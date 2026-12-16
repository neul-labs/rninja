//! Server configuration

use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

/// Cache server configuration
#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    /// Listen address (e.g., "tcp://0.0.0.0:9999")
    #[serde(default = "default_listen_addr")]
    pub listen_addr: String,

    /// Storage directory for cache data
    #[serde(default = "default_storage_dir")]
    pub storage_dir: PathBuf,

    /// Maximum storage size in bytes (None = unlimited)
    #[serde(default)]
    pub max_storage_size: Option<u64>,

    /// Authentication configuration
    #[serde(default)]
    pub auth: AuthConfig,

    /// Number of worker threads (0 = auto)
    #[serde(default)]
    pub workers: usize,

    /// Maximum concurrent connections
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,

    /// Cache entry TTL (None = no expiry)
    #[serde(default)]
    pub entry_ttl_secs: Option<u64>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen_addr: default_listen_addr(),
            storage_dir: default_storage_dir(),
            max_storage_size: None,
            auth: AuthConfig::default(),
            workers: 0,
            max_connections: default_max_connections(),
            entry_ttl_secs: None,
        }
    }
}

impl ServerConfig {
    /// Load configuration from a TOML file
    pub fn from_file(path: &std::path::Path) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let config: ServerConfig = toml::from_str(&content)?;
        Ok(config)
    }

    /// Create config from environment variables
    pub fn from_env() -> Self {
        let mut config = Self::default();

        if let Ok(addr) = std::env::var("RNINJA_SERVER_LISTEN") {
            config.listen_addr = addr;
        }

        if let Ok(dir) = std::env::var("RNINJA_SERVER_STORAGE") {
            config.storage_dir = PathBuf::from(dir);
        }

        if let Ok(size) = std::env::var("RNINJA_SERVER_MAX_SIZE") {
            if let Ok(bytes) = parse_size(&size) {
                config.max_storage_size = Some(bytes);
            }
        }

        if let Ok(tokens) = std::env::var("RNINJA_SERVER_TOKENS") {
            config.auth.tokens = tokens.split(',').map(|s| s.trim().to_string()).collect();
        }

        if let Ok(ttl) = std::env::var("RNINJA_SERVER_ENTRY_TTL") {
            if let Ok(secs) = ttl.parse::<u64>() {
                config.entry_ttl_secs = Some(secs);
            }
        }

        config
    }

    /// Get entry TTL as Duration
    pub fn entry_ttl(&self) -> Option<Duration> {
        self.entry_ttl_secs.map(Duration::from_secs)
    }
}

/// Parse the text of a tokens file: one token per line, surrounding whitespace
/// trimmed, blank lines and lines starting with `#` ignored.
pub fn parse_tokens_file(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Work out the authentication tokens from the inline form (`--tokens` or
/// `RNINJA_SERVER_TOKENS`) and the file form (`--tokens-file` or
/// `RNINJA_SERVER_TOKENS_FILE`).
///
/// Returns `Ok(None)` when neither is set, so tokens from a config file are kept.
/// Setting both forms is an error, and so is a file that cannot be read.
pub fn resolve_tokens(
    inline: Option<&str>,
    file: Option<&std::path::Path>,
) -> Result<Option<Vec<String>>, String> {
    match (inline, file) {
        (Some(_), Some(_)) => Err(
            "Set either the inline tokens (--tokens or RNINJA_SERVER_TOKENS) or a tokens file \
             (--tokens-file or RNINJA_SERVER_TOKENS_FILE), not both"
                .to_string(),
        ),
        (Some(inline), None) => Ok(Some(
            inline.split(',').map(|s| s.trim().to_string()).collect(),
        )),
        (None, Some(path)) => std::fs::read_to_string(path)
            .map(|text| Some(parse_tokens_file(&text)))
            .map_err(|e| format!("Failed to read tokens file {}: {}", path.display(), e)),
        (None, None) => Ok(None),
    }
}

/// Authentication configuration
#[derive(Debug, Clone, Deserialize)]
pub struct AuthConfig {
    /// Valid authentication tokens
    #[serde(default)]
    pub tokens: Vec<String>,

    /// Whether authentication is required
    #[serde(default = "default_require_auth")]
    pub require_auth: bool,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            tokens: Vec::new(),
            require_auth: default_require_auth(),
        }
    }
}

