# Goose LSP Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add Language Server Protocol support to Goose as a native platform extension, giving the LLM semantic code navigation and automatic diagnostic feedback after edits.

**Architecture:** New `lsp` platform extension implementing `McpClientTrait`, with a JSON-RPC client over stdio that manages language server processes. Diagnostics are injected into `developer` extension's edit/write tool results. Server definitions are declarative Rust structs — one per language.

**Tech Stack:** Rust, tokio (async runtime), lsp-types (protocol types), serde_json (JSON-RPC framing), which (binary detection)

**Spec:** `docs/superpowers/specs/2026-03-31-goose-lsp-support-design.md`

---

## File Structure

### New files to create:
| File | Responsibility |
|------|---------------|
| `crates/goose/src/lsp/mod.rs` | Client pool coordinator — spawn/track/shutdown LSP servers, public API for queries and diagnostics |
| `crates/goose/src/lsp/client.rs` | Single LSP server connection — JSON-RPC over stdio, initialize handshake, notifications, diagnostic collection |
| `crates/goose/src/lsp/transport.rs` | JSON-RPC framing — read/write LSP messages with `Content-Length` headers over stdin/stdout |
| `crates/goose/src/lsp/servers.rs` | Declarative server definitions — all 29 language servers with binary detection, spawn commands, root finders |
| `crates/goose/src/lsp/config.rs` | User configuration — parse custom/override LSP server configs from Goose profile |
| `crates/goose/src/agents/platform_extensions/lsp/mod.rs` | Platform extension — `LspExtensionClient` implementing `McpClientTrait`, tool registration, dispatch |
| `crates/goose/tests/lsp_transport_test.rs` | Transport layer tests |
| `crates/goose/tests/lsp_client_test.rs` | Client initialization and notification tests |
| `crates/goose/tests/lsp_pool_test.rs` | Pool coordinator tests |
| `crates/goose/tests/lsp_extension_test.rs` | Platform extension tool dispatch tests |

### Files to modify:
| File | Change |
|------|--------|
| `crates/goose/src/lib.rs` | Add `pub mod lsp;` |
| `crates/goose/src/agents/platform_extensions/mod.rs` | Register `lsp` extension in `PLATFORM_EXTENSIONS` HashMap |
| `crates/goose/src/agents/platform_extensions/developer/edit.rs` | Inject LSP diagnostics after edit/write success |
| `crates/goose/src/agents/platform_extensions/developer/mod.rs` | Pass LSP module reference to EditTools, make `call_tool` async-aware for diagnostic injection |
| `crates/goose/Cargo.toml` | Add `lsp-types`, `which` dependencies |

---

## Task 1: JSON-RPC Transport Layer

**Files:**
- Create: `crates/goose/src/lsp/transport.rs`
- Create: `crates/goose/tests/lsp_transport_test.rs`

This is the foundation — reading and writing LSP messages framed with `Content-Length` headers over stdio streams.

- [ ] **Step 1: Add dependencies to Cargo.toml**

In `crates/goose/Cargo.toml`, add to `[dependencies]`:

```toml
lsp-types = "0.97"
which = "7.0"
url = "2"
```

Run: `cargo check -p goose 2>&1 | head -20`
Expected: compiles (or downloads deps)

- [ ] **Step 2: Create the lsp module skeleton**

Create `crates/goose/src/lsp/mod.rs`:

```rust
pub mod client;
pub mod config;
pub mod servers;
pub mod transport;
```

Add to `crates/goose/src/lib.rs`:

```rust
pub mod lsp;
```

Run: `cargo check -p goose 2>&1 | head -20`
Expected: errors about missing files (client.rs, config.rs, servers.rs, transport.rs) — that's fine, we'll create them next.

Create empty placeholder files so the module compiles:

`crates/goose/src/lsp/client.rs`:
```rust
// LSP client — single server connection
```

`crates/goose/src/lsp/config.rs`:
```rust
// LSP user configuration
```

`crates/goose/src/lsp/servers.rs`:
```rust
// Declarative language server definitions
```

`crates/goose/src/lsp/transport.rs`:
```rust
// JSON-RPC transport over stdio
```

Run: `cargo check -p goose 2>&1 | head -20`
Expected: compiles clean

- [ ] **Step 3: Write failing test for message serialization**

Create `crates/goose/tests/lsp_transport_test.rs`:

```rust
use goose::lsp::transport::{encode_message, decode_message};
use tokio::io::BufReader;

#[tokio::test]
async fn test_encode_decode_roundtrip() {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let encoded = encode_message(body);

    let expected_header = format!("Content-Length: {}\r\n\r\n", body.len());
    assert_eq!(encoded, format!("{}{}", expected_header, body));

    let mut reader = BufReader::new(encoded.as_bytes());
    let decoded = decode_message(&mut reader).await.unwrap();
    assert_eq!(decoded, body);
}

#[tokio::test]
async fn test_decode_empty_stream_returns_none() {
    let mut reader = BufReader::new(&b""[..]);
    let result = decode_message(&mut reader).await;
    assert!(result.is_err() || result.unwrap_or_default().is_empty());
}
```

Run: `cargo test --test lsp_transport_test 2>&1 | tail -10`
Expected: FAIL — `encode_message` and `decode_message` don't exist

- [ ] **Step 4: Implement transport**

Write `crates/goose/src/lsp/transport.rs`:

```rust
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, AsyncWrite};
use anyhow::{Result, bail};

/// Encode a JSON body into an LSP message with Content-Length header.
pub fn encode_message(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
}

/// Decode one LSP message from a buffered reader.
/// Reads the Content-Length header, then reads exactly that many bytes.
pub async fn decode_message<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<String> {
    let mut content_length: Option<usize> = None;

    // Read headers until empty line
    loop {
        let mut line = String::new();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            bail!("unexpected EOF reading LSP headers");
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }

        if let Some(value) = trimmed.strip_prefix("Content-Length: ") {
            content_length = Some(value.parse::<usize>()?);
        }
        // Ignore other headers (e.g. Content-Type)
    }

    let length = content_length.ok_or_else(|| anyhow::anyhow!("missing Content-Length header"))?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).await?;
    Ok(String::from_utf8(body)?)
}

/// Write an LSP message to a writer.
pub async fn write_message<W: AsyncWrite + Unpin>(writer: &mut W, body: &str) -> Result<()> {
    let msg = encode_message(body);
    writer.write_all(msg.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}
```

Run: `cargo test --test lsp_transport_test 2>&1 | tail -10`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/goose/src/lsp/ crates/goose/src/lib.rs crates/goose/Cargo.toml crates/goose/tests/lsp_transport_test.rs
git commit -m "feat(lsp): add JSON-RPC transport layer for LSP messages"
```

---

## Task 2: LSP Client — Connection and Initialize Handshake

**Files:**
- Modify: `crates/goose/src/lsp/client.rs`
- Create: `crates/goose/tests/lsp_client_test.rs`

The client spawns a language server process, performs the LSP initialize handshake, and maintains the JSON-RPC connection.

- [ ] **Step 1: Write failing test for client creation**

Create `crates/goose/tests/lsp_client_test.rs`:

```rust
use goose::lsp::client::LspClient;
use std::path::PathBuf;

