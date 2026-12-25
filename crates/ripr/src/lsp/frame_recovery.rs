//! Recovery from one well-framed message whose body the codec refuses
//! (#14219).
//!
//! tower-lsp-server answers a body it cannot decode with one null-id
//! JSON-RPC error and means to keep reading, but tokio-util's `FramedRead`
//! fuses after the first decoder error, so the whole session ends. A body
//! that is not JSON, is JSON but not a JSON-RPC message, or holds a lone
//! surrogate escape (`"\ud800"`, which `JSON.stringify` writes for a
//! JavaScript string with an unpaired surrogate) therefore stopped the
//! server, and an editor that restarts it and reopens the same buffer hit
//! the same stop again.
//!
//! When the frame boundary is intact the next frame is recoverable, so this
//! adapter holds one complete frame at a time and checks its body with the
//! same untagged `Response | Request` deserialization the codec runs. A body
//! the codec would accept passes through byte for byte. A refused body is
//! replaced by a private [`UNDECODABLE_MESSAGE_METHOD`] request with a null
//! id that carries the codec's own error class; [`AnswerUndecodableMessages`]
//! answers it before the language server sees it, so the client receives the
//! same null-id `-32700`/`-32600` reply as before and the session keeps
//! serving.
//!
//! A delimited frame whose headers the codec would refuse although the
//! protocol allows them (a lowercase `content-length`, `charset=UTF-8`, a
//! `Content-Type` without a charset, extra headers) reaches the codec with
//! its `Content-Length` header only (#20778, `headers.rs`).
//!
//! Header-level violations keep the transport contract in
//! `transport_bounds.rs`: a header block without a parseable
//! `Content-Length` has no frame boundary to recover at, so from that point
//! every byte passes through unchanged and the codec gives its one reply and
//! stops, exactly as before. The size caps are enforced upstream by
//! `BoundedStdinReader`, which this adapter reads from, so a held frame is
//! never larger than the transport's message cap.

mod headers;

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};
use tower::Service;
use tower_lsp_server::jsonrpc::{Error, Request, Response};

/// Private method of the replacement frame. A client that sends it itself
/// only gets the same error reply, so the name needs no secrecy.
pub(super) const UNDECODABLE_MESSAGE_METHOD: &str = "ripr/undecodableMessage";

/// Framing terminator between LSP headers and body.
const HEADER_TERMINATOR: &[u8] = b"\r\n\r\n";

/// Bounds the header accumulator. `BoundedStdinReader` upstream trips at its
/// own smaller header cap first; this only keeps a hostile header from
/// growing memory if that cap is ever raised past it.
const HEADER_SCAN_CAP: usize = 64 * 1024;

/// Bytes requested from the inner reader per poll, so a multi-MiB
/// `didOpen` is read in a few hundred polls rather than tens of thousands.
const READ_CHUNK: usize = 64 * 1024;

/// The codec's error class for a refused body, mirrored from
/// tower-lsp-server's `to_jsonrpc_error`: a body that is JSON but not a
/// JSON-RPC message is an invalid request; anything else is a parse error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    ParseError,
    InvalidRequest,
}

impl Refusal {
    const fn code(self) -> i64 {
        match self {
            Self::ParseError => -32700,
            Self::InvalidRequest => -32600,
        }
    }
}

/// The codec's message shape: tower-lsp-server decodes every body as this
/// untagged enum (its own `Message` is crate-private), with these public
/// variant types in this order.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Envelope {
    Response(Response),
    Request(Request),
}

/// Whether the codec would refuse `body`, and with which error class. An
/// empty body is not refused: the codec skips it as "no message".
fn refusal(body: &[u8]) -> Option<Refusal> {
    if body.is_empty() {
        return None;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return Some(Refusal::ParseError);
    };
    match serde_json::from_str::<Envelope>(text) {
        Ok(Envelope::Response(response)) => {
            drop(response);
            None
        }
        Ok(Envelope::Request(request)) => {
            drop(request);
            None
        }
        Err(err) if err.is_data() => Some(Refusal::InvalidRequest),
        Err(_) => Some(Refusal::ParseError),
    }
}

/// The frame that stands in for a refused one.
fn replacement_frame(refusal: Refusal) -> Vec<u8> {
    let body = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"{UNDECODABLE_MESSAGE_METHOD}\",\"params\":{{\"code\":{}}}}}",
        refusal.code()
    );
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body.as_bytes());
    frame
}

/// `frame` with its header block reduced to `Content-Length` when the
/// codec would refuse a header the protocol allows (#20778); otherwise
/// `frame` unchanged.
fn with_normalized_header(frame: Vec<u8>, body_start: usize, length: usize) -> Vec<u8> {
    let block_end = body_start.saturating_sub(HEADER_TERMINATOR.len());
    let Some(mut normalized) = frame
        .get(..block_end)
        .and_then(|block| headers::normalized_header(block, length))
    else {
        return frame;
    };
    match frame.get(body_start..) {
        Some(body) => {
            normalized.extend_from_slice(body);
            normalized
        }
        None => frame,
    }
}

