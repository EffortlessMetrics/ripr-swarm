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