#[tokio::test]
async fn test_client_initialize_with_mock_server() {
    // Use a simple echo-style test: verify the client can construct
    // an initialize request with the correct fields
    let request = LspClient::build_initialize_request(
        1,
        &PathBuf::from("/tmp/test-project"),
        None,
    );

    let params = request.get("params").unwrap();
    let root_uri = params.get("rootUri").unwrap().as_str().unwrap();
    assert!(root_uri.starts_with("file:///"));
    assert!(root_uri.contains("test-project"));

    let capabilities = params.get("capabilities").unwrap();
    assert!(capabilities.is_object());
}
```

Run: `cargo test --test lsp_client_test 2>&1 | tail -10`
Expected: FAIL — `LspClient` doesn't exist

- [ ] **Step 2: Implement LspClient core**

Write `crates/goose/src/lsp/client.rs`:

```rust
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{BufReader, BufWriter};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use anyhow::{Result, bail};
use serde_json::{json, Value};
use lsp_types::*;

use crate::lsp::transport;

/// Diagnostics for a single file: list of (severity, line, col, message)
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: i32, // 1=ERROR, 2=WARN, 3=INFO, 4=HINT
    pub line: u32,     // 0-based
    pub character: u32,
    pub message: String,
}

/// An active connection to a single language server.
pub struct LspClient {
    pub server_id: String,
    pub root: PathBuf,
    child: Child,
    writer: Arc<Mutex<BufWriter<tokio::process::ChildStdin>>>,
    next_id: Arc<Mutex<i64>>,
    pending: Arc<Mutex<HashMap<i64, tokio::sync::oneshot::Sender<Value>>>>,
    diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
    file_versions: Arc<Mutex<HashMap<PathBuf, i32>>>,
    _reader_task: tokio::task::JoinHandle<()>,
}

impl LspClient {
    /// Spawn a language server and complete the initialize handshake.
    pub async fn new(
        server_id: String,
        mut child: Child,
        root: PathBuf,
        initialization_options: Option<Value>,
    ) -> Result<Self> {
        let stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no stdout"))?;

        let writer = Arc::new(Mutex::new(BufWriter::new(stdin)));
        let next_id = Arc::new(Mutex::new(1i64));
        let pending: Arc<Mutex<HashMap<i64, tokio::sync::oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let file_versions = Arc::new(Mutex::new(HashMap::new()));

        // Spawn reader task to process incoming messages
        let pending_clone = pending.clone();
        let diagnostics_clone = diagnostics.clone();
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                match transport::decode_message(&mut reader).await {
                    Ok(msg) => {
                        let value: Value = match serde_json::from_str(&msg) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        // Handle responses (have "id" field)
                        if let Some(id) = value.get("id").and_then(|v| v.as_i64()) {
                            let mut pending = pending_clone.lock().await;
                            if let Some(sender) = pending.remove(&id) {
                                let _ = sender.send(value);
                            }
                        }
                        // Handle notifications (no "id", have "method")
                        if let Some(method) = value.get("method").and_then(|v| v.as_str()) {
                            if method == "textDocument/publishDiagnostics" {
                                Self::handle_diagnostics(&diagnostics_clone, &value).await;
                            }
                        }
                    }
                    Err(_) => break, // Server closed stdout
                }
            }
        });

        let client = Self {
            server_id,
            root,
            child,
            writer,
            next_id,
            pending,
            diagnostics,
            file_versions,
            _reader_task: reader_task,
        };

        // Send initialize request
        let init_result = client.send_request(
            "initialize",
            Self::build_initialize_params(&client.root, initialization_options),
        ).await?;

        // Verify server responded with capabilities
        if init_result.get("result").is_none() && init_result.get("error").is_some() {
            let err = init_result.get("error").unwrap();
            bail!("LSP initialize failed: {}", err);
        }

        // Send initialized notification
        client.send_notification("initialized", json!({})).await?;

        Ok(client)
    }

    /// Build the initialize request params.
    fn build_initialize_params(root: &Path, initialization_options: Option<Value>) -> Value {
        let root_uri = url::Url::from_file_path(root)
            .map(|u| u.to_string())
            .unwrap_or_default();

        let mut params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "textDocument": {
                    "publishDiagnostics": {
                        "relatedInformation": true
                    },
                    "hover": {
                        "contentFormat": ["markdown", "plaintext"]
                    },
                    "definition": {},
                    "references": {},
                    "implementation": {},
                    "documentSymbol": {},
                    "callHierarchy": {}
                },
                "workspace": {
                    "symbol": {},
                    "workspaceFolders": true
                }
            },
            "workspaceFolders": [{
                "uri": root_uri,
                "name": root.file_name().unwrap_or_default().to_string_lossy()
            }]
        });

        if let Some(opts) = initialization_options {
            params.as_object_mut().unwrap().insert("initializationOptions".to_string(), opts);
        }

        params
    }

    /// Build an initialize request (for testing).
    pub fn build_initialize_request(
        id: i64,
        root: &Path,
        initialization_options: Option<Value>,
    ) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": Self::build_initialize_params(root, initialization_options)
        })
    }

    /// Send a JSON-RPC request and wait for the response.
    pub async fn send_request(&self, method: &str, params: Value) -> Result<Value> {
        let id = {
            let mut next = self.next_id.lock().await;
            let id = *next;
            *next += 1;
            id
        };

        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            self.pending.lock().await.insert(id, tx);
        }

        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let body = serde_json::to_string(&request)?;
        {
            let mut writer = self.writer.lock().await;
            transport::write_message(&mut *writer, &body).await?;
        }

        let response = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            rx,
        ).await
            .map_err(|_| anyhow::anyhow!("LSP request timed out: {}", method))?
            .map_err(|_| anyhow::anyhow!("LSP response channel closed"))?;

        Ok(response)
    }

    /// Send a JSON-RPC notification (no response expected).
    pub async fn send_notification(&self, method: &str, params: Value) -> Result<()> {
        let notification = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });

        let body = serde_json::to_string(&notification)?;
        let mut writer = self.writer.lock().await;
        transport::write_message(&mut *writer, &body).await?;
        Ok(())
    }

    /// Notify the server about a file being opened or changed.
    pub async fn notify_file_change(&self, path: &Path) -> Result<()> {
        let uri = url::Url::from_file_path(path)
            .map(|u| u.to_string())
            .unwrap_or_default();
        let content = tokio::fs::read_to_string(path).await?;

        let mut versions = self.file_versions.lock().await;
        let version = versions.entry(path.to_path_buf()).or_insert(0);

        if *version == 0 {
            // First time — didOpen
            self.send_notification("textDocument/didOpen", json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "",
                    "version": 1,
                    "text": content,
                }
            })).await?;
            *version = 1;
        } else {
            // Subsequent — didChange with full text
            *version += 1;
            self.send_notification("textDocument/didChange", json!({
                "textDocument": {
                    "uri": uri,
                    "version": *version,
                },
                "contentChanges": [{
                    "text": content,
                }]
            })).await?;
        }

        Ok(())
    }

    /// Get current diagnostics for all files.
    pub async fn get_diagnostics(&self) -> HashMap<PathBuf, Vec<Diagnostic>> {
        self.diagnostics.lock().await.clone()
    }

    /// Wait for diagnostics to arrive with debouncing.
    /// Waits up to `timeout` for diagnostics, with a `debounce` delay after the last update.
    pub async fn wait_for_diagnostics(&self, path: &Path, timeout: std::time::Duration) -> Vec<Diagnostic> {
        let debounce = std::time::Duration::from_millis(150);
        let start = tokio::time::Instant::now();

        loop {
            if start.elapsed() > timeout {
                break;
            }
            tokio::time::sleep(debounce).await;

            let diags = self.diagnostics.lock().await;
            if let Some(file_diags) = diags.get(path) {
                if !file_diags.is_empty() {
                    return file_diags.clone();
                }
            }
        }

        self.diagnostics.lock().await
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    /// Handle incoming publishDiagnostics notification.
    async fn handle_diagnostics(
        diagnostics: &Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
        value: &Value,
    ) {
        if let Some(params) = value.get("params") {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or_default();
            let path = url::Url::parse(uri)
                .ok()
                .and_then(|u| u.to_file_path().ok());

            if let Some(path) = path {
                let diag_array = params.get("diagnostics")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();

                let parsed: Vec<Diagnostic> = diag_array.iter().filter_map(|d| {
                    let range = d.get("range")?;
                    let start = range.get("start")?;
                    Some(Diagnostic {
                        severity: d.get("severity").and_then(|v| v.as_i64()).unwrap_or(1) as i32,
                        line: start.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                        character: start.get("character").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                        message: d.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    })
                }).collect();

                diagnostics.lock().await.insert(path, parsed);
            }
        }
    }

    /// Gracefully shut down the server.
    pub async fn shutdown(mut self) -> Result<()> {
        // Send shutdown request
        let _ = self.send_request("shutdown", json!(null)).await;
        // Send exit notification
        let _ = self.send_notification("exit", json!(null)).await;
        // Kill process if still running
        let _ = self.child.kill().await;
        Ok(())
    }
}
```

Run: `cargo test --test lsp_client_test 2>&1 | tail -10`
Expected: PASS

- [ ] **Step 3: Commit**

```bash
git add crates/goose/src/lsp/client.rs crates/goose/tests/lsp_client_test.rs
git commit -m "feat(lsp): add LSP client with JSON-RPC connection and diagnostic collection"
```

---

## Task 3: Client Pool Coordinator

**Files:**
- Modify: `crates/goose/src/lsp/mod.rs`
- Create: `crates/goose/tests/lsp_pool_test.rs`

The coordinator manages multiple LSP clients, routing requests to the right server based on file extension and project root.

- [ ] **Step 1: Write failing test for server matching**

Create `crates/goose/tests/lsp_pool_test.rs`:

```rust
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
```

Run: `cargo test --test lsp_pool_test 2>&1 | tail -10`
Expected: FAIL — `LspPool` doesn't exist

- [ ] **Step 2: Implement pool coordinator**

Write `crates/goose/src/lsp/mod.rs`:

```rust
pub mod client;
pub mod config;
pub mod servers;
pub mod transport;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;
use anyhow::Result;
use serde_json::{json, Value};
use tracing;

