//! Rust canonical-gap identity shaping.
//!
//! Mirrors the Python producer's `probe_shape` module: the Rust diff and repo
//! production loops call [`canonical_rust_gap_for`] after the finding's typed
//! static limitation is settled, so a finding that names no producer-named
//! missing discriminator still carries the canonical gap identity the MCP
//! discriminator gate reads (`#5268`).
//!
//! Honesty boundaries, shared with the Python/Perl producers:
//!
//! - the gap is an identity, not an establishment claim. Its
//!   `normalized_discriminator` names the changed behavior a focused test
//!   would need to discriminate (the same boundary the classifier's
//!   missing-discriminator statement renders for a comparison seam); whether
//!   a test observes it stays a separate, downstream producer fact.
//! - a finding withheld behind its own typed static limitation keeps
//!   `canonical_gap: None` (the caller gates on `static_limit_kind`), exactly
//!   like the Python producer, so the MCP readiness refusal stays
//!   `static_limitation`.
//! - a probe with no owner identity anchors no canonical gap (`None`): an
//!   ownerless line names no canonical owner to burn down against.
//!
//! The key normalization mirrors the Python producer's conventions (word runs
//! joined with `_`, operator characters preserved, lowercase) so both
//! languages project the same compact identity shape from their own changed
//! line; each language keeps its own matcher by contract.

use crate::analysis::classify::{changed_comparison_conjunct, comparison_operands};
use crate::analysis::seams::SeamKind;
use crate::domain::{FindingCanonicalGap, ProbeFamily, SymbolId};
use ra_ap_syntax::ast;
use std::path::Path;

/// Build the canonical gap identity for one Rust finding's probe, or `None`
/// when the probe carries no owner to anchor it.
///
/// `file` is the producer's workspace-relative path (the same projection the
/// index builds [`crate::domain::SymbolId`]s from); `expression` is the
/// changed line text the probe carries (`Probe::expression`).
pub(crate) fn canonical_rust_gap_for(
    file: &Path,
    owner: Option<&SymbolId>,
    probe_family: &ProbeFamily,
    expression: &str,
) -> Option<FindingCanonicalGap> {
    let owner = qualified_owner(owner, file)?;
    let file = crate::analysis::stable_path_text(file);
    let behavior_kind = rust_behavior_kind(probe_family).to_string();
    let probe_kind = probe_family.as_str().to_string();
    let normalized_discriminator = normalize_rust_gap_discriminator(probe_family, expression);
    let id = mint_rust_gap_id(
        &file,
        &owner,
        &behavior_kind,
        &probe_kind,
        &normalized_discriminator,
    );
    Some(FindingCanonicalGap {
        id,
        language: "rust".to_string(),
        file,
        owner,
        behavior_kind,
        probe_kind,
        normalized_discriminator,
    })
}

/// The module-qualified owner path (`pricing::score`) a repo seam's owner
/// projection uses: the index builds symbol ids as
/// `{stable file text}::{module path}::{name}`, so the file prefix strips off.
/// The full symbol id survives when it does not carry the expected prefix.
fn qualified_owner(owner: Option<&SymbolId>, file: &Path) -> Option<String> {
    let id = owner.as_ref()?.0.as_str();
    let prefix = format!("{}::", crate::analysis::stable_path_text(file));
    Some(id.strip_prefix(&prefix).unwrap_or(id).to_string())
}

/// The one place the readable Rust gap id spelling
/// (`gap:rust:{file}:{owner}:{behavior_kind}:{probe_kind}:{discriminator}`) is
/// minted. The finding-side producer ([`canonical_rust_gap_for`]) and the
/// seam-side re-mint ([`rust_gap_id_for_seam_shape`]) both call it, so
/// `ripr check`, `ripr_list_gaps`/`ripr_get_gap` and the repair card cannot
/// drift onto different spellings (#8638).
fn mint_rust_gap_id(
    file: &str,
    owner: &str,
    behavior_kind: &str,
    probe_kind: &str,
    normalized_discriminator: &str,
) -> String {
    crate::analysis::escape_id_controls(&format!(
        "gap:rust:{file}:{owner}:{behavior_kind}:{probe_kind}:{normalized_discriminator}"
    ))
}

/// The probe family a seam kind is produced from, when it has one.
fn probe_family_for_seam_kind(seam_kind: SeamKind) -> Option<ProbeFamily> {
    const FAMILIES: [ProbeFamily; 7] = [
        ProbeFamily::Predicate,
        ProbeFamily::ReturnValue,
        ProbeFamily::ErrorPath,
        ProbeFamily::CallDeletion,
        ProbeFamily::FieldConstruction,
        ProbeFamily::SideEffect,
        ProbeFamily::MatchArm,
    ];
    FAMILIES.into_iter().find(|family| {
        crate::analysis::seam_kind_for_probe_family(family.as_str()) == Some(seam_kind)
    })
}

