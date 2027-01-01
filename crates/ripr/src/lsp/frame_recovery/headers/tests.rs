use super::normalized_header;

const CANONICAL: &[u8] = b"Content-Length: 12\r\n\r\n";

#[test]
fn a_conformant_header_is_left_as_sent() {
    assert_eq!(normalized_header(b"Content-Length: 12", 12), None);
}

#[test]
fn headers_the_protocol_allows_are_reduced_to_content_length() {
    for block in [
        &b"Content-Length: 12\r\nContent-Type: application/vscode-jsonrpc; charset=UTF-8"[..],
        b"Content-Length: 12\r\nContent-Type: application/vscode-jsonrpc",
        b"Content-Length: 12\r\nContent-Type: application/vscode-jsonrpc; charset=\"Utf8\"",
        b"content-length: 12",
        b"CONTENT-LENGTH:12",
        b"Content-Length: 12\r\nX-A: 1\r\nX-B: 2",
        b"X-A: 1\r\ncontent-type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: 12",
    ] {
        assert_eq!(
            normalized_header(block, 12).as_deref(),
            Some(CANONICAL),
            "{}",
            String::from_utf8_lossy(block)
        );
    }
}

#[test]
fn headers_the_codec_must_still_refuse_keep_their_bytes() {
    for block in [
        &b"Content-Length: 12\r\nContent-Type: application/vscode-jsonrpc; charset=latin1"[..],
        b"Content-Length: 12\r\nContent-Type: text/plain; charset=utf-16",
        b"Content-Length: 12\r\nnot a header line",
        b"Content-Length: 12\r\nBad Name: 1",
        b"Content-Length: 12\r\n: empty name",
        b"Content-Length: 12\r\nX-A: \xff",
    ] {
        assert_eq!(
            normalized_header(block, 12),
            None,
            "{}",
            String::from_utf8_lossy(block)
        );
    }
}