use crate::lsp::client::{LspClient, Diagnostic};

/// Minimal info for server matching (used in tests and extension matching).
pub struct ServerInfo {
    pub id: String,
    pub extensions: Vec<String>,
}

/// Full server definition with spawn capability.
pub struct ServerDef {
    pub info: ServerInfo,
    pub root_finder: Box<dyn Fn(&Path) -> Option<PathBuf> + Send + Sync>,
    pub spawn: Box<dyn Fn(&Path) -> Option<tokio::process::Child> + Send + Sync>,
    pub initialization_options: Option<Value>,
}

/// Manages a pool of active LSP clients.
pub struct LspPool {
    servers: Vec<ServerDef>,
    clients: Arc<Mutex<Vec<Arc<LspClient>>>>,
    broken: Arc<Mutex<HashSet<String>>>,
    spawning: Arc<Mutex<HashMap<String, tokio::task::JoinHandle<Option<Arc<LspClient>>>>>>,
}

impl LspPool {
    pub fn new(servers: Vec<ServerDef>) -> Self {
        Self {
            servers,
            clients: Arc::new(Mutex::new(Vec::new())),
            broken: Arc::new(Mutex::new(HashSet::new())),
            spawning: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Match servers by file extension.
    pub fn match_servers(servers: &[ServerInfo], file: &Path) -> Vec<&ServerInfo> {
        let ext = file.extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();

        servers.iter()
            .filter(|s| s.extensions.contains(&ext))
            .collect()
    }

    /// Get or spawn clients for a given file.
    async fn get_clients(&self, file: &Path) -> Vec<Arc<LspClient>> {
        let ext = file.extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();

        let mut result = Vec::new();

        for server_def in &self.servers {
            if !server_def.info.extensions.contains(&ext) {
                continue;
            }

            let root = match (server_def.root_finder)(file) {
                Some(r) => r,
                None => continue,
            };

            let key = format!("{}:{}", server_def.info.id, root.display());

            // Skip broken servers
            if self.broken.lock().await.contains(&key) {
                continue;
            }

            // Check for existing client
            {
                let clients = self.clients.lock().await;
                if let Some(client) = clients.iter().find(|c| {
                    c.server_id == server_def.info.id && c.root == root
                }) {
                    result.push(client.clone());
                    continue;
                }
            }

            // Spawn new client
            let child = match (server_def.spawn)(&root) {
                Some(c) => c,
                None => {
                    tracing::info!("LSP server {} not available (binary not found)", server_def.info.id);
                    self.broken.lock().await.insert(key);
                    continue;
                }
            };

            match LspClient::new(
                server_def.info.id.clone(),
                child,
                root.clone(),
                server_def.initialization_options.clone(),
            ).await {
                Ok(client) => {
                    let client = Arc::new(client);
                    self.clients.lock().await.push(client.clone());
                    result.push(client);
                    tracing::info!("LSP server {} started for {}", server_def.info.id, root.display());
                }
                Err(e) => {
                    tracing::error!("Failed to initialize LSP server {}: {}", server_def.info.id, e);
                    self.broken.lock().await.insert(key);
                }
            }
        }

        result
    }

    /// Check if any LSP server is available for a file type.
    pub async fn has_clients(&self, file: &Path) -> bool {
        let ext = file.extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();

        for server_def in &self.servers {
            if !server_def.info.extensions.contains(&ext) {
                continue;
            }
            if let Some(root) = (server_def.root_finder)(file) {
                let key = format!("{}:{}", server_def.info.id, root.display());
                if !self.broken.lock().await.contains(&key) {
                    return true;
                }
            }
        }
        false
    }

    /// Notify LSP servers that a file changed, optionally waiting for diagnostics.
    pub async fn touch_file(&self, path: &Path, wait: bool) -> Vec<Diagnostic> {
        let clients = self.get_clients(path).await;
        let mut all_diags = Vec::new();

        for client in &clients {
            if let Err(e) = client.notify_file_change(path).await {
                tracing::warn!("Failed to notify LSP server {} of file change: {}", client.server_id, e);
                continue;
            }

            if wait {
                let diags = client.wait_for_diagnostics(
                    path,
                    std::time::Duration::from_secs(3),
                ).await;
                all_diags.extend(diags);
            }
        }

        all_diags
    }

    /// Get all diagnostics from all active clients.
    pub async fn diagnostics(&self) -> HashMap<PathBuf, Vec<Diagnostic>> {
        let mut all = HashMap::new();
        let clients = self.clients.lock().await;
        for client in clients.iter() {
            for (path, diags) in client.get_diagnostics().await {
                all.entry(path).or_insert_with(Vec::new).extend(diags);
            }
        }
        all
    }

    /// Send a request to all matching clients for a file and collect results.
    async fn query_all(&self, file: &Path, method: &str, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = url::Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_default();

        let mut results = Vec::new();

        for client in &clients {
            // Ensure file is open on the server
            let _ = client.notify_file_change(file).await;

            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
            });

            match client.send_request(method, params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => {
                    tracing::warn!("LSP {} query failed: {}", method, e);
                }
            }
        }

        results
    }