/// The `gap:rust:` identity with the workspace-relative file segment removed.
/// Two ids that differ only by file agree here; used when relocating a
/// baselined gap without changing `canonical_gap_id` hashing (#20369).
pub(crate) fn rust_check_gap_file_agnostic_key(gap_id: &str) -> Option<String> {
    let tail = gap_id.strip_prefix("gap:rust:")?;
    let (_, rest) = tail.split_once(':')?;
    Some(format!("gap:rust:{rest}"))
}

const RUST_CHECK_GAP_BEHAVIOR_KINDS: &[&str] = &[
    "predicate_boundary",
    "return_value",
    "error_variant",
    "field_construction",
    "side_effect",
    "match_arm",
    "call_deletion",
    "static_unknown",
];

/// Qualified owner segment minted into a `gap:rust:` id for `function`.
pub(crate) fn rust_gap_qualified_owner_for_function(
    file: &Path,
    function: &ast::Fn,
) -> Option<String> {
    let symbol = crate::analysis::syntax::ra::rust_symbol_id_for_function(file, function)?;
    let file_text = crate::analysis::stable_path_text(file);
    let prefix = format!("{file_text}::");
    Some(
        symbol
            .0
            .strip_prefix(&prefix)
            .unwrap_or(symbol.0.as_str())
            .to_string(),
    )
}

/// Workspace-relative file and qualified owner from a `gap:rust:` check id.
pub(crate) fn rust_check_gap_location(gap_id: &str) -> Option<(&str, &str)> {
    let tail = gap_id.strip_prefix("gap:rust:")?;
    let (file, after_file) = tail.split_once(':')?;
    for behavior in RUST_CHECK_GAP_BEHAVIOR_KINDS {
        let needle = format!(":{behavior}:");
        if let Some(pos) = after_file.find(needle.as_str()) {
            let owner = &after_file[..pos];
            return Some((file, owner));
        }
    }
    None
}

/// Re-mint the readable producer gap id (as `ripr check` prints it and
/// `ripr_list_gaps` lists it) from a seam's own file, owner, kind and source
/// expression, using the producer's minting and normalization. `None` when the
/// seam kind names no probe family. A seam and the finding that names it
/// therefore carry the same id (#8638).
pub(crate) fn rust_gap_id_for_seam_shape(
    seam_file: &str,
    seam_owner: &str,
    seam_kind: SeamKind,
    seam_expression: &str,
) -> Option<String> {
    let family = probe_family_for_seam_kind(seam_kind)?;
    let qualified = seam_owner
        .strip_prefix(seam_file)
        .and_then(|tail| tail.strip_prefix("::"))
        .unwrap_or(seam_owner);
    Some(mint_rust_gap_id(
        seam_file,
        qualified,
        rust_behavior_kind(&family),
        family.as_str(),
        &normalize_rust_gap_discriminator(&family, seam_expression),
    ))
}

/// Whether a Rust producer gap id (`gap:rust:{file}:{owner}:{behavior_kind}:
/// {probe_kind}:{discriminator}`, as `ripr check` prints it) names the seam
/// with this file, owner, kind and source expression.
///
/// The id is read from the seam side because owners carry `::` and
/// discriminators carry arbitrary operator text, so splitting the id alone is
/// ambiguous. The whole id is re-minted from the seam's own expression with
/// the producer's minting and normalization ([`rust_gap_id_for_seam_shape`]),
/// so a changed line the seam does not carry never matches. Several seams can
/// still share one id; the caller owns that uniqueness decision.
pub(crate) fn producer_gap_names_seam_shape(
    gap_id: &str,
    seam_file: &str,
    seam_owner: &str,
    seam_kind: SeamKind,
    seam_expression: &str,
) -> bool {
    rust_gap_id_for_seam_shape(seam_file, seam_owner, seam_kind, seam_expression).as_deref()
        == Some(gap_id)
}

fn rust_behavior_kind(probe_family: &ProbeFamily) -> &'static str {
    match probe_family {
        ProbeFamily::Predicate => "predicate_boundary",
        ProbeFamily::ReturnValue => "return_value",
        ProbeFamily::ErrorPath => "error_variant",
        ProbeFamily::FieldConstruction => "field_construction",
        ProbeFamily::SideEffect => "side_effect",
        ProbeFamily::MatchArm => "match_arm",
        ProbeFamily::CallDeletion => "call_deletion",
        ProbeFamily::StaticUnknown => "static_unknown",
    }
}

