//! Rendered command help contract, portable in the published source package.
//! Repository guide audits live in the unpublished xtask package.

use std::process::Command;

#[path = "common/help_contract.rs"]
mod help_contract;
use help_contract::{assert_contains, normalized, undocumented_doc_flags};

#[path = "common/help_workspace.rs"]
mod help_workspace;
use help_workspace::in_help_workspace;

fn run_ripr(args: &[&str]) -> Result<std::process::Output, String> {
    run_ripr_in(args, None)
}

fn run_ripr_in(
    args: &[&str],
    root: Option<&std::path::Path>,
) -> Result<std::process::Output, String> {
    run_program_in(env!("CARGO_BIN_EXE_ripr"), args, root)
}

/// The single process spawn point for this target (process-policy bound).
fn run_program_in(
    program: &str,
    args: &[&str],
    root: Option<&std::path::Path>,
) -> Result<std::process::Output, String> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(root) = root {
        // Fixtures inside Cargo's repository-local temp directory must not
        // discover the source checkout when the fixture has no repository.
        command
            .current_dir(root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir());
    }
    command
        .output()
        .map_err(|error| format!("failed to run {program} {args:?}: {error}"))
}

/// Run `test` in a fresh Git repository root. Cargo runs this target from the
/// package directory, which sits below the checkout's Git top level when built
/// from the repository, and `init --ci` refuses a root below the top level
/// (#15389); an adopter runs it at the repository root.
fn in_git_root(
    label: &str,
    test: impl FnOnce(&std::path::Path) -> Result<(), String>,
) -> Result<(), String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("ripr-help-{label}-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let result = run_program_in("git", &["init", "-q"], Some(&root))
        .and_then(|output| {
            if output.status.success() {
                Ok(())
            } else {
                Err(format!("git init failed: {output:?}"))
            }
        })
        .and_then(|()| test(&root));
    let cleanup = std::fs::remove_dir_all(&root).map_err(|error| error.to_string());
    result.and(cleanup)
}

#[test]
fn help_documentation_links_work_outside_the_source_checkout() -> Result<(), String> {
    let docs = "https://github.com/EffortlessMetrics/ripr/blob/main/docs/";
    let analysis_modes = "CONFIGURATION.md#analysis-modes";
    let cases: &[(&[&str], &[&str])] = &[
        (&["--help"], &["EXIT_CODES.md"]),
        (
            &["help", "check", "--all"],
            &[analysis_modes, "BADGE_ADOPTION.md", "OUTPUT_SCHEMA.md"],
        ),
        (&["help", "context"], &[analysis_modes]),
    ];

    in_help_workspace(|root| {
        for (args, pages) in cases {
            let output = run_ripr_in(args, Some(root))?;
            assert!(output.status.success(), "{args:?}: {output:?}");
            let help = String::from_utf8_lossy(&output.stdout);
            for token in help.split_whitespace() {
                let path = token.trim_matches(['(', ')', '.', ',', '`']);
                // The overview's quickstart pointer is tracked separately in #16401.
                assert!(
                    !path.starts_with("docs/")
                        || (args == &["--help"] && path == "docs/AGENT_QUICKSTART.md"),
                    "{args:?} contains a checkout-relative documentation path: {path}"
                );
            }
            for page in *pages {
                let url = format!("{docs}{page}");
                assert!(
                    help.split_whitespace().any(|token| token == url),
                    "{args:?} is missing {url}"
                );
            }
        }
        Ok(())
    })
}

#[test]
fn pilot_help_describes_limit_summary_without_inventing_a_quote() -> Result<(), String> {
    let output = run_ripr(&["help", "pilot"])?;
    assert!(output.status.success(), "{output:?}");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.contains("the summary reports how many spots were ranked"),
        "{help}"
    );
    assert!(!help.contains("ranked N of M gaps"), "{help}");
    Ok(())
}

#[test]
fn agent_setup_help_is_usable_without_repository_docs() -> Result<(), String> {
    in_help_workspace(|root| {
        assert!(!root.join("docs").exists(), "{root:?}");
        let overview: &[&str] = &["ripr check", "ripr init --agents all"];
        let init: &[&str] = &[
            "--agents TARGET",
            "CLAUDE.md",
            "AGENTS.md",
            ".cursor/rules/ripr.mdc",
            "all -> all three",
        ];
        let mut stale = Vec::new();
        for (args, expected) in [
            (&["--help"][..], overview),
            (&["help"][..], overview),
            (&["init", "--help"][..], init),
            (&["help", "init"][..], init),
        ] {
            let output = run_ripr_in(args, Some(root))?;
            assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
            assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
            let help = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
            for expected in expected {
                assert!(help.contains(expected), "{args:?}: missing {expected:?}");
            }
            if help.contains("docs/AGENT_QUICKSTART.md") {
                stale.push(args);
            }
        }
        assert!(
            stale.is_empty(),
            "checkout-relative agent guide in {stale:?}"
        );
        Ok(())
    })
}

#[test]
fn init_ci_provider_errors_recover_near_misses() -> Result<(), String> {
    for (value, suggestion) in [
        ("githb", " Did you mean `github`?"),
        ("githbu", " Did you mean `github`?"),
        ("gitlab-ci", ""),
        ("zzzzzzzzzzzz", ""),
    ] {
        let output = run_ripr(&["init", "--ci", value, "--dry-run"])?;
        assert_eq!(output.status.code(), Some(2), "provider {value:?}");
        assert!(output.stdout.is_empty(), "provider {value:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
            format!(
                "ripr: unknown init --ci provider {value:?}.{suggestion} Accepted: github, gitlab.\n"
            ),
            "provider {value:?}"
        );
    }
    in_git_root("init-gitlab", |root| {
        let gitlab = run_ripr_in(
            &["init", "--ci", "gitlab", "--dry-run", "--force"],
            Some(root),
        )?;
        assert!(gitlab.status.success(), "{gitlab:?}");
        let stdout = String::from_utf8_lossy(&gitlab.stdout);
        assert!(stdout.contains(".gitlab-ci.yml"), "{stdout}");
        assert!(stdout.contains("allow_failure: true"), "{stdout}");
        Ok(())
    })?;
    let missing = run_ripr(&["init", "--ci"])?;
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&missing.stderr).replace("\r\n", "\n"),
        "ripr: missing value for --ci; pass a value right after it\n"
    );
    Ok(())
}

#[test]
fn init_ci_provider_valid_preview_keeps_workflow_contract() -> Result<(), String> {
    in_git_root("init-github", |root| {
        let output = run_ripr_in(
            &["init", "--ci", "github", "--dry-run", "--force"],
            Some(root),
        )?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(".github/workflows/ripr.yml"), "{stdout}");
        assert!(stdout.contains("continue-on-error: true"), "{stdout}");
        assert!(
            stdout.contains("Rerun without --dry-run to apply."),
            "{stdout}"
        );
        Ok(())
    })
}

#[test]
fn agent_repair_phase_refusals_render_scoped_recovery_without_writes() -> Result<(), String> {
    in_help_workspace(|root| {
        for (value, suggestion) in [
            ("befor", " Did you mean `before`?"),
            ("aftr", " Did you mean `after`?"),
            ("verfy", " Did you mean `verify`?"),
            ("", ""),
            ("zzzzzzzzzzzz", ""),
            ("packet", ""),
        ] {
            // A later valid occurrence must not hide an earlier invalid one.
            for repeated in [false, true] {
                let mut args = vec![
                    "agent",
                    "repair",
                    "--store",
                    "must-not-exist",
                    "--phase",
                    value,
                ];
                if repeated {
                    args.extend(["--phase", "before"]);
                }
                let output = run_ripr_in(&args, Some(root))?;
                assert_eq!(output.status.code(), Some(2), "{args:?}");
                assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
                assert_eq!(
                    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
                    format!(
                        "ripr: unknown --phase {value:?}.{suggestion} Accepted: before, after, verify.\n"
                    ),
                    "{args:?}"
                );
            }
        }
        let missing = run_ripr_in(&["agent", "repair", "--phase"], Some(root))?;
        assert_eq!(missing.status.code(), Some(2));
        assert!(missing.stdout.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&missing.stderr).replace("\r\n", "\n"),
            "ripr: missing value for --phase; pass a value right after it\n"
        );
        let help = run_ripr_in(
            &["agent", "repair", "--phase", "befor", "--help"],
            Some(root),
        )?;
        assert!(help.status.success());
        assert!(help.stderr.is_empty());
        assert_contains(
            "repair help",
            &String::from_utf8_lossy(&help.stdout),
            "Usage: ripr agent repair",
        )?;
        Ok(())
    })
}

#[test]
fn agent_repair_default_and_later_phase_selectors_match_help() -> Result<(), String> {
    in_help_workspace(|root| {
        let implicit = run_ripr_in(&["agent", "repair", "--root", "."], Some(root))?;
        let explicit = run_ripr_in(
            &["agent", "repair", "--root", ".", "--phase", "before"],
            Some(root),
        )?;
        for output in [&implicit, &explicit] {
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .starts_with("ripr: agent repair --phase before requires --seam-id <id>;")
            );
        }
        assert_eq!(implicit.stderr, explicit.stderr);
        for (phase, expected) in [
            (
                "after",
                "requires --attempt <id> or --seam-id <id>; pass the attempt ID the before phase printed, or the seam ID",
            ),
            (
                "verify",
                "requires --attempt <id>; add `--attempt <id>` to the command",
            ),
        ] {
            let output = run_ripr_in(&["agent", "repair", "--phase", phase], Some(root))?;
            assert_eq!(output.status.code(), Some(2), "{phase}: {output:?}");
            assert!(output.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
                format!("ripr: agent repair --phase {phase} {expected}\n")
            );
        }
        Ok(())
    })
}

