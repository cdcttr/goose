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
}
