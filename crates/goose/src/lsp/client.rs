use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{BufReader, BufWriter};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{timeout, Duration};
use url::Url;

use crate::lsp::transport::{decode_message, write_message};

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: i32, // 1=ERROR, 2=WARN, 3=INFO, 4=HINT
    pub line: u32,     // 0-based
    pub character: u32,
    pub message: String,
}

pub struct LspClient {
    pub server_id: String,
    pub root: PathBuf,
    child: Child,
    writer: Arc<Mutex<BufWriter<ChildStdin>>>,
    next_id: Arc<Mutex<i64>>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>,
    diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
    file_versions: Arc<Mutex<HashMap<PathBuf, i32>>>,
    _reader_task: JoinHandle<()>,
}

impl LspClient {
    pub async fn new(
        server_id: String,
        mut child: Child,
        root: PathBuf,
        initialization_options: Option<Value>,
    ) -> Result<Self> {
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("child stdin not available"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("child stdout not available"))?;

        let writer = Arc::new(Mutex::new(BufWriter::new(stdin)));
        let next_id: Arc<Mutex<i64>> = Arc::new(Mutex::new(1));
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        // Spawn reader task
        let pending_clone = pending.clone();
        let diagnostics_clone = diagnostics.clone();
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                match decode_message(&mut reader).await {
                    Ok(msg) => {
                        let value: Value = match serde_json::from_str(&msg) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };

                        // Check if it's a response (has "id" field)
                        if let Some(id) = value.get("id").and_then(|v| v.as_i64()) {
                            let mut pending_map = pending_clone.lock().await;
                            if let Some(sender) = pending_map.remove(&id) {
                                let _ = sender.send(value);
                            }
                        } else if let Some(method) =
                            value.get("method").and_then(|v| v.as_str())
                        {
                            if method == "textDocument/publishDiagnostics" {
                                if let Some(params) = value.get("params") {
                                    Self::handle_diagnostics(
                                        diagnostics_clone.clone(),
                                        params.clone(),
                                    )
                                    .await;
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let client = LspClient {
            server_id,
            root: root.clone(),
            child,
            writer: writer.clone(),
            next_id: next_id.clone(),
            pending: pending.clone(),
            diagnostics,
            file_versions: Arc::new(Mutex::new(HashMap::new())),
            _reader_task: reader_task,
        };

        // Perform initialize handshake
        let init_params = Self::build_initialize_params(&root, initialization_options);
        let id = {
            let mut id_guard = next_id.lock().await;
            let id = *id_guard;
            *id_guard += 1;
            id
        };

        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": init_params,
        });

        // Register the response handler BEFORE sending to avoid a race where the
        // reader task processes the response before we insert into the pending map.
        let (tx, rx) = oneshot::channel();
        {
            let mut pending_map = pending.lock().await;
            pending_map.insert(id, tx);
        }

        // Send initialize request
        {
            let body = serde_json::to_string(&request)?;
            let mut w = writer.lock().await;
            write_message(&mut *w, &body).await?;
        }

        // Wait for initialize response

        let _response = timeout(Duration::from_secs(45), rx)
            .await
            .map_err(|_| anyhow!("initialize timed out"))?
            .map_err(|_| anyhow!("initialize sender dropped"))?;

        // Send initialized notification
        let notification = json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {},
        });
        {
            let body = serde_json::to_string(&notification)?;
            let mut w = writer.lock().await;
            write_message(&mut *w, &body).await?;
        }

        Ok(client)
    }

    fn build_initialize_params(root: &PathBuf, initialization_options: Option<Value>) -> Value {
        let root_uri = path_to_uri(root);
        let mut params = json!({
            "rootUri": root_uri,
            "rootPath": root.to_string_lossy(),
            "capabilities": {
                "textDocument": {
                    "publishDiagnostics": {
                        "relatedInformation": true
                    },
                    "hover": {
                        "contentFormat": ["markdown", "plaintext"]
                    },
                    "definition": {
                        "linkSupport": false
                    },
                    "references": {},
                    "implementation": {
                        "linkSupport": false
                    },
                    "documentSymbol": {
                        "hierarchicalDocumentSymbolSupport": true
                    },
                    "callHierarchy": {}
                },
                "workspace": {
                    "symbol": {}
                }
            }
        });

        if let Some(opts) = initialization_options {
            params["initializationOptions"] = opts;
        }

        params
    }

