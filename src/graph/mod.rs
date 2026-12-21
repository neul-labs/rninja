mod node;

pub use node::Node;

use crate::error::GraphError;
use crate::parser::{Build, Manifest, Rule};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Hash a command string for quick comparison
#[inline]
fn hash_command(cmd: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    let mut hasher = DefaultHasher::new();
    cmd.hash(&mut hasher);
    hasher.finish()
}

/// The items of `list` whose position plus `offset` is not in `positions`
fn without_positions(list: &[String], offset: usize, positions: &[usize]) -> Vec<String> {
    list.iter()
        .enumerate()
        .filter(|(i, _)| !positions.contains(&(offset + i)))
        .map(|(_, item)| item.clone())
        .collect()
}

/// The build graph - a DAG of nodes representing build targets
#[derive(Debug)]
pub struct Graph {
    /// All nodes indexed by output path
    nodes: HashMap<String, Node>,
    /// Rules from the manifest
    #[allow(dead_code)]
    rules: HashMap<String, Rule>,
    /// Global variables for expansion
    variables: HashMap<String, String>,
    /// Pool depths for parallelism limiting
    pools: HashMap<String, usize>,
    /// Warnings raised while building the graph, for the caller to print
    warnings: Vec<String>,
}

/// What to do when two build edges produce the same output (`-w dupbuild=`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DupeEdgeAction {
    /// Stop with a "multiple rules generate" error (`dupbuild=err`, the default).
    #[default]
    Error,
    /// Warn and keep the first edge that produces the output (`dupbuild=warn`).
    Warn,
}

/// Options for building the graph, set by the `-w` flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphOptions {
    pub dupe_edge_action: DupeEdgeAction,
}

impl Graph {
    /// Build a graph from a parsed manifest with the default options
    pub fn from_manifest(manifest: &Manifest) -> Result<Self, GraphError> {
        Self::from_manifest_with_options(manifest, GraphOptions::default())
    }

    /// Build a graph from a parsed manifest
    pub fn from_manifest_with_options(
        manifest: &Manifest,
        options: GraphOptions,
    ) -> Result<Self, GraphError> {
        let mut graph = Self {
            nodes: HashMap::new(),
            rules: manifest.rules.clone(),
            variables: manifest.variables.clone(),
            pools: manifest
                .pools
                .iter()
                .map(|(k, v)| (k.clone(), v.depth))
                .collect(),
            warnings: Vec::new(),
        };

        // First pass: create nodes for all build outputs
        for build in &manifest.builds {
            // Positions (in all_outputs() order) of outputs that an earlier
            // edge, or an earlier position in this edge, already produces.
            let mut seen = HashSet::new();
            let mut duplicates = Vec::new();
            for (index, output) in build.all_outputs().enumerate() {
                if graph.nodes.contains_key(output) || !seen.insert(output) {
                    if options.dupe_edge_action == DupeEdgeAction::Error {
                        return Err(GraphError::DuplicateOutput {
                            output: output.to_string(),
                        });
                    }
                    graph.warnings.push(format!(
                        "multiple rules generate {}. builds involving this target \
                         will not be correct; continuing anyway",
                        output
                    ));
                    duplicates.push(index);
                }
            }

            // With dupbuild=warn the first edge keeps the output. As in Ninja,
            // the output is dropped from this edge, so $out no longer names
            // it; an edge left with no outputs adds no nodes.
            let trimmed;
            let build = if duplicates.is_empty() {
                build
            } else {
                let explicit = build.outputs.len();
                trimmed = Build {
                    outputs: without_positions(&build.outputs, 0, &duplicates),
                    implicit_outputs: without_positions(
                        &build.implicit_outputs,
                        explicit,
                        &duplicates,
                    ),
                    ..build.clone()
                };
                &trimmed
            };

            let rule = manifest.rules.get(&build.rule);
            let expand = |s: Option<&String>, quote| {
                s.map(|s| graph.expand_var(s, build, rule, quote))
                    .transpose()
            };
            let command = expand(rule.and_then(|r| r.command.as_ref()), true)?;
            let description = expand(rule.and_then(|r| r.description.as_ref()), true)?;
            let depfile = expand(rule.and_then(|r| r.depfile.as_ref()), false)?.unwrap_or_default();
            let deps_style =
                expand(rule.and_then(|r| r.deps.as_ref()), false)?.filter(|s| !s.is_empty());
            let rspfile = expand(rule.and_then(|r| r.rspfile.as_ref()), false)?;
            let rspfile_content = expand(rule.and_then(|r| r.rspfile_content.as_ref()), true)?;

            // Pre-compute command hash for fast up-to-date checking
            let command_hash = command.as_ref().map(|c| hash_command(c)).unwrap_or(0);

            for output in build.all_outputs() {
                let node = Node {
                    path: output.to_string(),
                    command: command.clone(),
                    command_hash,
                    description: description.clone(),
                    deps: build.all_deps().map(|s| s.to_string()).collect(),
                    order_only_count: build.order_only_deps.len(),
                    rule: build.rule.clone(),
                    is_phony: build.rule == "phony",
                    is_source: false,
                    restat: rule.map(|r| r.restat).unwrap_or(false),
                    depfile: depfile.clone(),
                    deps_style: deps_style.clone(),
                    pool: rule.and_then(|r| r.pool.clone()),
                    generator: rule.map(|r| r.generator).unwrap_or(false),
                    rspfile: rspfile.clone(),
                    rspfile_content: rspfile_content.clone(),
                };

                graph.nodes.insert(output.to_string(), node);
            }
        }

        // Second pass: create implicit nodes for source files (files with no build rule)
        let mut source_files = HashSet::new();
        for node in graph.nodes.values() {
            for dep in &node.deps {
                if !graph.nodes.contains_key(dep) {
                    source_files.insert(dep.clone());
                }
            }
        }

        for source in source_files {
            graph.nodes.insert(
                source.clone(),
                Node {
                    path: source,
                    is_source: true,
                    ..Default::default()
                },
            );
        }

        // Validate: check for cycles
        graph.check_cycles()?;

        Ok(graph)
    }