/// Keep Git metadata in the owned parent. The no-write check on the working
/// directory continues to permit only the original invalid configuration.
fn in_help_checkout(
    test: impl FnOnce(&std::path::Path) -> Result<(), String>,
) -> Result<(), String> {
    in_git_root("repair", |repo| {
        help_workspace::in_help_workspace_under(repo, test)
    })
}

#[test]
fn agent_repair_later_phases_require_existing_attempts_without_writes() -> Result<(), String> {
    in_help_checkout(|root| {
        let attempt = "repair-attempt-0123456789abcdef01234567";
        for phase in ["after", "verify"] {
            let mut args = vec![
                "agent",
                "repair",
                "--root",
                ".",
                "--phase",
                phase,
                "--attempt",
                attempt,
            ];
            if phase == "verify" {
                args.extend(["--verify-authorized", "--verify-authority", "help-contract"]);
            }
            let output = run_ripr_in(&args, Some(root))?;
            assert_eq!(output.status.code(), Some(2), "{phase}: {output:?}");
            assert!(output.stdout.is_empty());
            assert_contains(
                phase,
                &String::from_utf8_lossy(&output.stderr),
                &format!("repair attempt manifest not found for {attempt}"),
            )?;
        }
        // After's compatibility selector still resolves an existing attempt;
        // it must not start one, nor be refused as an unsupported selector.
        let output = run_ripr_in(
            &[
                "agent",
                "repair",
                "--root",
                ".",
                "--phase",
                "after",
                "--seam-id",
                "seam:missing",
            ],
            Some(root),
        )?;
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_contains(
            "after seam selector",
            &String::from_utf8_lossy(&output.stderr),
            "no repair is in progress for this gap; start one with",
        )?;
        Ok(())
    })
}

#[test]
fn agent_subcommand_typos_render_scoped_recovery() -> Result<(), String> {
    let accepted = "start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair";
    for (typo, suggestion) in [("brief2", "brief"), ("verify-execue", "verify-execute")] {
        let output = run_ripr(&["agent", typo])?;
        assert_eq!(output.status.code(), Some(2), "agent {typo}");
        assert!(output.stdout.is_empty(), "agent {typo} wrote stdout");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim_end(),
            format!(
                "ripr: unknown agent subcommand {typo:?}. Did you mean `{suggestion}`? Accepted: {accepted}."
            )
        );
    }
    Ok(())
}

#[test]
fn agent_subcommand_far_and_sibling_misses_render_no_suggestion() -> Result<(), String> {
    // `ingest` belongs to swarm and must not leak into agent recovery.
    for value in ["zzzzzzzzzzzz", "ingest"] {
        let output = run_ripr(&["agent", value])?;
        assert_eq!(output.status.code(), Some(2), "agent {value}");
        assert!(output.stdout.is_empty(), "agent {value} wrote stdout");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim_end(),
            format!(
                "ripr: unknown agent subcommand {value:?}. Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair."
            )
        );
    }
    Ok(())
}

#[test]
fn agent_recovery_preserves_group_and_child_help() -> Result<(), String> {
    let group = run_ripr(&["agent", "--help"])?;
    assert!(group.status.success());
    assert!(group.stderr.is_empty());
    assert!(!group.stdout.is_empty());
    for args in [["agent"].as_slice(), ["help", "agent"].as_slice()] {
        let output = run_ripr(args)?;
        assert!(output.status.success(), "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}");
        assert_eq!(output.stdout, group.stdout, "{args:?}");
    }
    let child = run_ripr(&["agent", "brief", "--help"])?;
    assert!(child.status.success());
    assert!(child.stderr.is_empty());
    assert_contains(
        "agent brief help",
        &String::from_utf8_lossy(&child.stdout),
        "Usage: ripr agent brief",
    )?;
    Ok(())
}

const BARE_HELP_GROUPS: &[&str] = &[
    "cache",
    "baseline",
    "policy",
    "reports",
    "calibrate",
    "zero",
    "assistant-loop",
    "config",
    "pr-ledger",
    "pr-review",
    // #15985: joined the list when bare `pr-comments` stopped implying `plan`.
    "pr-comments",
    "coverage-grip",
    "gate",
];

/// Std-only machine-discovery parser for the portable `rustc --test` path.
/// `xtask/tests/ripr_public_guide_contract.rs` compiles this file without crate
/// dependencies, so the same-row check cannot import `serde_json`.
mod discovery_rows {
    use std::collections::BTreeMap;

