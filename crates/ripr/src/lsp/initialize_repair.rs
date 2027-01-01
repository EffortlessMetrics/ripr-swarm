//! Repair of raw (non-percent-encoded) non-ASCII characters in the
//! `initialize` request's URIs before tower-lsp-server deserializes them
//! (#10016).
//!
//! `ls_types::Uri` is a strict RFC 3986 parser: a `rootUri` of
//! `file:///tmp/café-repo` (raw UTF-8, no percent-encoding) fails the WHOLE
//! `initialize` params deserialization with an untyped
//! "unexpected character at index N" JSON-RPC error, so the session cannot
//! start even though the LSP spec only says clients SHOULD percent-encode and
//! real editors on non-English directory names send raw UTF-8.
//!
//! This adapter sits on the ingress byte stream (after the transport bounds,
//! so header/message caps still apply) and rewrites exactly one frame: the
//! first message whose `method` is `initialize`. Raw non-ASCII bytes in
//! `params.rootUri` and `params.workspaceFolders[].uri` are UTF-8
//! percent-encoded; ASCII — including an existing `%XX` escape — passes
//! untouched, so already-conformant clients are byte-identical. The repair is
//! a spelling repair only: `lsp/uri.rs` remains the single admission
//! authority for what the decoded path means. Every failure mode
//! (non-UTF-8 body, non-JSON body, missing Content-Length, oversized header)
//! falls through with the original bytes, preserving the pre-existing error
//! behavior exactly.
//!
//! Framing interpretation is pinned to the transport: the governing
//! `Content-Length` is the LAST header occurrence, exactly as
//! `transport_bounds::declared_content_length` and the tower-lsp codec read
//! it, so the inspected frame always ends where the codec will slice it
//! (#10034 review). Frame-end arithmetic is checked; an anomalous length
//! fails closed into pass-through instead of overflowing.
//!
//! Envelope admission is pinned to the codec too: the body must deserialize
//! as `tower_lsp_server::jsonrpc::Request` BEFORE any repair, so duplicate
//! JSON-RPC fields keep the rejection the original bytes would receive. A
//! lossy `serde_json::Value` round trip would collapse duplicate keys and
//! reserialize an invalid envelope into an acceptable one.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};

/// Header scan cap. The bounded reader upstream enforces the real
/// `max_header_bytes`; this only bounds our accumulator so a hostile header
/// cannot grow memory before that trip fires.
const HEADER_SCAN_CAP: usize = 64 * 1024;

/// Framing terminator between LSP headers and body.
const HEADER_TERMINATOR: &[u8] = b"\r\n\r\n";

/// Incremental scan state for the one frame inspected before pass-through.
#[derive(Default)]
struct FrameScan {
    /// Everything read so far: header bytes, then body bytes once
    /// `content_length` is known.
    buf: Vec<u8>,
    /// Parsed Content-Length, set once the header terminator is seen. Always
    /// the transport's governing (last) occurrence.
    content_length: Option<usize>,
    /// How far `buf` has already been searched for the header terminator, so
    /// the per-chunk search only inspects the new tail.
    header_scanned: usize,
}

impl FrameScan {
    /// End offset of the header block (just past the terminator) in the
    /// current buffer, if the terminator has arrived.
    fn header_len(&self) -> Option<usize> {
        self.buf
            .windows(HEADER_TERMINATOR.len())
            .position(|window| window == HEADER_TERMINATOR)
            .map(|at| at + HEADER_TERMINATOR.len())
    }

    /// Checked end offset of the framed message per the governing
    /// `Content-Length`. `None` when the header is incomplete or the
    /// frame-end arithmetic would overflow (an anomalous admitted length):
    /// both fail closed into pass-through.
    fn frame_end(&self) -> Option<usize> {
        self.header_len()?.checked_add(self.content_length?)
    }

    /// Whether the buffer already holds the complete framed message.
    fn frame_complete(&self) -> bool {
        self.frame_end().is_some_and(|end| end <= self.buf.len())
    }
}

