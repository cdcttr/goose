use anyhow::{bail, Result};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Encode a JSON body into an LSP message with Content-Length header.
pub fn encode_message(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
}

/// Decode one LSP message from a buffered reader.
pub async fn decode_message<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<String> {
    let mut content_length: Option<usize> = None;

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
    }

    let length =
        content_length.ok_or_else(|| anyhow::anyhow!("missing Content-Length header"))?;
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
