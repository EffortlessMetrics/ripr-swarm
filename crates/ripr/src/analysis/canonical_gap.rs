//! Canonical behavioral gap identity for Lane 1 evidence.
//!
//! `RepoSeam` IDs stay tied to source locations so before/after movement can
//! track exact static seams. Canonical gap IDs are a separate burn-down key:
//! they group visible gap records by the behavior a focused test would need to
//! discriminate, while leaving line numbers as locators.

use super::ClassifiedSeam;
use super::language::{
    producer_gap_names_seam_shape, rust_check_gap_behavioral_identity, rust_gap_id_for_seam_shape,
};
use super::seams::{RequiredDiscriminator, SeamId, SeamKind};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) const CANONICAL_GAP_REASON: &str =
    "same owner, seam kind, flow sink, missing discriminator, and assertion shape";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CanonicalGapIdentity {
    pub(crate) id: String,
    pub(crate) group_size: usize,
    pub(crate) reason: &'static str,
    pub(crate) owner: String,
    pub(crate) seam_kind: String,
    pub(crate) flow_sink: String,
    pub(crate) missing_discriminator: String,
    pub(crate) assertion_shape: String,
}

/// Return canonical gap identities keyed by seam ID.
///
/// Only headline-eligible seam classes receive canonical gap IDs. Strong,
/// intentional, suppressed, and opaque static-limitation records remain visible
/// but are not grouped as actionable behavioral debt.
pub(crate) fn canonical_gap_identities(
    classified: &[ClassifiedSeam],
) -> BTreeMap<SeamId, CanonicalGapIdentity> {
    let mut pending = Vec::new();
    let mut group_counts = BTreeMap::<String, usize>::new();

    for entry in classified {
        let Some(identity) = canonical_gap_identity(entry) else {
            continue;
        };
        *group_counts.entry(identity.id.clone()).or_insert(0) += 1;
        pending.push((entry.seam.id().clone(), identity));
    }

    pending
        .into_iter()
        .map(|(seam_id, mut identity)| {
            identity.group_size = group_counts.get(&identity.id).copied().unwrap_or(1);
            (seam_id, identity)
        })
        .collect()
}

pub(crate) fn canonical_gap_identity(entry: &ClassifiedSeam) -> Option<CanonicalGapIdentity> {
    if !entry.class.is_headline_eligible() {
        return None;
    }

    let owner = entry.seam.owner().to_string();
    let identity_owner = owner_for_canonical_identity(entry.seam.file(), &owner);
    let seam_kind = entry.seam.kind().as_str().to_string();
    let flow_sink = entry.seam.expected_sink().as_str().to_string();
    let missing_discriminator = missing_discriminator_key(entry);
    let assertion_shape = assertion_shape_kind_for(entry.seam.kind()).to_string();
    let id = compute_canonical_gap_id([
        identity_owner.as_str(),
        seam_kind.as_str(),
        flow_sink.as_str(),
        missing_discriminator.as_str(),
        assertion_shape.as_str(),
    ]);

    Some(CanonicalGapIdentity {
        id,
        group_size: 1,
        reason: CANONICAL_GAP_REASON,
        owner,
        seam_kind,
        flow_sink,
        missing_discriminator,
        assertion_shape,
    })
}

