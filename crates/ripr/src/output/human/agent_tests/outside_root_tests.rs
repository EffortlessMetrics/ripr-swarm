//! #19556: `--format agent` stdout names changed files outside a nested
//! `--root`, so an agent that reads stdout alone sees a partial scope.

use super::{agent_dispatch, finding, outcome_output};
use crate::analysis_outcome::AnalysisOutcomeKind::{CompleteNoFindings, CompleteWithFindings};
use crate::config::RiprConfig;
use crate::domain::ExposureClass;
use crate::git::OutsideRootChanges;

fn changes(paths: &[&str], root_has_changes: bool) -> OutsideRootChanges {
    OutsideRootChanges::for_test("/repo/pkg", "/repo", paths, Some("main"), root_has_changes)
}

#[test]
fn a_partly_analyzed_diff_names_the_files_left_out_before_the_terminal() -> Result<(), String> {
    let mut output = outcome_output(
        CompleteWithFindings,
        vec![finding("probe:ok", ExposureClass::Exposed, 4)],
    )?;
    output.outside_root_changes = Some(changes(&["src/lib.rs", "README.md"], true));
    let text = agent_dispatch(&output, &RiprConfig::default())?;
    let line = "\nscope=partial|outside_root=2|files=src/lib.rs,README.md|rerun=ripr check --root /repo --base main\n";
    assert_eq!(text.matches("\nscope=").count(), 1, "{text}");
    let scope = text
        .find(line)
        .ok_or_else(|| format!("scope line missing: {text}"))?;
    let done = text
        .find("\ndone=")
        .ok_or_else(|| format!("done line missing: {text}"))?;
    assert!(scope < done, "the scope line precedes the terminal: {text}");
    // The completion record is unchanged and stays the last line.
    assert!(
        text.ends_with("\nverify=complete|outcome=complete_with_findings|findings=1|exposed=1\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn an_unchanged_root_names_the_outside_files_as_the_only_changes() -> Result<(), String> {
    let mut output = outcome_output(CompleteNoFindings, Vec::new())?;
    output.outside_root_changes = Some(changes(&["a.py", "b.py", "c.py", "d.py", "e.py"], false));
    let text = agent_dispatch(&output, &RiprConfig::default())?;
    assert!(
        text.contains("\nscope=outside_root_only|outside_root=5|files=a.py,b.py,c.py,+2|rerun=ripr check --root /repo --base main\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn separators_in_a_file_name_stay_inside_the_scope_record() -> Result<(), String> {
    let mut output = outcome_output(CompleteNoFindings, Vec::new())?;
    output.outside_root_changes = Some(changes(&["odd\nna|me,x\r\\y.rs"], true));
    let text = agent_dispatch(&output, &RiprConfig::default())?;
    assert!(
        text.contains("|files=odd\\nna\\|me\\,x\\r\\\\y.rs|"),
        "{text}"
    );
    assert!(!text.contains("\nna"), "{text}");
    Ok(())
}

#[test]
fn a_run_with_no_outside_changes_has_no_scope_line() -> Result<(), String> {
    let output = outcome_output(
        CompleteWithFindings,
        vec![finding("probe:ok", ExposureClass::Exposed, 4)],
    )?;
    let text = agent_dispatch(&output, &RiprConfig::default())?;
    assert!(!text.contains("\nscope="), "{text}");
    Ok(())
}
