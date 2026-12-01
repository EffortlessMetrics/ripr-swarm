//! Compatibility front door; existing test identities exercise the canonical owner.
pub(crate) use repo_policy::cli_exit_contract::check_cli_exit_contract_impl;
#[cfg(test)]
use repo_policy::cli_exit_contract::{
    ALLOWLIST_PATH, AllowEntry, ExitLiteralFinding, exit_literal_violations, exit_literals_in_text,
    parse_allowlist,
};

#[cfg(test)]
mod tests {
    use super::{
        AllowEntry, ExitLiteralFinding, exit_literal_violations, exit_literals_in_text,
        parse_allowlist,
    };

    fn finding(path: &str, line: usize, literal: i32) -> ExitLiteralFinding {
        ExitLiteralFinding {
            path: path.to_string(),
            line,
            literal,
            line_text: format!("std::process::exit({literal});"),
        }
    }

    fn pin(path: &str, literal: i32, count: usize) -> AllowEntry {
        AllowEntry {
            path: path.to_string(),
            literal,
            count,
            reason: "test".to_string(),
        }
    }

    fn rejects(text: &str) -> bool {
        parse_allowlist(text).err().is_some()
    }

    fn lits(text: &str) -> Vec<i32> {
        exit_literals_in_text(text)
            .into_iter()
            .map(|(_, literal)| literal)
            .collect()
    }

    #[test]
    fn numeric_process_exit_is_found_including_multiline_calls() {
        assert_eq!(lits("Err(x) => std::process::exit(1),"), vec![1]);
        assert_eq!(lits("std::process::exit(\n    9\n);"), vec![9]);
        assert_eq!(lits("std::process::exit (7 );"), vec![7]);
        assert_eq!(
            exit_literals_in_text("fn a() {}\nstd::process::exit(\n 4\n);"),
            vec![(2, 4)]
        );
    }

    #[test]
    fn comments_strings_and_non_literals_are_not_literal_exits() {
        assert!(lits("std::process::exit(code)").is_empty());
        assert!(lits("std::process::exit(1 + code)").is_empty());
        assert!(lits("// Avoid std::process::exit(9) here").is_empty());
        assert!(lits("/* std::process::exit(9) */ let x = 1;").is_empty());
        assert!(lits("let s = \"process::exit(7)\";").is_empty());
        assert!(lits("let s = \"esc \\\" process::exit(7)\";").is_empty());
        assert!(lits("let s = r#\"process::exit(7)\"#;").is_empty());
        assert_eq!(
            lits("let c = '\"'; let lt: &'a str = \"\"; std::process::exit(3);"),
            vec![3]
        );
    }

    #[test]
    fn pinned_literal_passes_wherever_its_line_moves() {
        let pins = [pin("a.rs", 2, 1)];
        assert!(exit_literal_violations(&[finding("a.rs", 10, 2)], &pins).is_empty());
        assert!(exit_literal_violations(&[finding("a.rs", 400, 2)], &pins).is_empty());
    }

    #[test]
    fn unpinned_new_or_extra_literal_exit_is_rejected() {
        let pins = [pin("a.rs", 2, 1)];
        let new_literal = exit_literal_violations(&[finding("a.rs", 3, 9)], &pins);
        assert!(
            new_literal.iter().any(|v| v.contains("Literal exit: 9")),
            "{new_literal:?}"
        );
        let extra = exit_literal_violations(&[finding("a.rs", 3, 2), finding("a.rs", 8, 2)], &pins);
        assert!(
            extra.iter().any(|v| v.contains("2 numeric process::exit")),
            "{extra:?}"
        );
        let other_file = exit_literal_violations(&[finding("b.rs", 3, 2)], &pins);
        assert!(
            other_file.iter().any(|v| v.contains("Path: b.rs")),
            "{other_file:?}"
        );
    }