/// Whether a `ripr check` finding ID (`probe:...`, or `repo-probe:...` for a
/// whole-repo probe) names this seam (#8166 residual).
///
/// Like [`producer_gap_id_names_seam`], the ID is read from the seam side:
/// the probe fingerprint is re-minted from the seam's file, the probe family
/// its kind names, its owner, and its own source expression, with the same
/// content-addressed fingerprint the probe producer uses. A changed line the
/// seam does not carry therefore never matches. Several seams can still
/// share one re-minted ID (the fingerprint carries no line); the caller owns
/// that uniqueness decision.
///
/// The collision ordinal (`.2`, ...) the probe producers append to the
/// 2nd+ occurrence of a repeated ID is handled per ID family, because the
/// two producers mint over different sets:
///
/// * `repo-probe:` — rank-binding. The repo producer
///   (`probes/repo.rs:82`) scans every probe shape in the repo, so its
///   mint set is the seam set: the first occurrence of a base ID keeps it
///   bare and each later occurrence takes its 1-based encounter rank.
///   The seam side mirrors that ordering exactly: `seams` is scanned in
///   slice order (the classified inventory order, which sorts by file
///   then byte offset in `seam_inventory.rs:2800`, i.e. source order
///   within the one file a base ID can name, since the fingerprint
///   carries that file), and an explicit ordinal `N` names only the seam
///   whose rank among the seams re-minting the same base ID equals `N`.
///   An invented ordinal (`.999`) or a `.2` whose second occurrence was
///   seam-filtered so only the first seam remains therefore names
///   nothing (stale).
/// * `probe:` — NOT rank-binding. The diff producer
///   (`dedup_probe_ids` in `probes/diff.rs:582`) ranks only the probes
///   for changed lines, while the seam inventory also contains unchanged
///   seams re-minting the same base ID. A diff ordinal therefore cannot
///   be rank-bound from the full inventory: with three identical
///   predicates where the diff touches only occurrences 1 and 3, the
///   second changed probe is `.2` but inventory rank 2 is the unchanged
///   middle seam, so rank-binding would silently start repair on a seam
///   the diff never touched. Instead an explicit diff ordinal names
///   every seam re-minting the shared base, so the caller refuses it as
///   ambiguous (bounded seam list, no attempt). The sole exception is a
///   single sharing seam, where an explicit ordinal (`.2`, `.999`) still
///   names nothing (stale): its second occurrence is not in the
///   inventory at all.
///
/// With no ordinal, the bare base ID names every sharing seam for both
/// families, so the caller refuses it as ambiguous rather than picking
/// an occurrence.
pub(crate) fn probe_id_names_seam(
    item: &str,
    entry: &ClassifiedSeam,
    seams: &[ClassifiedSeam],
) -> bool {
    let prefix = if item.starts_with("probe:") {
        "probe"
    } else if item.starts_with("repo-probe:") {
        "repo-probe"
    } else {
        return false;
    };
    // Whether `candidate` re-mints `id` at `rank`, from any source text its
    // producer may have minted it from.
    let mints = |candidate: &ClassifiedSeam, rank: u32, id: &str| {
        probe_texts(candidate, prefix, seams).iter().any(|text| {
            reminted_probe_id_from(candidate, prefix, text, rank).as_deref() == Some(id)
        })
    };
    let explicit_ordinal = item
        .rsplit_once(':')
        .and_then(|(_, fp)| fp.rsplit_once('.'))
        .and_then(|(_, ordinal)| ordinal.parse::<u32>().ok());
    let Some(ordinal) = explicit_ordinal else {
        // No ordinal: the bare base ID names every seam re-minting it;
        // the caller owns the resulting ambiguity.
        return mints(entry, 1, item);
    };
    let Some(base) = probe_texts(entry, prefix, seams)
        .iter()
        .find(|text| reminted_probe_id_from(entry, prefix, text, ordinal).as_deref() == Some(item))
        .and_then(|text| reminted_probe_id_from(entry, prefix, text, 1))
    else {
        return false;
    };
    let sharing = seams
        .iter()
        .filter(|candidate| mints(candidate, 1, &base))
        .count();
    match prefix {
        // `repo-probe:` ordinals CAN be rank-bound: the repo producer's
        // mint set is the seam set (see the doc comment above), so the
        // seam at 1-based rank `ordinal` among the seams re-minting
        // `base`, in slice (inventory/source) order, is the named seam.
        "repo-probe" => {
            let mut rank = 0u32;
            for candidate in seams {
                if mints(candidate, 1, &base) {
                    rank += 1;
                    if candidate.seam.id() == entry.seam.id() {
                        return rank == ordinal;
                    }
                }
            }
            false
        }
        // `probe:` ordinals CANNOT be rank-bound from the full inventory:
        // the diff producer ranked only changed-line probes, so inventory
        // rank can name an unchanged seam the diff never touched. Fall
        // back to the shared-base seam set (the caller refuses it as
        // ambiguous); a sole sharing seam still names nothing, so a
        // filtered-twin `.2` refuses as stale.
        _ => sharing > 1,
    }
}

/// Whether a bare (no collision ordinal) `probe:` / `repo-probe:` check
/// finding ID names this seam, by the seam-side re-mint alone (#13895).
///
/// Unlike [`probe_id_names_seam`] this does not look at the rest of the
/// inventory: the caller supplies the uniqueness decision over the seams it
/// holds. An ID carrying an ordinal (`.2`) is refused here because an
/// ordinal cannot be bound to one seam without the full inventory, so a
/// policy keyed on it fails closed.
pub(crate) fn bare_probe_id_names_seam(item: &str, entry: &ClassifiedSeam) -> bool {
    let prefix = if item.starts_with("probe:") {
        "probe"
    } else if item.starts_with("repo-probe:") {
        "repo-probe"
    } else {
        return false;
    };
    let has_ordinal = item
        .rsplit_once(':')
        .is_some_and(|(_, fingerprint)| fingerprint.contains('.'));
    !has_ordinal && reminted_probe_id(entry, prefix, 1).as_deref() == Some(item)
}

