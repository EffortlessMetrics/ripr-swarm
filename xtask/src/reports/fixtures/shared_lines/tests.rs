use super::*;

const LEGEND: &str =
    "    Terms: rerun with `--legend` for the stage, state and summary definitions\n";
const OLD_FINDINGS: &str = "Note: 1 Python file analyzed under preview support — preview evidence is advisory and may be incomplete. Treat its findings as advisory, not Rust-grade.\n";
const NEW_FINDINGS: &str = "Note: 1 Python file analyzed under preview support — preview evidence is advisory and may be incomplete. Treat its findings as advisory.\n";
const OLD_EMPTY: &str = "Note: 1 Python file analyzed under preview support — preview evidence is advisory and may be incomplete. An empty result here is NOT a clean Rust-grade result.\n";
const NEW_EMPTY: &str = "Note: 1 Python file analyzed under preview support — preview evidence is advisory and may be incomplete. An empty result here is not an all-clear.\n";

fn same(expected: &str, actual: &str) -> bool {
    mask_shared_report_lines("some_fixture", expected)
        == mask_shared_report_lines("some_fixture", actual)
}

#[test]
fn legend_pointer_presence_is_not_compared() {
    let finding = "  Evidence: reach no · infection unknown\n";
    let tail = "    - reach no: No static test path found\n";
    assert!(same(
        &format!("{finding}{LEGEND}{tail}"),
        &format!("{finding}{tail}")
    ));
    // Only the exact line: a reworded or re-indented pointer is still drift.
    let reworded = "    Terms: rerun with `--legend` for definitions\n";
    assert!(!same(
        &format!("{finding}{reworded}{tail}"),
        &format!("{finding}{tail}")
    ));
    assert!(!same(
        &format!("{finding}{}{tail}", LEGEND.trim_start()),
        &format!("{finding}{tail}")
    ));
}

#[test]
fn preview_caveat_wording_is_compared_by_class() {
    assert!(same(OLD_FINDINGS, NEW_FINDINGS));
    assert!(same(OLD_EMPTY, NEW_EMPTY));
    // The empty-result class is not the findings class.
    assert!(!same(OLD_FINDINGS, NEW_EMPTY));
    assert!(!same(NEW_EMPTY, OLD_FINDINGS));
}

#[test]
fn preview_note_count_language_and_middle_stay_compared() {
    let two = NEW_FINDINGS.replacen("Note: 1 Python file ", "Note: 2 Python files ", 1);
    assert!(!same(OLD_FINDINGS, &two));
    let typescript = NEW_FINDINGS.replacen("Python", "TypeScript", 1);
    assert!(!same(OLD_FINDINGS, &typescript));
    let middle = NEW_FINDINGS.replacen("may be incomplete", "is incomplete", 1);
    assert!(!same(OLD_FINDINGS, &middle));
    // An unknown language or caveat is not masked at all.
    let perl = OLD_FINDINGS.replacen("Python", "Perl", 1);
    assert_eq!(mask_shared_report_lines("some_fixture", &perl), perl);
    let other = OLD_FINDINGS.replacen("not Rust-grade.", "not final.", 1);
    assert_eq!(mask_shared_report_lines("some_fixture", &other), other);
}

#[test]
fn finding_lines_are_untouched() {
    let text = "Start here:\n  ripr found no static test path\n  Gap ID (for scripts): gap:typescript:typescript_preview:1b2\n  no repair start offered: ripr has no complete repair packet\n";
    assert_eq!(mask_shared_report_lines("some_fixture", text), text);
}

#[test]
fn pinned_fixtures_compare_shared_lines_verbatim() {
    for fixture in PINNED_FIXTURES {
        assert_ne!(
            mask_shared_report_lines(fixture, &format!("{LEGEND}{OLD_FINDINGS}")),
            mask_shared_report_lines(fixture, NEW_FINDINGS),
            "{fixture} must pin the shared wording"
        );
    }
}

#[test]
fn crlf_line_endings_are_kept() {
    let crlf = OLD_FINDINGS.replace('\n', "\r\n");
    let masked = mask_shared_report_lines("some_fixture", &crlf);
    assert!(masked.ends_with("<findings caveat>\r\n"), "{masked}");
    let legend = LEGEND.replace('\n', "\r\n");
    assert_eq!(mask_shared_report_lines("some_fixture", &legend), "");
}