    /// Get a node by path
    pub fn get_node(&self, path: &str) -> Option<&Node> {
        self.nodes.get(path)
    }

    /// Warnings raised while building the graph, such as duplicate outputs
    /// under `-w dupbuild=warn`, in manifest order
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Get all nodes
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// Get pool depths for parallelism limiting
    pub fn pool_depths(&self) -> HashMap<String, usize> {
        self.pools.clone()
    }

    /// Get nodes in topological order for given targets
    pub fn topo_order(&self, targets: &[&str]) -> Result<Vec<&Node>, GraphError> {
        let mut result = Vec::new();
        let mut visited = HashSet::new();
        let mut in_stack = HashSet::new();

        for target in targets {
            self.topo_visit(target, &mut visited, &mut in_stack, &mut result)?;
        }

        Ok(result)
    }

    /// Get topological order as paths (for compatibility)
    pub fn topological_order(&self, targets: &[&str]) -> Result<Vec<String>, GraphError> {
        let nodes = self.topo_order(targets)?;
        Ok(nodes.iter().map(|n| n.path.clone()).collect())
    }

    /// Get all built outputs (non-source nodes)
    pub fn outputs(&self) -> Vec<&str> {
        self.nodes
            .values()
            .filter(|n| !n.is_source)
            .map(|n| n.path.as_str())
            .collect()
    }

    /// Find the shortest path between two nodes
    pub fn find_path(&self, from: &str, to: &str) -> Option<Vec<String>> {
        use std::collections::VecDeque;

        let mut queue = VecDeque::new();
        let mut visited = HashSet::new();
        let mut parent: HashMap<String, String> = HashMap::new();

        queue.push_back(from.to_string());
        visited.insert(from.to_string());

        while let Some(current) = queue.pop_front() {
            if current == to {
                // Reconstruct path
                let mut path = vec![to.to_string()];
                let mut node = to.to_string();
                while let Some(p) = parent.get(&node) {
                    path.push(p.clone());
                    node = p.clone();
                }
                path.reverse();
                return Some(path);
            }

            if let Some(n) = self.nodes.get(&current) {
                for dep in &n.deps {
                    if !visited.contains(dep) {
                        visited.insert(dep.clone());
                        parent.insert(dep.clone(), current.clone());
                        queue.push_back(dep.clone());
                    }
                }
            }
        }

        None
    }

