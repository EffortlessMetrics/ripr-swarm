#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn leaf_paths() -> Vec<&'static str> {
    crate::cli::help::registered_command_paths()
        .iter()
        .copied()
        .filter(|path| option_section(path).is_some())
        .filter(|path| {
            path.split_once(' ')
                .is_some_and(|(family, _)| LEAF_SCOPED_FAMILIES.contains(&family))
        })
        .collect()
}

/// `gate` subcommands keep the shared body (#14086).
#[test]
fn gate_subcommands_keep_the_shared_body() {
    for path in ["gate check", "gate evaluate"] {
        assert!(option_section(path).is_some(), "{path}");
        assert!(leaf_help(path).is_none(), "{path} must stay shared");
    }
}

fn section_headings(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.ends_with(" options:") && !line.starts_with(' '))
        .collect()
}

#[test]
fn every_shared_body_leaf_has_scoped_help() {
    let leaves = leaf_paths();
    assert_eq!(leaves.len(), 23, "{leaves:?}");
    for path in leaves {
        assert!(leaf_help(path).is_some(), "{path} has no scoped help");
    }
}

#[test]
fn scoped_help_has_the_leaf_section_and_no_sibling_section() {
    for path in leaf_paths() {
        let Some(section) = option_section(path) else {
            continue;
        };
        let help = leaf_help(path).unwrap_or_default();
        assert!(!help.is_empty(), "{path} has no scoped help");
        assert_eq!(section_headings(&help), vec![section], "{path}: {help}");
        let family_body = help_text_for(path).unwrap_or_default();
        assert!(
            help.lines().count() < family_body.lines().count(),
            "{path}: scoped help must be shorter than the family body"
        );
        assert!(
            help.lines()
                .filter(|line| line.starts_with("  ripr "))
                .all(|line| usage_line_belongs_to_command(line.trim(), path)),
            "{path}: foreign usage or example line: {help}"
        );
        assert!(
            help.contains(&format!("\n  ripr {path}")),
            "{path}: usage line missing: {help}"
        );
        assert!(
            help.contains("\nExamples:\n  ripr "),
            "{path}: catalog example missing: {help}"
        );
        let family = path.split(' ').next().unwrap_or_default();
        assert!(
            help.ends_with(&format!(
                "\nRun `ripr help {family}` for every {family} subcommand.\n"
            )),
            "{path}: family pointer missing: {help}"
        );
    }
}

#[test]
fn scoped_help_leads_with_the_catalog_summary() {
    for path in leaf_paths() {
        let summary = catalog_summary(path).unwrap_or_default();
        let help = leaf_help(path).unwrap_or_default();
        assert!(!summary.is_empty(), "{path}");
        assert_eq!(help.lines().next(), Some(summary), "{path}");
    }
}

#[test]
fn multi_usage_leaves_keep_every_own_line_and_no_sibling_line() {
    let gap = leaf_help("reports gap-ledger").unwrap_or_default();
    for flag in [
        "--records PATH",
        "--check-output PATH",
        "--repo-exposure PATH",
    ] {
        assert!(
            gap.contains(&format!("ripr reports gap-ledger {flag}")),
            "{gap}"
        );
    }
    assert!(!gap.contains("reports kani"), "{gap}");
    let update = leaf_help("baseline update").unwrap_or_default();
    // Both usage lines, counted before the catalog example.
    let usage = update.split("\nExamples:").next().unwrap_or_default();
    assert_eq!(
        usage.matches("  ripr baseline update ").count(),
        2,
        "{update}"
    );
    let promote = leaf_help("policy promote").unwrap_or_default();
    assert!(!promote.contains("preview-promote"), "{promote}");
}

/// The scoped page and typo suggestions must agree on which flags the
/// leaf owns: `known_flags` over the scoped page equals `known_flags`
/// over the whole family body (a section that ran past a blank line, or
/// a usage line that was dropped, would split the two).
#[test]
fn scoped_help_lists_exactly_the_flags_suggestions_know() {
    for path in leaf_paths() {
        let family_body = help_text_for(path).unwrap_or_default();
        let help = leaf_help(path).unwrap_or_default();
        let mut from_family = crate::cli::suggest::known_flags(path, family_body);
        let mut from_leaf = crate::cli::suggest::known_flags(path, &help);
        from_family.sort_unstable();
        from_family.dedup();
        from_leaf.sort_unstable();
        from_leaf.dedup();
        assert_eq!(from_leaf, from_family, "{path}: {help}");
    }
}

/// Every leaf keeps its own contract prose, and each named opening
/// matches exactly one paragraph of the family body (#14366 review: the
/// scoped page had dropped exit status, environment and side effects).
#[test]
fn every_leaf_keeps_its_own_contract_paragraphs() {
    for path in leaf_paths() {
        let body = help_text_for(path).unwrap_or_default();
        let openings = leaf_note_openings(path);
        assert!(!openings.is_empty(), "{path}: no contract paragraph named");
        for opening in openings {
            let matches = body
                .split("\n\n")
                .filter(|paragraph| paragraph.trim_matches('\n').starts_with(opening))
                .count();
            assert_eq!(matches, 1, "{path}: opening {opening:?}");
        }
        let help = leaf_help(path).unwrap_or_default();
        for note in leaf_notes(body, path) {
            assert!(help.contains(note), "{path}: missing {note:?}");
        }
    }
    let kani = leaf_help("reports kani").unwrap_or_default();
    assert!(kani.contains("ripr_kani_binding.v1"), "{kani}");
    assert!(kani.contains("docs/OUTPUT_SCHEMA.md"), "{kani}");
    assert!(
        kani.contains("docs/verification/kani-binding-v1.example.json"),
        "{kani}"
    );
    assert!(kani.contains("Exit 0 means"), "{kani}");
    assert!(!kani.contains("The CI packet runs"), "{kani}");
    let ci = leaf_help("reports ci-packet").unwrap_or_default();
    assert!(ci.contains("RIPR_GATE_MODE"), "{ci}");
    let requests = leaf_help("pr-comments requests").unwrap_or_default();
    assert!(requests.contains("requests.tsv"), "{requests}");
    assert!(!requests.contains("`summary` renders"), "{requests}");
    assert!(!requests.contains("`existing` keeps"), "{requests}");
    let existing = leaf_help("pr-comments existing").unwrap_or_default();
    assert!(!existing.contains("requests.tsv"), "{existing}");
    let readiness = leaf_help("policy readiness").unwrap_or_default();
    assert!(
        readiness.contains("These policy commands do not"),
        "{readiness}"
    );
    assert!(!readiness.contains("waiver-aging report"), "{readiness}");
    assert!(!readiness.contains("promotion packet"), "{readiness}");
}

#[test]
fn a_path_without_a_shared_body_has_no_scoped_help() {
    assert!(leaf_help("check").is_none());
    assert!(leaf_help("reports").is_none());
}