/// The pins are only a regression guard while the pinned goldens actually
/// carry both caveat classes. Since #18710 a run that prints the legend block
/// prints no legend pointer, so the pinned legend golden must stay without it:
/// a pointer coming back there is the regression the pin exists to catch.
#[test]
fn pinned_goldens_cover_every_shared_line_class() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures");
    let mut legend = false;
    let mut classes = std::collections::BTreeSet::new();
    for fixture in PINNED_FIXTURES {
        let path = root.join(fixture).join("expected/human.txt");
        let text = std::fs::read_to_string(&path)
            .map_err(|err| format!("read {}: {err}", path.display()))?;
        for line in text.lines() {
            legend |= LEGEND_POINTER_LINES.contains(&line);
            if let Some((_, class)) = preview_note_class(line) {
                classes.insert(class);
            }
        }
    }
    assert!(
        !legend,
        "a pinned golden prints the legend pointer again (#18710)"
    );
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        vec!["<empty-result caveat>", "<findings caveat>"]
    );
    Ok(())
}

fn legend_block() -> String {
    LEGEND_BLOCK
        .iter()
        .map(|line| format!("{line}\n"))
        .collect()
}

/// #17835: the first-run legend block moved from after the routes to above
/// `Start here:`. A golden blessed with it in either place matches output
/// with it in the other.
#[test]
fn legend_block_position_is_not_compared() {
    let block = legend_block();
    let head =
        "Analysis outcome: findings below (analysis complete)\n  Counts: 1 changed file(s)\n";
    let action = "\nStart here:\n  State: a test gap to inspect or repair\n";
    let routes = "Write a test for it:\n  ripr agent stub --at src/lib.rs:2\n";
    let tail = "\nMore:\n  Full evidence: rerun with --format human-full\n";
    let old = format!("{head}{action}{routes}{block}{tail}");
    let new = format!("{head}{block}{action}{routes}{tail}");
    assert!(same(&old, &new));
    assert!(same(&new, &old));
    // The report around the block is still compared.
    let other_routes = format!("{head}{block}{action}Write this test by hand:\n{tail}");
    assert!(!same(&old, &other_routes));
}

/// Only the exact twelve lines are dropped. An edited definition, a missing
/// line, an extra line inside the block or a re-indented heading is drift.
#[test]
fn an_edited_or_partial_legend_block_is_still_compared() {
    let block = legend_block();
    let report = |legend: &str| format!("head\n{legend}\nStart here:\n");
    let without = report("");
    assert!(same(&report(&block), &without));

    let edited = block.replace("weak = partial evidence", "weak = some evidence");
    assert_ne!(edited, block);
    assert!(!same(&report(&edited), &without));

    let short: String = LEGEND_BLOCK[..11]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(!same(&report(&short), &without));

    let mut padded: Vec<&str> = LEGEND_BLOCK.to_vec();
    padded.insert(4, "    Extra: an inserted definition");
    let padded: String = padded.iter().map(|line| format!("{line}\n")).collect();
    assert!(!same(&report(&padded), &without));

    let dedented = block.replacen("  Evidence terms:", "Evidence terms:", 1);
    assert!(!same(&report(&dedented), &without));

    // A second, different block is not hidden by a first exact one.
    assert!(!same(&report(&format!("{block}{edited}")), &without));
}

#[test]
fn pinned_fixtures_compare_the_legend_block_position() {
    let block = legend_block();
    let old = format!("head\n\nStart here:\nroutes\n{block}\nMore:\n");
    let new = format!("head\n{block}\nStart here:\nroutes\n\nMore:\n");
    for fixture in PINNED_FIXTURES {
        assert_ne!(
            mask_shared_report_lines(fixture, &old),
            mask_shared_report_lines(fixture, &new)
        );
    }
}

/// The copy of the block above is the text `ripr check` prints: the pinned
/// golden carries it byte for byte, above `Start here:`.
#[test]
fn pinned_golden_carries_the_legend_block_above_start_here() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(PINNED_FIXTURES[0])
        .join("expected/human.txt");
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let block = legend_block();
    assert_eq!(text.matches(&block).count(), 1, "{}", path.display());
    assert!(
        text.contains(&format!("{block}\nStart here:\n")),
        "the legend block must close the header paragraph, directly above Start here:"
    );
    Ok(())
}