    /// Generate GraphViz DOT format for targets
    pub fn to_dot(&self, targets: &[&str]) -> String {
        let mut lines = vec![
            "digraph ninja {".to_string(),
            "  rankdir=BT;".to_string(),
            "  node [shape=box];".to_string(),
        ];

        // Collect all nodes reachable from targets
        let mut to_visit: Vec<&str> = targets.to_vec();
        let mut visited = HashSet::new();

        while let Some(path) = to_visit.pop() {
            if visited.contains(path) {
                continue;
            }
            visited.insert(path.to_string());

            if let Some(node) = self.nodes.get(path) {
                let node_id = escape_dot_id(path);
                let shape = if node.is_source { "ellipse" } else { "box" };
                lines.push(format!(
                    "  {} [shape={}, label=\"{}\"];",
                    node_id,
                    shape,
                    escape_dot_label(path)
                ));

                for dep in &node.deps {
                    let dep_id = escape_dot_id(dep);
                    lines.push(format!("  {} -> {};", dep_id, node_id));
                    to_visit.push(dep);
                }
            }
        }

        lines.push("}".to_string());
        lines.join("\n")
    }

    /// Get inputs for a target
    pub fn inputs_for(&self, target: &str) -> Option<&Vec<String>> {
        self.nodes.get(target).map(|n| &n.deps)
    }

    /// Get all outputs that depend on a given target
    pub fn outputs_for(&self, target: &str) -> Vec<&str> {
        self.nodes
            .values()
            .filter(|n| n.deps.contains(&target.to_string()))
            .map(|n| n.path.as_str())
            .collect()
    }

    fn topo_visit<'a>(
        &'a self,
        target: &str,
        visited: &mut HashSet<String>,
        in_stack: &mut HashSet<String>,
        result: &mut Vec<&'a Node>,
    ) -> Result<(), GraphError> {
        if visited.contains(target) {
            return Ok(());
        }

        if in_stack.contains(target) {
            return Err(GraphError::Cycle {
                target: target.to_string(),
            });
        }

        let node = self
            .nodes
            .get(target)
            .ok_or_else(|| GraphError::UnknownTarget {
                target: target.to_string(),
            })?;

        in_stack.insert(target.to_string());

        for dep in &node.deps {
            self.topo_visit(dep, visited, in_stack, result)?;
        }

        in_stack.remove(target);
        visited.insert(target.to_string());
        result.push(node);

        Ok(())
    }

    fn check_cycles(&self) -> Result<(), GraphError> {
        let mut visited = HashSet::new();
        let mut in_stack = HashSet::new();

        for path in self.nodes.keys() {
            self.check_cycles_visit(path, &mut visited, &mut in_stack)?;
        }

        Ok(())
    }

    fn check_cycles_visit(
        &self,
        path: &str,
        visited: &mut HashSet<String>,
        in_stack: &mut HashSet<String>,
    ) -> Result<(), GraphError> {
        if visited.contains(path) {
            return Ok(());
        }

        if in_stack.contains(path) {
            return Err(GraphError::Cycle {
                target: path.to_string(),
            });
        }

        in_stack.insert(path.to_string());

        if let Some(node) = self.nodes.get(path) {
            for dep in &node.deps {
                self.check_cycles_visit(dep, visited, in_stack)?;
            }
        }

        in_stack.remove(path);
        visited.insert(path.to_string());

        Ok(())
    }

    /// Evaluate rule bindings once. An unbound name contributes no text.
    fn expand_var(
        &self,
        s: &str,
        build: &Build,
        rule: Option<&Rule>,
        quote: bool,
    ) -> Result<String, GraphError> {
        crate::parser::expand(s, |key, result| {
            let paths = match key {
                "in" | "in_newline" => &build.inputs[..],
                "out" => &build.outputs[..],
                "first_input" => &build.inputs[..build.inputs.len().min(1)],
                "first_output" => &build.outputs[..build.outputs.len().min(1)],
                _ => {
                    if let Some(value) = build
                        .variables
                        .get(key)
                        .or_else(|| rule.and_then(|r| r.variables.get(key)))
                        .or_else(|| self.variables.get(key))
                    {
                        result.push_str(value);
                    }
                    return;
                }
            };
            for (index, path) in paths.iter().enumerate() {
                if index > 0 {
                    result.push(if key == "in_newline" { '\n' } else { ' ' });
                }
                if quote {
                    append_quoted_path(result, path);
                } else {
                    result.push_str(path);
                }
            }
        })
        .map_err(GraphError::InvalidBinding)
    }
}