fn default_listen_addr() -> String {
    "tcp://0.0.0.0:9999".to_string()
}

fn default_storage_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_DATA_HOME") {
        return PathBuf::from(dir).join("rninja-cached");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("rninja-cached");
    }
    PathBuf::from("/var/cache/rninja-cached")
}

fn default_max_connections() -> usize {
    100
}

fn default_require_auth() -> bool {
    true
}

/// Parse a size string like "1G", "500M", "1024K", or just bytes
fn parse_size(s: &str) -> Result<u64, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Err(());
    }

    let (num, mult) = if s.ends_with('G') || s.ends_with('g') {
        (&s[..s.len() - 1], 1024u64 * 1024 * 1024)
    } else if s.ends_with('M') || s.ends_with('m') {
        (&s[..s.len() - 1], 1024u64 * 1024)
    } else if s.ends_with('K') || s.ends_with('k') {
        (&s[..s.len() - 1], 1024u64)
    } else {
        (s, 1u64)
    };

    num.parse::<u64>().map(|n| n * mult).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = ServerConfig::default();
        assert_eq!(config.listen_addr, "tcp://0.0.0.0:9999");
        assert!(config.auth.require_auth);
    }

    #[test]
    fn test_parse_tokens_file() {
        let text = "# production tokens\n\n  alpha  \nbeta\r\n   # rotated out\ngamma\n";
        assert_eq!(parse_tokens_file(text), vec!["alpha", "beta", "gamma"]);
        assert!(parse_tokens_file("\n# only a comment\n").is_empty());
    }

    #[test]
    fn test_resolve_tokens_from_file() {
        let dir = std::env::temp_dir().join(format!("rninja-tokens-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tokens");
        std::fs::write(&path, "# comment\none\n\ntwo\n").unwrap();
        assert_eq!(
            resolve_tokens(None, Some(&path)),
            Ok(Some(vec!["one".to_string(), "two".to_string()]))
        );
        assert!(resolve_tokens(None, Some(&dir.join("missing")))
            .unwrap_err()
            .contains("Failed to read tokens file"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_resolve_tokens_inline_and_none() {
        assert_eq!(
            resolve_tokens(Some("a, b"), None),
            Ok(Some(vec!["a".to_string(), "b".to_string()]))
        );
        assert_eq!(resolve_tokens(None, None), Ok(None));
    }

    #[test]
    fn test_resolve_tokens_rejects_both_forms() {
        let err = resolve_tokens(Some("a"), Some(std::path::Path::new("tokens"))).unwrap_err();
        assert!(err.contains("not both"));
    }

    #[test]
    fn test_documented_config_file_parses() {
        // The example config in docs/remote-cache-deployment.md must stay valid.
        let doc = include_str!("../../docs/remote-cache-deployment.md").replace("\r\n", "\n");
        let start = doc
            .find("```toml\nlisten_addr")
            .expect("config example in guide");
        let body = &doc[start + "```toml\n".len()..];
        let toml_text = &body[..body.find("```").unwrap()];
        let config: ServerConfig = toml::from_str(toml_text).unwrap();
        assert_eq!(config.listen_addr, "tcp://0.0.0.0:9999");
        assert_eq!(config.storage_dir, PathBuf::from("/var/cache/rninja"));
        assert_eq!(config.max_storage_size, Some(10737418240));
        assert_eq!(config.max_connections, 100);
        assert_eq!(config.entry_ttl_secs, Some(2592000));
        assert!(config.auth.require_auth);
        assert_eq!(config.auth.tokens, vec!["your-secret-token"]);
    }

    #[test]
    fn test_parse_size() {
        assert_eq!(parse_size("1024"), Ok(1024));
        assert_eq!(parse_size("1K"), Ok(1024));
        assert_eq!(parse_size("1M"), Ok(1024 * 1024));
        assert_eq!(parse_size("1G"), Ok(1024 * 1024 * 1024));
    }
}
