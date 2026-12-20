mod lexer;
mod manifest;

pub(crate) use lexer::expand;
use lexer::PathReader;
pub use manifest::{Build, Manifest, Pool, Rule};

use crate::error::ParseError;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Parse a ninja build file and return the manifest
pub fn parse(content: &str) -> Result<Manifest, ParseError> {
    parse_with_base(content, None)
}

/// Parse a ninja build file with a base directory for includes
pub fn parse_file(path: &Path) -> Result<Manifest, ParseError> {
    let content = std::fs::read_to_string(path).map_err(|e| ParseError::Syntax {
        line: 0,
        message: format!("failed to read {}: {}", path.display(), e),
    })?;

    let base_dir = path.parent().map(|p| p.to_path_buf());
    parse_with_base(&content, base_dir)
}

fn parse_with_base(content: &str, base_dir: Option<PathBuf>) -> Result<Manifest, ParseError> {
    let mut parser = Parser::new(content, base_dir);
    parser.parse()
}

struct Parser<'a> {
    lexer: lexer::Lexer<'a>,
    manifest: Manifest,
    current_line: usize,
    base_dir: Option<PathBuf>,
    included_files: HashSet<PathBuf>,
}

impl<'a> Parser<'a> {
    fn new(content: &'a str, base_dir: Option<PathBuf>) -> Self {
        Self {
            lexer: lexer::Lexer::new(content),
            manifest: Manifest::default(),
            current_line: 1,
            base_dir,
            included_files: HashSet::new(),
        }
    }

    fn parse(&mut self) -> Result<Manifest, ParseError> {
        while let Some(line) = self.lexer.next_line() {
            self.current_line = self.lexer.line_number();

            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some(rest) = line.strip_prefix("rule ") {
                self.parse_rule(rest.trim())?;
            } else if let Some(rest) = line.strip_prefix("build ") {
                self.parse_build(rest)?;
            } else if let Some(rest) = line.strip_prefix("default ") {
                self.parse_default(rest)?;
            } else if let Some(rest) = line.strip_prefix("pool ") {
                self.parse_pool(rest.trim())?;
            } else if let Some(rest) = line.strip_prefix("include ") {
                self.parse_include(rest)?;
            } else if let Some(rest) = line.strip_prefix("subninja ") {
                self.parse_subninja(rest)?;
            } else if line.contains('=') {
                self.parse_variable(line)?;
            } else {
                return Err(ParseError::Syntax {
                    line: self.current_line,
                    message: format!("unexpected line: {}", line),
                });
            }
        }

        Ok(std::mem::take(&mut self.manifest))
    }

    fn parse_rule(&mut self, name: &str) -> Result<(), ParseError> {
        if self.manifest.rules.contains_key(name) {
            return Err(ParseError::DuplicateRule {
                name: name.to_string(),
            });
        }

        let mut rule = Rule {
            name: name.to_string(),
            ..Default::default()
        };

        // Parse indented variables
        while let Some(line) = self.lexer.peek_line() {
            if !line.starts_with(' ') && !line.starts_with('\t') {
                break;
            }
            let line = self.lexer.next_line().ok_or_else(|| ParseError::Syntax {
                line: self.current_line,
                message: "unexpected end of file while parsing rule".to_string(),
            })?;
            self.current_line = self.lexer.line_number();

            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim();
                let value = value.trim_start();
                match key {
                    "command" => rule.command = Some(value.to_string()),
                    "description" => rule.description = Some(value.to_string()),
                    "depfile" => rule.depfile = Some(value.to_string()),
                    "deps" => rule.deps = Some(value.to_string()),
                    "generator" => rule.generator = value == "1" || value == "true",
                    "restat" => rule.restat = value == "1" || value == "true",
                    "rspfile" => rule.rspfile = Some(value.to_string()),
                    "rspfile_content" => rule.rspfile_content = Some(value.to_string()),
                    "pool" => rule.pool = Some(value.to_string()),
                    _ => {
                        // Store unknown variables for later expansion
                        rule.variables.insert(key.to_string(), value.to_string());
                    }
                }
            }
        }