/// Derive the normalized discriminator from the changed line text.
///
/// For a comparison predicate this is the equality boundary form the
/// classifier's missing-discriminator statement renders
/// (`amount >= threshold` renders `amount == threshold`), extracted by the
/// same operand reader, so one changed seam cannot name two different
/// discriminators. Other families strip the family's statement prefix, again
/// mirroring the Python matcher's shape.
fn normalize_rust_gap_discriminator(probe_family: &ProbeFamily, expression: &str) -> String {
    let text = expression.trim();
    let stripped = match probe_family {
        // The same single-comparison reading as the classifier (#14719,
        // #9637), so `a && s.len() > 1` names `s.len() == 1`, never the
        // conjunction. Seams carry no pre-edit text, so neither side passes
        // one, and finding and seam ids stay equal. A shape with no single
        // comparison keeps its existing id.
        ProbeFamily::Predicate => changed_comparison_conjunct(text, None)
            .and_then(comparison_operands)
            .or_else(|| comparison_operands(text))
            .map(|(left, right)| format!("{left} == {right}"))
            .unwrap_or_else(|| strip_predicate_statement(text)),
        ProbeFamily::ReturnValue | ProbeFamily::ErrorPath => strip_return_statement(text),
        ProbeFamily::MatchArm => strip_match_arm_arrow(text),
        _ => text.to_string(),
    };
    const MAX_DISCRIMINATOR_BYTES: usize = 256;
    let key = rust_gap_key_text(&encode_rust_string_literals(&stripped));
    if key.len() <= MAX_DISCRIMINATOR_BYTES {
        return key;
    }
    // Hash the complete historical key to preserve its equivalence rules.
    // A readable key cannot contain '~', so it cannot impersonate a digest.
    format!("sha256~{}", super::sha256_hex(key.as_bytes()))
}

/// Encode Rust string and char literals into collision-free key tokens
/// (`"a b"` -> `lit612062`): a literal's exact bytes carry the discriminating
/// input, so whitespace collapsing or `_`-joins must never merge two distinct
/// literals (`"a b"` vs `"a_b"` name different test inputs and different
/// gaps). Each literal becomes `lit` plus the lowercase hex of its inner
/// bytes; text outside literals is copied through unchanged, and an
/// unterminated quote passes through, deterministically.
fn encode_rust_string_literals(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0_usize;
    let mut index = 0_usize;
    while index < bytes.len() {
        let quote = bytes[index];
        if (quote == b'"' || quote == b'\'') && bytes[index + 1..].contains(&quote) {
            let mut cursor = index + 1;
            let mut terminator = None;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\\' && cursor + 1 < bytes.len() {
                    cursor += 2;
                    continue;
                }
                if bytes[cursor] == quote {
                    terminator = Some(cursor);
                    break;
                }
                cursor += 1;
            }
            if let Some(end) = terminator {
                // `index` and `end + 1` sit on ASCII quote bytes, so both are
                // char boundaries and the plain-text slices stay lossless.
                output.push_str(&text[copied..index]);
                output.push_str("lit");
                for byte in &bytes[index + 1..end] {
                    output.push_str(&format!("{byte:02x}"));
                }
                index = end + 1;
                copied = index;
                continue;
            }
        }
        index += 1;
    }
    output.push_str(&text[copied..]);
    output
}

fn strip_predicate_statement(text: &str) -> String {
    let mut text = text
        .trim_start_matches("if let ")
        .trim_start_matches("if ")
        .trim_start_matches("while let ")
        .trim_start_matches("while ")
        .trim();
    if let Some((before, _)) = text.split_once('{') {
        text = before.trim();
    }
    text.trim_end_matches(';').trim().to_string()
}

fn strip_return_statement(text: &str) -> String {
    text.trim()
        .strip_prefix("return ")
        .unwrap_or(text)
        .trim()
        .trim_end_matches(';')
        .trim()
        .to_string()
}

fn strip_match_arm_arrow(text: &str) -> String {
    text.trim().trim_end_matches("=>").trim().to_string()
}

/// Same key conventions as the Python producer's `normalize_gap_key_text`:
/// word runs keep their characters lowercased and rejoin with `_`, operator
/// characters survive verbatim, any other character separates, and an empty
/// result falls back to `unknown` so an id component is never empty.
fn rust_gap_key_text(text: &str) -> String {
    let mut normalized = String::new();
    let mut previous_was_word = false;
    let mut pending_separator = false;

    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' || character == '.' {
            if pending_separator && previous_was_word {
                normalized.push('_');
            }
            normalized.push(character.to_ascii_lowercase());
            previous_was_word = true;
            pending_separator = false;
        } else if matches!(
            character,
            '=' | '!' | '<' | '>' | '+' | '-' | '*' | '/' | '%' | '[' | ']'
        ) {
            normalized.push(character);
            previous_was_word = false;
            pending_separator = false;
        } else {
            pending_separator = true;
        }
    }

    let trimmed = normalized.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests;