    pub fn build_initialize_request(
        id: i64,
        root: &PathBuf,
        initialization_options: Option<Value>,
    ) -> Value {
        let params = Self::build_initialize_params(root, initialization_options);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": params,
        })
    }

    pub async fn send_request(&self, method: &str, params: Value) -> Result<Value> {
        let id = {
            let mut id_guard = self.next_id.lock().await;
            let id = *id_guard;
            *id_guard += 1;
            id
        };

        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let (tx, rx) = oneshot::channel();
        {
            let mut pending_map = self.pending.lock().await;
            pending_map.insert(id, tx);
        }

        {
            let body = serde_json::to_string(&request)?;
            let mut w = self.writer.lock().await;
            write_message(&mut *w, &body).await?;
        }

        let response = timeout(Duration::from_secs(45), rx)
            .await
            .map_err(|_| anyhow!("request '{}' timed out", method))?
            .map_err(|_| anyhow!("request '{}' sender dropped", method))?;

        Ok(response)
    }

    pub async fn send_notification(&self, method: &str, params: Value) -> Result<()> {
        let notification = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let body = serde_json::to_string(&notification)?;
        let mut w = self.writer.lock().await;
        write_message(&mut *w, &body).await
    }

    pub async fn notify_file_change(&self, path: &PathBuf) -> Result<()> {
        let text = tokio::fs::read_to_string(path).await?;
        let uri = path_to_uri(path);

        let mut versions = self.file_versions.lock().await;
        if let Some(version) = versions.get_mut(path) {
            // didChange (subsequent)
            *version += 1;
            let v = *version;
            drop(versions);
            self.send_notification(
                "textDocument/didChange",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "version": v,
                    },
                    "contentChanges": [
                        { "text": text }
                    ]
                }),
            )
            .await
        } else {
            // didOpen (first time)
            versions.insert(path.clone(), 1);
            drop(versions);

            let language_id = language_id_for_path(path);
            self.send_notification(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": language_id,
                        "version": 1,
                        "text": text,
                    }
                }),
            )
            .await
        }
    }

    pub async fn get_diagnostics(&self) -> HashMap<PathBuf, Vec<Diagnostic>> {
        self.diagnostics.lock().await.clone()
    }

    pub async fn wait_for_diagnostics(&self, path: &PathBuf, timeout_dur: Duration) -> Vec<Diagnostic> {
        let max_timeout = Duration::from_secs(3);
        let effective_deadline = tokio::time::Instant::now()
            + timeout_dur.min(max_timeout);

        let debounce = Duration::from_millis(150);

        loop {
            tokio::time::sleep(debounce).await;

            let diags = self.diagnostics.lock().await;
            if let Some(d) = diags.get(path) {
                return d.clone();
            }
            drop(diags);

            if tokio::time::Instant::now() >= effective_deadline {
                break;
            }
        }

        Vec::new()
    }

    async fn handle_diagnostics(
        diagnostics_map: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
        value: Value,
    ) {
        let uri = match value.get("uri").and_then(|v| v.as_str()) {
            Some(u) => u.to_string(),
            None => return,
        };

        let path = match uri_to_path(&uri) {
            Some(p) => p,
            None => return,
        };

        let raw_diags = match value.get("diagnostics").and_then(|v| v.as_array()) {
            Some(d) => d.clone(),
            None => return,
        };

        let mut diags = Vec::new();
        for d in &raw_diags {
            let severity = d
                .get("severity")
                .and_then(|v| v.as_i64())
                .unwrap_or(1) as i32;
            let line = d
                .get("range")
                .and_then(|r| r.get("start"))
                .and_then(|s| s.get("line"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let character = d
                .get("range")
                .and_then(|r| r.get("start"))
                .and_then(|s| s.get("character"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let message = d
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            diags.push(Diagnostic {
                severity,
                line,
                character,
                message,
            });
        }

        let mut map = diagnostics_map.lock().await;
        map.insert(path, diags);
    }

    pub async fn shutdown(mut self) -> Result<()> {
        let _ = self.send_request("shutdown", json!(null)).await;
        let _ = self.send_notification("exit", json!(null)).await;
        let _ = self.child.kill().await;
        Ok(())
    }
}

fn path_to_uri(path: &PathBuf) -> String {
    Url::from_file_path(path)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| format!("file://{}", path.to_string_lossy()))
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri)
        .ok()
        .and_then(|u| u.to_file_path().ok())
}

fn language_id_for_path(path: &PathBuf) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => "rust",
        Some("ts") | Some("tsx") => "typescript",
        Some("js") | Some("jsx") => "javascript",
        Some("py") => "python",
        Some("go") => "go",
        Some("java") => "java",
        Some("rb") => "ruby",
        Some("c") | Some("h") => "c",
        Some("cpp") | Some("hpp") | Some("cc") | Some("cxx") => "cpp",
        Some("cs") => "csharp",
        Some("kt") => "kotlin",
        Some("swift") => "swift",
        _ => "plaintext",
    }
}
