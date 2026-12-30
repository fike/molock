// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

//! Bounded newline-delimited JSON-RPC 2.0 stdio transport for `molock mcp`.

use crate::mcp::{
    JsonRpcError, JsonRpcResponse, McpServer, JSONRPC_INVALID_REQUEST, MAX_MCP_REQUEST_BYTES,
};
use serde_json::Value;
use tokio::io::{self, AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

enum ReadLineOutcome {
    Eof,
    Line(String),
    TooLarge,
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<ReadLineOutcome> {
    let mut buf = Vec::new();
    let mut exceeded = false;

    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if exceeded {
                return Ok(ReadLineOutcome::TooLarge);
            }
            if buf.is_empty() {
                return Ok(ReadLineOutcome::Eof);
            }
            break;
        }

        if let Some(newline_idx) = available.iter().position(|b| *b == b'\n') {
            if !exceeded {
                if buf.len().saturating_add(newline_idx) > max_bytes {
                    exceeded = true;
                } else {
                    buf.extend_from_slice(&available[..newline_idx]);
                }
            }
            reader.consume(newline_idx + 1);
            if exceeded {
                return Ok(ReadLineOutcome::TooLarge);
            }
            break;
        }

        let chunk_len = available.len();
        if !exceeded {
            if buf.len().saturating_add(chunk_len) > max_bytes {
                exceeded = true;
                buf.clear();
            } else {
                buf.extend_from_slice(available);
            }
        }
        reader.consume(chunk_len);
    }

    if buf.last() == Some(&b'\r') {
        buf.pop();
    }

    String::from_utf8(buf)
        .map(ReadLineOutcome::Line)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

async fn write_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    response: &JsonRpcResponse,
) -> anyhow::Result<()> {
    let encoded = serde_json::to_string(response)?;
    writer.write_all(encoded.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

/// Runs the MCP JSON-RPC 2.0 loop over process `stdin` and `stdout`.
///
/// Only JSON-RPC response lines are written to `stdout`.
///
/// # Errors
///
/// Returns an error if reading from `stdin`, decoding UTF-8, or writing to `stdout` fails.
pub async fn run_stdio(server: McpServer) -> anyhow::Result<()> {
    let stdin = BufReader::new(io::stdin());
    let stdout = io::stdout();
    serve_stdio(&server, stdin, stdout).await
}

/// Runs the bounded NDJSON MCP server loop over arbitrary async reader/writer streams.
///
/// Lines exceeding [`MAX_MCP_REQUEST_BYTES`] are drained safely and answered with a
/// JSON-RPC `-32600` error without terminating the session.
///
/// # Errors
///
/// Returns an error if an underlying I/O or JSON serialization failure occurs.
pub async fn serve_stdio<R, W>(
    server: &McpServer,
    mut reader: R,
    mut writer: W,
) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    loop {
        match read_bounded_line(&mut reader, MAX_MCP_REQUEST_BYTES).await? {
            ReadLineOutcome::Eof => break,
            ReadLineOutcome::TooLarge => {
                let err = JsonRpcResponse::error(
                    Value::Null,
                    JsonRpcError::new(
                        JSONRPC_INVALID_REQUEST,
                        format!("Invalid Request: frame exceeds {MAX_MCP_REQUEST_BYTES} bytes"),
                    ),
                );
                write_response(&mut writer, &err).await?;
            }
            ReadLineOutcome::Line(line) => {
                if line.trim().is_empty() {
                    continue;
                }
                if let Some(resp) = server.handle_json_str(&line).await {
                    write_response(&mut writer, &resp).await?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{JSONRPC_INVALID_REQUEST, JSONRPC_PARSE_ERROR};

    #[tokio::test]
    async fn test_serve_stdio_handles_lifecycle_notifications_and_errors() {
        let server = McpServer::stdio(None).unwrap();
        let input = concat!(
            "\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            "\r\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            "{invalid-json\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
            "\n"
        );
        let mut output = Vec::new();
        serve_stdio(&server, std::io::Cursor::new(input.as_bytes()), &mut output)
            .await
            .unwrap();

        let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
        assert_eq!(lines.len(), 4, "notification must produce no stdout line");

        let r1: JsonRpcResponse = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(r1.id, 1);
        assert_eq!(r1.result.unwrap()["serverInfo"]["name"], "molock");

        let r2: JsonRpcResponse = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(r2.id, 2);
        assert_eq!(r2.result.unwrap()["tools"].as_array().unwrap().len(), 8);

        let r3: JsonRpcResponse = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(r3.error.unwrap().code, JSONRPC_PARSE_ERROR);

        let r4: JsonRpcResponse = serde_json::from_str(lines[3]).unwrap();
        assert_eq!(r4.id, 3);
        assert!(r4.error.is_none());
    }

    #[tokio::test]
    async fn test_serve_stdio_rejects_oversized_frame_and_recovers() {
        let server = McpServer::stdio(None).unwrap();
        let mut input = vec![b'a'; MAX_MCP_REQUEST_BYTES + 32];
        input.push(b'\n');
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
        input.push(b'\n');

        let mut output = Vec::new();
        serve_stdio(&server, std::io::Cursor::new(input), &mut output)
            .await
            .unwrap();

        let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
        assert_eq!(lines.len(), 2);

        let oversized: JsonRpcResponse = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(oversized.error.unwrap().code, JSONRPC_INVALID_REQUEST);

        let recovered: JsonRpcResponse = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(recovered.id, 9);
        assert!(recovered.error.is_none());
    }
}
