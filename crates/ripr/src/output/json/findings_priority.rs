//! Which findings survive the check-JSON findings-array byte budget (#10093).
//!
//! The budget used to cut the array in `sort_findings` order (file, line,
//! family), so the last files lost findings first regardless of how actionable
//! they were. When the budget engages, findings now render in a deterministic
//! priority order and the kept set is emitted in the unchanged sort order, so a
//! budget that does not engage stays byte-identical.
//!
//! Priority only chooses what renders. It never changes a class, a count, a
//! currentness or any other field of a finding.

use crate::domain::{ExposureClass, Finding, SourceCurrentness};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::path::Path;

/// Most files named by name in the omitted-set disclosure; the rest are counted.
const OMITTED_FILES_NAMED: usize = 5;

/// `(non-current, class gap strength, no repair route)`: lower renders first.
/// Candidate-current findings are edit targets, base-side and unresolved ones
/// are not. Within a currentness band the gap classes lead (`reachable_unrevealed`
/// and `weakly_exposed` name a missing discriminator), `exposed` goes last, and a
/// recommended next step breaks ties. Equal keys keep the sort order. A
/// strong-but-untied weak finding ranks behind the unknowns (#19531).
fn priority_key(finding: &Finding) -> (u8, u8, u8) {
    (
        u8::from(finding.source_currentness != SourceCurrentness::CandidateCurrent),
        priority_class_rank(finding),
        u8::from(finding.recommended_next_step.is_none()),
    )
}

/// The class rank, with a strong-but-untied TypeScript weak finding
/// (`domain::is_untied_strong_oracle`, #19531) placed behind the unknowns and
/// ahead of `exposed`: its misses track the `exposed` rate on the Stryker corpus.
fn priority_class_rank(finding: &Finding) -> u8 {
    if crate::domain::is_untied_strong_oracle(finding) {
        UNTIED_STRONG_ORACLE_RANK
    } else {
        class_rank(&finding.class)
    }
}

/// Between the unknown classes (3) and `exposed` (5 here, see `class_rank`).
const UNTIED_STRONG_ORACLE_RANK: u8 = 4;

fn class_rank(class: &ExposureClass) -> u8 {
    match class {
        ExposureClass::ReachableUnrevealed => 0,
        ExposureClass::WeaklyExposed => 1,
        ExposureClass::NoStaticPath => 2,
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => 3,
        ExposureClass::Exposed => 5,
    }
}

/// Indices of `findings` in render-priority order. A stable sort, so findings
/// with equal keys keep their (deterministic) position in `findings`.
///
/// Generic over owned and borrowed findings so the human `Hidden:` window
/// chooses its bounded rows with this same order instead of a second ranking.
pub(crate) fn priority_order<F: Borrow<Finding>>(findings: &[F]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..findings.len()).collect();
    order.sort_by_key(|&index| priority_key(findings[index].borrow()));
    order
}

/// Names what the budget dropped: counts per class and per file (bounded), plus
/// the non-candidate count when any was dropped. `kept` holds indices into
/// `findings`.
pub(super) fn omitted_summary(findings: &[Finding], kept: &[usize]) -> String {
    let mut is_kept = vec![false; findings.len()];
    for &index in kept {
        if let Some(slot) = is_kept.get_mut(index) {
            *slot = true;
        }
    }
    let mut by_class: BTreeMap<(u8, &'static str), usize> = BTreeMap::new();
    let mut by_file: BTreeMap<&Path, usize> = BTreeMap::new();
    let mut omitted = 0usize;
    let mut non_current = 0usize;
    for (finding, kept) in findings.iter().zip(&is_kept) {
        if *kept {
            continue;
        }
        omitted += 1;
        *by_class
            .entry((class_rank(&finding.class), finding.class.as_str()))
            .or_default() += 1;
        *by_file
            .entry(finding.probe.location.file.as_path())
            .or_default() += 1;
        if finding.source_currentness != SourceCurrentness::CandidateCurrent {
            non_current += 1;
        }
    }
    let classes = by_class
        .iter()
        .map(|((_, label), count)| format!("{label}={count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut files: Vec<(&Path, usize)> = by_file.iter().map(|(file, n)| (*file, *n)).collect();
    // Count descending, then `Path` component order (deterministic; avoids
    // building a display string for every omitted file). Ties can order
    // differently from the display string only for names that differ at a
    // separator; `display_path` runs only for the named files.
    files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let named = files
        .iter()
        .take(OMITTED_FILES_NAMED)
        .map(|(file, count)| format!("{}={count}", crate::output::path::display_path(file)))
        .collect::<Vec<_>>()
        .join(", ");
    let more = files.len().saturating_sub(OMITTED_FILES_NAMED);
    let mut summary = format!("omitted {omitted}: by class {classes}; by file {named}");
    if more > 0 {
        summary.push_str(&format!(" (+{more} more file(s))"));
    }
    if non_current > 0 {
        summary.push_str(&format!(
            "; {non_current} base-side or unresolved-currentness"
        ));
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::priority_order;
    use crate::domain::{ExposureClass, Finding, UNTIED_STRONG_ORACLE_PREFIX};

    fn finding(id: &str, class: ExposureClass, untied: bool) -> Result<Finding, String> {
        let mut finding = crate::mcp::gaps::test_finding()?;
        finding.id = id.to_string();
        finding.class = class;
        finding
            .evidence
            .retain(|line| !line.starts_with(UNTIED_STRONG_ORACLE_PREFIX));
        if untied {
            finding.evidence.push(format!(
                "{UNTIED_STRONG_ORACLE_PREFIX}line_shape_unrecognised"
            ));
        }
        Ok(finding)
    }

    /// #19531: the budget and the human `Hidden:` window keep a marked weak
    /// finding behind the unknowns and ahead of `exposed`; unmarked weak keeps
    /// its gap rank.
    #[test]
    fn untied_strong_oracle_ranks_between_unknowns_and_exposed() -> Result<(), String> {
        let findings = vec![
            finding("untied", ExposureClass::WeaklyExposed, true)?,
            finding("exposed", ExposureClass::Exposed, false)?,
            finding("unknown", ExposureClass::StaticUnknown, false)?,
            finding("weak", ExposureClass::WeaklyExposed, false)?,
            finding("exposed-marked", ExposureClass::Exposed, true)?,
        ];
        let order: Vec<&str> = priority_order(&findings)
            .into_iter()
            .filter_map(|index| findings.get(index).map(|finding| finding.id.as_str()))
            .collect();
        assert_eq!(
            order,
            ["weak", "unknown", "untied", "exposed", "exposed-marked"]
        );
        Ok(())
    }
}