/// Wraps the ingress reader: repairs the first `initialize` frame, then
/// passes every later byte through unmodified.
pub(crate) struct InitializeRepairReader<R> {
    inner: R,
    scan: FrameScan,
    /// Bytes of the (repaired or original) inspected frame not yet consumed.
    pending: Vec<u8>,
    pending_pos: usize,
    /// Set once the first `initialize` frame has been inspected (or the scan
    /// gave up): afterwards `poll_read` delegates to `inner` directly.
    initialize_settled: bool,
}

impl<R: AsyncRead + Unpin> InitializeRepairReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            scan: FrameScan::default(),
            pending: Vec::new(),
            pending_pos: 0,
            initialize_settled: false,
        }
    }

    /// True when the accumulated buffer ends with the header terminator not
    /// yet consumed into `content_length`. Searches only the unscanned tail.
    fn header_terminator_at(&mut self) -> Option<usize> {
        if self.scan.content_length.is_some() {
            return None;
        }
        let start = self
            .scan
            .header_scanned
            .saturating_sub(HEADER_TERMINATOR.len() - 1);
        let at = self.scan.buf[start..]
            .windows(HEADER_TERMINATOR.len())
            .position(|window| window == HEADER_TERMINATOR)
            .map(|pos| start + pos);
        self.scan.header_scanned = self.scan.buf.len();
        at
    }

    /// Reads the next chunk into the scan buffer. `Ok(false)` means the
    /// stream ended or the header cap tripped — the caller flushes what it
    /// has. A chunk read (not byte-by-byte) keeps a multi-KB `initialize`
    /// payload at a handful of polls instead of thousands.
    fn poll_scan_chunk(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<bool>> {
        if self.scan.content_length.is_none() && self.scan.buf.len() >= HEADER_SCAN_CAP {
            return Poll::Ready(Ok(false));
        }
        let mut chunk = [0u8; 512];
        let mut read_buf = ReadBuf::new(&mut chunk);
        match Pin::new(&mut self.inner).poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                if read_buf.filled().is_empty() {
                    return Poll::Ready(Ok(false));
                }
                self.scan.buf.extend_from_slice(read_buf.filled());
                Poll::Ready(Ok(true))
            }
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for InitializeRepairReader<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // Inspect one frame. Loop while the scan makes progress; yield on
        // Pending so the waker is registered by the inner read. The pending
        // drain and the pass-through delegation run at the TOP of every
        // iteration: settling a frame or hitting EOF `continue`s here rather
        // than scanning further.
        loop {
            if this.pending_pos < this.pending.len() {
                let available = this.pending.len() - this.pending_pos;
                let n = available.min(buf.remaining());
                buf.put_slice(&this.pending[this.pending_pos..this.pending_pos + n]);
                this.pending_pos += n;
                if this.pending_pos == this.pending.len() {
                    this.pending.clear();
                    this.pending_pos = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if this.initialize_settled {
                return Pin::new(&mut this.inner).poll_read(cx, buf);
            }
            if this.scan.content_length.is_some() {
                if let Some(frame_end) = this
                    .scan
                    .frame_end()
                    .filter(|end| *end <= this.scan.buf.len())
                {
                    // Settle exactly one frame: a single chunk read can carry
                    // the following frames too, and those must pass through
                    // untouched behind the inspected one.
                    let mut frame: Vec<u8> = this.scan.buf.drain(..frame_end).collect();
                    let settled = settle_frame(std::mem::take(&mut frame));
                    this.pending = settled;
                    this.pending.extend_from_slice(&this.scan.buf);
                    this.scan.buf.clear();
                    this.pending_pos = 0;
                    this.initialize_settled = true;
                    continue;
                }
            } else if let Some(at) = this.header_terminator_at() {
                match super::transport_bounds::declared_content_length(&this.scan.buf[..at]) {
                    Some(content_length) => {
                        this.scan.content_length = Some(content_length);
                        // Re-loop: the frame may already be complete in the
                        // buffer (a chunk read carries header and body).
                        continue;
                    }
                    // Unparseable or ambiguous header: forward what we have
                    // unchanged; the codec rejects the frame deterministically
                    // downstream either way.
                    None => {
                        this.pending = std::mem::take(&mut this.scan.buf);
                        this.pending_pos = 0;
                        this.initialize_settled = true;
                        continue;
                    }
                }
            }
            match this.poll_scan_chunk(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Ready(Ok(true)) => continue,
                Poll::Ready(Ok(false)) => {
                    // EOF or header cap mid-frame. A complete frame still
                    // settles (an EOF exactly at the frame boundary reaches
                    // here when the terminator arrived with the last chunk).
                    // A truncated frame must not loop: it falls through and
                    // is flushed unchanged in pass-through mode.
                    if this.scan.frame_complete() {
                        continue;
                    }
                    // Forward the partial bytes unchanged and switch to
                    // pass-through.
                    this.pending = std::mem::take(&mut this.scan.buf);
                    this.pending_pos = 0;
                    this.initialize_settled = true;
                    continue;
                }
            }
        }
    }
}

/// Processes one complete (or EOF-truncated) frame: repairs it when it is an
/// `initialize` request with raw non-ASCII URIs; otherwise returns the
/// original bytes.
fn settle_frame(frame: Vec<u8>) -> Vec<u8> {
    let Some(header_end) = frame
        .windows(HEADER_TERMINATOR.len())
        .position(|window| window == HEADER_TERMINATOR)
    else {
        return frame;
    };
    let body = &frame[header_end + HEADER_TERMINATOR.len()..];
    let Ok(text) = std::str::from_utf8(body) else {
        return frame;
    };
    // Envelope admission BEFORE the lossy Value round trip: the codec's
    // Request deserializer rejects duplicate JSON-RPC fields, and a
    // serde_json::Value parse would collapse those duplicates and reserialize
    // an envelope the original bytes would have rejected (#10034 review).
    if serde_json::from_str::<tower_lsp_server::jsonrpc::Request>(text).is_err() {
        return frame;
    }
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(text) else {
        return frame;
    };
    if value.get("method").and_then(serde_json::Value::as_str) != Some("initialize") {
        return frame;
    }
    if !repair_initialize_params(&mut value) {
        return frame;
    }
    let Ok(new_body) = serde_json::to_vec(&value) else {
        return frame;
    };
    build_frame(&frame[..header_end], &new_body)
}

/// Rebuilds a framed message, rewriting or appending Content-Length and
/// keeping every other header line as received.
fn build_frame(original_header: &[u8], body: &[u8]) -> Vec<u8> {
    let header_text = String::from_utf8_lossy(original_header);
    let mut out = String::with_capacity(header_text.len() + 32);
    let mut found = false;
    for line in header_text.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        match line.split_once(':') {
            Some((name, _)) if name.trim().eq_ignore_ascii_case("content-length") => {
                found = true;
                out.push_str("Content-Length: ");
                out.push_str(body.len().to_string().as_str());
                out.push_str("\r\n");
            }
            _ => {
                out.push_str(line);
                out.push_str("\r\n");
            }
        }
    }
    if !found {
        out.push_str("Content-Length: ");
        out.push_str(body.len().to_string().as_str());
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    let mut frame = out.into_bytes();
    frame.extend_from_slice(body);
    frame
}

/// Percent-encodes raw non-ASCII bytes, leaving every ASCII byte — including
/// an existing `%` of a valid escape — untouched.
fn percent_encode_non_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii() {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0F));
        }
    }
    out
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => char::from(b'0' + nibble),
        10..=15 => char::from(b'A' + (nibble - 10)),
        _ => '0',
    }
}

/// Repairs `params.rootUri` and `params.workspaceFolders[].uri` in place.
/// Returns true when any value changed.
fn repair_initialize_params(value: &mut serde_json::Value) -> bool {
    let mut changed = false;
    let Some(params) = value.get_mut("params") else {
        return false;
    };
    if let Some(root_uri) = params.get_mut("rootUri") {
        changed |= repair_uri_value(root_uri);
    }
    if let Some(folders) = params
        .get_mut("workspaceFolders")
        .and_then(serde_json::Value::as_array_mut)
    {
        for folder in folders {
            if let Some(uri) = folder.get_mut("uri") {
                changed |= repair_uri_value(uri);
            }
        }
    }
    changed
}

/// Replaces a raw non-ASCII URI string with its percent-encoded spelling.
fn repair_uri_value(value: &mut serde_json::Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    if text.is_ascii() {
        return false;
    }
    *value = serde_json::Value::String(percent_encode_non_ascii(text));
    true
}

#[cfg(test)]
mod tests;
