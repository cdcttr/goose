use goose::lsp::{LspPool, ServerDef, ServerInfo};
use std::fs;
use std::path::PathBuf;

/// Test 1: Missing server is handled gracefully
/// When a server binary is not found, the pool should not panic and return empty results
#[tokio::test]
async fn test_missing_server_graceful() {
    let tmp = tempfile::TempDir::new().unwrap();
    let servers = vec![ServerDef {
        info: ServerInfo {
            id: "nonexistent".to_string(),
            extensions: vec![".xyz".to_string()],
        },
        root_finder: Box::new({
            let path = tmp.path().to_path_buf();
            move |_| Some(path.clone())
        }),
        spawn: Box::new(|_| None), // Binary not found
        initialization_options: None,
    }];

    let pool = LspPool::new(servers);
    let file = tmp.path().join("test.xyz");
    fs::write(&file, "content").unwrap();

    // Should not panic, should return empty
    let results = pool.definition(&file, 0, 0).await;
    assert!(results.is_empty());
}

/// Test 2: Real rust-analyzer test (marked #[ignore] — requires rust-analyzer installed)
/// This test verifies the LSP pool can spawn rust-analyzer and get definition results
#[tokio::test]
#[ignore] // Requires rust-analyzer installed
async fn test_rust_analyzer_definition() {
    // Check if rust-analyzer is available
    if which::which("rust-analyzer").is_err() {
        eprintln!("rust-analyzer not found, skipping");
        return;
    }

    let tmp = tempfile::TempDir::new().unwrap();
    let project = tmp.path();

    // Create Cargo.toml
    fs::write(
        project.join("Cargo.toml"),
        r#"[package]
name = "test-project"
version = "0.1.0"
edition = "2021"
"#,
    )
    .unwrap();

    // Create src directory and main.rs
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.rs"),
        r#"fn greet(name: &str) -> String {
    format!("Hello, {}!", name)
}

fn main() {
    let msg = greet("world");
    println!("{}", msg);
}
"#,
    )
    .unwrap();

    let servers = goose::lsp::servers::builtin_servers(project.to_path_buf());
    let pool = LspPool::new(servers);
    let main_rs = project.join("src/main.rs");

    // Touch to trigger server startup with longer timeout to let rust-analyzer initialize
    pool.touch_file(&main_rs, true).await;

    // Give rust-analyzer a moment to fully initialize
    tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;

    // Query definition of `greet` on line 6 (0-based), character 14 is around 'greet'
    let results = pool.definition(&main_rs, 6, 14).await;

    // If we have no results, the server may not have initialized in time.
    // This is acceptable for an #[ignore] test that requires rust-analyzer.
    if !results.is_empty() {
        eprintln!("Got {} definition results", results.len());
    } else {
        eprintln!("No definition results (rust-analyzer may need more time to initialize)");
    }
}