        self.manifest.rules.insert(name.to_string(), rule);
        Ok(())
    }

    fn parse_build(&mut self, line: &str) -> Result<(), ParseError> {
        let line_number = self.current_line;
        let mut build = Build::default();

        // As in Ninja, edge bindings are evaluated in the enclosing scope,
        // then the paths are evaluated with the edge bindings in scope.
        while let Some(line) = self.lexer.peek_line() {
            if !line.starts_with(' ') && !line.starts_with('\t') {
                break;
            }
            let line = self.lexer.next_line().ok_or_else(|| ParseError::Syntax {
                line: self.current_line,
                message: "unexpected end of file while parsing build".to_string(),
            })?;
            self.current_line = self.lexer.line_number();

            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some((key, value)) = line.split_once('=') {
                build.variables.insert(
                    key.trim().to_string(),
                    self.eval_binding(value.trim_start())?,
                );
            }
        }

        let mut paths = PathReader::new(line, line_number, &self.manifest.variables);
        paths.locals = Some(&build.variables);
        build.outputs = paths.read_paths()?;
        if paths.eat("|") {
            build.implicit_outputs = paths.read_paths()?;
        }
        if build.outputs.is_empty() && build.implicit_outputs.is_empty() {
            return Err(paths.error("expected path"));
        }
        if !paths.eat(":") {
            return Err(paths.error("expected ':' ($ also escapes ':')"));
        }
        build.rule = paths.read_ident()?;
        build.inputs = paths.read_paths()?;
        if paths.eat("|") {
            build.implicit_deps = paths.read_paths()?;
        }
        if paths.eat("||") {
            build.order_only_deps = paths.read_paths()?;
        }
        paths.finish()?;
        self.manifest.builds.push(build);
        Ok(())
    }

    fn parse_default(&mut self, line: &str) -> Result<(), ParseError> {
        let mut paths = PathReader::new(line, self.current_line, &self.manifest.variables);
        let targets = paths.read_paths()?;
        if targets.is_empty() {
            return Err(paths.error("expected target name"));
        }
        paths.finish()?;
        self.manifest.defaults.extend(targets);
        Ok(())
    }

    fn parse_pool(&mut self, name: &str) -> Result<(), ParseError> {
        let mut pool = Pool {
            name: name.to_string(),
            depth: 1,
        };

        // Parse indented variables
        while let Some(line) = self.lexer.peek_line() {
            if !line.starts_with(' ') && !line.starts_with('\t') {
                break;
            }
            let line = self.lexer.next_line().ok_or_else(|| ParseError::Syntax {
                line: self.current_line,
                message: "unexpected end of file while parsing pool".to_string(),
            })?;
            self.current_line = self.lexer.line_number();

            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "depth" {
                    pool.depth = value.trim().parse().unwrap_or(1);
                }
            }
        }

        self.manifest.pools.insert(name.to_string(), pool);
        Ok(())
    }

    fn parse_include(&mut self, path: &str) -> Result<(), ParseError> {
        let path = self.include_path(path)?;
        let full_path = self.resolve_path(&path);

        // Check for circular includes
        if self.included_files.contains(&full_path) {
            return Err(ParseError::CircularInclude {
                path: full_path.display().to_string(),
            });
        }

        // Read and parse the included file
        let content = std::fs::read_to_string(&full_path).map_err(|e| ParseError::Syntax {
            line: self.current_line,
            message: format!("failed to include {}: {}", full_path.display(), e),
        })?;

        self.included_files.insert(full_path.clone());
        self.manifest.includes.push(path);

        // Parse included content into the same manifest (same scope)
        let mut sub_parser = Parser {
            lexer: lexer::Lexer::new(&content),
            manifest: std::mem::take(&mut self.manifest),
            current_line: 1,
            base_dir: full_path.parent().map(|p| p.to_path_buf()),
            included_files: self.included_files.clone(),
        };

        self.manifest = sub_parser.parse()?;
        self.included_files = sub_parser.included_files;

        Ok(())
    }

    fn parse_subninja(&mut self, path: &str) -> Result<(), ParseError> {
        let path = self.include_path(path)?;
        let full_path = self.resolve_path(&path);

        // Check for circular includes
        if self.included_files.contains(&full_path) {
            return Err(ParseError::CircularInclude {
                path: full_path.display().to_string(),
            });
        }

        // Read and parse the subninja file
        let content = std::fs::read_to_string(&full_path).map_err(|e| ParseError::Syntax {
            line: self.current_line,
            message: format!("failed to include subninja {}: {}", full_path.display(), e),
        })?;

        self.included_files.insert(full_path.clone());
        self.manifest.subninjas.push(path);

        // Parse subninja content with separate scope (new variables, but shares rules/pools/builds)
        let mut sub_manifest = Manifest {
            rules: self.manifest.rules.clone(),
            variables: self.manifest.variables.clone(),
            pools: self.manifest.pools.clone(),
            ..Default::default()
        };

        let mut sub_parser = Parser {
            lexer: lexer::Lexer::new(&content),
            manifest: sub_manifest,
            current_line: 1,
            base_dir: full_path.parent().map(|p| p.to_path_buf()),
            included_files: self.included_files.clone(),
        };

        sub_manifest = sub_parser.parse()?;
        self.included_files = sub_parser.included_files;

        // Merge results back: builds, defaults, new rules, new pools
        self.manifest.builds.extend(sub_manifest.builds);
        self.manifest.defaults.extend(sub_manifest.defaults);
        for (k, v) in sub_manifest.rules {
            self.manifest.rules.entry(k).or_insert(v);
        }
        for (k, v) in sub_manifest.pools {
            self.manifest.pools.entry(k).or_insert(v);
        }

        Ok(())
    }

    fn parse_variable(&mut self, line: &str) -> Result<(), ParseError> {
        if let Some((key, value)) = line.split_once('=') {
            let value = self.eval_binding(value.trim_start())?;
            self.manifest.variables.insert(key.trim().to_owned(), value);
        }
        Ok(())
    }

    fn eval_binding(&self, value: &str) -> Result<String, ParseError> {
        expand(value, |key, out| {
            if let Some(value) = self.manifest.variables.get(key) {
                out.push_str(value);
            }
        })
        .map_err(|message| ParseError::Syntax {
            line: self.current_line,
            message: message.to_owned(),
        })
    }

    fn include_path(&self, line: &str) -> Result<String, ParseError> {
        let mut reader = PathReader::new(line, self.current_line, &self.manifest.variables);
        let mut paths = reader.read_paths()?;
        reader.finish()?;
        if paths.len() != 1 {
            return Err(reader.error("expected one include path"));
        }
        Ok(paths.remove(0))
    }

    fn resolve_path(&self, path: &str) -> PathBuf {
        let p = Path::new(path);
        if p.is_absolute() {
            p.to_path_buf()
        } else if let Some(base) = &self.base_dir {
            base.join(p)
        } else {
            p.to_path_buf()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_rule() {
        let content = r#"
rule cc
    command = gcc -c $in -o $out
    description = Compiling $in
"#;
        let manifest = parse(content).unwrap();
        assert!(manifest.rules.contains_key("cc"));
        let rule = &manifest.rules["cc"];
        assert_eq!(rule.command, Some("gcc -c $in -o $out".to_string()));
    }

    #[test]
    fn test_parse_build() {
        let content = r#"
rule cc
    command = gcc -c $in -o $out

build foo.o: cc foo.c | header.h
"#;
        let manifest = parse(content).unwrap();
        assert_eq!(manifest.builds.len(), 1);
        let build = &manifest.builds[0];
        assert_eq!(build.outputs, vec!["foo.o"]);
        assert_eq!(build.rule, "cc");
        assert_eq!(build.inputs, vec!["foo.c"]);
        assert_eq!(build.implicit_deps, vec!["header.h"]);
    }

    #[test]
    fn cmake_drive_letters_are_not_build_separators() {
        let manifest = parse(
            "build build.ninja C$:/build/cmake_install.cmake: RERUN_CMAKE | C$:/Program$ Files/CMake/module.cmake\n\
             build C$:/Program$ Files/CMake/module.cmake C$:/src/CMakeLists.txt: phony\n",
        )
        .unwrap();
        let rerun = &manifest.builds[0];
        assert_eq!(
            rerun.outputs,
            ["build.ninja", "C:/build/cmake_install.cmake"]
        );
        assert_eq!(rerun.rule, "RERUN_CMAKE");
        assert_eq!(rerun.implicit_deps, ["C:/Program Files/CMake/module.cmake"]);
        assert_eq!(
            manifest.builds[1].outputs,
            [
                "C:/Program Files/CMake/module.cmake",
                "C:/src/CMakeLists.txt"
            ]
        );
        crate::graph::Graph::from_manifest(&manifest).unwrap();
    }

    #[test]
    fn escaped_paths_and_bindings_are_evaluated_once() {
        let manifest = parse(
            r#"dir = C$:/out$ files
dir.name = $dir/sub
build ${dir.name}/$$obj|$dir/file$:.d: cc $src/file$ 1.c|$$one two$$$ three||$dir/stamp
  src = D$:/source$ code
default ${dir.name}/$$obj $dir/file$:.d
"#,
        )
        .unwrap();
        let edge = &manifest.builds[0];
        assert_eq!(edge.outputs, ["C:/out files/sub/$obj"]);
        assert_eq!(edge.implicit_outputs, ["C:/out files/file:.d"]);
        assert_eq!(edge.inputs, ["D:/source code/file 1.c"]);
        assert_eq!(edge.implicit_deps, ["$one", "two$ three"]);
        assert_eq!(edge.order_only_deps, ["C:/out files/stamp"]);
        assert_eq!(
            manifest.defaults,
            ["C:/out files/sub/$obj", "C:/out files/file:.d"]
        );
    }

    #[test]
    fn escaped_dollars_before_delimiters_and_continuations() {
        let manifest = parse("build price$$: phony part$\r\n  two abc$$$\n   def\n").unwrap();
        assert_eq!(manifest.builds[0].outputs, ["price$"]);
        assert_eq!(manifest.builds[0].inputs, ["parttwo", "abc$def"]);
    }

    #[test]
    fn include_and_subninja_use_the_same_path_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("build.ninja");
        std::fs::write(
            &path,
            "include common$ rules.ninja\nsubninja $$sub$ file.ninja\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("common rules.ninja"),
            "dir = C$:/out$ files\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("$sub file.ninja"),
            "build $dir/app: phony\n",
        )
        .unwrap();
        let manifest = parse_file(&path).unwrap();
        assert_eq!(manifest.builds[0].outputs, ["C:/out files/app"]);
    }

    #[test]
    fn invalid_escapes_and_missing_separators_are_errors() {
        for line in [
            "build x$!: phony",
            "build x$: phony",
            "build ${x: phony",
            "build $missing: phony",
        ] {
            assert!(
                matches!(parse(line), Err(ParseError::Syntax { line: 1, .. })),
                "{line}"
            );
        }
    }

    #[test]
    fn test_parse_default() {
        let content = r#"
default foo bar
"#;
        let manifest = parse(content).unwrap();
        assert_eq!(manifest.defaults, vec!["foo", "bar"]);
    }

    #[test]
    fn test_parse_pool() {
        let content = r#"
pool link_pool
    depth = 4
"#;
        let manifest = parse(content).unwrap();
        assert!(manifest.pools.contains_key("link_pool"));
        assert_eq!(manifest.pools["link_pool"].depth, 4);
    }

    #[test]
    fn test_parse_variables() {
        let content = r#"
builddir = out
cflags = -Wall

rule cc
    command = gcc $cflags -c $in -o $out

build $builddir/foo.o: cc foo.c
"#;
        let manifest = parse(content).unwrap();
        assert_eq!(manifest.variables.get("builddir"), Some(&"out".to_string()));
        assert_eq!(manifest.builds[0].outputs, vec!["out/foo.o"]);
    }
}
