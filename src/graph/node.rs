use std::time::SystemTime;

/// Why a depfile marks a node dirty
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveredDirty {
    /// The depfile from the last run is missing or unreadable.
    MissingDepfile,
    /// A dependency the depfile lists no longer exists.
    Missing(String),
    /// A dependency the depfile lists is newer than the output.
    Newer(String),
}

/// A node in the build graph
#[derive(Debug, Default, Clone)]
pub struct Node {
    /// The output path this node produces
    pub path: String,
    /// The expanded command to run
    pub command: Option<String>,
    /// Pre-computed hash of the command (for fast comparison in up-to-date checks)
    pub command_hash: u64,
    /// Human-readable description
    pub description: Option<String>,
    /// Dependencies (paths of other nodes)
    pub deps: Vec<String>,
    /// Trailing dependencies that affect scheduling but not freshness.
    pub order_only_count: usize,
    /// Rule name
    pub rule: String,
    /// Is this a phony target?
    pub is_phony: bool,
    /// Is this a source file (no build rule)?
    pub is_source: bool,
    /// Should we re-stat after running to check if output changed?
    pub restat: bool,
    /// Path to depfile for discovered dependencies
    pub depfile: String,
    /// Pool name for parallelism limiting
    pub pool: Option<String>,
    /// Is this a generator rule?
    pub generator: bool,
    /// Response file path
    pub rspfile: Option<String>,
    /// Response file content
    pub rspfile_content: Option<String>,
}

impl Node {
    pub fn dirty_check_deps(&self) -> &[String] {
        &self.deps[..self.deps.len() - self.order_only_count]
    }

    /// Check if this node needs to be rebuilt
    pub fn needs_rebuild(&self) -> bool {
        if self.is_phony {
            return true; // phony targets always "run"
        }

        if self.is_source {
            return false; // source files don't need building
        }

        // Check if output exists
        let output_path = std::path::Path::new(&self.path);
        if !output_path.exists() {
            return true;
        }

        // Check if any dependency is newer
        let output_mtime = match output_path.metadata().and_then(|m| m.modified()) {
            Ok(t) => t,
            Err(_) => return true,
        };

        for dep in self.dirty_check_deps() {
            let dep_path = std::path::Path::new(dep);
            if let Ok(meta) = dep_path.metadata() {
                if let Ok(dep_mtime) = meta.modified() {
                    if dep_mtime > output_mtime {
                        return true;
                    }
                }
            }
        }

        self.discovered_dep_dirty(output_mtime).is_some()
    }

    /// Check the dependencies recorded in this node's depfile.
    ///
    /// rninja keeps depfiles after a build, so the depfile from the last run
    /// is the record of which headers the command read (Ninja's deps log).
    /// Returns why the node is dirty, or `None` when it is clean:
    /// - the node has a depfile but it is missing or unreadable, so its
    ///   dependencies are unknown;
    /// - a recorded dependency is missing or newer than `output_mtime`.
    pub fn discovered_dep_dirty(&self, output_mtime: SystemTime) -> Option<DiscoveredDirty> {
        if self.depfile.is_empty() {
            return None;
        }
        let parsed = match crate::executor::depfile::parse(&self.depfile) {
            Ok(parsed) => parsed,
            Err(_) => return Some(DiscoveredDirty::MissingDepfile),
        };
        for dep in parsed.deps {
            match std::path::Path::new(&dep)
                .metadata()
                .and_then(|m| m.modified())
            {
                Ok(dep_mtime) if dep_mtime <= output_mtime => {}
                Ok(_) => return Some(DiscoveredDirty::Newer(dep)),
                Err(_) => return Some(DiscoveredDirty::Missing(dep)),
            }
        }
        None
    }

    /// Get a display string for this node (description or command)
    pub fn display(&self) -> &str {
        self.description
            .as_deref()
            .or(self.command.as_deref())
            .unwrap_or(&self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::path::Path;
    use std::time::Duration;

    fn set_mtime(path: &Path, t: SystemTime) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    /// An object built from `a.c` whose depfile also lists `foo.h`
    fn compiled_node(dir: &Path) -> (Node, SystemTime) {
        let base = SystemTime::now() - Duration::from_secs(100);
        for name in ["a.c", "foo.h", "a.o"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let depfile = dir.join("a.o.d");
        fs::write(
            &depfile,
            format!(
                "{}: {} \\\n  {}\n",
                dir.join("a.o").display(),
                dir.join("a.c").display(),
                dir.join("foo.h").display()
            ),
        )
        .unwrap();
        set_mtime(&dir.join("a.c"), base);
        set_mtime(&dir.join("foo.h"), base);
        let built = base + Duration::from_secs(10);
        set_mtime(&dir.join("a.o"), built);
        let node = Node {
            path: dir.join("a.o").display().to_string(),
            command: Some("cc".into()),
            deps: vec![dir.join("a.c").display().to_string()],
            depfile: depfile.display().to_string(),
            ..Default::default()
        };
        (node, built)
    }

    #[test]
    fn clean_when_depfile_headers_are_older() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _) = compiled_node(dir.path());
        assert!(!node.needs_rebuild());
    }

    #[test]
    fn newer_header_from_depfile_is_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let (node, built) = compiled_node(dir.path());
        set_mtime(&dir.path().join("foo.h"), built + Duration::from_secs(5));
        assert!(node.needs_rebuild());
        assert_eq!(
            node.discovered_dep_dirty(built),
            Some(DiscoveredDirty::Newer(
                dir.path().join("foo.h").display().to_string()
            ))
        );
    }

    #[test]
    fn missing_depfile_is_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let (node, built) = compiled_node(dir.path());
        fs::remove_file(&node.depfile).unwrap();
        assert!(node.needs_rebuild());
        assert_eq!(
            node.discovered_dep_dirty(built),
            Some(DiscoveredDirty::MissingDepfile)
        );
    }

    #[test]
    fn missing_header_from_depfile_is_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _) = compiled_node(dir.path());
        fs::remove_file(dir.path().join("foo.h")).unwrap();
        assert!(node.needs_rebuild());
    }

    #[test]
    fn node_without_depfile_ignores_depfile_check() {
        let dir = tempfile::tempdir().unwrap();
        let (mut node, built) = compiled_node(dir.path());
        node.depfile.clear();
        assert_eq!(node.discovered_dep_dirty(built), None);
        assert!(!node.needs_rebuild());
    }
}
