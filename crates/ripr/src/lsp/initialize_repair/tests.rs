#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use tokio::io::AsyncReadExt;

fn frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

#[test]
fn percent_encode_encodes_only_non_ascii_bytes() {
    assert_eq!(
        percent_encode_non_ascii("file:///tmp/café-repo"),
        "file:///tmp/caf%C3%A9-repo"
    );
    assert_eq!(
        percent_encode_non_ascii("file:///tmp/caf%C3%A9-repo"),
        "file:///tmp/caf%C3%A9-repo"
    );
    assert_eq!(
        percent_encode_non_ascii("file:///plain/path"),
        "file:///plain/path"
    );
}

#[test]
fn repair_rewrites_raw_non_ascii_root_uri() -> Result<(), String> {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":"file:///tmp/café-repo","capabilities":{}}}"#;
    let input = frame(body);
    let out = settle_frame(input.clone());
    assert_ne!(out, input);
    let text =
        String::from_utf8(out).map_err(|err| format!("repaired frame must be utf-8: {err}"))?;
    assert!(text.contains("caf%C3%A9-repo"), "repaired frame: {text}");
    let length_line = text.lines().next().ok_or("missing header line")?;
    let declared: usize = length_line
        .split(':')
        .nth(1)
        .ok_or("missing length value")?
        .trim()
        .parse()
        .map_err(|err| format!("length must be numeric: {err}"))?;
    let body_start = text.find("\r\n\r\n").ok_or("missing terminator")? + 4;
    assert_eq!(declared, text.len() - body_start);
    Ok(())
}

#[test]
fn repair_rewrites_workspace_folder_uris() -> Result<(), String> {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"workspaceFolders":[{"uri":"file:///c:/用户/proj","name":"proj"}],"capabilities":{}}}"#;
    let out = settle_frame(frame(body));
    let text =
        String::from_utf8(out).map_err(|err| format!("repaired frame must be utf-8: {err}"))?;
    assert!(
        text.contains("%E7%94%A8%E6%88%B7"),
        "repaired frame: {text}"
    );
    Ok(())
}

#[test]
fn already_encoded_and_ascii_uris_pass_through_unchanged() {
    let encoded = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":"file:///tmp/caf%C3%A9-repo","capabilities":{}}}"#;
    assert_eq!(settle_frame(frame(encoded)), frame(encoded));
    let plain = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":"file:///tmp/plain","capabilities":{}}}"#;
    assert_eq!(settle_frame(frame(plain)), frame(plain));
}

#[test]
fn non_initialize_and_malformed_frames_pass_through_unchanged() {
    let other = r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#;
    assert_eq!(settle_frame(frame(other)), frame(other));
    let malformed = "not json at all";
    assert_eq!(settle_frame(frame(malformed)), frame(malformed));
}

#[test]
fn missing_content_length_flushes_original_bytes() {
    let raw = b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}".to_vec();
    assert_eq!(settle_frame(raw.clone()), raw);
}

#[tokio::test]
async fn reader_repairs_initialize_then_passes_through_byte_identical() -> Result<(), String> {
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":"file:///tmp/café-repo","capabilities":{}}}"#;
    let next = r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#;
    let mut stream = frame(init);
    stream.extend_from_slice(&frame(next));
    let mut reader = InitializeRepairReader::new(stream.as_slice());
    let mut out = Vec::new();
    reader
        .read_to_end(&mut out)
        .await
        .map_err(|err| format!("read failed: {err}"))?;
    let text = String::from_utf8(out).map_err(|err| format!("output must be utf-8: {err}"))?;
    assert!(text.contains("caf%C3%A9-repo"), "repaired: {text}");
    // The frame after initialize is byte-identical, including its own
    // Content-Length line.
    let next_frame =
        String::from_utf8(frame(next)).map_err(|err| format!("frame must be utf-8: {err}"))?;
    assert!(text.contains(&next_frame));
    Ok(())
}

#[tokio::test]
async fn reader_terminates_at_eof_after_the_inspected_frame() -> Result<(), String> {
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":"file:///tmp/café-repo","capabilities":{}}}"#;
    let mut stream = frame(init);
    stream.extend_from_slice(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
    let mut reader = InitializeRepairReader::new(stream.as_slice());
    let mut out = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_to_end(&mut out),
    )
    .await
    .map_err(|err| format!("read_to_end must terminate at EOF: {err}"))?
    .map_err(|err| format!("read failed: {err}"))?;
    let text = String::from_utf8(out).map_err(|err| format!("output must be utf-8: {err}"))?;
    assert!(text.contains("caf%C3%A9-repo"), "repaired: {text}");
    assert!(
        text.contains("exit"),
        "trailing frame passes through: {text}"
    );
    Ok(())
}

