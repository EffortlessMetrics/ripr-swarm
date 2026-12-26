#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::{FrameRecoveryReader, Refusal, UNDECODABLE_MESSAGE_METHOD, refusal, replacement_frame};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};

fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// Serves its bytes `step` at a time, so frames arrive split across reads.
struct Chunked {
    bytes: Vec<u8>,
    at: usize,
    step: usize,
}

impl AsyncRead for Chunked {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let end = (self.at + self.step)
            .min(self.bytes.len())
            .min(self.at + buf.remaining());
        let chunk = self.bytes[self.at..end].to_vec();
        buf.put_slice(&chunk);
        self.at = end;
        Poll::Ready(Ok(()))
    }
}

async fn through(input: &[u8], step: usize) -> io::Result<Vec<u8>> {
    let mut reader = FrameRecoveryReader::new(Chunked {
        bytes: input.to_vec(),
        at: 0,
        step,
    });
    let mut out = Vec::new();
    reader.read_to_end(&mut out).await?;
    Ok(out)
}

#[test]
fn refusal_mirrors_the_codec_error_classes() {
    let accepted: [&[u8]; 4] = [
        br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        br#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        br#"{"jsonrpc":"2.0","id":7,"result":null}"#,
        b"",
    ];
    for body in accepted {
        assert_eq!(refusal(body), None, "{}", String::from_utf8_lossy(body));
    }
    let lone_surrogate = br#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///a.rs","languageId":"rust","version":1,"text":"\ud800"}}}"#;
    let parse_errors: [&[u8]; 3] = [lone_surrogate, b"{nope", b"\xff\xfe"];
    for body in parse_errors {
        assert_eq!(
            refusal(body),
            Some(Refusal::ParseError),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    let invalid_requests: [&[u8]; 4] = [
        br#"{"jsonrpc":"2.0","id":3,"method":7}"#,
        b"42",
        b"{}",
        b"[]",
    ];
    for body in invalid_requests {
        assert_eq!(
            refusal(body),
            Some(Refusal::InvalidRequest),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
}

#[tokio::test]
async fn accepted_frames_pass_through_byte_for_byte() -> io::Result<()> {
    let mut input = frame(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    // Extra headers survive on an accepted frame.
    input.extend_from_slice(
        b"Content-Length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}",
    );
    input.extend_from_slice(&frame(br#"{"jsonrpc":"2.0","method":"exit"}"#));
    // `{}` above is refused; compare against the expected splice.
    let mut expected = frame(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    expected.extend_from_slice(&replacement_frame(Refusal::InvalidRequest));
    expected.extend_from_slice(&frame(br#"{"jsonrpc":"2.0","method":"exit"}"#));
    for step in [1, 3, 17, 4096] {
        assert_eq!(through(&input, step).await?, expected, "step {step}");
    }

    let clean: Vec<u8> = [
        frame(br#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#),
        frame(b""),
        frame(br#"{"jsonrpc":"2.0","method":"exit"}"#),
    ]
    .concat();
    for step in [1, 5, 4096] {
        assert_eq!(through(&clean, step).await?, clean, "step {step}");
    }
    Ok(())
}

#[tokio::test]
async fn a_refused_body_is_replaced_by_a_null_id_request_with_its_error_class() -> io::Result<()> {
    let out = through(&frame(br#"{"text":"\ud800"}"#), 4096).await?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (header, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| io::Error::other("no header terminator"))?;
    assert_eq!(header, format!("Content-Length: {}", body.len()));
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|err| io::Error::other(err.to_string()))?;
    assert_eq!(value["method"], UNDECODABLE_MESSAGE_METHOD);
    assert!(value["id"].is_null());
    assert_eq!(value["params"]["code"], -32700);
    Ok(())
}

#[tokio::test]
async fn header_violations_and_truncated_frames_pass_through_unchanged() -> io::Result<()> {
    // No frame boundary: everything from the bad header on is untouched,
    // including a refusable body behind it.
    let mut no_length = b"Content-Length: nope\r\n\r\n{nope".to_vec();
    no_length.extend_from_slice(&frame(b"{nope"));
    assert_eq!(through(&no_length, 7).await?, no_length);

    // A frame cut off by end of input reaches the codec as sent.
    let cut = b"Content-Length: 40\r\n\r\n{\"json".to_vec();
    assert_eq!(through(&cut, 3).await?, cut);
    let header_only = b"Content-Le".to_vec();
    assert_eq!(through(&header_only, 3).await?, header_only);
    Ok(())
}

#[tokio::test]
async fn one_read_never_carries_two_frames() -> io::Result<()> {
    // The codec skips an empty body without looking at bytes behind it in
    // the same read, so each read must end at a frame boundary.
    let input: Vec<u8> = [
        frame(b""),
        frame(br#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#),
    ]
    .concat();
    let mut reader = FrameRecoveryReader::new(&input[..]);
    let mut first = vec![0; 1024];
    let read = reader.read(&mut first).await?;
    assert_eq!(&first[..read], frame(b"").as_slice());
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).await?;
    assert_eq!(
        rest,
        frame(br#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#)
    );
    Ok(())
}
