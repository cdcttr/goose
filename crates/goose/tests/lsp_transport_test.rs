use goose::lsp::transport::{decode_message, encode_message};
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
async fn test_decode_empty_stream_returns_error() {
    let mut reader = BufReader::new(&b""[..]);
    let result = decode_message(&mut reader).await;
    assert!(result.is_err());
}
