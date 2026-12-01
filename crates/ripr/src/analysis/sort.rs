use crate::domain::{ExposureClass, Finding, LanguageId, ProbeFamily};

pub(crate) fn sort_findings(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        python_preview_rank(a)
            .cmp(&python_preview_rank(b))
            .then(a.probe.location.file.cmp(&b.probe.location.file))
            .then(a.probe.location.line.cmp(&b.probe.location.line))
            .then(a.probe.family.as_str().cmp(b.probe.family.as_str()))
    });
}

fn python_preview_rank(finding: &Finding) -> u8 {
    if finding.language != Some(LanguageId::Python) {
        return 0;
    }

    if is_repairable_python_finding(finding) {
        let mut rank = 0;
        if !python_owner_is_public(finding) {
            rank += 4;
        }
        if !has_direct_python_test_relation(finding) {
            rank += 8;
        }
        if !has_python_verify_command(finding) {
            rank += 2;
        }
        if !is_core_python_repair_family(&finding.probe.family) {
            rank += 4;
        }
        return rank;
    }

    match finding.class {
        ExposureClass::Exposed => 40,
        ExposureClass::WeaklyExposed => 50,
        ExposureClass::ReachableUnrevealed => 55,
        ExposureClass::NoStaticPath => 60,
        ExposureClass::InfectionUnknown | ExposureClass::PropagationUnknown => 70,
        ExposureClass::StaticUnknown => 80,
    }
}

fn is_repairable_python_finding(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && finding.static_limit_kind.is_none()
        && finding.canonical_gap.is_some()
        && finding.recommended_next_step.is_some()
        && !finding.activation.missing_discriminators.is_empty()
}

fn python_owner_is_public(finding: &Finding) -> bool {
    let Some(owner) = &finding.probe.owner else {
        return false;
    };
    let owner_path = owner.0.rsplit("::").next().unwrap_or(owner.0.as_str());
    let owner_name = owner_path.rsplit('.').next().unwrap_or(owner_path);
    !owner_name.starts_with('_')
}

fn has_direct_python_test_relation(finding: &Finding) -> bool {
    finding.evidence.iter().any(|entry| {
        entry.starts_with("related_test_relation: syntactic_call")
            || entry.starts_with("related_test_relation: import_alias_call")
    })
}

fn has_python_verify_command(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|entry| entry.starts_with("test_verify_command: "))
}

fn is_core_python_repair_family(family: &ProbeFamily) -> bool {
    matches!(
        family,
        ProbeFamily::Predicate
            | ProbeFamily::ReturnValue
            | ProbeFamily::ErrorPath
            | ProbeFamily::FieldConstruction
            | ProbeFamily::SideEffect
    )
}

#[cfg(test)]
mod tests;