    struct JsonRead<'a> {
        bytes: &'a [u8],
        i: usize,
    }

    impl<'a> JsonRead<'a> {
        fn new(src: &'a str) -> Self {
            Self {
                bytes: src.as_bytes(),
                i: 0,
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.i).copied()
        }

        fn bump(&mut self) -> Result<u8, String> {
            let byte = self
                .peek()
                .ok_or_else(|| "unexpected end of JSON".to_string())?;
            self.i += 1;
            Ok(byte)
        }

        fn skip_ws(&mut self) {
            while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                self.i += 1;
            }
        }

        fn require_byte(&mut self, wanted: u8) -> Result<(), String> {
            self.skip_ws();
            let got = self.bump()?;
            if got == wanted {
                Ok(())
            } else {
                Err(format!(
                    "required {:?}, got {:?}",
                    wanted as char, got as char
                ))
            }
        }

        fn finish(mut self) -> Result<(), String> {
            self.skip_ws();
            if self.i == self.bytes.len() {
                Ok(())
            } else {
                Err("trailing JSON after the discovery document".to_string())
            }
        }

        fn parse_string(&mut self) -> Result<String, String> {
            if self.bump()? != b'"' {
                return Err("expected a JSON string".to_string());
            }
            let mut out = Vec::new();
            loop {
                let byte = self.bump()?;
                match byte {
                    b'"' => {
                        return String::from_utf8(out)
                            .map_err(|error| format!("non-UTF-8 JSON string: {error}"));
                    }
                    b'\\' => {
                        let escaped = self.bump()?;
                        match escaped {
                            b'"' | b'\\' | b'/' => out.push(escaped),
                            b'b' => out.push(0x08),
                            b'f' => out.push(0x0c),
                            b'n' => out.push(b'\n'),
                            b'r' => out.push(b'\r'),
                            b't' => out.push(b'\t'),
                            b'u' => {
                                let ch = self.parse_hex_escape()?;
                                let mut buf = [0; 4];
                                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            }
                            other => {
                                return Err(format!("unknown string escape \\{}", other as char));
                            }
                        }
                    }
                    0x00..=0x1f => {
                        return Err("unescaped control character in JSON string".to_string());
                    }
                    _ => out.push(byte),
                }
            }
        }

        fn parse_hex_escape(&mut self) -> Result<char, String> {
            let mut value = 0u32;
            for _ in 0..4 {
                let digit = self.bump()?;
                let nibble = match digit {
                    b'0'..=b'9' => u32::from(digit - b'0'),
                    b'a'..=b'f' => u32::from(digit - b'a' + 10),
                    b'A'..=b'F' => u32::from(digit - b'A' + 10),
                    _ => return Err("invalid \\u escape".to_string()),
                };
                value = (value << 4) | nibble;
            }
            char::from_u32(value).ok_or_else(|| format!("invalid unicode escape {value:04x}"))
        }

        fn skip_string(&mut self) -> Result<(), String> {
            if self.bump()? != b'"' {
                return Err("expected a JSON string".to_string());
            }
            loop {
                match self.bump()? {
                    b'"' => return Ok(()),
                    b'\\' => {
                        let escaped = self.bump()?;
                        if escaped == b'u' {
                            for _ in 0..4 {
                                let digit = self.bump()?;
                                if !digit.is_ascii_hexdigit() {
                                    return Err("invalid \\u escape".to_string());
                                }
                            }
                        } else if !matches!(
                            escaped,
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'
                        ) {
                            return Err(format!("unknown string escape \\{}", escaped as char));
                        }
                    }
                    0x00..=0x1f => {
                        return Err("unescaped control character in JSON string".to_string());
                    }
                    _ => {}
                }
            }
        }

        fn skip_literal(&mut self, literal: &[u8]) -> Result<(), String> {
            for expected in literal {
                let got = self.bump()?;
                if got != *expected {
                    return Err(format!(
                        "expected literal {}, got {:?}",
                        String::from_utf8_lossy(literal),
                        got as char
                    ));
                }
            }
            Ok(())
        }

        fn skip_number(&mut self) -> Result<(), String> {
            let start = self.i;
            if self.peek() == Some(b'-') {
                self.i += 1;
            }
            while matches!(
                self.peek(),
                Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
            ) {
                self.i += 1;
            }
            if self.i == start {
                return Err("expected a JSON number".to_string());
            }
            Ok(())
        }

        fn skip_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            match self.peek() {
                Some(b'"') => self.skip_string(),
                Some(b'{') => self.skip_object(),
                Some(b'[') => self.skip_array(),
                Some(b't') => self.skip_literal(b"true"),
                Some(b'f') => self.skip_literal(b"false"),
                Some(b'n') => self.skip_literal(b"null"),
                Some(b'-' | b'0'..=b'9') => self.skip_number(),
                Some(other) => Err(format!(
                    "unexpected JSON value starting with {:?}",
                    other as char
                )),
                None => Err("unexpected end of JSON".to_string()),
            }
        }

        fn skip_object(&mut self) -> Result<(), String> {
            self.parse_object(|_, reader| reader.skip_value())
        }

        fn skip_array(&mut self) -> Result<(), String> {
            self.require_byte(b'[')?;
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.i += 1;
                return Ok(());
            }
            loop {
                self.skip_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b']') => {
                        self.i += 1;
                        return Ok(());
                    }
                    Some(b',') => {
                        self.i += 1;
                        self.skip_ws();
                        if self.peek() == Some(b']') {
                            return Err("trailing comma in JSON array".to_string());
                        }
                    }
                    _ => return Err("expected comma or ] in JSON array".to_string()),
                }
            }
        }

        fn parse_object(
            &mut self,
            mut on_field: impl FnMut(&str, &mut Self) -> Result<(), String>,
        ) -> Result<(), String> {
            self.require_byte(b'{')?;
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.i += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.require_byte(b':')?;
                self.skip_ws();
                on_field(&key, self)?;
                self.skip_ws();
                match self.peek() {
                    Some(b'}') => {
                        self.i += 1;
                        return Ok(());
                    }
                    Some(b',') => {
                        self.i += 1;
                        self.skip_ws();
                        if self.peek() == Some(b'}') {
                            return Err("trailing comma in JSON object".to_string());
                        }
                    }
                    _ => return Err("expected comma or } in JSON object".to_string()),
                }
            }
        }

        fn parse_command_row(&mut self) -> Result<(String, String), String> {
            let mut path = None;
            let mut example = None;
            self.parse_object(|key, reader| match key {
                "path" => {
                    if path.is_some() {
                        return Err("command row has a duplicate path field".to_string());
                    }
                    path = Some(reader.parse_string()?);
                    Ok(())
                }
                "example" => {
                    if example.is_some() {
                        return Err("command row has a duplicate example field".to_string());
                    }
                    example = Some(reader.parse_string()?);
                    Ok(())
                }
                _ => reader.skip_value(),
            })?;
            match (path, example) {
                (Some(path), Some(example)) => Ok((path, example)),
                (None, _) => Err("command row missing string path".to_string()),
                (_, None) => Err("command row missing string example".to_string()),
            }
        }

        fn parse_command_rows(&mut self) -> Result<Vec<(String, String)>, String> {
            self.require_byte(b'[')?;
            self.skip_ws();
            if self.peek() == Some(b']') {
                return Err("commands array is empty".to_string());
            }
            let mut rows = Vec::new();
            loop {
                self.skip_ws();
                rows.push(self.parse_command_row()?);
                self.skip_ws();
                match self.peek() {
                    Some(b']') => {
                        self.i += 1;
                        return Ok(rows);
                    }
                    Some(b',') => {
                        self.i += 1;
                        self.skip_ws();
                        if self.peek() == Some(b']') {
                            return Err("trailing comma in JSON array".to_string());
                        }
                    }
                    _ => return Err("expected comma or ] in commands array".to_string()),
                }
            }
        }
    }

    pub(super) fn require_groups(json: &str, groups: &[&str]) -> Result<(), String> {
        let mut reader = JsonRead::new(json);
        let mut commands = None;
        reader.parse_object(|key, reader| {
            if key == "commands" {
                if commands.is_some() {
                    return Err("discovery document has a duplicate commands array".to_string());
                }
                commands = Some(reader.parse_command_rows()?);
                Ok(())
            } else {
                reader.skip_value()
            }
        })?;
        reader.finish()?;
        let rows =
            commands.ok_or_else(|| "discovery document missing commands array".to_string())?;
        let mut by_path: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (path, example) in &rows {
            by_path
                .entry(path.as_str())
                .or_default()
                .push(example.as_str());
        }
        for &group in groups {
            let expected = format!("ripr {group}");
            match by_path.get(group).map(Vec::as_slice) {
                Some([example]) if *example == expected => {}
                Some([example]) => {
                    return Err(format!(
                        "{group} discovery row example {example:?} does not match {expected:?}"
                    ));
                }
                Some(examples) => {
                    return Err(format!(
                        "duplicate {group} discovery rows ({})",
                        examples.len()
                    ));
                }
                None => {
                    return Err(format!(
                        "missing {group} discovery row in machine discovery output"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[test]
fn bare_groups_display_their_documented_help() -> Result<(), String> {
    in_help_workspace(|root| {
        let discovery = run_ripr_in(&["help", "--json"], Some(root))?;
        if !discovery.status.success() || !discovery.stderr.is_empty() {
            return Err(format!("machine discovery failed: {discovery:?}"));
        }
        let discovery_text = String::from_utf8_lossy(&discovery.stdout);
        discovery_rows::require_groups(&discovery_text, BARE_HELP_GROUPS)?;
        let mut failures = Vec::new();
        for &group in BARE_HELP_GROUPS {
            let help = run_ripr_in(&["help", group], Some(root))?;
            if !help.status.success()
                || !help.stderr.is_empty()
                || !String::from_utf8_lossy(&help.stdout).contains("Usage:")
            {
                return Err(format!("invalid reference help for {group}: {help:?}"));
            }
            let bare = run_ripr_in(&[group], Some(root))?;
            let flag = run_ripr_in(&[group, "--help"], Some(root))?;
            for (spelling, output) in [("bare", bare), ("--help", flag)] {
                if output.status.code() != Some(0)
                    || !output.stderr.is_empty()
                    || output.stdout != help.stdout
                {
                    failures.push(format!(
                        "{group} ({spelling}) differs from group help: {output:?}"
                    ));
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("\n"))
        }
    })
}

/// Independent `"path"` / `"example"` substring searches cannot notice a
/// swapped pair of discovery rows. This control keeps the same-object parser
/// honest without invoking the CLI.
#[test]
fn discovery_rows_require_path_and_example_in_the_same_object() -> Result<(), String> {
    let coupled = r#"{"commands":[{"path":"cache","nested":{"path":"policy","example":"ripr policy"},"example":"ripr cache"},{"path":"policy","example":"ripr policy"}]}"#;
    discovery_rows::require_groups(coupled, &["cache", "policy"])?;
    discovery_rows::require_groups(
        "{\n  \"commands\": [\n    { \"path\": \"cache\", \"example\": \"ripr cache\" }\n  ]\n}\n",
        &["cache"],
    )?;

    let swapped = r#"{"commands":[{"path":"cache","example":"ripr policy"},{"path":"policy","example":"ripr cache"}]}"#;
    if !(swapped.contains("\"path\":\"cache\"")
        && swapped.contains("\"example\":\"ripr cache\"")
        && swapped.contains("\"path\":\"policy\"")
        && swapped.contains("\"example\":\"ripr policy\""))
    {
        return Err("swapped-row fixture lost the independent substrings".to_string());
    }
    match discovery_rows::require_groups(swapped, &["cache", "policy"]) {
        Err(error)
            if error.contains("cache discovery row example \"ripr policy\"")
                || error.contains("policy discovery row example \"ripr cache\"") => {}
        other => {
            return Err(format!(
                "swapped discovery rows must fail the same-object check, got {other:?}"
            ));
        }
    }

    let nested_credit = r#"{"commands":[{"path":"cache","effects":{"path":"cache","example":"ripr cache"},"example":"ripr policy"}]}"#;
    match discovery_rows::require_groups(nested_credit, &["cache"]) {
        Err(error) if error.contains("cache discovery row example \"ripr policy\"") => {}
        other => {
            return Err(format!(
                "nested matching fields must not credit the parent row, got {other:?}"
            ));
        }
    }

    for (label, json, wanted) in [
        (
            "duplicate group row",
            r#"{"commands":[{"path":"cache","example":"ripr cache"},{"path":"cache","example":"ripr cache"}]}"#,
            "duplicate cache discovery rows",
        ),
        (
            "missing example",
            r#"{"commands":[{"path":"cache"}]}"#,
            "missing string example",
        ),
        (
            "missing path",
            r#"{"commands":[{"example":"ripr cache"}]}"#,
            "missing string path",
        ),
        (
            "empty commands",
            r#"{"commands":[]}"#,
            "commands array is empty",
        ),
        (
            "missing commands",
            r#"{"workflows":[]}"#,
            "missing commands array",
        ),
        (
            "truncated",
            r#"{"commands":[{"path":"cache","example":"ripr cache"}]"#,
            "expected comma or } in JSON object",
        ),
        (
            "non-string path",
            r#"{"commands":[{"path":1,"example":"ripr cache"}]}"#,
            "expected a JSON string",
        ),
        (
            "invalid skipped escape",
            r#"{"commands":[{"path":"cache","summary":"bad \q","example":"ripr cache"}]}"#,
            "unknown string escape",
        ),
    ] {
        match discovery_rows::require_groups(json, &["cache"]) {
            Err(error) if error.contains(wanted) => {}
            other => {
                return Err(format!(
                    "{label} must be rejected with {wanted:?}, got {other:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn group_help_preserves_explicit_errors_and_gate_flag_alias() -> Result<(), String> {
    in_help_workspace(|root| {
        for &group in BARE_HELP_GROUPS {
            let output = run_ripr_in(&[group, "bogus"], Some(root))?;
            assert_eq!(output.status.code(), Some(2), "{group}: {output:?}");
            assert!(output.stdout.is_empty(), "{group}: {output:?}");
            assert_contains(
                group,
                &String::from_utf8_lossy(&output.stderr),
                &format!("unknown {group} subcommand"),
            )?;
        }
        for (args, error) in [
            (["zero", "status"], "zero status requires --delta"),
            (
                ["pr-ledger", "record"],
                "pr-ledger record requires at least one",
            ),
            (
                ["pr-review", "front-panel"],
                "pr-review front-panel requires at least one",
            ),
            (
                ["coverage-grip", "frontier"],
                "coverage-grip frontier requires at least one",
            ),
            (["gate", "evaluate"], "gate evaluate requires at least one"),
            (
                ["calibrate", "cargo-mutants"],
                "calibrate cargo-mutants requires --mutants-json",
            ),
            (
                ["assistant-loop", "proof"],
                "assistant-loop proof requires at least one",
            ),
        ] {
            let output = run_ripr_in(&args, Some(root))?;
            assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
            assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
            assert_contains(args[0], &String::from_utf8_lossy(&output.stderr), error)?;
        }
        // #14086: a gate flag typo is answered from the subcommand that
        // parsed it. `gate evaluate` used to offer `gate check`'s `--base`,
        // which it rejects, and `gate check` offered nothing.
        for (args, suggestion) in [
            (["gate", "check", "--bse", "x"], Some("--base")),
            (["gate", "check", "--timeout", "5"], Some("--timeout-ms")),
            (["gate", "check", "--out-m", "x"], Some("--out-md")),
            (["gate", "check", "--pr-guidanc", "x"], None),
            (["gate", "evaluate", "--mde", "x"], Some("--mode")),
            (["gate", "evaluate", "--bse", "x"], None),
            (["gate", "evaluate", "--hed", "x"], None),
        ] {
            let output = run_ripr_in(&args, Some(root))?;
            assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
            assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            match suggestion {
                Some(flag) => assert_contains(
                    "gate flag typo",
                    &stderr,
                    &format!("Did you mean `{flag}`?"),
                )?,
                None => assert!(!stderr.contains("Did you mean"), "{args:?}: {stderr}"),
            }
        }
        let alias = run_ripr_in(&["gate", "--pr-guidance"], Some(root))?;
        let explicit = run_ripr_in(&["gate", "evaluate", "--pr-guidance"], Some(root))?;
        assert_eq!(alias.status.code(), Some(2));
        assert!(alias.stdout.is_empty());
        assert_eq!(alias.stderr, explicit.stderr);
        assert_contains(
            "gate flag alias",
            &String::from_utf8_lossy(&alias.stderr),
            "missing value for --pr-guidance",
        )?;
        Ok(())
    })
}

fn rendered_help(args: &[&str]) -> Result<String, String> {
    let output = run_ripr(args)?;
    if !output.status.success() {
        return Err(format!(
            "ripr {args:?} failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("ripr {args:?} emitted non-UTF-8 stdout: {error}"))
}

#[test]
fn workflow_help_lists_the_five_governed_identities() -> Result<(), String> {
    let stdout = rendered_help(&["help", "workflow"])?;
    for id in [
        "inspect-change",
        "guided-adoption",
        "repair-gap",
        "compose-pr-evidence",
        "adopt-ci",
    ] {
        assert_contains("`ripr help workflow`", &stdout, id)?;
    }
    assert_contains(
        "`ripr help workflow`",
        &stdout,
        "Run `ripr help workflow <name>` for one workflow's steps",
    )?;
    // The listing is guidance only: it must not silently execute anything.
    assert_contains(
        "`ripr help workflow`",
        &stdout,
        "Nothing on this screen runs a command",
    )
}

#[test]
fn workflow_help_renders_one_workflow_with_bounded_sections() -> Result<(), String> {
    let stdout = rendered_help(&["help", "workflow", "repair-gap"])?;
    for section in [
        "Workflow: repair-gap",
        "Purpose:",
        "Applies when:",
        "Commands (ordered):",
        "Result families:",
        "Artifacts:",
        "Recovery:",
        "Stop conditions:",
        "Limitations:",
    ] {
        assert_contains("`ripr help workflow repair-gap`", &stdout, section)?;
    }
    // Aliases resolve on the render path.
    assert_contains(
        "`ripr help workflow repair-gap`",
        &rendered_help(&["help", "workflow", "adoption"])?,
        "Workflow: guided-adoption",
    )?;
    Ok(())
}

/// A slip on one of `ripr help`'s own options, or a reach for a `workflow`
/// command, is answered with the route that works. `help --al` used to be
/// told to move the flag behind `check`, which has no such flag.
#[test]
fn help_route_typos_name_the_route_that_works() -> Result<(), String> {
    for (args, expected) in [
        (
            &["help", "--al"][..],
            "ripr: unknown help argument \"--al\". Did you mean `--all`? Run `ripr --help`.",
        ),
        (
            &["help", "--jsn"][..],
            "ripr: unknown help argument \"--jsn\". Did you mean `--json`? Run `ripr --help`.",
        ),
        (
            &["help", "workflows"][..],
            "ripr: unknown command \"workflows\". Did you mean `ripr help workflow`? Run `ripr --help`.",
        ),
        (
            &["workflow"][..],
            "ripr: unknown command \"workflow\". Did you mean `ripr help workflow`? Run `ripr --help`.",
        ),
        // A command typo after `help` is a help-topic refusal that keeps its
        // suggestion (#16374); a top-level flag slip keeps its own.
        (
            &["help", "chekc"][..],
            "ripr: unknown help topic \"chekc\". Did you mean `ripr help check`? Run `ripr help` to list commands, or `ripr help workflow` to list workflows.",
        ),
        (
            &["help", "--hlep"][..],
            "ripr: unknown command \"--hlep\". Did you mean `--help`? Run `ripr --help`.",
        ),
    ] {
        let output = run_ripr(args)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim_end(),
            expected,
            "{args:?}"
        );
    }
    // The suggested routes themselves succeed.
    for args in [
        &["help", "--all"][..],
        &["help", "--json"],
        &["help", "workflow"],
    ] {
        let output = run_ripr(args)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        assert!(!output.stdout.is_empty(), "{args:?} printed nothing");
    }
    Ok(())
}

#[test]
fn unknown_workflow_fails_with_a_family_distinct_from_unknown_command() -> Result<(), String> {
    let output = run_ripr(&["help", "workflow", "repar-gap"])?;
    if output.status.success() {
        return Err(format!(
            "unknown workflow exited 0\nstdout:\n{}",
            String::from_utf8_lossy(&output.stdout)
        ));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.contains("unknown workflow") {
        return Err(format!(
            "unknown workflow error missing its family marker:\n{stderr}"
        ));
    }
    if stderr.contains("unknown command") {
        return Err(format!(
            "unknown workflow error leaked the unknown-command family:\n{stderr}"
        ));
    }
    // Suggestions, when present, must come from workflow identities only and
    // must not suggest a command spelling for a workflow typo.
    if stderr.contains("repair-loop") || stderr.contains("ripr agent") {
        return Err(format!(
            "unknown workflow error suggested command machinery instead of a workflow:\n{stderr}"
        ));
    }
    Ok(())
}

#[test]
fn default_help_keeps_the_task_roles_distinct() -> Result<(), String> {
    for args in [["--help"].as_slice(), ["help"].as_slice()] {
        let stdout = normalized(&rendered_help(args)?);
        for needle in [
            "Diagnose setup ripr doctor",
            "Inspect one change ripr check",
            "Guided repo adoption ripr pilot --root .",
            "Repair a Rust gap ripr repair",
            "Repair a diff gap follow the start from ripr check, when offered",
            "Compose PR evidence ripr first-pr",
            "Adopt advisory CI ripr init --ci github",
            "ripr help --all",
            "ripr help --json",
        ] {
            assert_contains(
                "default help (`ripr --help` / `ripr help`)",
                &stdout,
                needle,
            )?;
        }
    }
    Ok(())
}

/// #9865: the first screen names the global exit vocabulary and the global
/// `-v`/`--verbose` flag. Before this block, no help surface disclosed
/// either: the exit contract lived only in docs/EXIT_CODES.md and `-v` only
/// in the `help --all` preamble.
#[test]
fn default_help_discloses_exit_codes_and_global_verbose() -> Result<(), String> {
    for args in [["--help"].as_slice(), ["help"].as_slice()] {
        let stdout = normalized(&rendered_help(args)?);
        for needle in [
            "Exit codes: 0 completed",
            "2 could not complete",
            "3 ripr declined",
            "130 interrupted",
            "https://github.com/EffortlessMetrics/ripr/blob/main/docs/EXIT_CODES.md",
            "-v, --verbose",
            "Extra pipeline diagnostics on stderr",
        ] {
            assert_contains(
                "default help (`ripr --help` / `ripr help`)",
                &stdout,
                needle,
            )?;
        }
    }
    Ok(())
}

/// #9864: per-command help renders the catalog `example` field — the same
/// string `ripr help --json` emits for the command — so a runnable
/// invocation is on the screen a new user actually reads. `check` keeps its
/// richer hand-written examples; these cover the other command families,
/// including parents (`agent`, `swarm`) and catalog-only nested paths
/// (`gate evaluate`).
#[test]
fn per_command_help_renders_the_catalog_example() -> Result<(), String> {
    for (args, example) in [
        (
            &["zero", "status", "--help"][..],
            "ripr zero status --delta target/ripr/reports/baseline-debt-delta.json",
        ),
        (
            &["cache", "export", "--help"][..],
            "ripr cache export --out NEW_DIRECTORY",
        ),
        (
            &["baseline", "diff", "--help"][..],
            "ripr baseline diff --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json",
        ),
        (&["mcp", "--help"][..], "ripr mcp --stdio"),
        (
            &["feedback", "record", "--help"][..],
            "ripr feedback record --snapshot ID --reason CODE",
        ),
        (&["status", "--help"][..], "ripr status --root ."),
        (
            &["first-pr", "--help"][..],
            "ripr first-pr --root . --base BASE --head HEAD",
        ),
        (
            &["gate", "evaluate", "--help"][..],
            "ripr gate evaluate --pr-guidance target/ripr/review/comments.json",
        ),
        (
            &["agent", "--help"][..],
            "ripr agent verify --root . --before before.json --after after.json --json",
        ),
        (
            &["swarm", "--help"][..],
            "ripr swarm ingest --root . --result target/ripr/workflow/agent-result.json",
        ),
    ] {
        let stdout = normalized(&rendered_help(args)?);
        let route = args[..args.len() - 1].join(" ");
        assert_contains(&format!("help for `ripr {route}`"), &stdout, example)?;
    }
    Ok(())
}

/// #9867: `ripr help --all <extra>` used to print the full reference and exit
/// 0 with the extra token silently discarded, so `ripr help --all check`
/// (meant `ripr help check`) produced the widest possible output with a
/// success code. The route is now as strict as `help --json`: exactly one
/// flag, and any trailing argument exits 2 naming the accepted form.
#[test]
fn help_all_rejects_trailing_arguments() -> Result<(), String> {
    for trailing in [&["check"][..], &["foo", "bar"][..]] {
        let mut argv = vec!["help", "--all"];
        argv.extend(trailing);
        let output = run_ripr(&argv)?;
        assert_eq!(output.status.code(), Some(2), "ripr {argv:?}");
        assert!(output.stdout.is_empty(), "ripr {argv:?}: {output:?}");
        assert_contains(
            "ripr help --all trailing-argument error",
            &String::from_utf8_lossy(&output.stderr),
            "usage: ripr help --all (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands",
        )?;
    }
    // The bare selector is unchanged on both spellings.
    for argv in [&["help", "--all"][..], &["--help", "--all"][..]] {
        let output = run_ripr(argv)?;
        assert!(output.status.success(), "ripr {argv:?}: {output:?}");
    }
    Ok(())
}

/// #9867: `--help --all` is a real extended-help grammar only on `check`
/// (#8163). On every other command the pair exits 2 naming the supported
/// routes, instead of printing ordinary help while silently discarding
/// `--all` — the flag can no longer lie.
#[test]
fn help_all_flag_pair_is_rejected_outside_check() -> Result<(), String> {
    for argv in [
        &["repair", "--help", "--all"][..],
        &["zero", "status", "--help", "--all"][..],
        &["agent", "brief", "--help", "--all"][..],
    ] {
        let output = run_ripr(argv)?;
        assert_eq!(output.status.code(), Some(2), "ripr {argv:?}");
        assert!(output.stdout.is_empty(), "ripr {argv:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_contains(
            &format!("extended-help rejection for `ripr {}`", argv.join(" ")),
            &stderr,
            "extended help is available via `ripr help --all`",
        )?;
        assert_contains(
            &format!("extended-help rejection for `ripr {}`", argv.join(" ")),
            &stderr,
            "`ripr check --help --all` for check",
        )?;
    }
    // `check` keeps its documented progressive-help grammar, in both
    // spellings.
    for argv in [
        &["check", "--help", "--all"][..],
        &["help", "check", "--all"][..],
    ] {
        let output = run_ripr(argv)?;
        assert!(output.status.success(), "ripr {argv:?}: {output:?}");
        assert!(!output.stdout.is_empty(), "ripr {argv:?}: {output:?}");
    }
    Ok(())
}

#[test]
fn exhaustive_help_keeps_the_same_roles_and_boundaries() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["help", "--all"])?);
    for needle in [
        "Diagnose setup ripr doctor",
        "Inspect one change ripr check",
        "Guided repo adoption ripr pilot --root .",
        "Repair a Rust gap ripr repair [<item>] | ripr continue | ripr status",
        "Repair a diff gap follow the start from ripr check, when offered",
        "Compose PR evidence ripr first-pr --root . --base BASE --head HEAD",
        "Adopt advisory CI ripr init --ci github",
        "`ripr check` is the ordinary first-value analysis; `ripr pilot` is the guided repo-adoption workflow.",
        "`ripr first-pr` and `ripr start-here` compose `target/ripr/reports/start-here.{json,md}` from existing artifacts; they do not run analysis or repair a gap.",
        "ripr help --json",
        "this route accepts no other arguments",
        "except on ripr help --json",
    ] {
        assert_contains("exhaustive help (`ripr help --all`)", &stdout, needle)?;
    }
    Ok(())
}

/// Non-public rows are visibly distinct in the exhaustive reference
/// (issue #4823): advanced rows carry an `[advanced]` line marker and the
/// compatibility alias carries `[compatibility]`, so a reader can tell the
/// primary surface from control and legacy commands without opening each
/// help page. The projection is validated against the typed tables in
/// `command_metadata::tests::human_surfaces_agree_with_the_typed_tables`.
#[test]
fn exhaustive_help_marks_non_public_rows_visibly() -> Result<(), String> {
    let rendered = rendered_help(&["help", "--all"])?;
    let stdout = normalized(&rendered);
    for needle in [
        "ripr agent repair --root PATH --seam-id ID --phase before [options] [advanced]",
        "ripr agent repair --root PATH (--attempt ID | --seam-id ID) --phase after [options] [advanced]",
        "ripr agent repair --root PATH --attempt ID --phase verify --verify-authorized --verify-authority ID [options] [advanced]",
        "ripr agent status --root PATH [--json] [options] [advanced]",
        "ripr agent start --root PATH --seam-id ID [--out PATH] [--json] [advanced]",
        "ripr agent brief --root PATH (--diff PATH|--base REV|--files PATHS|--seam-id ID) --json [options] [advanced]",
        "ripr agent packet --root PATH (--seam-id ID | --gap-ledger PATH --gap-id ID) --json [--out PATH] [advanced]",
        "ripr agent card --root PATH --seam-id ID [--json] [advanced]",
        "ripr agent verify --root PATH --before PATH --after PATH [--gap-id ID] --json [--out PATH] [advanced]",
        "ripr agent verify-execute --root PATH --packet PATH --result-json PATH --authorize [--cancel-after-ms MS] --json [advanced]",
        "ripr agent receipt --root PATH --verify-json PATH --seam-id ID --json [options] [advanced]",
        "ripr agent review-summary --root PATH [--json] [advanced]",
        "ripr start-here [same options as first-pr] [compatibility]",
    ] {
        assert_contains("exhaustive help (`ripr help --all`)", &stdout, needle)?;
    }
    // The primary public rows stay unmarked. Inspect each original rendered
    // row: a class marker anywhere on the row (not just adjacent to the
    // route) is a leak, and the canonical route must still be present.
    let rendered_rows: Vec<String> = rendered.lines().map(normalized).collect();
    for needle in [
        "ripr check [--base REV] [--worktree] [--diff PATH] [--mode draft] [--format FORMAT]",
        "ripr repair [<item>] [--root PATH]",
        "ripr continue [--attempt ID] [--root PATH]",
        "ripr status [--attempt ID] [--root PATH] [--json]",
    ] {
        let mut found = false;
        for row in &rendered_rows {
            if row.contains(needle) {
                found = true;
                for marker in ["[advanced]", "[compatibility]"] {
                    if row.contains(marker) {
                        return Err(format!(
                            "public row unexpectedly carries a class marker: {needle} {marker}"
                        ));
                    }
                }
            }
        }
        if !found {
            return Err(format!(
                "exhaustive help (`ripr help --all`) lost the canonical route `{needle}`"
            ));
        }
    }
    Ok(())
}

/// The help screens are the exhaustive reference, so a line on one is a claim
/// about what the command accepts. Each needle below was wrong against source
/// until this test existed: the repair rows printed `--phase verify` forms that
/// always fail (the verify phase refuses without `--verify-authorized` and
/// `--verify-authority`, and takes only `--attempt`), two report rows named
/// default outputs the producers never write, and four rows omitted selectors
/// the parsers accept. The negative asserts are the discriminators — they fail
/// on the exact prior wording.
#[test]
fn help_screens_state_the_surfaces_the_parsers_accept() -> Result<(), String> {
    // The default screen is a bounded first screen with a line budget
    // (`help_leads_with_a_bounded_first_screen_that_routes_onward`), so the
    // verify phase does not belong on it at all: it is reachable only for
    // trust-bound Python attempts and needs an authorization pair that would
    // not fit. Its repair teaser is before -> edit -> after, the ordinary Rust
    // path, and the full invocation lives in `help --all` and
    // `agent repair --help`.
    let default_help = normalized(&rendered_help(&["--help"])?);
    for needle in ["ripr repair [<item>]", "ripr continue"] {
        assert_contains("default help (`ripr --help`)", &default_help, needle)?;
    }
    if default_help.contains("ripr agent repair --attempt ID --phase verify") {
        return Err(
            "the bounded first screen must not print a verify invocation it cannot make runnable"
                .to_string(),
        );
    }

    let all = normalized(&rendered_help(&["help", "--all"])?);
    for needle in [
        // The verify phase takes `--attempt`, never `--seam-id`, and refuses
        // without both authorization signals.
        "ripr agent repair --root PATH --attempt ID --phase verify --verify-authorized --verify-authority ID",
        "ripr agent repair --root PATH (--attempt ID | --seam-id ID) --phase after",
        // `gate evaluate --help` lists four modes; this screen listed two.
        "--mode visible-only|acknowledgeable|baseline-check|calibrated-gate",
        // Selectors the parsers accept that this screen did not name.
        "ripr reports gap-ledger (--records PATH | --repo-exposure PATH | --check-output PATH)",
        "ripr agent packet --root PATH (--seam-id ID | --gap-ledger PATH --gap-id ID) --json",
        "--gap CANONICAL_GAP_ID --gap-ledger PATH",
        // `ripr mcp --help` states `--stdio` is optional and the default.
        "ripr mcp [--stdio] [--root PATH]",
    ] {
        assert_contains("exhaustive help (`ripr help --all`)", &all, needle)?;
    }

    // Producer defaults moved out of the overview to the leaf help, from
    // typescript_limitations.rs and typescript_false_actionable.rs.
    for (command, default) in [
        (
            "ts-limitations",
            "target/ripr/reports/typescript-limitations.json",
        ),
        (
            "ts-false-actionable",
            "target/ripr/reports/typescript-false-actionable-audit.json",
        ),
    ] {
        let leaf = normalized(&rendered_help(&["reports", command, "--help"])?);
        assert_contains(&format!("`ripr reports {command} --help`"), &leaf, default)?;
    }

    // Discriminators. The `Repair a Rust gap` role line is the task-first
    // alternation `repair | continue | status`: it names the ordinary
    // commands rather than the internal phase vocabulary, and
    // `default_help_keeps_the_task_roles_distinct` pins it as role
    // vocabulary.
    for (surface, text, stale) in [
        (
            "exhaustive help",
            &all,
            "ripr agent repair --root . --seam-id ID --phase before|after|verify",
        ),
        (
            "exhaustive help",
            &all,
            "target/ripr/reports/ts-limitations.json",
        ),
        (
            "exhaustive help",
            &all,
            "target/ripr/reports/ts-false-actionable.json",
        ),
        (
            "exhaustive help",
            &all,
            "--mode visible-only|acknowledgeable]",
        ),
        ("exhaustive help", &all, "ripr mcp --stdio [--root PATH]"),
    ] {
        if text.contains(stale) {
            return Err(format!("{surface} still prints the stale form `{stale}`"));
        }
    }
    Ok(())
}

/// #7450: `--help` must name how to produce the cargo-mutants artifacts the
/// importer consumes. The option one-liner naming `outcomes.json` is not
/// enough; a reader still cannot install, run, or point at `mutants.out`.
#[test]
fn calibrate_help_names_how_to_produce_the_imported_artifacts() -> Result<(), String> {
    let help = normalized(&rendered_help(&["calibrate", "cargo-mutants", "--help"])?);
    for needle in [
        "Producing the input:",
        "cargo install cargo-mutants --locked",
        "cargo mutants",
        "mutants.out",
        "27.1.0",
        "calibration fixtures",
        "runtime-mutants.json",
    ] {
        assert_contains(
            "calibrate help (`ripr calibrate cargo-mutants --help`)",
            &help,
            needle,
        )?;
    }
    if help.contains("It does not run mutation testing") {
        return Ok(());
    }
    Err("calibrate help producer recipe must keep the existing non-runner bound".to_string())
}

/// #7451: `--help` must say that a mutants.json-only import counts
/// unexecuted candidates in matched_total. Naming mutants.json as a valid
/// path is not the denominator caveat.
#[test]
fn calibrate_help_discloses_mutants_json_only_denominator() -> Result<(), String> {
    let help = normalized(&rendered_help(&["calibrate", "cargo-mutants", "--help"])?);
    for needle in [
        "mutants.json-only import counts unexecuted candidates in matched_total",
        "no runtime observation",
        "no_runtime_data",
        "Pass outcomes.json",
    ] {
        assert_contains(
            "calibrate help (`ripr calibrate cargo-mutants --help`)",
            &help,
            needle,
        )?;
    }
    Ok(())
}

/// #7202 drift guard. `ripr outcome --help` must describe the canonical-gap
/// refusal as it is enforced: Rust `ripr check --json` findings carry
/// `canonical_gap_id` and are compared by it, and the refusal keys on
/// findings that lack one. The help once claimed Rust check JSON "is refused
/// rather than compared" outright, sending agents down a needless
/// `repo-exposure-json` detour for a path that already worked.
#[test]
fn outcome_help_matches_the_enforced_canonical_gap_contract() -> Result<(), String> {
    let help = normalized(&rendered_help(&["outcome", "--help"])?);
    assert_contains(
        "outcome help (`ripr outcome --help`)",
        &help,
        "Rust `ripr check --json` findings carry canonical_gap_id and are compared by it",
    )?;
    assert_contains(
        "outcome help (`ripr outcome --help`)",
        &help,
        "Check output whose findings carry no canonical_gap_id is refused rather than compared",
    )?;
    if help.contains("no canonical_gap_id (Rust") {
        return Err(
            "outcome help claims Rust check JSON findings lack canonical_gap_id; they carry \
             it and are compared by it (#7202)"
                .to_string(),
        );
    }
    Ok(())
}

/// #9033: `--phase before` resolves a `ripr check` finding ID, so neither the
/// group help nor the missing-`--seam-id` refusal may say those IDs are not
/// seam IDs, and the group help points a newcomer at `ripr repair` first.
#[test]
fn agent_help_and_missing_seam_refusal_agree_that_finding_ids_resolve() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["agent", "--help"])?);
    assert_contains(
        "agent help",
        &stdout,
        "Repair path (start here): ripr repair [<item>] # edit one focused test ripr continue The same transaction with explicit phases:",
    )?;
    assert_contains(
        "agent help",
        &stdout,
        "`--phase before` also accepts a `ripr check` finding ID (`probe:...` or `repo-probe:...`)",
    )?;
    if stdout.contains("are not seam IDs") {
        return Err("agent help still says finding IDs are not seam IDs".to_string());
    }
    // The inspect-change catalog entry carries the same claim in its repair
    // handoff step and stop condition.
    let catalog = normalized(&rendered_help(&["help", "workflow", "inspect-change"])?);
    assert_contains(
        "inspect-change workflow",
        &catalog,
        "`ripr repair` also accepts a probe: finding ID, a canonical gap ID or a file:line naming one repair-eligible seam",
    )?;
    for stale in ["finding ID is not a seam ID", "repair refuses a probe:"] {
        if catalog.contains(stale) {
            return Err(format!(
                "inspect-change workflow still says {stale:?}: {catalog}"
            ));
        }
    }
    in_help_workspace(|root| {
        let output = run_ripr_in(
            &["agent", "repair", "--phase", "before", "--root", "."],
            Some(root),
        )?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_contains(
            "missing --seam-id refusal",
            &stderr,
            "requires --seam-id <id>",
        )?;
        assert_contains(
            "missing --seam-id refusal",
            &stderr,
            "pass a `ripr check` finding ID (`probe:...` or `repo-probe:...`)",
        )?;
        if stderr.contains("are not seam IDs") {
            return Err(format!(
                "refusal still says finding IDs are not seam IDs: {stderr}"
            ));
        }
        Ok(())
    })
}

#[test]
fn agent_help_makes_repair_primary_without_removing_control_surfaces() -> Result<(), String> {
    for args in [["agent", "--help"].as_slice(), ["agent"].as_slice()] {
        let stdout = rendered_help(args)?;
        let collapsed = normalized(&stdout);
        assert_contains("agent help", &collapsed, "Primary workflow:")?;

        assert_contains(
            "agent help",
            &collapsed,
            "repair Run the before/edit/after repair transaction and its verification phase for one gap.",
        )?;
        assert_contains(
            "agent help",
            &collapsed,
            "status Report existing agent-loop artifacts and the exact next command.",
        )?;
        let advanced = stdout
            .split("Advanced and compatibility workflows:")
            .nth(1)
            .ok_or_else(|| {
                "agent help lost the explicit advanced/compatibility boundary".to_string()
            })?;
        // Match each advanced command as the first token of a listed entry, so
        // a dropped entry cannot hide behind a substring of another command's
        // name or description (`verify` inside `verify-execute`, and so on).
        for command in [
            "start",
            "brief",
            "packet",
            "verify",
            "verify-execute",
            "receipt",
            "review-summary",
        ] {
            let listed = advanced
                .lines()
                .any(|line| line.split_whitespace().next() == Some(command));
            if !listed {
                return Err(format!(
                    "agent help lost the advanced command entry `{command}`"
                ));
            }
        }
    }
    Ok(())
}

/// The primary repair transaction has its own help surface; it must keep the
/// before/edit/after sequence and the explicit limits (no test generation, no
/// mutation execution, no merge authority) that keep the route advisory.
#[test]
fn agent_repair_help_names_the_primary_transaction_and_its_limits() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["agent", "repair", "--help"])?);
    for needle in [
        "Run the before/edit/after repair transaction and its verification phase for one named gap.",
        "ripr agent repair --seam-id ID --phase before",
        "# edit one focused test outside RIPR",
        "ripr agent repair --attempt ID --phase after",
        "--verify-authorized",
        "--verify-authority ID",
        "--verify-rollback",
        "Which phase of the repair loop to run. Defaults to `before` (start a new attempt); `after` and `verify` require an existing repair attempt.",
        "--attempt ID Select one durable repair attempt; valid for `after` and `verify` (verify accepts only `--attempt`).",
        "ripr agent repair [--root PATH] [--store PATH] --seam-id ID --phase before",
        "ripr agent repair [--root PATH] [--store PATH] (--attempt ID|--seam-id ID) --phase after",
        "ripr agent repair [--root PATH] [--store PATH] --attempt ID --phase verify",
        "--store PATH Explicit repair-attempt store, resolved against --root.",
        "The repair command does not generate or apply tests, execute mutation testing, or declare the repository safe to merge.",
        "One exception: when a seam's only tests live in one inline `#[cfg(test)]`",
        "production code outside the module stays",
        "the file must be committed before the start",
    ] {
        assert_contains(
            "agent repair help (`ripr agent repair --help`)",
            &stdout,
            needle,
        )?;
    }
    if stdout.contains("ripr agent repair [--root PATH] --attempt ID --phase verify") {
        return Err(
            "agent repair help still prints verify usage without optional [--store PATH]"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn agent_status_help_names_the_selected_store_and_exact_attempt_selection() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["agent", "status", "--help"])?);
    for needle in [
        "Usage: ripr agent status [--root PATH] [--store PATH] [--attempt ID] [--json] [--out PATH]",
        "--store PATH Explicit repair-attempt store, resolved against --root.",
        "Missing explicit stores do not fall back to the default.",
        "--attempt ID Select exactly one repair attempt by ID and report its",
        "corrupt_or_unavailable result, never as another attempt's state.",
    ] {
        assert_contains(
            "agent status help (`ripr agent status --help`)",
            &stdout,
            needle,
        )?;
    }
    Ok(())
}

/// The `help` index must route a subcommand to that subcommand's own help
/// (#4378): `ripr help agent repair` printed the parent `agent` overview
/// because the injected `--help` preceded `repair`. An unknown subcommand
/// errors instead of printing unrelated help.
#[test]
fn help_index_routes_agent_repair_to_repair_help() -> Result<(), String> {
    let via_index = rendered_help(&["help", "agent", "repair"])?;
    let direct = rendered_help(&["agent", "repair", "--help"])?;
    if via_index != direct {
        return Err(format!(
            "`ripr help agent repair` must print the same help as `ripr agent repair --help`\n\
             help index:\n{via_index}\ndirect:\n{direct}"
        ));
    }
    let unknown = run_ripr(&["help", "agent", "no-such-subcommand"])?;
    if unknown.status.success() {
        return Err(format!(
            "`ripr help agent no-such-subcommand` must fail, got stdout:\n{}",
            String::from_utf8_lossy(&unknown.stdout)
        ));
    }
    assert_contains(
        "unknown agent subcommand via help index",
        &String::from_utf8_lossy(&unknown.stderr),
        "unknown agent subcommand",
    )
}

/// `check` and `context` must say what each `--mode` value means and where
/// the full table lives (#4378), not only list the bare names. `check` reads
/// the mode table through its `--help --all` reference; `context` has no
/// extended form (#9867), so its single `--help` screen must carry the table.
#[test]
fn mode_help_names_index_scope_and_points_at_the_mode_table() -> Result<(), String> {
    for (command, help_args) in [
        ("check", ["check", "--help", "--all"].as_slice()),
        ("context", ["context", "--help"].as_slice()),
    ] {
        let help = normalized(&rendered_help(help_args)?);
        for needle in [
            "instant (changed files only, cheapest)",
            "deep and ready (whole workspace, slowest)",
            "https://github.com/EffortlessMetrics/ripr/blob/main/docs/CONFIGURATION.md#analysis-modes",
        ] {
            assert_contains(&format!("{command} --help --mode line"), &help, needle)?;
        }
    }
    Ok(())
}

/// `check --help` must teach the loader's real default-base resolution order
/// (#3885), not the old `origin/main` shorthand. `diff` resolves an omitted
/// base through the same authority (#3952), so its help states the same order.
#[test]
fn check_and_diff_help_state_the_real_base_default() -> Result<(), String> {
    let check = normalized(&rendered_help(&["check", "--help", "--all"])?);
    for needle in [
        "the local origin/HEAD ref, then origin/main, origin/master, main, and master in order",
        "when none of those resolves, the analysis does not run",
    ] {
        assert_contains("check help (`ripr check --help`)", &check, needle)?;
    }
    if check.contains("Defaults to origin/main") {
        return Err(
            "check help still teaches the origin/main default instead of the resolution order"
                .to_string(),
        );
    }
    let diff = normalized(&rendered_help(&["diff", "--help"])?);
    assert_contains(
        "diff help (`ripr diff --help`)",
        &diff,
        "the local origin/HEAD ref, then origin/main, origin/master, main, and master",
    )?;
    if diff.contains("Defaults to origin/main") {
        return Err("diff help still teaches the origin/main default".to_string());
    }
    Ok(())
}

/// #5211 direction B: `check --help` keeps every format but chooses one
/// per task, so a newcomer maps their job to a format without re-reading
/// the group list. Each task below must keep exactly its recommended path.
#[test]
fn check_help_chooses_one_format_per_task() -> Result<(), String> {
    let check = normalized(&rendered_help(&["check", "--help", "--all"])?);
    for needle in [
        "Choose by task:",
        "eye review -> human",
        "every finding with drill-in commands -> human-full",
        "machine consumer (jq, CI scripts) -> json",
        "file annotations in Actions logs -> github",
        "code scanning upload -> sarif",
        "README badge -> repo-badge-shields (repo ledger)",
        "PR/CI status badge -> badge-shields (diff)",
        "whole-repo inventory -> repo-exposure-json",
        "agent repair evidence -> agent-seam-packets-json",
    ] {
        assert_contains("check help (`ripr check --help`)", &check, needle)?;
    }
    // The chooser orients before the group list it summarizes.
    let chooser = check
        .find("Choose by task:")
        .ok_or("chooser missing from check help")?;
    let groups = check
        .find("Analysis (diff-scoped):")
        .ok_or("format groups missing from check help")?;
    if chooser > groups {
        return Err("the task chooser must precede the format groups".to_string());
    }
    // BADGE_ADOPTION.md rule 1: README badges are repo-scoped. The README
    // mapping must name only the repo format; the diff format belongs to
    // the PR/CI mapping.
    let readme = check
        .find("README badge ->")
        .ok_or("README mapping missing from the chooser")?;
    let pr = check
        .find("PR/CI status badge ->")
        .ok_or("PR/CI mapping missing from the chooser")?;
    if readme > pr {
        return Err("the README mapping must precede the PR/CI mapping".to_string());
    }
    let readme_span = &check[readme..pr];
    if !readme_span.contains("repo-badge-shields") {
        return Err("the README mapping must recommend repo-badge-shields".to_string());
    }
    if readme_span.contains("badge-shields (diff)") {
        return Err("the README mapping must not include the diff format".to_string());
    }
    // #6180: the diff-scoped badge group must not claim README status.
    if check.contains("diff-scoped, for README") {
        return Err("the diff-scoped badge group must not be labeled for README".to_string());
    }
    assert_contains(
        "check help (`ripr check --help`)",
        &check,
        "Badge (diff-scoped, for PR/CI status):",
    )?;
    Ok(())
}

#[test]
fn doc_flag_guard_rejects_removed_flags_and_accepts_prose() -> Result<(), String> {
    let mut cache = std::collections::BTreeMap::new();
    let bad = "Run `ripr check --no-such-flag` first.\n";
    let drift = undocumented_doc_flags(&[("bad.md", bad)], &mut cache, &run_ripr)?;
    if drift.len() != 1 || !drift[0].contains("bad.md:1 `ripr check --no-such-flag`") {
        return Err(format!("guard missed a removed check flag: {drift:?}"));
    }
    let sub =
        "```bash\nripr agent repair --root . \\\n  --seam-id ID --phase before --bogus\n```\n";
    let drift = undocumented_doc_flags(&[("sub.md", sub)], &mut cache, &run_ripr)?;
    if drift.len() != 1 || !drift[0].contains("`ripr agent repair --bogus`") {
        return Err(format!(
            "guard missed a continued-line subcommand flag: {drift:?}"
        ));
    }
    let quoted = "Run `ripr check --diff \"a b.patch\" --bogus`.\n";
    let drift = undocumented_doc_flags(&[("quoted.md", quoted)], &mut cache, &run_ripr)?;
    if drift.len() != 1 || !drift[0].contains("`ripr check --bogus`") {
        return Err(format!(
            "guard missed a flag after a quoted value: {drift:?}"
        ));
    }
    let good = "Use ripr check with --json, or `ripr pilot --root .`. The ripr is static; \
                cargo-ripr --x and ripr-swarm --y are not invocations.\n";
    let drift = undocumented_doc_flags(&[("good.md", good)], &mut cache, &run_ripr)?;
    if !drift.is_empty() {
        return Err(format!("guard rejected valid prose: {drift:?}"));
    }
    Ok(())
}

/// The exhaustive `check` reference must keep every option, output format and
/// environment variable by name, so a removed entry fails even when the help
/// stays long.
const CHECK_REFERENCE_OPTIONS: &[&str] = &[
    "--root",
    "--base",
    "--diff",
    "--candidate-tree",
    "--candidate-base",
    "--worktree",
    "--committed",
    "--mode",
    "--format",
    "--gap-ledger",
    "--json",
    "--no-unchanged-tests",
    "--perl-facts",
    "--suppression-policy",
    "--write-artifact",
    "--git-timeout",
    "--quiet",
    "--all",
];
const CHECK_REFERENCE_FORMATS: &[&str] = &[
    "human",
    "human-full",
    "json",
    "github",
    "sarif",
    "agent",
    "badge-json",
    "badge-shields",
    "badge-plus-json",
    "badge-plus-shields",
    "repo-seams-json",
    "repo-seams-md",
    "repo-exposure-json",
    "repo-exposure-summary-json",
    "repo-exposure-md",
    "repo-sarif",
    "repo-badge-json",
    "repo-badge-shields",
    "repo-badge-plus-json",
    "repo-badge-plus-shields",
    "agent-seam-packets-json",
];
const CHECK_REFERENCE_ENVIRONMENT: &[&str] = &[
    "RIPR_MAX_DIFF_CHANGED_LINES",
    "RIPR_MAX_DIFF_CHANGED_RUST_LINES",
    "RIPR_MAX_DIFF_CHANGED_PYTHON_LINES",
    "RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES",
    "RIPR_MAX_DIFF_INDEX_FILES",
    "RIPR_DIFF_NARROW_INDEX_FILES",
    "RIPR_DIFF_DEPENDENT_SCOPE",
    "RIPR_PARTIAL_DIFF_FILE_BUDGET",
    "RIPR_PARTIAL_DIFF_LINE_BUDGET",
    "RIPR_QUIET",
    "RIPR_PROGRESS",
    "RIPR_GIT_TIMEOUT",
    "RIPR_REPO_EXPOSURE_LATENCY_TRACE",
    "RIPR_ALLOW_REPO_PERL_EXECUTABLE",
];

/// #8158 item 2: `check --help` is one screen that still answers the first
/// questions (which base, which scope, which format, what the exit code
/// means) and points at the exhaustive reference, which stays reachable and
/// complete.
#[test]
fn check_help_is_one_screen_and_all_is_the_full_reference() -> Result<(), String> {
    let short = rendered_help(&["check", "--help"])?;
    let lines = short.lines().count();
    if lines > 35 {
        return Err(format!(
            "`ripr check --help` must fit one screen (<= 35 lines), got {lines}"
        ));
    }
    // #17342: the one screen also fits an 80-column terminal.
    if let Some(wide) = short.lines().find(|line| line.chars().count() > 80) {
        return Err(format!(
            "`ripr check --help` must fit 80 columns, got {} in {wide:?}",
            wide.chars().count()
        ));
    }
    let short = normalized(&short);
    for needle in [
        "--base REV",
        "origin/HEAD ref, then origin/main",
        "--diff PATH",
        "--worktree",
        "tracked edits (default if any)",
        "--committed",
        "committed history only",
        "--format FORMAT",
        "--json",
        "--mode MODE",
        "instant, draft (default), fast (same as draft), deep, or",
        "--root PATH",
        // #10515: discover the shipped analysis budget and recover before a
        // first run reaches it. Repo seam walks bypass that budget.
        "--timeout SECS",
        "Seconds for analysis (default 600, 0 = none; repo-wide formats ignore it)",
        "Loading the diff counts",
        "each git call has its own timeout",
        "If it times out, raise it or pass 0",
        "--quiet",
        "Hide progress lines on stderr",
        "percentage or ETA for an unknown total, nor a speed claim",
        // The completed-run and gate-blocked exit contract, sentence by sentence.
        "Exit status: 0 for a completed run, including findings that are `exposed` or weak.",
        "`unsupported_input` reports exit 2, as do usage errors.",
        "run `ripr gate evaluate` (exit 3 on `blocked`)",
        "ripr check --help --all",
    ] {
        assert_contains("`ripr check --help`", &short, needle)?;
    }
    if short.contains("3 for a completed run") {
        return Err("short check help must not give a completed run exit 3".to_string());
    }
    // Reference-only detail stays behind `--all`.
    let deep: Vec<&str> = CHECK_REFERENCE_ENVIRONMENT
        .iter()
        .copied()
        .chain([
            "--candidate-tree",
            "--suppression-policy",
            "--write-artifact",
        ])
        .chain(["--git-timeout", "--gap-ledger", "badge-shields"])
        .collect();
    for item in deep {
        if short.contains(item) {
            return Err(format!("short check help leaked reference detail {item:?}"));
        }
    }
    let full_text = rendered_help(&["check", "--help", "--all"])?;
    if full_text.lines().count() <= 150 {
        return Err("`--help --all` must be the exhaustive reference (> 150 lines)".to_string());
    }
    let full = normalized(&full_text);
    for (name, help) in [("short check help", &short), ("full check help", &full)] {
        assert_contains(
            name,
            help,
            "Rust, with Python, TypeScript and JavaScript in preview",
        )?;
        assert_contains(name, help, "ripr capabilities")?;
    }
    // Options and environment variables must be DEFINED (an entry at the start
    // of a line), not merely mentioned in another entry's prose.
    for name in CHECK_REFERENCE_OPTIONS
        .iter()
        .chain(CHECK_REFERENCE_ENVIRONMENT)
    {
        let defined = full_text.lines().any(|line| {
            line.trim_start()
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        });
        if !defined {
            return Err(format!(
                "`ripr check --help --all` has no entry defining `{name}`"
            ));
        }
    }
    for name in CHECK_REFERENCE_FORMATS {
        assert_contains("`ripr check --help --all`", &full, name)?;
    }
    // Every spelling of "help for check" agrees, and `--all` order is free.
    let help_check_all = rendered_help(&["help", "check", "--all"])?;
    let all_first = rendered_help(&["check", "--all", "--help"])?;
    if help_check_all != full_text || all_first != full_text {
        return Err(
            "`help check --all` and `check --all --help` must equal `check --help --all`"
                .to_string(),
        );
    }
    let summary = rendered_help(&["check", "--help"])?;
    if rendered_help(&["help", "check"])? != summary || rendered_help(&["check", "-h"])? != summary
    {
        return Err("`help check` and `check -h` must equal `check --help`".to_string());
    }
    // `--all` is not a general check flag: without `--help` it is an unknown
    // argument (exit 2), in the same family as any other typo.
    let bare = run_ripr(&["check", "--all"])?;
    if bare.status.code() != Some(2) {
        return Err(format!(
            "`ripr check --all` must exit 2, got {:?}",
            bare.status.code()
        ));
    }
    assert_contains(
        "`ripr check --all` stderr",
        &String::from_utf8_lossy(&bare.stderr),
        "unknown check argument \"--all\"",
    )?;
    // A mistyped advanced flag is suggested from the exhaustive reference and
    // points at it, because the summary omits that flag.
    let typo = run_ripr(&["check", "--candidate-tre"])?;
    if typo.status.code() != Some(2) {
        return Err(format!(
            "a mistyped advanced flag must exit 2, got {:?}",
            typo.status.code()
        ));
    }
    let typo_stderr = String::from_utf8_lossy(&typo.stderr).into_owned();
    assert_contains(
        "typo stderr",
        &typo_stderr,
        "Did you mean `--candidate-tree`?",
    )?;
    assert_contains(
        "typo stderr",
        &typo_stderr,
        "Run `ripr check --help --all`.",
    )?;
    Ok(())
}

/// A value consumed by an option is never the `--all` flag: `--diff --all
/// --help` names a diff file called `--all` and wants the default summary,
/// while a real trailing `--all` still selects the reference.
#[test]
fn check_help_all_is_a_parsed_flag_not_a_raw_scan() -> Result<(), String> {
    let short = rendered_help(&["check", "--help"])?;
    if rendered_help(&["check", "--diff", "--all", "--help"])? != short {
        return Err("`--diff --all --help` must print the one-screen summary".to_string());
    }
    let full = rendered_help(&["check", "--help", "--all"])?;
    if rendered_help(&["check", "--diff", "d.patch", "--help", "--all"])? != full {
        return Err("a real `--all` after other options must select the reference".to_string());
    }
    assert_contains(
        "`ripr check --help`",
        &normalized(&short),
        "walks up to the enclosing workspace or package",
    )
}

/// Help wins over later option values: a missing or invalid value after
/// `--help` must not turn the help request into a usage error.
#[test]
fn check_help_wins_over_later_option_values() -> Result<(), String> {
    let short = rendered_help(&["check", "--help"])?;
    for args in [
        &["check", "--help", "--format"][..],
        &["check", "--help", "--mode", "invalid"][..],
        &["check", "--bogus", "--help"][..],
        // Enumerated values never look like flags, so these are help requests.
        &["check", "--mode", "--help"][..],
        &["check", "--format", "-h"][..],
    ] {
        if rendered_help(args)? != short {
            return Err(format!("{args:?} must print the one-screen summary"));
        }
    }
    // A free-form value may be flag-shaped: `--diff --help` names a file called
    // `--help`, so it is not a help request.
    let diff = run_ripr(&["check", "--diff", "--help"])?;
    if diff.status.success() || String::from_utf8_lossy(&diff.stdout).contains("Common options:") {
        return Err("`check --diff --help` must treat `--help` as a diff path".to_string());
    }
    Ok(())
}