#[tokio::test]
async fn reader_flushes_truncated_frame_at_eof_without_looping() -> Result<(), String> {
    // Declared length exceeds the bytes actually sent: the client
    // disconnected mid-`initialize`. The reader must terminate (no
    // busy-spin), forward the truncated frame unchanged, and settle into
    // pass-through so a trailing complete frame still arrives intact.
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":"file:///tmp/café-repo","capabilities":{}}}"#;
    let truncated = format!("Content-Length: {}\r\n\r\n{}", init.len() + 64, init);
    let mut stream = truncated.clone().into_bytes();
    stream.extend_from_slice(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
    let mut reader = InitializeRepairReader::new(stream.as_slice());
    let mut out = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_to_end(&mut out),
    )
    .await
    .map_err(|err| format!("read_to_end must terminate on a truncated frame: {err}"))?
    .map_err(|err| format!("read failed: {err}"))?;
    let text = String::from_utf8(out).map_err(|err| format!("output must be utf-8: {err}"))?;
    assert!(
        text.contains("café-repo"),
        "truncated frame must pass through unrepaired: {text}"
    );
    assert!(
        text.contains("exit"),
        "trailing frame passes through: {text}"
    );
    Ok(())
}

#[tokio::test]
async fn reader_passes_through_when_no_initialize_arrives() -> Result<(), String> {
    let other = r#"{"jsonrpc":"2.0","method":"exit"}"#;
    let stream = frame(other);
    let mut reader = InitializeRepairReader::new(stream.as_slice());
    let mut out = Vec::new();
    reader
        .read_to_end(&mut out)
        .await
        .map_err(|err| format!("read failed: {err}"))?;
    assert_eq!(out, frame(other));
    Ok(())
}

/// #10034 review P1: the governing Content-Length is the LAST occurrence
/// (tower-lsp codec and transport_bounds agree). A first header of
/// usize::MAX must not overflow the frame-end arithmetic; the last, valid
/// length governs and the frame is repaired normally.
#[tokio::test]
async fn reader_treats_last_content_length_as_governing() -> Result<(), String> {
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":"file:///tmp/café-repo","capabilities":{}}}"#;
    let framed = format!(
        "Content-Length: {}\r\nContent-Length: {}\r\n\r\n{}",
        usize::MAX,
        init.len(),
        init
    );
    let mut stream = framed.clone().into_bytes();
    stream.extend_from_slice(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
    let mut reader = InitializeRepairReader::new(stream.as_slice());
    let mut out = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_to_end(&mut out),
    )
    .await
    .map_err(|err| format!("read_to_end must terminate with a duplicate-length header: {err}"))?
    .map_err(|err| format!("read failed: {err}"))?;
    let text = String::from_utf8(out).map_err(|err| format!("output must be utf-8: {err}"))?;
    assert!(
        text.contains("caf%C3%A9-repo"),
        "the governed frame is repaired: {text}"
    );
    assert!(
        text.contains("exit"),
        "trailing frame passes through: {text}"
    );
    Ok(())
}

/// #10034 review P1: when the LAST (governing) length is the anomalous
/// one, checked frame-end arithmetic fails closed — the reader flushes the
/// buffered bytes unchanged at EOF instead of overflowing or looping.
#[tokio::test]
async fn reader_fails_closed_when_governing_length_overflows() -> Result<(), String> {
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":"file:///tmp/plain","capabilities":{}}}"#;
    let framed = format!(
        "Content-Length: {}\r\nContent-Length: {}\r\n\r\n{}",
        init.len(),
        usize::MAX,
        init
    );
    let mut reader = InitializeRepairReader::new(framed.as_bytes());
    let mut out = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        reader.read_to_end(&mut out),
    )
    .await
    .map_err(|err| format!("read_to_end must terminate with an overflowing length: {err}"))?
    .map_err(|err| format!("read failed: {err}"))?;
    assert_eq!(
        out,
        framed.as_bytes(),
        "an anomalous governing length must pass through byte-identical"
    );
    Ok(())
}

/// #10034 review P1: a duplicate JSON-RPC envelope field makes the whole
/// request invalid; the codec's Request deserializer rejects it. The
/// repair reader must NOT collapse the duplicate through a lossy Value
/// round trip and reserialize an acceptable request — the frame passes
/// through unchanged.
#[tokio::test]
async fn duplicate_envelope_fields_pass_through_unrepaired() -> Result<(), String> {
    let params =
        r#""params":{"processId":null,"rootUri":"file:///tmp/café-repo","capabilities":{}}"#;
    for (name, body) in [
        (
            "id",
            format!(r#"{{"jsonrpc":"2.0","id":0,"id":1,"method":"initialize",{params}}}"#),
        ),
        (
            "method",
            format!(r#"{{"jsonrpc":"2.0","method":"other","method":"initialize",{params}}}"#),
        ),
    ] {
        let input = frame(&body);
        let out = settle_frame(input.clone());
        assert_eq!(
            out, input,
            "duplicate {name} must survive unrepaired so the codec rejects it"
        );
    }
    Ok(())
}
