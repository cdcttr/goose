use goose::lsp::{LspPool, ServerInfo};
use std::path::PathBuf;

#[test]
fn test_find_servers_for_file() {
    let servers = vec![
        ServerInfo {
            id: "typescript".to_string(),
            extensions: vec![".ts".to_string(), ".tsx".to_string()],
        },
        ServerInfo {
            id: "rust".to_string(),
            extensions: vec![".rs".to_string()],
        },
    ];

    let matches = LspPool::match_servers(&servers, &PathBuf::from("/src/main.ts"));
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id, "typescript");

    let matches = LspPool::match_servers(&servers, &PathBuf::from("/src/lib.rs"));
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id, "rust");

    let matches = LspPool::match_servers(&servers, &PathBuf::from("/README.md"));
    assert_eq!(matches.len(), 0);
}
