pub mod client;
pub mod config;
pub mod servers;
pub mod transport;

use crate::lsp::client::{Diagnostic, LspClient};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;
use url::Url;

/// Minimal info for server matching.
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

/// Manages a pool of active LSP clients, routing requests by file extension and project root.
pub struct LspPool {
    servers: Vec<ServerDef>,
    clients: Arc<Mutex<Vec<Arc<LspClient>>>>,
    broken: Arc<Mutex<HashSet<String>>>,
}

impl LspPool {
    pub fn new(servers: Vec<ServerDef>) -> Self {
        LspPool {
            servers,
            clients: Arc::new(Mutex::new(Vec::new())),
            broken: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Match servers by file extension.
    pub fn match_servers<'a>(servers: &'a [ServerInfo], file: &Path) -> Vec<&'a ServerInfo> {
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e))
            .unwrap_or_default();

        servers
            .iter()
            .filter(|s| s.extensions.iter().any(|e| e == &ext))
            .collect()
    }

    /// Get or spawn clients for a file.
    async fn get_clients(&self, file: &Path) -> Vec<Arc<LspClient>> {
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e))
            .unwrap_or_default();

        let mut result = Vec::new();

        for server_def in &self.servers {
            // Check extension match
            if !server_def.info.extensions.iter().any(|e| e == &ext) {
                continue;
            }

            // Find root for this file
            let root = match (server_def.root_finder)(file) {
                Some(r) => r,
                None => {
                    tracing::warn!(
                        "No root found for file {:?} with server {}",
                        file,
                        server_def.info.id
                    );
                    continue;
                }
            };

            let broken_key = format!("{}:{}", server_def.info.id, root.display());

            // Check broken set
            {
                let broken = self.broken.lock().await;
                if broken.contains(&broken_key) {
                    tracing::info!(
                        "Skipping broken server {} for root {:?}",
                        server_def.info.id,
                        root
                    );
                    continue;
                }
            }

            // Check for existing client
            {
                let clients = self.clients.lock().await;
                if let Some(existing) = clients
                    .iter()
                    .find(|c| c.server_id == server_def.info.id && c.root == root)
                {
                    result.push(existing.clone());
                    continue;
                }
            }

            // Spawn new client
            tracing::info!(
                "Spawning LSP client for server {} at root {:?}",
                server_def.info.id,
                root
            );

            let child = match (server_def.spawn)(&root) {
                Some(c) => c,
                None => {
                    tracing::error!(
                        "Failed to spawn LSP server {} for root {:?}",
                        server_def.info.id,
                        root
                    );
                    let mut broken = self.broken.lock().await;
                    broken.insert(broken_key);
                    continue;
                }
            };

            match LspClient::new(
                server_def.info.id.clone(),
                child,
                root.clone(),
                server_def.initialization_options.clone(),
            )
            .await
            {
                Ok(client) => {
                    let arc_client = Arc::new(client);
                    {
                        let mut clients = self.clients.lock().await;
                        clients.push(arc_client.clone());
                    }
                    result.push(arc_client);
                }
                Err(e) => {
                    tracing::error!(
                        "Failed to initialize LSP client for server {}: {}",
                        server_def.info.id,
                        e
                    );
                    let mut broken = self.broken.lock().await;
                    broken.insert(broken_key);
                }
            }
        }

        result
    }

    pub async fn has_clients(&self, file: &Path) -> bool {
        !self.get_clients(file).await.is_empty()
    }

    pub async fn touch_file(&self, path: &Path, wait: bool) -> Vec<Diagnostic> {
        let clients = self.get_clients(path).await;
        let path_buf = path.to_path_buf();

        let mut all_diags = Vec::new();

        for client in &clients {
            if let Err(e) = client.notify_file_change(&path_buf).await {
                tracing::warn!("notify_file_change failed for {}: {}", client.server_id, e);
                continue;
            }

            if wait {
                let diags = client
                    .wait_for_diagnostics(&path_buf, tokio::time::Duration::from_secs(3))
                    .await;
                all_diags.extend(diags);
            }
        }

        all_diags
    }

    pub async fn diagnostics() -> HashMap<PathBuf, Vec<Diagnostic>> {
        HashMap::new()
    }

    fn file_uri(file: &Path) -> String {
        Url::from_file_path(file)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("file://{}", file.to_string_lossy()))
    }

    fn extract_array(response: Value) -> Vec<Value> {
        match response.get("result") {
            Some(Value::Array(arr)) => arr.clone(),
            Some(v) if !v.is_null() => vec![v.clone()],
            _ => Vec::new(),
        }
    }

    async fn notify_and_request(
        clients: &[Arc<LspClient>],
        file: &Path,
        method: &str,
        params: Value,
    ) -> Vec<Value> {
        let path_buf = file.to_path_buf();
        let mut results = Vec::new();

        for client in clients {
            if let Err(e) = client.notify_file_change(&path_buf).await {
                tracing::warn!("notify_file_change failed for {}: {}", client.server_id, e);
                continue;
            }
            match client.send_request(method, params.clone()).await {
                Ok(response) => {
                    results.extend(Self::extract_array(response));
                }
                Err(e) => {
                    tracing::warn!("{} request failed for {}: {}", method, client.server_id, e);
                }
            }
        }

        results
    }

    pub async fn definition(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        });
        Self::notify_and_request(&clients, file, "textDocument/definition", params).await
    }

    pub async fn references(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
            "context": { "includeDeclaration": true }
        });
        Self::notify_and_request(&clients, file, "textDocument/references", params).await
    }

    pub async fn hover(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        });
        Self::notify_and_request(&clients, file, "textDocument/hover", params).await
    }

    pub async fn document_symbol(&self, file: &Path) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let params = serde_json::json!({
            "textDocument": { "uri": uri }
        });
        Self::notify_and_request(&clients, file, "textDocument/documentSymbol", params).await
    }

    pub async fn workspace_symbol(&self, query: &str) -> Vec<Value> {
        let clients = self.clients.lock().await.clone();
        let params = serde_json::json!({ "query": query });
        let mut results = Vec::new();

        for client in &clients {
            match client.send_request("workspace/symbol", params.clone()).await {
                Ok(response) => {
                    results.extend(Self::extract_array(response));
                }
                Err(e) => {
                    tracing::warn!(
                        "workspace/symbol request failed for {}: {}",
                        client.server_id,
                        e
                    );
                }
            }
        }

        results
    }

    pub async fn implementation(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character }
        });
        Self::notify_and_request(&clients, file, "textDocument/implementation", params).await
    }

    pub async fn incoming_calls(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let path_buf = file.to_path_buf();
        let mut results = Vec::new();

        for client in &clients {
            if let Err(e) = client.notify_file_change(&path_buf).await {
                tracing::warn!("notify_file_change failed for {}: {}", client.server_id, e);
                continue;
            }

            // Step 1: prepareCallHierarchy
            let prepare_params = serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            });

            let items = match client
                .send_request("textDocument/prepareCallHierarchy", prepare_params)
                .await
            {
                Ok(response) => Self::extract_array(response),
                Err(e) => {
                    tracing::warn!(
                        "prepareCallHierarchy failed for {}: {}",
                        client.server_id,
                        e
                    );
                    continue;
                }
            };

            // Step 2: callHierarchy/incomingCalls for each item
            for item in items {
                let params = serde_json::json!({ "item": item });
                match client
                    .send_request("callHierarchy/incomingCalls", params)
                    .await
                {
                    Ok(response) => {
                        results.extend(Self::extract_array(response));
                    }
                    Err(e) => {
                        tracing::warn!(
                            "callHierarchy/incomingCalls failed for {}: {}",
                            client.server_id,
                            e
                        );
                    }
                }
            }
        }

        results
    }

    pub async fn outgoing_calls(&self, file: &Path, line: u32, character: u32) -> Vec<Value> {
        let clients = self.get_clients(file).await;
        let uri = Self::file_uri(file);
        let path_buf = file.to_path_buf();
        let mut results = Vec::new();

        for client in &clients {
            if let Err(e) = client.notify_file_change(&path_buf).await {
                tracing::warn!("notify_file_change failed for {}: {}", client.server_id, e);
                continue;
            }

            // Step 1: prepareCallHierarchy
            let prepare_params = serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            });

            let items = match client
                .send_request("textDocument/prepareCallHierarchy", prepare_params)
                .await
            {
                Ok(response) => Self::extract_array(response),
                Err(e) => {
                    tracing::warn!(
                        "prepareCallHierarchy failed for {}: {}",
                        client.server_id,
                        e
                    );
                    continue;
                }
            };

            // Step 2: callHierarchy/outgoingCalls for each item
            for item in items {
                let params = serde_json::json!({ "item": item });
                match client
                    .send_request("callHierarchy/outgoingCalls", params)
                    .await
                {
                    Ok(response) => {
                        results.extend(Self::extract_array(response));
                    }
                    Err(e) => {
                        tracing::warn!(
                            "callHierarchy/outgoingCalls failed for {}: {}",
                            client.server_id,
                            e
                        );
                    }
                }
            }
        }

        results
    }

    pub async fn shutdown(self) {
        let clients = {
            let mut guard = self.clients.lock().await;
            std::mem::take(&mut *guard)
        };

        for client in clients {
            match Arc::try_unwrap(client) {
                Ok(c) => {
                    if let Err(e) = c.shutdown().await {
                        tracing::warn!("Error shutting down LSP client: {}", e);
                    }
                }
                Err(_) => {
                    tracing::warn!("Could not shut down LSP client: still referenced");
                }
            }
        }
    }
}