/// Every bare check-finding id that names this seam: the `probe:` and
/// `repo-probe:` re-mints and the readable producer gap id (#13895). A caller
/// that counts these over a whole diff-scoped inventory learns which ids are
/// shared by several seams, which a selected or capped subset cannot show.
pub(crate) fn seam_nameable_ids(entry: &ClassifiedSeam) -> Vec<String> {
    let mut ids = Vec::new();
    for prefix in ["probe", "repo-probe"] {
        ids.extend(reminted_probe_id(entry, prefix, 1));
    }
    let file = crate::analysis::stable_path_text(entry.seam.file());
    ids.extend(rust_gap_id_for_seam_shape(
        &file,
        entry.seam.owner(),
        entry.seam.kind(),
        entry.seam.expression(),
    ));
    ids
}

/// True for a `probe:` / `repo-probe:` id carrying a collision ordinal
/// (`...:fingerprint.2`), which cannot be bound to one seam.
pub(crate) fn probe_id_carries_ordinal(item: &str) -> bool {
    (item.starts_with("probe:") || item.starts_with("repo-probe:"))
        && item
            .rsplit_once(':')
            .is_some_and(|(_, fingerprint)| fingerprint.contains('.'))
}

/// The source texts `prefix`'s producer may have minted this seam's probe
/// from, normally the seam's own expression alone.
///
/// #20497: the diff producer mints an error-path probe on a `return Err(..)`
/// statement from the whole statement, while the `error_variant` seam carries
/// only the operand. Inside a closure, an `async` block or a nested `fn` it
/// mints from the operand instead. The inventory records a `return_value`
/// sibling in both places and does not say which one this is, so a returned
/// error answers to both texts. When a tail `Err(..)` of the same function
/// has the same operand, the operand ID then names both seams and the caller
/// refuses it as ambiguous instead of picking one the diff may not touch.
fn probe_texts(entry: &ClassifiedSeam, prefix: &str, seams: &[ClassifiedSeam]) -> Vec<String> {
    let mut texts = vec![entry.seam.expression().to_string()];
    if prefix == "probe" && entry.seam.kind() == SeamKind::ErrorVariant {
        texts.extend(return_statement_of(entry, seams));
    }
    texts
}

/// The `return <operand>` statement whose operand is this seam, as the
/// sibling `return_value` seam spells it.
fn return_statement_of(entry: &ClassifiedSeam, seams: &[ClassifiedSeam]) -> Option<String> {
    let operand = super::normalize_rust_expression(entry.seam.expression());
    let statement = format!("return {operand}");
    seams
        .iter()
        .find(|sibling| {
            sibling.seam.kind() == SeamKind::ReturnValue
                && sibling.seam.file() == entry.seam.file()
                && sibling.seam.owner() == entry.seam.owner()
                && sibling.seam.display_line() == entry.seam.display_line()
                && super::normalize_rust_expression(sibling.seam.expression()) == statement
        })
        .map(|sibling| sibling.seam.expression().to_string())
}

/// Re-mint the probe ID for one seam at `ordinal`, or `None` when the
/// seam's kind names no probe family.
fn reminted_probe_id(entry: &ClassifiedSeam, prefix: &str, ordinal: u32) -> Option<String> {
    reminted_probe_id_from(entry, prefix, entry.seam.expression(), ordinal)
}

/// [`reminted_probe_id`] over the source text the producer minted from.
fn reminted_probe_id_from(
    entry: &ClassifiedSeam,
    prefix: &str,
    expression: &str,
    ordinal: u32,
) -> Option<String> {
    const FAMILIES: [crate::domain::ProbeFamily; 8] = [
        crate::domain::ProbeFamily::Predicate,
        crate::domain::ProbeFamily::ReturnValue,
        crate::domain::ProbeFamily::ErrorPath,
        crate::domain::ProbeFamily::CallDeletion,
        crate::domain::ProbeFamily::FieldConstruction,
        crate::domain::ProbeFamily::SideEffect,
        crate::domain::ProbeFamily::MatchArm,
        crate::domain::ProbeFamily::StaticUnknown,
    ];
    let sanitized = super::sanitize_path(entry.seam.file());
    let owner = crate::domain::SymbolId(entry.seam.owner().to_string());
    FAMILIES.iter().find_map(|family| {
        (super::seam_kind_for_probe_family(family.as_str()) == Some(entry.seam.kind())).then(|| {
            super::fingerprint_probe_id(
                prefix,
                &sanitized,
                family.as_str(),
                &owner.0,
                &super::normalize_rust_expression(expression),
                ordinal,
            )
            .0
        })
    })
}