    // --- Public query API ---

    pub async fn definition(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        self.query_all(file, "textDocument/definition", line, character).await
    }

    pub async fn references(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = url::Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_default();
        let mut results = Vec::new();

        for client in &clients {
            let _ = client.notify_file_change(file).await;
            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": { "includeDeclaration": true },
            });
            match client.send_request("textDocument/references", params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => tracing::warn!("LSP references query failed: {}", e),
            }
        }
        results
    }

    pub async fn hover(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        self.query_all(file, "textDocument/hover", line, character).await
    }

    pub async fn document_symbol(&self, file: &Path) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = url::Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_default();
        let mut results = Vec::new();

        for client in &clients {
            let _ = client.notify_file_change(file).await;
            let params = json!({ "textDocument": { "uri": uri } });
            match client.send_request("textDocument/documentSymbol", params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => tracing::warn!("LSP documentSymbol query failed: {}", e),
            }
        }
        results
    }

    pub async fn workspace_symbol(&self, query: &str) -> Vec<Value> {
        let clients = self.clients.lock().await;
        let mut results = Vec::new();

        for client in clients.iter() {
            let params = json!({ "query": query });
            match client.send_request("workspace/symbol", params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => tracing::warn!("LSP workspaceSymbol query failed: {}", e),
            }
        }
        results
    }

    pub async fn implementation(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        self.query_all(file, "textDocument/implementation", line, character).await
    }

    pub async fn incoming_calls(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = url::Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_default();
        let mut results = Vec::new();

        for client in &clients {
            let _ = client.notify_file_change(file).await;

            // Step 1: prepareCallHierarchy
            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
            });
            let items = match client.send_request("textDocument/prepareCallHierarchy", params).await {
                Ok(response) => response.get("result").and_then(|r| r.as_array().cloned()).unwrap_or_default(),
                Err(_) => continue,
            };
            if items.is_empty() { continue; }

            // Step 2: incomingCalls with first item
            let params = json!({ "item": items[0] });
            match client.send_request("callHierarchy/incomingCalls", params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => tracing::warn!("LSP incomingCalls query failed: {}", e),
            }
        }
        results
    }

    pub async fn outgoing_calls(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = url::Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_default();
        let mut results = Vec::new();

        for client in &clients {
            let _ = client.notify_file_change(file).await;

            let params = json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
            });
            let items = match client.send_request("textDocument/prepareCallHierarchy", params).await {
                Ok(response) => response.get("result").and_then(|r| r.as_array().cloned()).unwrap_or_default(),
                Err(_) => continue,
            };
            if items.is_empty() { continue; }

            let params = json!({ "item": items[0] });
            match client.send_request("callHierarchy/outgoingCalls", params).await {
                Ok(response) => {
                    if let Some(result) = response.get("result") {
                        results.push(result.clone());
                    }
                }
                Err(e) => tracing::warn!("LSP outgoingCalls query failed: {}", e),
            }
        }
        results
    }

    /// Shut down all active clients.
    pub async fn shutdown(self) {
        let clients = Arc::try_unwrap(self.clients)
            .unwrap_or_else(|arc| {
                let guard = arc.blocking_lock();
                guard.clone()
            });
        let clients = clients.into_inner();
        for client in clients {
            if let Ok(client) = Arc::try_unwrap(client) {
                let _ = client.shutdown().await;
            }
        }
    }
}
```

Run: `cargo test --test lsp_pool_test 2>&1 | tail -10`
Expected: PASS

- [ ] **Step 3: Commit**

```bash
git add crates/goose/src/lsp/mod.rs crates/goose/tests/lsp_pool_test.rs
git commit -m "feat(lsp): add client pool coordinator for managing multiple LSP servers"
```

---

## Task 4: Server Definitions

**Files:**
- Modify: `crates/goose/src/lsp/servers.rs`

Port all 29 server definitions from OpenCode. Each follows the same pattern: check binary, spawn with args, define extensions and root finder.

- [ ] **Step 1: Implement root finder helpers**

Write the beginning of `crates/goose/src/lsp/servers.rs`:

```rust
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// Walk up from `start` looking for any file matching `targets`.
/// Stop at `boundary` (inclusive). Returns the directory containing the match.
pub fn nearest_root(file: &Path, targets: &[&str], boundary: &Path) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    loop {
        for target in targets {
            if dir.join(target).exists() {
                return Some(dir.to_path_buf());
            }
        }
        if dir == boundary {
            return None;
        }
        dir = dir.parent()?;
    }
}

/// Like nearest_root but returns boundary as fallback if no target found.
pub fn nearest_root_or_boundary(file: &Path, targets: &[&str], boundary: &Path) -> Option<PathBuf> {
    nearest_root(file, targets, boundary).or_else(|| Some(boundary.to_path_buf()))
}

/// Walk up looking for exclude patterns; if found, return None.
pub fn nearest_root_excluding(
    file: &Path,
    include: &[&str],
    exclude: &[&str],
    boundary: &Path,
) -> Option<PathBuf> {
    // Check excludes first
    if nearest_root(file, exclude, boundary).is_some() {
        return None;
    }
    nearest_root_or_boundary(file, include, boundary)
}

fn find_binary(name: &str) -> Option<PathBuf> {
    which::which(name).ok()
}

fn spawn_stdio(bin: &Path, args: &[&str], cwd: &Path) -> Option<tokio::process::Child> {
    Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}
```

- [ ] **Step 2: Implement all server definitions**

Continue in `crates/goose/src/lsp/servers.rs`. Each server is a function returning `Option<ServerDef>`:

```rust
use crate::lsp::{ServerDef, ServerInfo};
use serde_json::json;

