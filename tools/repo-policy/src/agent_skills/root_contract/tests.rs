use super::*;

const SOURCE: &str = include_str!("../../../../../xtask/src/main.rs");
const AGENTS: &str = include_str!("../../../../../AGENTS.md");
const CLAUDE: &str = include_str!("../../../../../CLAUDE.md");

#[test]
fn current_roots_cover_actual_owner_and_new_gates_require_updates() -> Result<(), String> {
    let required = required_gates(SOURCE)?;
    for text in [AGENTS, CLAUDE] {
        assert!(inventory_findings(&required, text).is_empty());
    }
    let changed = SOURCE.replace(
        GATE_DECLARATION,
        &format!("{GATE_DECLARATION}\n    \"check-new-required-gate\","),
    );
    let required = required_gates(&changed)?;
    assert!(required.contains("check-new-required-gate"));
    for text in [AGENTS, CLAUDE] {
        assert_eq!(
            inventory_findings(&required, text),
            ["omits required precommit gate check-new-required-gate"]
        );
    }
    Ok(())
}

#[test]
fn outside_mentions_comments_and_duplicates_do_not_complete_inventory() -> Result<(), String> {
    let required = required_gates(SOURCE)?;
    let line = "cargo xtask check-user-text\n";
    for original in [AGENTS, CLAUDE] {
        assert_eq!(original.matches(line).count(), 1, "controlled gate removal");
        let missing = original.replace(line, "");
        let outside = format!("{missing}\n{line}");
        assert_eq!(
            inventory_findings(&required, &outside),
            ["omits required precommit gate check-user-text"]
        );
        let comment = original.replace(line, &format!("# {line}"));
        let findings = inventory_findings(&required, &comment);
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("invalid required"))
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("omits required"))
        );
        let duplicate = original.replace(line, &line.repeat(2));
        assert_eq!(
            inventory_findings(&required, &duplicate),
            ["duplicates required precommit inventory entry check-user-text"]
        );
    }
    Ok(())
}

#[test]
fn owner_and_markers_refuse_empty_ambiguous_or_computed_inputs() {
    for source in [
        String::new(),
        format!("{GATE_DECLARATION}\n];"),
        format!("{GATE_DECLARATION}\nother_owner()\n];"),
        format!("{GATE_DECLARATION}\n\"check-a\",\n\"check-a\",\n];"),
        format!("{GATE_DECLARATION}\n\"check-a\","),
        format!("{SOURCE}\n{GATE_DECLARATION}\n\"check-b\",\n];"),
    ] {
        assert!(required_gates(&source).is_err(), "malformed owner accepted");
    }
    for text in [
        String::new(),
        format!("{EVIDENCE_START}\n\n{EVIDENCE_END}"),
        format!("{EVIDENCE_END}\ntext\n{EVIDENCE_START}"),
        format!("{AGENTS}\n{EVIDENCE_START}\nextra\n{EVIDENCE_END}"),
    ] {
        assert!(!evidence_findings(&text, &text).is_empty());
    }
}

#[test]
fn only_the_real_root_literal_can_supply_required_gates() -> Result<(), String> {
    let old = format!("{GATE_DECLARATION}\n\"check-old\",\n];");
    let real = format!("{GATE_DECLARATION}\n\"check-current\",\n];");
    let computed = "const PRECOMMIT_GATE_COMMANDS: &[&str] = required_commands();";
    for decoy in [
        format!("/* outer /* nested */\n{old}\n*/"),
        format!("const TEXT: &str = r##\"\n{old}\n\"##;"),
        format!("const BYTES: &[u8] = br##\"\n{old}\n\"##;"),
        format!("const TEXT: &str = {old:?};"),
        format!("fn nested() {{\n{old}\n}}"),
        format!("macro_rules! example {{ () => {{\n{old}\n}} }}"),
    ] {
        for source in [format!("{decoy}\n{real}"), format!("{real}\n{decoy}")] {
            assert_eq!(
                required_gates(&source)?,
                BTreeSet::from(["check-current".into()])
            );
        }
        assert!(
            required_gates(&decoy).is_err(),
            "decoy supplied a missing owner"
        );
        assert!(
            required_gates(&format!("{computed}\n{decoy}")).is_err(),
            "decoy hid a computed real owner"
        );
    }
    Ok(())
}

#[test]
fn conditional_literal_cannot_impersonate_a_macro_generated_owner() -> Result<(), String> {
    let old = format!("{GATE_DECLARATION}\n\"check-old\",\n];");
    let real = format!("{GATE_DECLARATION}\n\"check-current\",\n];");
    let generated = format!("macro_rules! current {{ () => {{ {real} }} }} current!();");
    for attribute in [
        "#[cfg(any())]",
        "#[cfg_attr(all(), cfg(any()))]",
        "/// documented old owner\n#[cfg(any())]",
        "#[cfg(any())]\n/// documented old owner",
        "#[cfg(any())] pub",
        "#[cfg(any())] pub(crate)",
        "#![cfg(any())]",
    ] {
        let source = format!("{attribute}\n{old}\n{generated}");
        assert!(
            required_gates(&source).is_err(),
            "inactive literal selected"
        );
    }
    assert_eq!(
        required_gates(&format!("/// actual owner\n{real}"))?,
        BTreeSet::from(["check-current".into()])
    );
    Ok(())
}

#[test]
fn shared_evidence_drift_is_detected_without_requiring_all_prose_to_match() {
    assert!(evidence_findings(AGENTS, CLAUDE).is_empty());
    assert_ne!(
        AGENTS, CLAUDE,
        "provider roots retain their distinct procedures"
    );
    let clause = "Do not promote static evidence to";
    assert_eq!(
        CLAUDE.matches(clause).count(),
        1,
        "controlled contract mutation"
    );
    let changed = CLAUDE.replace(clause, "Promote static evidence to");
    assert_eq!(
        evidence_findings(AGENTS, &changed),
        ["root-contract: CLAUDE.md shared evidence contract differs from AGENTS.md"]
    );
    assert!(evidence_findings(&AGENTS.replace('\n', "\r\n"), CLAUDE).is_empty());
}
