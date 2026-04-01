use serde::Deserialize;
use std::collections::HashMap;

/// User-defined LSP server configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct LspServerConfig {
    pub command: Option<Vec<String>>,
    pub extensions: Option<Vec<String>>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub initialization: Option<serde_json::Value>,
}

/// Top-level LSP config: either `false` (disable all) or a map of server configs.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum LspConfig {
    Disabled(bool),
    Servers(HashMap<String, LspServerConfig>),
}

impl Default for LspConfig {
    fn default() -> Self {
        LspConfig::Servers(HashMap::new())
    }
}

impl LspConfig {
    pub fn is_disabled(&self) -> bool {
        matches!(self, LspConfig::Disabled(false))
    }

    pub fn servers(&self) -> &HashMap<String, LspServerConfig> {
        static EMPTY: once_cell::sync::Lazy<HashMap<String, LspServerConfig>> =
            once_cell::sync::Lazy::new(HashMap::new);
        match self {
            LspConfig::Servers(map) => map,
            LspConfig::Disabled(_) => &EMPTY,
        }
    }
}