/// Whether a Rust producer gap id as `ripr check` prints it names this seam.
/// That id is minted from the changed line, not from the seam, so it joins on
/// the seam's stable file, owner, kind and source expression. A shared id
/// still resolves to several seams; the caller decides that ambiguity.
pub(crate) fn producer_gap_id_names_seam(item: &str, entry: &ClassifiedSeam) -> bool {
    let file = crate::analysis::stable_path_text(entry.seam.file());
    producer_gap_names_seam_shape(
        item,
        &file,
        entry.seam.owner(),
        entry.seam.kind(),
        entry.seam.expression(),
    )
}

/// The gap id `ripr check` prints for a Rust seam, from the seam facts a review
/// card carries. `None` for another language or an unknown seam kind.
pub(crate) fn check_gap_id_for_seam(
    file: &str,
    owner: &str,
    kind: &str,
    expression: &str,
) -> Option<String> {
    if !file.ends_with(".rs") {
        return None;
    }
    rust_gap_id_for_seam_shape(file, owner, SeamKind::from_str(kind)?, expression)
}

fn missing_discriminator_key(entry: &ClassifiedSeam) -> String {
    let mut missing = entry
        .evidence
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    missing.sort();
    missing.dedup();
    if missing.is_empty() {
        required_discriminator_text(entry.seam.required_discriminator())
    } else {
        missing.join(" | ")
    }
}

fn required_discriminator_text(discriminator: &RequiredDiscriminator) -> String {
    match discriminator {
        RequiredDiscriminator::BoundaryValue { description } => description.clone(),
        RequiredDiscriminator::ErrorVariant { variant } => variant.clone(),
        RequiredDiscriminator::ReturnValue { description } => description.clone(),
        RequiredDiscriminator::FieldValue { field } => field.clone(),
        RequiredDiscriminator::Effect { sink } => sink.clone(),
        RequiredDiscriminator::MatchArmTaken { arm } => arm.clone(),
        RequiredDiscriminator::CallSite { target } => target.clone(),
    }
}

fn assertion_shape_kind_for(kind: SeamKind) -> &'static str {
    match kind {
        SeamKind::PredicateBoundary => "exact_return_value",
        SeamKind::ErrorVariant => "exact_error_variant",
        SeamKind::ReturnValue => "exact_return_value",
        SeamKind::FieldConstruction => "field_equality",
        SeamKind::SideEffect => "side_effect_observer",
        SeamKind::MatchArm => "match_result",
        SeamKind::CallPresence => "call_expectation",
    }
}

/// Owner token for canonical gap identity: strip a file-qualified prefix so a
/// pure file move keeps the same behavioral debt key (issues #20369,
/// RIPR-SPEC-0014).
fn owner_for_canonical_identity(file: &Path, owner: &str) -> String {
    let normalized = owner.replace('\\', "/");
    let stable_file = crate::analysis::stable_path_text(file);
    let located = file.to_string_lossy().replace('\\', "/");
    let tail = [stable_file.as_str(), located.as_str()]
        .into_iter()
        .find_map(|prefix| normalized.strip_prefix(&format!("{prefix}::")));
    match tail {
        Some(tail) if !tail.is_empty() && !owner_carries_disambiguation_suffix(tail) =>
        {
            tail.to_string()
        }
        _ => normalized,
    }
}

/// Extra stable identity spellings baseline comparison may join on.
pub(crate) fn baseline_gap_identity_aliases(id: &str) -> Vec<String> {
    let mut aliases = vec![id.to_string()];
    if let Some(alias) = rust_check_gap_behavioral_identity(id)
        && alias != id
    {
        aliases.push(alias);
    }
    aliases
}

fn owner_carries_disambiguation_suffix(owner: &str) -> bool {
    let Some((base, suffix)) = owner.rsplit_once('#') else {
        return false;
    };
    let digits = suffix.strip_prefix('L').unwrap_or(suffix);
    !base.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn compute_canonical_gap_id<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let mut hash: u64 = FNV_OFFSET;
    for part in parts {
        for byte in part.as_bytes().iter().chain([0].iter()) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    format!("gap:{hash:016x}")
}

#[cfg(test)]
mod tests;
