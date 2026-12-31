use crate::domain::{ProbeFamily, ProbeId, SymbolId};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Historical cross-language whitespace normalization. Foreign producers and
/// 0.10 ID reconstruction retain this boundary until their native literal
/// semantics are handled by their language owner.
pub(crate) fn normalize_expression(expr: &str) -> String {
    normalize_outside_literals(expr.trim(), &[], &[])
}

/// Collapse formatting whitespace without collapsing Rust literal values or
/// the lexical boundary that ends a line comment.
/// Keep the shared lexical scanner's raw-string, escape and lifetime rules.
/// Consume original source once: flattening a line comment's newline changes
/// how a second lexical scan would interpret the following literal.
pub(crate) fn normalize_rust_expression(expr: &str) -> String {
    let trimmed = expr.trim();
    let spans = crate::analysis::extract::rust_identity_spans(trimmed);
    normalize_outside_literals(trimmed, &spans.literal_ranges, &spans.line_comment_ends)
}

fn normalize_outside_literals(
    trimmed: &str,
    ranges: &[(usize, usize)],
    line_comment_ends: &[usize],
) -> String {
    let mut ranges = ranges.iter().peekable();
    let mut line_comment_ends = line_comment_ends.iter().peekable();
    let mut result = String::with_capacity(trimmed.len());
    let mut last_was_space = false;
    for (offset, ch) in trimmed.char_indices() {
        if line_comment_ends.peek().is_some_and(|end| **end == offset) {
            // A line comment's terminator separates comment text from active
            // tokens. Canonicalize CRLF, trailing comment whitespace and the
            // following indentation to one LF, retaining that distinction.
            if result.ends_with(' ') {
                result.pop();
            }
            result.push('\n');
            last_was_space = true;
            line_comment_ends.next();
            continue;
        }
        while ranges.peek().is_some_and(|(_, close)| offset > *close) {
            ranges.next();
        }
        let literal = ranges
            .peek()
            .is_some_and(|(open, close)| *open <= offset && offset <= *close);
        if ch.is_whitespace() && !literal {
            if !last_was_space {
                result.push(' ');
            }
            last_was_space = true;
        } else {
            result.push(ch);
            last_was_space = false;
        }
    }
    result
}

/// SHA-256 over the identity payload
/// `<sanitized_path>\0<family_str>\0<owner_str>\0<normalized_expression>\0`.
fn payload_digest(
    sanitized_path: &str,
    family_str: &str,
    owner_str: &str,
    normalized_expression: &str,
) -> [u8; 32] {
    // Normalize path separators in the owner symbol so the fingerprint is
    // platform-independent. The owner `SymbolId` embeds a file path walked
    // from the filesystem, which uses `\` on Windows and `/` elsewhere;
    // without this, the same code hashes to different ids per OS and goldens
    // blessed on one platform fail CI on another (#1053).
    let owner_normalized = owner_str.replace('\\', "/");
    let mut hasher = Sha256::new();
    hasher.update(sanitized_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(family_str.as_bytes());
    hasher.update(b"\0");
    hasher.update(owner_normalized.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalized_expression.as_bytes());
    hasher.update(b"\0");
    hasher.finalize().into()
}

/// Compute the 8-char hex fingerprint for a content-addressed probe id.
fn compute_fp8(
    sanitized_path: &str,
    family_str: &str,
    owner_str: &str,
    normalized_expression: &str,
) -> String {
    let hash = payload_digest(sanitized_path, family_str, owner_str, normalized_expression);
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        hash[0], hash[1], hash[2], hash[3]
    )
}

/// Full-width digest of the payload a probe id fingerprints, for ranking
/// probes that share one eight-hex id but carry different payloads (#8838).
/// It is the digest `fp8` is a prefix of, so ranking by it does not depend on
/// the order the diff presents the probes in. The sanitized path and family
/// are read back from `base_id` (`<prefix>:<path>:<family>:<fp8>`),
/// preserving colons in Python paths, and keeping the payload identical to the one
/// `fingerprint_probe_id` hashed; the caller passes the owner and the
/// expression normalized the way its producer normalized it. A malformed id
/// falls back to ranking by the whole id, which still ties by encounter order.
pub(crate) fn collision_rank_key(
    base_id: &str,
    owner_str: &str,
    normalized_expression: &str,
) -> [u8; 32] {
    let parsed = base_id.split_once(':').and_then(|(_, rest)| {
        let (path_and_family, _) = rest.rsplit_once(':')?;
        path_and_family.rsplit_once(':')
    });
    match parsed {
        Some((path, family)) => payload_digest(path, family, owner_str, normalized_expression),
        None => payload_digest(base_id, "", owner_str, normalized_expression),
    }
}

/// The collision ordinal (1-based) of each probe, given its base id and rank
/// key. Probes sharing a base id are ranked by key, then by encounter index,
/// so distinct payloads get the same ordinals whichever order they arrive in
/// and exact duplicates keep encounter order (#8838).
pub(crate) fn collision_ordinals(entries: &[(&str, [u8; 32])]) -> Vec<u32> {
    use std::collections::HashMap;
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, (base, _)) in entries.iter().enumerate() {
        groups.entry(base).or_default().push(index);
    }
    let mut ordinals = vec![1; entries.len()];
    for indices in groups.into_values().filter(|indices| indices.len() > 1) {
        let mut ranked = indices
            .into_iter()
            .map(|index| (entries[index].1, index))
            .collect::<Vec<_>>();
        ranked.sort();
        for (rank, (_, index)) in ranked.into_iter().enumerate() {
            ordinals[index] = rank as u32 + 1;
        }
    }
    ordinals
}

