#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::{AGENT_REPAIR_HELP, AGENT_STUB_HELP};

#[test]
fn agent_repair_help_seam_id_names_before_phase_finding_id_acceptance() -> Result<(), String> {
    // #8686: pin the `--seam-id` entry, not AGENT_HELP.
    let seam_id = AGENT_REPAIR_HELP
        .split("  --seam-id ID")
        .nth(1)
        .and_then(|rest| rest.split("  --attempt ID").next())
        .ok_or("AGENT_REPAIR_HELP must have a --seam-id entry before --attempt")?;
    for needle in [
        "`ripr check` finding ID",
        "`probe:`",
        "`repo-probe:`",
        "canonical gap ID",
        "`file:line`",
        "`--phase before`",
        "`--phase after` keeps exact seam",
        "unmapped ID refuses",
        "`ripr pilot`",
    ] {
        if !seam_id.contains(needle) {
            return Err(format!(
                "AGENT_REPAIR_HELP --seam-id omitted {needle:?}: {seam_id}"
            ));
        }
    }
    if seam_id.contains("are not seam IDs") {
        return Err(format!(
            "stale pre-#8556 wording must not remain on --seam-id: {seam_id}"
        ));
    }
    Ok(())
}

#[test]
fn agent_stub_kind_help_names_the_refusal_and_recovery() -> Result<(), String> {
    let kind = AGENT_STUB_HELP
        .split("  --kind FAMILY")
        .nth(1)
        .and_then(|rest| rest.split("  --write").next())
        .ok_or("AGENT_STUB_HELP must have a --kind entry before --write")?;
    for needle in [
        "--at considers only",
        "reported gaps",
        "existing tests already pin",
        "no reported gap",
        "Pass --kind FAMILY or --seam-id ID instead",
    ] {
        if !kind.contains(needle) {
            return Err(format!("AGENT_STUB_HELP --kind omitted {needle:?}: {kind}"));
        }
    }
    if kind.contains("a seam tests pin is refused") {
        return Err("garbled pre-#16506 wording remains".to_string());
    }
    Ok(())
}
