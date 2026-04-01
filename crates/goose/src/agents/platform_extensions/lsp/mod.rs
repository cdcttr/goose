use crate::agents::extension::PlatformExtensionContext;
use crate::agents::mcp_client::{Error, McpClientTrait};
use crate::agents::tool_execution::ToolCallContext;
use crate::lsp::servers::builtin_servers;
use crate::lsp::LspPool;
use anyhow::Result;
use async_trait::async_trait;
use indoc::indoc;
use rmcp::model::{
    CallToolResult, Content, Implementation, InitializeResult, JsonObject, ListToolsResult,
    ServerCapabilities, Tool, ToolAnnotations,
};
use schemars::{schema_for, JsonSchema};
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

pub static EXTENSION_NAME: &str = "lsp";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LspParams {
    pub operation: LspOperation,
    /// Absolute or relative path to the file (use file_path as query string for workspaceSymbol)
    pub file_path: String,
    /// Line number (1-based)
    pub line: u32,
    /// Character offset (1-based)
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
    pub fn new(_context: PlatformExtensionContext) -> Result<Self> {
        let info = InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(EXTENSION_NAME, "1.0.0").with_title("LSP"))
            .with_instructions(indoc! {"
                Use the lsp tool for code intelligence powered by Language Server Protocol.

                Supported operations:
                - goToDefinition: Navigate to the definition of a symbol at the given position
                - findReferences: Find all references to a symbol at the given position
                - hover: Get hover information (type, docs) for a symbol at the given position
                - documentSymbol: List all symbols (functions, classes, etc.) in a file
                - workspaceSymbol: Search for symbols across the workspace (use file_path as query string)
                - goToImplementation: Navigate to the implementation of an interface/abstract symbol
                - incomingCalls: Find all callers of the function at the given position
                - outgoingCalls: Find all functions called by the function at the given position

                Line and character are 1-based (the tool converts to 0-based internally).
                For workspaceSymbol, file_path is used as the search query string.
            "});

        let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

        Ok(Self {
            info,
            pool: Arc::new(OnceCell::new()),
            project_root,
        })
    }

    async fn pool(&self) -> &LspPool {
        let project_root = self.project_root.clone();
        self.pool
            .get_or_init(|| async move {
                let servers = builtin_servers(project_root);
                LspPool::new(servers)
            })
            .await
    }

    pub fn get_tools() -> Vec<Tool> {
        vec![Tool::new(
            "lsp".to_string(),
            "Language Server Protocol code intelligence: go to definition, find references, \
             hover info, document/workspace symbols, implementations, and call hierarchy. \
             Requires an LSP server installed for the file's language."
                .to_string(),
            Self::schema::<LspParams>(),
        )
        .annotate(ToolAnnotations::from_raw(
            Some("LSP".to_string()),
            Some(true),
            Some(false),
            Some(true),
            Some(false),
        ))]
    }

    fn schema<T: JsonSchema>() -> JsonObject {
        serde_json::to_value(schema_for!(T))
            .expect("schema serialization should succeed")
            .as_object()
            .expect("schema should serialize to an object")
            .clone()
    }

    fn parse_args<T: serde::de::DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, String> {
        let value = arguments
            .map(Value::Object)
            .ok_or_else(|| "Missing arguments".to_string())?;
        serde_json::from_value(value).map_err(|e| format!("Failed to parse arguments: {e}"))
    }

    fn resolve_path(path_str: &str, working_dir: Option<&std::path::Path>) -> PathBuf {
        let path = PathBuf::from(path_str);
        if path.is_absolute() {
            path
        } else if let Some(dir) = working_dir {
            dir.join(path)
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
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
        match name {
            "lsp" => {
                let params = match Self::parse_args::<LspParams>(arguments) {
                    Ok(p) => p,
                    Err(e) => {
                        return Ok(CallToolResult::error(vec![Content::text(format!(
                            "Error: {e}"
                        ))
                        .with_priority(0.0)]));
                    }
                };

                let working_dir = ctx.working_dir.as_deref();
                let file_path = Self::resolve_path(&params.file_path, working_dir);

                // Convert 1-based to 0-based line/character
                let line = params.line.saturating_sub(1);
                let character = params.character.saturating_sub(1);

                let pool = self.pool().await;

                // For non-workspaceSymbol operations, validate the file
                let results: Vec<Value> = match params.operation {
                    LspOperation::WorkspaceSymbol => {
                        // file_path is used as the query string for workspace symbol search
                        pool.workspace_symbol(&params.file_path).await
                    }
                    LspOperation::DocumentSymbol => {
                        if !file_path.exists() {
                            return Ok(CallToolResult::error(vec![Content::text(format!(
                                "Error: file not found: {}",
                                file_path.display()
                            ))
                            .with_priority(0.0)]));
                        }
                        if !pool.has_clients(&file_path).await {
                            return Ok(CallToolResult::error(vec![Content::text(format!(
                                "Error: no LSP server available for: {}",
                                file_path.display()
                            ))
                            .with_priority(0.0)]));
                        }
                        pool.document_symbol(&file_path).await
                    }
                    ref op => {
                        if !file_path.exists() {
                            return Ok(CallToolResult::error(vec![Content::text(format!(
                                "Error: file not found: {}",
                                file_path.display()
                            ))
                            .with_priority(0.0)]));
                        }
                        if !pool.has_clients(&file_path).await {
                            return Ok(CallToolResult::error(vec![Content::text(format!(
                                "Error: no LSP server available for: {}",
                                file_path.display()
                            ))
                            .with_priority(0.0)]));
                        }
                        match op {
                            LspOperation::GoToDefinition => {
                                pool.definition(&file_path, line, character).await
                            }
                            LspOperation::FindReferences => {
                                pool.references(&file_path, line, character).await
                            }
                            LspOperation::Hover => {
                                pool.hover(&file_path, line, character).await
                            }
                            LspOperation::GoToImplementation => {
                                pool.implementation(&file_path, line, character).await
                            }
                            LspOperation::IncomingCalls => {
                                pool.incoming_calls(&file_path, line, character).await
                            }
                            LspOperation::OutgoingCalls => {
                                pool.outgoing_calls(&file_path, line, character).await
                            }
                            // Already handled above
                            LspOperation::WorkspaceSymbol | LspOperation::DocumentSymbol => {
                                unreachable!()
                            }
                        }
                    }
                };

                let json_result = serde_json::to_string_pretty(&results)
                    .unwrap_or_else(|_| "[]".to_string());

                Ok(CallToolResult::success(vec![Content::text(json_result)
                    .with_priority(0.0)]))
            }
            _ => Ok(CallToolResult::error(vec![Content::text(format!(
                "Error: Unknown tool: {name}"
            ))
            .with_priority(0.0)])),
        }
    }

    fn get_info(&self) -> Option<&InitializeResult> {
        Some(&self.info)
    }
}