#[cfg(windows)]
fn append_quoted_path(out: &mut String, path: &str) {
    if !path.contains([' ', '"']) {
        out.push_str(path);
        return;
    }
    out.push('"');
    let mut backslashes = 0;
    for ch in path.chars() {
        // Double backslashes before a quote, including the closing quote.
        if ch == '"' {
            out.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
        out.push(ch);
    }
    out.extend(std::iter::repeat_n('\\', backslashes));
    out.push('"');
}

#[cfg(not(windows))]
fn append_quoted_path(out: &mut String, path: &str) {
    if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_+-./".contains(c))
    {
        out.push_str(path);
    } else {
        out.push('\'');
        out.push_str(&path.replace('\'', "'\\''"));
        out.push('\'');
    }
}

fn escape_dot_id(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn escape_dot_label(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;

    #[test]
    fn command_expansion_uses_complete_names_and_preserves_literal_dollars() {
        let manifest = parser::parse(
            r#"
prefix = cc
rule cc
    command = ${LAUNCHER}${CODE_CHECK}$prefix $FLAGS $in $in_newline $out $$in $input
build obj: cc a b | implicit || order
    FLAGS = -Wall
"#,
        )
        .unwrap();
        let graph = Graph::from_manifest(&manifest).unwrap();
        assert_eq!(
            graph.get_node("obj").unwrap().command.as_deref(),
            Some("cc -Wall a b a\nb obj $in ")
        );
    }

    #[test]
    fn command_paths_are_quoted_but_depfile_paths_are_raw() {
        let manifest = parser::parse("rule cc\n  command = cc $in -o $out\n  depfile = $out.d\nbuild my$ obj: cc my$ file.c\n").unwrap();
        let graph = Graph::from_manifest(&manifest).unwrap();
        let node = graph.get_node("my obj").unwrap();
        assert_eq!(node.depfile, "my obj.d");
        #[cfg(windows)]
        assert_eq!(
            node.command.as_deref(),
            Some(r#"cc "my file.c" -o "my obj""#)
        );
        #[cfg(not(windows))]
        assert_eq!(node.command.as_deref(), Some("cc 'my file.c' -o 'my obj'"));
    }

    #[test]
    fn test_simple_graph() {
        let content = r#"
rule cc
    command = gcc -c $in -o $out

build foo.o: cc foo.c
build bar.o: cc bar.c
build prog: phony foo.o bar.o
"#;
        let manifest = parser::parse(content).unwrap();
        let graph = Graph::from_manifest(&manifest).unwrap();

        assert!(graph.get_node("foo.o").is_some());
        assert!(graph.get_node("bar.o").is_some());
        assert!(graph.get_node("prog").is_some());
        assert!(graph.get_node("foo.c").is_some()); // source file
    }

    #[test]
    fn test_topo_order() {
        let content = r#"
rule cc
    command = gcc -c $in -o $out
rule link
    command = gcc $in -o $out

build foo.o: cc foo.c
build bar.o: cc bar.c
build prog: link foo.o bar.o
"#;
        let manifest = parser::parse(content).unwrap();
        let graph = Graph::from_manifest(&manifest).unwrap();

        let order = graph.topo_order(&["prog"]).unwrap();
        let paths: Vec<&str> = order.iter().map(|n| n.path.as_str()).collect();

        // prog should come after foo.o and bar.o
        let prog_idx = paths.iter().position(|&p| p == "prog").unwrap();
        let foo_idx = paths.iter().position(|&p| p == "foo.o").unwrap();
        let bar_idx = paths.iter().position(|&p| p == "bar.o").unwrap();

        assert!(foo_idx < prog_idx);
        assert!(bar_idx < prog_idx);
    }

    #[test]
    fn test_cycle_detection() {
        let content = r#"
rule cc
    command = echo

build a: cc b
build b: cc c
build c: cc a
"#;
        let manifest = parser::parse(content).unwrap();
        let result = Graph::from_manifest(&manifest);
        assert!(matches!(result, Err(GraphError::Cycle { .. })));
    }

    /// Two edges produce `a`; the second also produces `b`.
    const DUPLICATE_OUTPUT: &str = r#"
rule first
    command = echo first $out
rule second
    command = echo second $out

build a: first x
build a b: second y
"#;

    fn warn_on_duplicates() -> GraphOptions {
        GraphOptions {
            dupe_edge_action: DupeEdgeAction::Warn,
        }
    }

    #[test]
    fn duplicate_output_is_an_error_by_default() {
        let manifest = parser::parse(DUPLICATE_OUTPUT).unwrap();
        for result in [
            Graph::from_manifest(&manifest),
            Graph::from_manifest_with_options(&manifest, GraphOptions::default()),
        ] {
            assert!(
                matches!(&result, Err(GraphError::DuplicateOutput { output }) if output == "a"),
                "{result:?}"
            );
        }
    }

    #[test]
    fn dupbuild_warn_keeps_the_first_edge_for_a_duplicate_output() {
        let manifest = parser::parse(DUPLICATE_OUTPUT).unwrap();
        let graph = Graph::from_manifest_with_options(&manifest, warn_on_duplicates()).unwrap();

        let a = graph.get_node("a").unwrap();
        assert_eq!(a.command.as_deref(), Some("echo first a"));
        assert_eq!(a.rule, "first");
        assert_eq!(a.deps, vec!["x"]);

        // The second edge still builds `b`, and its $out no longer names `a`.
        let b = graph.get_node("b").unwrap();
        assert_eq!(b.command.as_deref(), Some("echo second b"));
        assert_eq!(b.deps, vec!["y"]);

        assert_eq!(
            graph.warnings(),
            [
                "multiple rules generate a. builds involving this target will not be \
              correct; continuing anyway"
            ]
        );
    }

    #[test]
    fn dupbuild_warn_drops_an_edge_whose_outputs_are_all_taken() {
        let content = r#"
rule first
    command = echo first $out
rule second
    command = echo second $out

build a c: first x
build c a: second y
"#;
        let manifest = parser::parse(content).unwrap();
        let graph = Graph::from_manifest_with_options(&manifest, warn_on_duplicates()).unwrap();

        assert_eq!(graph.get_node("a").unwrap().rule, "first");
        assert_eq!(
            graph.get_node("c").unwrap().command.as_deref(),
            Some("echo first a c")
        );
        // `y` was only an input of the dropped edge, so it is not in the graph.
        assert!(graph.get_node("y").is_none());
        assert_eq!(graph.warnings().len(), 2);
    }

    #[test]
    fn dupbuild_warn_drops_a_duplicate_implicit_output() {
        let mut manifest =
            parser::parse("rule r\n    command = echo $out\nbuild a: r x\nbuild b: r y\n").unwrap();
        manifest.builds[0].implicit_outputs = vec!["a.d".to_string()];
        manifest.builds[1].implicit_outputs = vec!["a.d".to_string(), "b.d".to_string()];

        let graph = Graph::from_manifest_with_options(&manifest, warn_on_duplicates()).unwrap();

        assert_eq!(graph.get_node("a.d").unwrap().deps, vec!["x"]);
        assert_eq!(graph.get_node("b.d").unwrap().deps, vec!["y"]);
        assert_eq!(
            graph.get_node("b").unwrap().command.as_deref(),
            Some("echo b")
        );
        assert_eq!(graph.warnings().len(), 1);
        assert!(graph.warnings()[0].starts_with("multiple rules generate a.d."));
    }

    #[test]
    fn graph_without_duplicates_has_no_warnings() {
        let manifest = parser::parse("rule cc\n    command = cc\nbuild a: cc b\n").unwrap();
        let graph = Graph::from_manifest_with_options(&manifest, warn_on_duplicates()).unwrap();
        assert!(graph.warnings().is_empty());
    }
}
