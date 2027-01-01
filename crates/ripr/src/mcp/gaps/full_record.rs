//! The fetch-by-digest route for a cut gap record (#1698, #1899).
//!
//! `ripr_get_gap` caps observed values, related-test rows and their evidence
//! lines. A cut item names its complete record in `item.full_record`: the
//! SHA-256 and byte length of the compact JSON of the same item with no caps,
//! and the `ripr_get_gap` arguments that read it. The record is then served in
//! fixed chunks of its text, so the chunks concatenate to exactly the named
//! bytes. A cursor names the snapshot, the record and the offset; the server
//! keeps no paging state.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Most record bytes one continuation call carries. A chunk is JSON-escaped
/// once in `structuredContent` and twice in the text copy, and compact JSON
/// escapes at most by doubling, so the envelope stays under the response
/// bound for every request id the transport accepts.
pub(crate) const RECORD_CHUNK_BYTES: usize = 16 * 1024;

const CURSOR_PREFIX: &str = "record:";
const SNAPSHOT_PREFIX: &str = "snapshot:sha256:";

/// One parsed continuation cursor.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct RecordCursor {
    pub(crate) snapshot_id: String,
    pub(crate) sha256: String,
    pub(crate) offset: usize,
}

fn is_hex_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl RecordCursor {
    /// `record:<snapshot hex>:<record hex>:<offset>`, only as issued.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix(CURSOR_PREFIX)?.split(':');
        let (snapshot, sha256, offset_text) = (parts.next()?, parts.next()?, parts.next()?);
        let offset = offset_text.parse::<usize>().ok()?;
        (parts.next().is_none()
            && is_hex_digest(snapshot)
            && is_hex_digest(sha256)
            && offset.to_string() == offset_text)
            .then(|| Self {
                snapshot_id: format!("{SNAPSHOT_PREFIX}{snapshot}"),
                sha256: sha256.to_string(),
                offset,
            })
    }
}

fn cursor_text(snapshot_id: &str, sha256: &str, offset: usize) -> String {
    let snapshot = snapshot_id
        .strip_prefix(SNAPSHOT_PREFIX)
        .unwrap_or(snapshot_id);
    format!("{CURSOR_PREFIX}{snapshot}:{sha256}:{offset}")
}

pub(crate) fn record_sha256(record: &str) -> String {
    format!("{:x}", Sha256::digest(record.as_bytes()))
}

/// The commit-time marker, before a snapshot identity exists. It is part of
/// the evidence digest, so omitted evidence is bound into the snapshot id.
pub(super) fn commit_marker(record: &str) -> Value {
    json!({ "sha256": record_sha256(record), "bytes": record.len() })
}

/// The served marker: the digest and size of the record this read would
/// continue, with the arguments that read its first chunk.
pub(crate) fn served_marker(record: &str, snapshot_id: &str, address: &str) -> Value {
    let sha256 = record_sha256(record);
    json!({
        "sha256": sha256,
        "bytes": record.len(),
        "next": {
            "tool": "ripr_get_gap",
            "arguments": {
                "canonical_id": address,
                "cursor": cursor_text(snapshot_id, &sha256, 0),
            },
        },
    })
}

/// The chunk starting at `offset`, or `None` when `offset` is not one this
/// record issues.
pub(crate) fn chunk_at(record: &str, snapshot_id: &str, offset: usize) -> Option<Value> {
    let mut start = 0;
    while start < record.len() {
        let end = record.floor_char_boundary(start.saturating_add(RECORD_CHUNK_BYTES));
        if start == offset {
            let sha256 = record_sha256(record);
            let next_cursor = (end < record.len()).then(|| cursor_text(snapshot_id, &sha256, end));
            return Some(json!({
                "sha256": sha256,
                "bytes": record.len(),
                "offset": start,
                "text": record.get(start..end)?,
                "next_cursor": next_cursor,
            }));
        }
        start = end;
    }
    None
}