/// Build a content-addressed probe id.
/// Format: `<prefix>:<sanitized_path>:<family_str>:<fp8>[.<ordinal>]`
/// The ordinal suffix (`.2`, `.3`, …) is OMITTED when ordinal == 1.
pub(crate) fn fingerprint_probe_id(
    prefix: &str,
    sanitized_path: &str,
    family_str: &str,
    owner_str: &str,
    normalized_expression: &str,
    ordinal: u32,
) -> ProbeId {
    // Every producer passes through here, including the preview languages that
    // build their own path segment.
    // The fingerprint reads the segment as given: a name that spells the
    // escape literally (`a%0Ab`) then keeps an id of its own.
    let fp8 = compute_fp8(sanitized_path, family_str, owner_str, normalized_expression);
    let sanitized_path = &escape_id_controls(sanitized_path);
    if ordinal <= 1 {
        ProbeId(format!("{prefix}:{sanitized_path}:{family_str}:{fp8}"))
    } else {
        ProbeId(format!(
            "{prefix}:{sanitized_path}:{family_str}:{fp8}.{ordinal}"
        ))
    }
}

pub(crate) fn diff_probe_id(
    path: &Path,
    family: &ProbeFamily,
    owner: Option<&SymbolId>,
    expression: &str,
    ordinal: u32,
) -> ProbeId {
    let sp = sanitize_path(path);
    let family_str = family.as_str();
    let owner_str = owner.map(|o| o.0.as_str()).unwrap_or("");
    let norm = normalize_rust_expression(expression);
    fingerprint_probe_id("probe", &sp, family_str, owner_str, &norm, ordinal)
}

/// The id ripr 0.10 gave a Rust diff finding: the same fingerprint over the
/// whole trimmed changed line instead of the parser-canonical expression
/// (#4736). Used only to name the replacement for a stale suppression; it
/// never matches or suppresses anything by itself.
/// `source` is the current text of `probe.location.file`; the caller reads
/// it once per file.
pub(crate) fn legacy_whole_line_diff_probe_id(
    root: &Path,
    probe: &crate::domain::Probe,
    source: &str,
) -> Option<String> {
    let relative = probe.location.file.strip_prefix(root).ok()?;
    if relative.extension().and_then(|ext| ext.to_str()) != Some("rs") {
        return None;
    }
    let line = source.lines().nth(probe.location.line.checked_sub(1)?)?;
    // 0.10 suffixed repeated ids (`.2`, `.3`) in diff order. When the same
    // line text appears more than once in the file, which occurrence got the
    // bare id cannot be recovered from one finding, so name nothing rather
    // than risk naming the wrong replacement.
    let normalized = normalize_expression(line);
    if source
        .lines()
        .filter(|other| normalize_expression(other) == normalized)
        .nth(1)
        .is_some()
    {
        return None;
    }
    let id = fingerprint_probe_id(
        "probe",
        &sanitize_path(relative),
        probe.family.as_str(),
        probe.owner.as_ref().map_or("", |owner| owner.0.as_str()),
        &normalized,
        1,
    )
    .0;
    (id != probe.id.0).then_some(id)
}

pub(crate) fn repo_probe_id(
    path: &Path,
    family: &ProbeFamily,
    owner: Option<&SymbolId>,
    expression: &str,
    ordinal: u32,
) -> ProbeId {
    let sp = sanitize_path(path);
    let family_str = family.as_str();
    let owner_str = owner.map(|o| o.0.as_str()).unwrap_or("");
    let norm = normalize_rust_expression(expression);
    fingerprint_probe_id("repo-probe", &sp, family_str, owner_str, &norm, ordinal)
}

/// An id is one token of one output row, so a control character or line
/// separator taken from a file name is percent-encoded (a line feed becomes
/// `%0A`). Text without one is returned byte for byte.
pub(crate) fn escape_id_controls(text: &str) -> String {
    let breaks_a_row = |ch: char| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}');
    if !text.chars().any(breaks_a_row) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if breaks_a_row(ch) {
            let mut buf = [0u8; 4];
            for byte in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// A path that an id prints as it is: [`escape_id_controls`], where a name
/// that already spells such an escape (`a%0Ab`) has its `%` escaped too, so no
/// two paths share the text. Any other `%` stays, also in `a%20b`, which no
/// escape here writes: its id is the one saved reports and clients hold.
#[cfg(any(feature = "lang-python", feature = "lang-perl"))]
pub(crate) fn escape_id_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (at, ch) in path.char_indices() {
        out.push(ch);
        let spells_an_escape = ch == '%'
            && path
                .get(at + 1..at + 3)
                .filter(|pair| pair.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                // The first byte of a control character (C0, DEL, C1), of
                // U+2028 or U+2029, or the `%` this function escapes.
                .is_some_and(|byte| byte.is_ascii_control() || matches!(byte, 0xC2 | 0xE2 | b'%'));
        if spells_an_escape {
            out.push_str("25");
        }
    }
    escape_id_controls(&out)
}

pub(crate) fn sanitize_path(path: &Path) -> String {
    // `stable_path_text` has escaped every `%` of the name already.
    escape_id_controls(&crate::analysis::stable_path_text(path))
        .replace(['/', '\\', ':'], "_")
        .trim_matches('_')
        .to_string()
}

#[cfg(test)]
mod tests;