/// Ingress adapter; see the module docs.
pub(crate) struct FrameRecoveryReader<R> {
    inner: R,
    /// Bytes read from `inner` and not yet settled into `out`.
    buf: Vec<u8>,
    /// How far `buf` has been searched for the header terminator.
    scanned: usize,
    /// Body start offset and governing `Content-Length` of the frame in
    /// `buf`, once its header block is complete.
    frame: Option<(usize, usize)>,
    /// One settled frame (or pass-through bytes) being served.
    out: Vec<u8>,
    out_pos: usize,
    /// Set after a header with no frame boundary: every later byte passes
    /// through unchanged so the codec refuses it exactly as before.
    passthrough: bool,
    eof: bool,
    scratch: Box<[u8]>,
}

impl<R> FrameRecoveryReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Vec::new(),
            scanned: 0,
            frame: None,
            out: Vec::new(),
            out_pos: 0,
            passthrough: false,
            eof: false,
            scratch: vec![0; READ_CHUNK].into_boxed_slice(),
        }
    }

    /// Moves everything still buffered to `out` unchanged.
    fn flush_buffered(&mut self) {
        self.out = std::mem::take(&mut self.buf);
        self.out_pos = 0;
        self.frame = None;
        self.scanned = 0;
    }

    /// Settles the next complete frame in `buf` into `out`. Returns false
    /// when more input is needed.
    fn settle(&mut self) -> bool {
        let (body_start, length) = match self.frame {
            Some(frame) => frame,
            None => {
                let from = self.scanned.saturating_sub(HEADER_TERMINATOR.len() - 1);
                let found = self.buf[from..]
                    .windows(HEADER_TERMINATOR.len())
                    .position(|window| window == HEADER_TERMINATOR)
                    .map(|at| from + at);
                let Some(at) = found else {
                    self.scanned = self.buf.len();
                    if self.buf.len() > HEADER_SCAN_CAP {
                        self.passthrough = true;
                        self.flush_buffered();
                        return true;
                    }
                    return false;
                };
                match super::transport_bounds::declared_content_length(&self.buf[..at]) {
                    Some(length) => {
                        let frame = (at + HEADER_TERMINATOR.len(), length);
                        self.frame = Some(frame);
                        frame
                    }
                    None => {
                        self.passthrough = true;
                        self.flush_buffered();
                        return true;
                    }
                }
            }
        };
        let Some(end) = body_start.checked_add(length) else {
            self.passthrough = true;
            self.flush_buffered();
            return true;
        };
        if self.buf.len() < end {
            return false;
        }
        let rest = self.buf.split_off(end);
        let frame = std::mem::replace(&mut self.buf, rest);
        self.out = match frame.get(body_start..).and_then(refusal) {
            Some(refused) => replacement_frame(refused),
            None => with_normalized_header(frame, body_start, length),
        };
        self.out_pos = 0;
        self.frame = None;
        self.scanned = 0;
        true
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for FrameRecoveryReader<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            // Serve at most one settled frame per read: the codec skips an
            // empty body without re-running on bytes behind it in the same
            // read (see `BoundedStdinReader::observe`).
            if this.out_pos < this.out.len() {
                let n = (this.out.len() - this.out_pos).min(buf.remaining());
                buf.put_slice(&this.out[this.out_pos..this.out_pos + n]);
                this.out_pos += n;
                if this.out_pos == this.out.len() {
                    this.out.clear();
                    this.out_pos = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if this.passthrough {
                if !this.buf.is_empty() {
                    this.flush_buffered();
                    continue;
                }
                return Pin::new(&mut this.inner).poll_read(cx, buf);
            }
            if this.eof {
                if this.buf.is_empty() {
                    return Poll::Ready(Ok(()));
                }
                // A frame cut off by end of input reaches the codec as it
                // was sent, so its refusal is unchanged.
                this.passthrough = true;
                continue;
            }
            if this.settle() {
                continue;
            }
            let mut read = ReadBuf::new(&mut this.scratch);
            match Pin::new(&mut this.inner).poll_read(cx, &mut read) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Ready(Ok(())) => {
                    if read.filled().is_empty() {
                        this.eof = true;
                    } else {
                        this.buf.extend_from_slice(read.filled());
                    }
                }
            }
        }
    }
}

/// Answers [`UNDECODABLE_MESSAGE_METHOD`] with the refused body's error and
/// the request's own id (null for every replacement frame), before the
/// language server's lifecycle state can turn it into another error. Every
/// other request passes through untouched.
pub(super) struct AnswerUndecodableMessages<S>(pub(super) S);

impl<S> Service<Request> for AnswerUndecodableMessages<S>
where
    S: Service<Request, Response = Option<Response>>,
    S::Future: Send + 'static,
{
    type Response = Option<Response>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Option<Response>, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        if request.method() != UNDECODABLE_MESSAGE_METHOD {
            return Box::pin(self.0.call(request));
        }
        let (_, id, params) = request.into_parts();
        let error = match params
            .as_ref()
            .and_then(|params| params.get("code"))
            .and_then(serde_json::Value::as_i64)
        {
            Some(code) if code == Refusal::InvalidRequest.code() => Error::invalid_request(),
            _ => Error::parse_error(),
        };
        let response = id.map(|id| Response::from_error(id, error));
        Box::pin(async move { Ok(response) })
    }
}

#[cfg(test)]
mod tests;
