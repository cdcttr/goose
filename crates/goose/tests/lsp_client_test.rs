use goose::lsp::client::LspClient;
use std::path::PathBuf;

#[tokio::test]
async fn test_client_initialize_with_mock_server() {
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

    // Verify specific capability fields are present
    let text_document = capabilities.get("textDocument").unwrap();
    assert!(
        text_document.get("publishDiagnostics").is_some(),
        "textDocument.publishDiagnostics should be present"
    );
    assert!(
        text_document.get("hover").is_some(),
        "textDocument.hover should be present"
    );
    assert!(
        text_document.get("definition").is_some(),
        "textDocument.definition should be present"
    );
    assert!(
        text_document.get("references").is_some(),
        "textDocument.references should be present"
    );

    let workspace = capabilities.get("workspace").unwrap();
    assert!(
        workspace.get("symbol").is_some(),
        "workspace.symbol should be present"
    );
}