    #[test]
    fn stale_or_orphaned_pin_is_rejected() {
        let pins = [pin("a.rs", 2, 2)];
        let stale = exit_literal_violations(&[finding("a.rs", 3, 2)], &pins);
        assert!(stale.iter().any(|v| v.contains("stale")), "{stale:?}");
        let orphan = exit_literal_violations(&[], &pins);
        assert!(orphan.iter().any(|v| v.contains("stale")), "{orphan:?}");
    }

    #[test]
    fn parse_allowlist_reads_counted_entries() -> Result<(), String> {
        let entries = parse_allowlist(
            "schema_version = \"1\"\n[[allow]]\npath = \"a.rs\"\nliteral = 2\ncount = 3\nreason = \"r\"\n",
        )?;
        assert_eq!(entries, vec![pin_with_reason("a.rs", 2, 3, "r")]);
        Ok(())
    }

    #[test]
    fn parse_allowlist_rejects_malformed_entries() {
        let head = "schema_version = \"1\"\n[[allow]]\npath = \"a.rs\"\nliteral = 2\ncount = 1\n";
        // missing reason, empty reason, typo key, missing count, bad schema
        assert!(rejects(head));
        assert!(rejects(&format!("{head}reason = \" \"\n")));
        assert!(rejects(&format!("{head}reasn = \"r\"\n")));
        assert!(rejects(
            "schema_version = \"1\"\n[[allow]]\npath = \"a.rs\"\nliteral = 2\nreason = \"r\"\n"
        ));
        let wrong_schema = format!(
            "{}reason = \"r\"\n",
            head.replace("schema_version = \"1\"", "schema_version = \"2\"")
        );
        assert!(rejects(&wrong_schema));
        // a trailing comment on the header is valid TOML and still one entry
        let commented = format!(
            "{}reason = \"r\"\n",
            head.replace("[[allow]]", "[[allow]] # note")
        );
        assert!(matches!(parse_allowlist(&commented), Ok(entries) if entries.len() == 1));
    }

    #[test]
    fn signed_suffixed_and_radix_literals_are_found() {
        assert_eq!(lits("std::process::exit(-1);"), vec![-1]);
        assert_eq!(lits("std::process::exit(1_i32);"), vec![1]);
        assert_eq!(lits("std::process::exit(1i32);"), vec![1]);
        assert_eq!(lits("std::process::exit(0x7F);"), vec![127]);
        assert_eq!(lits("std::process::exit(0b101);"), vec![5]);
        assert!(lits("std::process::exit(1foo);").is_empty());
        assert!(lits("std::process::exit(MAX_CODE);").is_empty());
    }

    #[test]
    fn bare_exit_is_scanned_only_after_the_import() {
        assert!(lits("fn f() { exit(9); }").is_empty());
        assert_eq!(
            lits("use std::process::exit;\nfn f() { exit(9); }"),
            vec![9]
        );
        assert_eq!(
            lits("use std::process::{ExitCode, exit};\nfn f() { exit(8); }"),
            vec![8]
        );
        assert!(lits("use std::process::exit;\nfn f() { self.exit(9); my_exit(9); }").is_empty());
    }

    fn pin_with_reason(path: &str, literal: i32, count: usize, reason: &str) -> AllowEntry {
        AllowEntry {
            reason: reason.to_string(),
            ..pin(path, literal, count)
        }
    }

    #[test]
    fn repository_allowlist_parses_and_pins_the_main_panic_hook() -> Result<(), String> {
        let text = std::fs::read_to_string(super::ALLOWLIST_PATH)
            .or_else(|_| std::fs::read_to_string(format!("../{}", super::ALLOWLIST_PATH)))
            .map_err(|err| err.to_string())?;
        let entries = parse_allowlist(&text)?;
        assert!(
            entries
                .iter()
                .any(|entry| entry.path.ends_with("main.rs") && entry.literal == 2),
            "expected main.rs panic hook allow entry"
        );
        Ok(())
    }
}