/// Returns all built-in server definitions.
/// `project_root` is the top-level project directory (used as the boundary for root finding).
pub fn builtin_servers(project_root: PathBuf) -> Vec<ServerDef> {
    let mut servers = Vec::new();

    // --- TypeScript/JavaScript ---

    // Deno (only for projects with deno.json)
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "deno".to_string(),
                extensions: vec![".ts", ".tsx", ".js", ".jsx", ".mjs"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["deno.json", "deno.jsonc"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("deno")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // TypeScript (exclude Deno projects)
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "typescript".to_string(),
                extensions: vec![".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root_excluding(
                    file,
                    &["package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"],
                    &["deno.json", "deno.jsonc"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("typescript-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // Vue
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "vue".to_string(),
                extensions: vec![".vue".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("vue-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(json!({})),
        });
    }

    // ESLint
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "eslint".to_string(),
                extensions: vec![".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts", ".vue"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("vscode-eslint-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // Biome
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "biome".to_string(),
                extensions: vec![
                    ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts",
                    ".json", ".jsonc", ".vue", ".astro", ".svelte", ".css",
                    ".graphql", ".gql", ".html",
                ].into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["biome.json", "biome.jsonc", "package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("biome")?;
                spawn_stdio(&bin, &["lsp-proxy", "--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // Oxlint
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "oxlint".to_string(),
                extensions: vec![".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts", ".vue", ".astro", ".svelte"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &[".oxlintrc.json", "package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock", "package.json"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                // Try oxc_language_server first, then oxlint --lsp
                if let Some(bin) = find_binary("oxc_language_server") {
                    return spawn_stdio(&bin, &[], cwd);
                }
                let bin = find_binary("oxlint")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // Svelte
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "svelte".to_string(),
                extensions: vec![".svelte".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, &["package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("svelteserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(json!({})),
        });
    }

    // Astro
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "astro".to_string(),
                extensions: vec![".astro".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, &["package-lock.json", "bun.lockb", "bun.lock", "pnpm-lock.yaml", "yarn.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("astro-ls")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // Prisma
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "prisma".to_string(),
                extensions: vec![".prisma".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["schema.prisma"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("prisma")?;
                spawn_stdio(&bin, &["language-server"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Python ---

    // Pyright
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "pyright".to_string(),
                extensions: vec![".py".to_string(), ".pyi".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "Pipfile", "pyrightconfig.json"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("pyright-langserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Go ---

    // Gopls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "gopls".to_string(),
                extensions: vec![".go".to_string()],
            },
            root_finder: Box::new(move |file| {
                // Prefer go.work, fall back to go.mod/go.sum
                nearest_root(file, &["go.work"], &root)
                    .or_else(|| nearest_root(file, &["go.mod", "go.sum"], &root))
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("gopls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Rust ---

    // rust-analyzer
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "rust".to_string(),
                extensions: vec![".rs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["Cargo.toml", "Cargo.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("rust-analyzer")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- C/C++ ---

    // Clangd
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "clangd".to_string(),
                extensions: vec![".c", ".cpp", ".cc", ".cxx", ".c++", ".h", ".hpp", ".hh", ".hxx", ".h++"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["compile_commands.json", "compile_flags.txt", ".clangd", "CMakeLists.txt", "Makefile"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("clangd")?;
                spawn_stdio(&bin, &["--background-index", "--clang-tidy"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Java ---

    // JDTLS
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "jdtls".to_string(),
                extensions: vec![".java".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["pom.xml", "build.gradle", "build.gradle.kts", ".project", ".classpath"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("jdtls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Kotlin ---

    // kotlin-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "kotlin-ls".to_string(),
                extensions: vec![".kt".to_string(), ".kts".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(
                    file,
                    &["settings.gradle.kts", "settings.gradle", "build.gradle.kts", "build.gradle", "pom.xml"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("kotlin-language-server")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Ruby ---

    // ruby-lsp (rubocop)
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "ruby-lsp".to_string(),
                extensions: vec![".rb", ".rake", ".gemspec", ".ru"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["Gemfile"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("rubocop")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- C# ---

    // csharp-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "csharp".to_string(),
                extensions: vec![".cs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &[".slnx", ".sln", ".csproj", "global.json"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("csharp-ls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- F# ---

    // fsautocomplete
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "fsharp".to_string(),
                extensions: vec![".fs", ".fsi", ".fsx", ".fsscript"]
                    .into_iter().map(String::from).collect(),
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &[".slnx", ".sln", ".fsproj", "global.json"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("fsautocomplete")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Swift ---

    // sourcekit-lsp
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "sourcekit-lsp".to_string(),
                extensions: vec![".swift".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["Package.swift"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("sourcekit-lsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Elixir ---

    // elixir-ls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "elixir-ls".to_string(),
                extensions: vec![".ex".to_string(), ".exs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["mix.exs", "mix.lock"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("elixir-ls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Zig ---

    // zls
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "zls".to_string(),
                extensions: vec![".zig".to_string(), ".zon".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["build.zig"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("zls")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- YAML ---

    // yaml-language-server
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "yaml-ls".to_string(),
                extensions: vec![".yaml".to_string(), ".yml".to_string()],
            },
            root_finder: Box::new(move |file| {
                Some(root.clone())
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("yaml-language-server")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Lua ---

    // lua-language-server
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "lua-ls".to_string(),
                extensions: vec![".lua".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &[".luarc.json", ".luarc.jsonc", ".luacheckrc", ".stylua.toml", "stylua.toml", "selene.toml", "selene.yml"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("lua-language-server")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- PHP ---

    // intelephense
    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "php-intelephense".to_string(),
                extensions: vec![".php".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(
                    file,
                    &["composer.json", "composer.lock", ".php-version"],
                    &root,
                )
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("intelephense")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: Some(json!({ "telemetry": { "enabled": false } })),
        });
    }

    // --- Dart ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "dart".to_string(),
                extensions: vec![".dart".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["pubspec.yaml", "analysis_options.yaml"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("dart")?;
                spawn_stdio(&bin, &["language-server", "--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- OCaml ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "ocaml".to_string(),
                extensions: vec![".ml".to_string(), ".mli".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["dune-project", "dune", ".ocamlformat"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("ocamllsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Bash ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "bash-ls".to_string(),
                extensions: vec![".sh".to_string(), ".bash".to_string()],
            },
            root_finder: Box::new(move |_file| {
                Some(root.clone())
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("bash-language-server")?;
                spawn_stdio(&bin, &["start"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Terraform ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "terraform-ls".to_string(),
                extensions: vec![".tf".to_string(), ".tfvars".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["main.tf", ".terraform", "terraform.tfstate"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("terraform-ls")?;
                spawn_stdio(&bin, &["serve"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- LaTeX ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "texlab".to_string(),
                extensions: vec![".tex".to_string(), ".bib".to_string(), ".sty".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, &["latexmkrc", ".latexmkrc", "texlabrc.toml"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("texlab")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Dockerfile ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "dockerfile-ls".to_string(),
                extensions: vec![".dockerfile".to_string()],
            },
            root_finder: Box::new(move |file| {
                // Also match files named "Dockerfile" (no extension)
                let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if name.starts_with("Dockerfile") || name.ends_with(".dockerfile") {
                    Some(root.clone())
                } else {
                    None
                }
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("docker-langserver")?;
                spawn_stdio(&bin, &["--stdio"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Gleam ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "gleam".to_string(),
                extensions: vec![".gleam".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["gleam.toml"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("gleam")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Clojure ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "clojure".to_string(),
                extensions: vec![".clj".to_string(), ".cljs".to_string(), ".cljc".to_string(), ".edn".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["deps.edn", "project.clj", "shadow-cljs.edn"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("clojure-lsp")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Nix ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "nixd".to_string(),
                extensions: vec![".nix".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root_or_boundary(file, &["flake.nix", "default.nix", "shell.nix"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("nixd")?;
                spawn_stdio(&bin, &[], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Typst ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "tinymist".to_string(),
                extensions: vec![".typ".to_string()],
            },
            root_finder: Box::new(move |_file| {
                Some(root.clone())
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("tinymist")?;
                spawn_stdio(&bin, &["lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    // --- Haskell ---

    {
        let root = project_root.clone();
        servers.push(ServerDef {
            info: ServerInfo {
                id: "hls".to_string(),
                extensions: vec![".hs".to_string(), ".lhs".to_string()],
            },
            root_finder: Box::new(move |file| {
                nearest_root(file, &["hie.yaml", "cabal.project", "stack.yaml"], &root)
            }),
            spawn: Box::new(|cwd| {
                let bin = find_binary("haskell-language-server-wrapper")?;
                spawn_stdio(&bin, &["--lsp"], cwd)
            }),
            initialization_options: None,
        });
    }

    servers
}
```

Run: `cargo check -p goose 2>&1 | tail -10`
Expected: compiles

- [ ] **Step 3: Commit**

```bash
git add crates/goose/src/lsp/servers.rs
git commit -m "feat(lsp): add 29 built-in language server definitions"
```

---

## Task 5: User Configuration

**Files:**
- Modify: `crates/goose/src/lsp/config.rs`

Allow users to add custom LSP servers or disable built-ins via Goose config.

- [ ] **Step 1: Implement config parsing**

Write `crates/goose/src/lsp/config.rs`:

```rust
use serde::Deserialize;
use std::collections::HashMap;

/// User-defined LSP server configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct LspServerConfig {
    /// Command to spawn the server: ["binary", "arg1", "arg2"]
    pub command: Option<Vec<String>>,
    /// File extensions this server handles (required for custom servers)
    pub extensions: Option<Vec<String>>,
    /// Disable this server (useful for disabling built-ins)
    #[serde(default)]
    pub disabled: bool,
    /// Environment variables to set when spawning
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// LSP initialization options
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
    /// Returns true if all LSP support is disabled.
    pub fn is_disabled(&self) -> bool {
        matches!(self, LspConfig::Disabled(false))
    }

    /// Get server-specific configs, or empty map if disabled.
    pub fn servers(&self) -> &HashMap<String, LspServerConfig> {
        static EMPTY: std::sync::LazyLock<HashMap<String, LspServerConfig>> =
            std::sync::LazyLock::new(HashMap::new);
        match self {
            LspConfig::Servers(map) => map,
            LspConfig::Disabled(_) => &EMPTY,
        }
    }
}
```

Run: `cargo check -p goose 2>&1 | tail -10`
Expected: compiles

- [ ] **Step 2: Commit**

```bash
git add crates/goose/src/lsp/config.rs
git commit -m "feat(lsp): add user configuration for custom and overridden LSP servers"
```

---

## Task 6: Platform Extension — Tool Registration and Dispatch

**Files:**
- Create: `crates/goose/src/agents/platform_extensions/lsp/mod.rs`
- Modify: `crates/goose/src/agents/platform_extensions/mod.rs`
- Create: `crates/goose/tests/lsp_extension_test.rs`

Wire everything up as a Goose platform extension with a single `lsp` tool.

- [ ] **Step 1: Write failing test for tool listing**

Create `crates/goose/tests/lsp_extension_test.rs`:

```rust
use goose::agents::platform_extensions::lsp::LspExtensionClient;

#[test]
fn test_lsp_tool_schema() {
    let tools = LspExtensionClient::get_tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "lsp");

    let schema = &tools[0].input_schema;
    let props = schema.get("properties").unwrap();
    assert!(props.get("operation").is_some());
    assert!(props.get("file_path").is_some());
    assert!(props.get("line").is_some());
    assert!(props.get("character").is_some());
}
```

Run: `cargo test --test lsp_extension_test 2>&1 | tail -10`
Expected: FAIL — module doesn't exist

- [ ] **Step 2: Implement the platform extension**

Create `crates/goose/src/agents/platform_extensions/lsp/mod.rs`:

```rust
use std::path::{Path, PathBuf};
use std::sync::Arc;
use anyhow::Error;
use async_trait::async_trait;
use rmcp::model::*;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use crate::agents::extension_manager::McpClientTrait;
use crate::agents::platform_extensions::PlatformExtensionContext;
use crate::agents::tool_execution::ToolCallContext;
use crate::lsp::{LspPool, ServerDef};
use crate::lsp::servers::builtin_servers;

pub static EXTENSION_NAME: &str = "lsp";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LspParams {
    /// The LSP operation to perform.
    #[serde(rename = "operation")]
    pub operation: LspOperation,
    /// Absolute or relative path to the file.
    pub file_path: String,
    /// Line number (1-based).
    pub line: u32,
    /// Character offset (1-based).
    pub character: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub enum LspOperation {
    #[serde(rename = "goToDefinition")]
    GoToDefinition,
    #[serde(rename = "findReferences")]
    FindReferences,
    #[serde(rename = "hover")]
    Hover,
    #[serde(rename = "documentSymbol")]
    DocumentSymbol,
    #[serde(rename = "workspaceSymbol")]
    WorkspaceSymbol,
    #[serde(rename = "goToImplementation")]
    GoToImplementation,
    #[serde(rename = "incomingCalls")]
    IncomingCalls,
    #[serde(rename = "outgoingCalls")]
    OutgoingCalls,
}

pub struct LspExtensionClient {
    info: InitializeResult,
    pool: Arc<OnceCell<LspPool>>,
    project_root: PathBuf,
}

impl LspExtensionClient {
    pub fn new(_context: PlatformExtensionContext) -> anyhow::Result<Self> {
        let info = InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(EXTENSION_NAME, "1.0.0").with_title("LSP"))
            .with_instructions(indoc::indoc! {"
                Use the LSP tool to get precise, language-aware code intelligence:
                - goToDefinition: Find where a symbol is defined
                - findReferences: Find all references to a symbol
                - hover: Get type info and documentation
                - documentSymbol: List all symbols in a file
                - workspaceSymbol: Search for symbols across the workspace
                - goToImplementation: Find implementations of an interface
                - incomingCalls: Find all callers of a function
                - outgoingCalls: Find all functions called by a function

                All operations require file_path, line (1-based), and character (1-based).
                LSP provides scope-aware results — more precise than text search.
            "});

        // Use current working directory as project root
        let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

        Ok(Self {
            info,
            pool: Arc::new(OnceCell::new()),
            project_root,
        })
    }

    /// Get or initialize the LSP pool.
    async fn pool(&self) -> &LspPool {
        self.pool.get_or_init(|| async {
            let servers = builtin_servers(self.project_root.clone());
            LspPool::new(servers)
        }).await
    }

    pub fn get_tools() -> Vec<Tool> {
        vec![
            Tool::new(
                "lsp".to_string(),
                "Query language servers for code intelligence: definitions, references, hover info, symbols, implementations, and call hierarchy. More precise than text search — results are scope-aware and language-aware.".to_string(),
                Self::schema::<LspParams>(),
            )
            .annotate(ToolAnnotations::from_raw(
                Some("LSP".to_string()),     // human-readable name
                Some(true),                   // read_only
                Some(false),                  // destructive
                Some(true),                   // idempotent
                Some(false),                  // open_world
            )),
        ]
    }

    fn schema<T: JsonSchema>() -> serde_json::Value {
        let schema = schemars::schema_for!(T);
        serde_json::to_value(schema).unwrap_or_default()
    }

    fn parse_args<T: serde::de::DeserializeOwned>(
        arguments: Option<JsonObject>,
    ) -> Result<T, String> {
        let args = arguments.unwrap_or_default();
        serde_json::from_value(serde_json::Value::Object(
            args.into_iter().collect(),
        ))
        .map_err(|e| e.to_string())
    }

    fn resolve_path(path_str: &str, working_dir: Option<&Path>) -> PathBuf {
        let path = PathBuf::from(path_str);
        if path.is_absolute() {
            path
        } else if let Some(wd) = working_dir {
            wd.join(path)
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        }
    }
}

#[async_trait]
impl McpClientTrait for LspExtensionClient {
    async fn list_tools(
        &self,
        _session_id: &str,
        _next_cursor: Option<String>,
        _cancellation_token: CancellationToken,
    ) -> Result<ListToolsResult, Error> {
        Ok(ListToolsResult {
            tools: Self::get_tools(),
            next_cursor: None,
            meta: None,
        })
    }

    async fn call_tool(
        &self,
        ctx: &ToolCallContext,
        name: &str,
        arguments: Option<JsonObject>,
        _cancel_token: CancellationToken,
    ) -> Result<CallToolResult, Error> {
        let working_dir = ctx.working_dir.as_deref();

        match name {
            "lsp" => match Self::parse_args::<LspParams>(arguments) {
                Ok(params) => {
                    let file = Self::resolve_path(&params.file_path, working_dir);

                    if !file.exists() {
                        return Ok(CallToolResult::error(vec![
                            Content::text(format!("File not found: {}", params.file_path))
                                .with_priority(0.0)
                        ]));
                    }

                    let pool = self.pool().await;

                    if !pool.has_clients(&file).await {
                        return Ok(CallToolResult::error(vec![
                            Content::text("No LSP server available for this file type.")
                                .with_priority(0.0)
                        ]));
                    }

                    // Convert 1-based to 0-based for LSP protocol
                    let line = params.line.saturating_sub(1);
                    let character = params.character.saturating_sub(1);

                    let result: Vec<serde_json::Value> = match params.operation {
                        LspOperation::GoToDefinition => {
                            pool.definition(&file, line, character).await
                        }
                        LspOperation::FindReferences => {
                            pool.references(&file, line, character).await
                        }
                        LspOperation::Hover => {
                            pool.hover(&file, line, character).await
                        }
                        LspOperation::DocumentSymbol => {
                            pool.document_symbol(&file).await
                        }
                        LspOperation::WorkspaceSymbol => {
                            pool.workspace_symbol("").await
                        }
                        LspOperation::GoToImplementation => {
                            pool.implementation(&file, line, character).await
                        }
                        LspOperation::IncomingCalls => {
                            pool.incoming_calls(&file, line, character).await
                        }
                        LspOperation::OutgoingCalls => {
                            pool.outgoing_calls(&file, line, character).await
                        }
                    };

                    let output = if result.is_empty() {
                        format!("No results found for {:?}", params.operation)
                    } else {
                        serde_json::to_string_pretty(&result).unwrap_or_default()
                    };

                    let rel_path = file.strip_prefix(&self.project_root)
                        .unwrap_or(&file)
                        .display();
                    let title = format!("{:?} {}:{}:{}", params.operation, rel_path, params.line, params.character);

                    Ok(CallToolResult::success(vec![
                        Content::text(format!("{}\n\n{}", title, output))
                            .with_priority(0.0)
                    ]))
                }
                Err(error) => Ok(CallToolResult::error(vec![
                    Content::text(format!("Error: {error}")).with_priority(0.0)
                ])),
            },
            _ => Ok(CallToolResult::error(vec![
                Content::text(format!("Error: Unknown tool: {name}")).with_priority(0.0)
            ])),
        }
    }

    fn get_info(&self) -> Option<&InitializeResult> {
        Some(&self.info)
    }
}
```

- [ ] **Step 3: Register the extension**

In `crates/goose/src/agents/platform_extensions/mod.rs`, add to the `PLATFORM_EXTENSIONS` HashMap (after the existing entries):

```rust
pub mod lsp;

// Inside the lazy_static HashMap initialization:
map.insert(
    lsp::EXTENSION_NAME,
    PlatformExtensionDef {
        name: lsp::EXTENSION_NAME,
        display_name: "LSP",
        description: "Language Server Protocol support for code intelligence: definitions, references, hover, symbols, and diagnostics",
        default_enabled: true,
        unprefixed_tools: true,
        hidden: false,
        client_factory: |ctx| Box::new(lsp::LspExtensionClient::new(ctx).unwrap()),
    },
);
```

Run: `cargo test --test lsp_extension_test 2>&1 | tail -10`
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add crates/goose/src/agents/platform_extensions/lsp/ crates/goose/src/agents/platform_extensions/mod.rs crates/goose/tests/lsp_extension_test.rs
git commit -m "feat(lsp): add LSP platform extension with tool registration and dispatch"
```

---

## Task 7: Diagnostic Injection into Edit/Write

**Files:**
- Modify: `crates/goose/src/agents/platform_extensions/developer/edit.rs`
- Modify: `crates/goose/src/agents/platform_extensions/developer/mod.rs`

The highest-value integration: after every successful edit or write, notify LSP servers and append any errors to the tool result.

- [ ] **Step 1: Add LSP pool access to DeveloperClient**

In `crates/goose/src/agents/platform_extensions/developer/mod.rs`, add an LSP pool reference to `DeveloperClient`:

```rust
use crate::lsp::LspPool;
use std::sync::Arc;
use tokio::sync::OnceCell;

pub struct DeveloperClient {
    info: InitializeResult,
    shell_tool: Arc<ShellTool>,
    edit_tools: Arc<EditTools>,
    tree_tool: Arc<TreeTool>,
    lsp_pool: Arc<OnceCell<LspPool>>,
}
```

Update the constructor to initialize the pool:

```rust
Ok(Self {
    info,
    shell_tool: Arc::new(ShellTool::new()?),
    edit_tools: Arc::new(EditTools::new()),
    tree_tool: Arc::new(TreeTool::new()),
    lsp_pool: Arc::new(OnceCell::new()),
})
```

Add a helper method to get or initialize the pool:

```rust
async fn lsp_pool(&self) -> &LspPool {
    self.lsp_pool.get_or_init(|| async {
        let root = std::env::current_dir().unwrap_or_default();
        let servers = crate::lsp::servers::builtin_servers(root);
        LspPool::new(servers)
    }).await
}
```

- [ ] **Step 2: Add diagnostic formatting helper**

In `crates/goose/src/agents/platform_extensions/developer/edit.rs`, add:

```rust
use crate::lsp::client::Diagnostic;

const MAX_DIAGNOSTICS: usize = 20;

/// Format LSP diagnostics as a string to append to edit/write results.
pub fn format_diagnostics(path: &str, diagnostics: &[Diagnostic]) -> String {
    let errors: Vec<&Diagnostic> = diagnostics.iter()
        .filter(|d| d.severity == 1) // ERROR only
        .collect();

    if errors.is_empty() {
        return String::new();
    }

    let limited = &errors[..errors.len().min(MAX_DIAGNOSTICS)];
    let suffix = if errors.len() > MAX_DIAGNOSTICS {
        format!("\n... and {} more errors", errors.len() - MAX_DIAGNOSTICS)
    } else {
        String::new()
    };

    let diag_lines: Vec<String> = limited.iter().map(|d| {
        let severity = match d.severity {
            1 => "ERROR",
            2 => "WARN",
            3 => "INFO",
            4 => "HINT",
            _ => "ERROR",
        };
        // Display as 1-based line numbers
        format!("{} [{}:{}] {}", severity, d.line + 1, d.character + 1, d.message)
    }).collect();

    format!(
        "\n\nLSP errors detected in this file, please fix:\n<diagnostics file=\"{}\">\n{}{}\n</diagnostics>",
        path,
        diag_lines.join("\n"),
        suffix,
    )
}
```

- [ ] **Step 3: Modify call_tool to inject diagnostics after edit/write**

In `crates/goose/src/agents/platform_extensions/developer/mod.rs`, update the `call_tool` method. The edit and write arms need to become async to call LSP:

```rust
"write" => match Self::parse_args::<FileWriteParams>(arguments) {
    Ok(params) => {
        let path_str = params.path.clone();
        let mut result = self.edit_tools.file_write_with_cwd(params, working_dir);

        // Inject LSP diagnostics on success
        if !result.is_error.unwrap_or(false) {
            let path = crate::agents::platform_extensions::developer::edit::resolve_path(&path_str, working_dir);
            let diagnostics = self.lsp_pool().await.touch_file(&path, true).await;
            if !diagnostics.is_empty() {
                let diag_text = edit::format_diagnostics(&path_str, &diagnostics);
                if !diag_text.is_empty() {
                    result.content.push(Content::text(diag_text).with_priority(0.0));
                }
            }
        }
        Ok(result)
    }
    Err(error) => Ok(CallToolResult::error(vec![Content::text(format!(
        "Error: {error}"
    ))
    .with_priority(0.0)])),
},
"edit" => match Self::parse_args::<FileEditParams>(arguments) {
    Ok(params) => {
        let path_str = params.path.clone();
        let mut result = self.edit_tools.file_edit_with_cwd(params, working_dir);

        // Inject LSP diagnostics on success
        if !result.is_error.unwrap_or(false) {
            let path = crate::agents::platform_extensions::developer::edit::resolve_path(&path_str, working_dir);
            let diagnostics = self.lsp_pool().await.touch_file(&path, true).await;
            if !diagnostics.is_empty() {
                let diag_text = edit::format_diagnostics(&path_str, &diagnostics);
                if !diag_text.is_empty() {
                    result.content.push(Content::text(diag_text).with_priority(0.0));
                }
            }
        }
        Ok(result)
    }
    Err(error) => Ok(CallToolResult::error(vec![Content::text(format!(
        "Error: {error}"
    ))
    .with_priority(0.0)])),
},
```

Run: `cargo check -p goose 2>&1 | tail -20`
Expected: compiles

- [ ] **Step 4: Commit**

```bash
git add crates/goose/src/agents/platform_extensions/developer/
git commit -m "feat(lsp): inject diagnostics into edit/write tool results"
```

---

## Task 8: Integration Test with a Real Language Server

**Files:**
- Create: `crates/goose/tests/lsp_integration_test.rs`

End-to-end test using a real language server (rust-analyzer or typescript-language-server) to verify the full pipeline works.

- [ ] **Step 1: Write integration test**

Create `crates/goose/tests/lsp_integration_test.rs`:

```rust
//! Integration test requiring a real language server installed.
//! Skip with: cargo test --test lsp_integration_test -- --ignored
//! Run with: cargo test --test lsp_integration_test -- --include-ignored

use goose::lsp::{LspPool, ServerDef, ServerInfo};
use goose::lsp::servers::{builtin_servers, find_binary, nearest_root, spawn_stdio};
use std::path::PathBuf;
use tempfile::TempDir;
use std::fs;

/// Test with rust-analyzer if available.
#[tokio::test]
#[ignore] // Requires rust-analyzer installed
async fn test_rust_analyzer_definition() {
    if find_binary("rust-analyzer").is_none() {
        eprintln!("rust-analyzer not found, skipping");
        return;
    }

    // Create a minimal Rust project
    let tmp = TempDir::new().unwrap();
    let project = tmp.path();
    fs::write(project.join("Cargo.toml"), r#"
[package]
name = "test-project"
version = "0.1.0"
edition = "2021"
"#).unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/main.rs"), r#"
fn greet(name: &str) -> String {
    format!("Hello, {}!", name)
}

fn main() {
    let msg = greet("world");
    println!("{}", msg);
}
"#).unwrap();

    let servers = builtin_servers(project.to_path_buf());
    let pool = LspPool::new(servers);

    let main_rs = project.join("src/main.rs");

    // Touch the file to trigger server startup
    pool.touch_file(&main_rs, true).await;

    // Query definition of `greet` on line 7 (0-based: 6), character 14 (0-based: 14)
    let results = pool.definition(&main_rs, 6, 14).await;

    // Should find the definition on line 1 (0-based)
    assert!(!results.is_empty(), "Expected definition results for greet()");

    pool.shutdown().await;
}

/// Test that missing servers are handled gracefully.
#[tokio::test]
async fn test_missing_server_graceful() {
    let tmp = TempDir::new().unwrap();
    let servers = vec![ServerDef {
        info: ServerInfo {
            id: "nonexistent".to_string(),
            extensions: vec![".xyz".to_string()],
        },
        root_finder: Box::new(move |_| Some(tmp.path().to_path_buf())),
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
```

- [ ] **Step 2: Run tests**

Run: `cargo test --test lsp_integration_test test_missing_server_graceful 2>&1 | tail -10`
Expected: PASS (the non-ignored test)

Run: `cargo test --test lsp_integration_test -- --include-ignored 2>&1 | tail -20`
Expected: PASS if rust-analyzer is installed, skip message otherwise

- [ ] **Step 3: Commit**

```bash
git add crates/goose/tests/lsp_integration_test.rs
git commit -m "test(lsp): add integration tests for LSP pipeline"
```

---

## Task 9: Final Wiring and Compilation Check

**Files:**
- All previously created/modified files

Ensure everything compiles together and existing tests still pass.

- [ ] **Step 1: Full compilation check**

Run: `cargo check -p goose 2>&1 | tail -20`
Expected: compiles with no errors

- [ ] **Step 2: Run existing test suite**

Run: `cargo test -p goose 2>&1 | tail -30`
Expected: all existing tests still pass, new tests pass

- [ ] **Step 3: Fix any compilation or test issues**

Address any issues found in steps 1-2. Common things to check:
- Missing `pub` visibility on types shared across modules
- Missing `use` imports in mod.rs
- `resolve_path` function in edit.rs may need to be made `pub` for access from mod.rs
- `url` crate may need to be added to Cargo.toml dependencies

- [ ] **Step 4: Final commit**

```bash
git add -A
git commit -m "feat(lsp): complete LSP support integration"
```

---

## Summary

| Task | What it builds | Key files |
|------|---------------|-----------|
| 1 | JSON-RPC transport | `lsp/transport.rs` |
| 2 | LSP client (connection, init, diagnostics) | `lsp/client.rs` |
| 3 | Client pool coordinator | `lsp/mod.rs` |
| 4 | 29 language server definitions | `lsp/servers.rs` |
| 5 | User configuration | `lsp/config.rs` |
| 6 | Platform extension + tool | `platform_extensions/lsp/mod.rs` |
| 7 | Diagnostic injection into edit/write | `developer/edit.rs`, `developer/mod.rs` |
| 8 | Integration tests | `tests/lsp_integration_test.rs` |
| 9 | Final wiring | All files |
