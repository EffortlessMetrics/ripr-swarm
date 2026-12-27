use super::priority_order;
use crate::domain::{
    ExposureClass, Finding, LanguageStatus, SourceCurrentness, StaticLimitKind,
    UNTIED_STRONG_ORACLE_PREFIX,
};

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
/// finding behind the unmarked weak ones and ahead of a limited
/// `no_static_path`, the unknowns and `exposed`; a marker on any other class
/// changes nothing. #21212: a `no_static_path` line without a named limit leads.
#[test]
fn untied_strong_oracle_ranks_behind_other_weak_findings() -> Result<(), String> {
    let mut limited = finding("limited-no-path", ExposureClass::NoStaticPath, false)?;
    limited.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    let mut unexplained = finding("no-path", ExposureClass::NoStaticPath, false)?;
    unexplained.static_limit_kind = None;
    let findings = vec![
        finding("untied", ExposureClass::WeaklyExposed, true)?,
        finding("exposed", ExposureClass::Exposed, false)?,
        finding("unknown", ExposureClass::StaticUnknown, false)?,
        finding("weak", ExposureClass::WeaklyExposed, false)?,
        finding("exposed-marked", ExposureClass::Exposed, true)?,
        limited,
        unexplained,
    ];
    let order: Vec<&str> = priority_order(&findings)
        .into_iter()
        .filter_map(|index| findings.get(index).map(|finding| finding.id.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            "no-path",
            "weak",
            "untied",
            "limited-no-path",
            "unknown",
            "exposed",
            "exposed-marked"
        ]
    );
    Ok(())
}

/// #21212: the lead belongs to stable, candidate-current findings only.
#[test]
fn preview_and_base_side_no_path_findings_do_not_lead() -> Result<(), String> {
    let pair = |change: fn(&mut Finding)| -> Result<Vec<usize>, String> {
        let mut findings = [
            finding("no-path", ExposureClass::NoStaticPath, false)?,
            finding("weak", ExposureClass::WeaklyExposed, false)?,
        ];
        for finding in &mut findings {
            finding.static_limit_kind = None;
            change(finding);
        }
        Ok(priority_order(&findings))
    };
    assert_eq!(pair(|_| {})?, [0, 1]);
    assert_eq!(
        pair(|finding| finding.language_status = Some(LanguageStatus::Preview))?,
        [1, 0]
    );
    assert_eq!(
        pair(|finding| finding.source_currentness = SourceCurrentness::BaseDeleted)?,
        [1, 0]
    );
    Ok(())
}
