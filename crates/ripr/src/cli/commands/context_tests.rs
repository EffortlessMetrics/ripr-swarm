#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::super::tests::args;
use super::*;

/// #9244: the framing appears only for an interactive stdout. A piped or
/// redirected stdout (the machine contract) and `--quiet` stay silent.
#[test]
fn terminal_stdout_note_frames_json_only_for_an_interactive_stdout() {
    let note = terminal_stdout_note(true, false);
    assert!(
        matches!(note, Some(text) if text.contains("JSON") && text.contains("ripr explain")),
        "an interactive stdout must get the framing: {note:?}"
    );
    assert_eq!(terminal_stdout_note(false, false), None);
    assert_eq!(terminal_stdout_note(true, true), None);
}

#[test]
fn context_format_selection_is_consistent() -> Result<(), String> {
    let mut selected = None;
    select_context_format(&mut selected, OutputFormat::JsonCompact)?;
    select_context_format(&mut selected, OutputFormat::JsonCompact)?;
    assert!(select_context_format(&mut selected, OutputFormat::Json).is_err());
    assert_eq!(selected, Some(OutputFormat::JsonCompact));
    Ok(())
}

#[test]
fn context_rejects_invalid_max_related_tests() {
    let result = context(&args(&[
        "--at",
        "probe:file.rs:1:predicate",
        "--max-related-tests",
        "many",
    ]));
    assert!(
        matches!(result, Err(message) if message.starts_with("--max-related-tests requires a non-negative integer"))
    );
}

/// #4318 review: zero is a valid explicit per-invocation render cap (the
/// packet renders zero related tests), so it must pass parsing and fail
/// later — here on the missing root — never with the numeric-shape
/// message. The config key is the opposite contract: a zero
/// `reports.max_related_tests` now fails closed at config parse (#7353).
#[test]
fn context_accepts_zero_max_related_tests_at_parse_time() {
    let result = context(&args(&[
        "--root",
        "missing-ripr-root-for-context",
        "--at",
        "probe:file.rs:1:predicate",
        "--max-related-tests",
        "0",
    ]));
    assert!(
        matches!(
            &result,
            Err(message) if !message.contains("requires a non-negative integer")
        ),
        "zero is a valid cap and must not fail numeric parsing: {result:?}"
    );
    assert!(
        matches!(
            &result,
            Err(message) if message.contains("missing-ripr-root-for-context")
        ),
        "the accepted zero cap must reach the root-dependent failure: {result:?}"
    );
}

#[test]
fn context_requires_selector() {
    assert_eq!(
        context(&args(&[])),
        Err("missing --at or --finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string())
    );
}

#[test]
fn context_rejects_unknown_argument() {
    assert_eq!(
        context(&args(&["--unknown", "value"])),
        Err("unknown context argument \"--unknown\". Run `ripr context --help`.".to_string())
    );
}

/// Exercised through the parser, not `unknown_argument` directly: wiring
/// the help lookup is worthless if the parser never consults it, and this
/// arm previously returned a bare `format!` that bypassed the suggestion
/// helper entirely.
#[test]
fn context_suggests_the_nearest_flag_for_a_typo() {
    assert_eq!(
        context(&args(&["--fromm", "artifact.json"])),
        Err(
            "unknown context argument \"--fromm\". Did you mean `--from`? \
                 Run `ripr context --help`."
                .to_string()
        )
    );
}

/// #8745: a pasted finding id is the explain-habit follow-up, not an
/// unknown flag. `closest_flag` returns nothing for non-dash args, so the
/// generic unknown-argument arm never names `--at`. Grammar stays
/// flag-only; this arm only names the retry.
#[test]
fn context_hints_at_for_a_pasted_finding_id() {
    assert_eq!(
        context(&args(&["probe:src_lib.rs:return_value:abc123"])),
        Err(
            "unknown context argument \"probe:src_lib.rs:return_value:abc123\": \
                 `ripr context` takes the finding selector via `--at` (or `--finding`); \
                 try `ripr context --at probe:src_lib.rs:return_value:abc123`. \
                 Run `ripr context --help`."
                .to_string()
        )
    );
}

#[test]
fn context_hints_at_for_a_file_line_positional() {
    assert_eq!(
        context(&args(&["src_lib.rs:12"])),
        Err("unknown context argument \"src_lib.rs:12\": \
                 `ripr context` takes the finding selector via `--at` (or `--finding`); \
                 try `ripr context --at src_lib.rs:12`. \
                 Run `ripr context --help`."
            .to_string())
    );
}

/// `--at <id>` remains the accepted grammar. The positional hint must not
/// fire when the selector is already behind the flag.
#[test]
fn context_still_parses_at_selector() {
    let result = context(&args(&[
        "--root",
        "missing-ripr-root-for-context",
        "--at",
        "probe:src_lib.rs:return_value:abc123",
    ]));
    assert!(
        matches!(
            &result,
            Err(message)
                if !message.contains("takes the finding selector via")
                    && message.contains("missing-ripr-root-for-context")
        ),
        "`--at` must still parse the selector and reach the root-dependent failure: {result:?}"
    );
    let finding = context(&args(&[
        "--root",
        "missing-ripr-root-for-context",
        "--finding",
        "probe:src_lib.rs:return_value:abc123",
    ]));
    assert!(
        matches!(
            &finding,
            Err(message)
                if !message.contains("takes the finding selector via")
                    && message.contains("missing-ripr-root-for-context")
        ),
        "`--finding` must still parse the selector: {finding:?}"
    );
}

#[test]
fn context_requires_values_for_value_flags() {
    assert_eq!(
        context(&args(&["--at"])),
        Err("missing value for --at; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--finding"])),
        Err("missing value for --finding; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--perl-facts"])),
        Err("missing value for --perl-facts; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--suppression-policy"])),
        Err("missing value for --suppression-policy; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--path"])),
        Err("missing value for --path; pass a value right after it".to_string())
    );
    assert_eq!(
        context(&args(&["--exclude"])),
        Err("missing value for --exclude; pass a value right after it".to_string())
    );
}

/// #9340: the printed `ripr context --path/--exclude` line from a scoped
/// check must parse, and a pattern `check` would refuse must fail the
/// same way rather than as an unknown flag.
#[test]
fn context_accepts_path_and_exclude_and_rejects_a_dotdot_pattern() {
    let missing_root = context(&args(&[
        "--root",
        "missing-ripr-root-for-context-scope",
        "--path",
        "src/lib.rs",
        "--exclude",
        "generated/**",
        "--at",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(
        matches!(
            &missing_root,
            Err(message)
                if !message.contains("unknown context argument \"--path\"")
                    && !message.contains("unknown context argument \"--exclude\"")
                    && message.contains("missing-ripr-root-for-context-scope")
        ),
        "`--path`/`--exclude` must parse and reach the root-dependent failure: {missing_root:?}"
    );
    let refusal = context(&args(&[
        "--path",
        "../escape",
        "--at",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(refusal.is_err(), "dot-dot --path must fail: {refusal:?}");
    let err = refusal.err().unwrap_or_default();
    assert!(
        err.contains("--path pattern \"../escape\"") && err.contains("`..` segment"),
        "context must reuse check's pattern refusal, not an unknown-flag error: {err}"
    );
    assert!(
        !err.contains("unknown context argument"),
        "dot-dot --path must not look like an unknown flag: {err}"
    );
}

/// #4319: same parse-time `--base`+`--diff` conflict as `explain`. The
/// loader gives `--diff` precedence and never validates `--base` beside
/// it, so both flags on one command line silently analyzed the diff while
/// appearing to assert the base. The conflict fails before any pipeline
/// run and before the selector requirement. Message pinned verbatim.
#[test]
fn context_rejects_base_and_diff_together_at_parse_time() {
    let expected = Err(
        "context --base cannot be combined with --diff: --base and --diff are alternative diff sources; pass one"
            .to_string(),
    );
    assert_eq!(
        context(&args(&[
            "--diff",
            "sample.diff",
            "--base",
            "refs/heads/nope",
            "--at",
            "probe:src_lib.rs:error_path:abcd",
        ])),
        expected
    );
    assert_eq!(
        context(&args(&[
            "--base",
            "refs/heads/nope",
            "--diff",
            "sample.diff"
        ])),
        expected,
        "the conflict must not depend on flag order or selector presence"
    );
}

/// `--from` scope flags are assertions verified against the recording
/// (RIPR-SPEC-0140, `app/check_artifact.rs::verify_scope_assertions`),
/// not alternative diff sources, so the fresh-run conflict must not fire
/// on the reuse path. The parse proceeds past the gate and fails later,
/// on the missing artifact — never with the conflict message.
#[test]
fn context_keeps_base_and_diff_as_from_artifact_assertions() {
    let result = context(&args(&[
        "--from",
        "does-not-exist.json",
        "--diff",
        "sample.diff",
        "--base",
        "refs/heads/nope",
        "--at",
        "probe:src_lib.rs:error_path:abcd",
    ]));
    assert!(
        !matches!(&result, Err(message) if message.contains("cannot be combined with --diff")),
        "`--from` + `--base` + `--diff` is the reuse-verification path, not a diff-source conflict: {result:?}"
    );
}

/// #7331 review: `--from` + `--diff -` is an argv usage conflict, not an
/// artifact defect, so the CLI gate must fire before any refusal
/// envelope — and before the artifact is even read — with the exact
/// prose the smoke contract pins (empty stdout, exit 2, `pass --diff
/// <path>` guidance on stderr).
#[test]
fn context_rejects_from_with_stdin_diff_as_usage_conflict() {
    let expected = Err(
        "--from cannot be combined with --diff -: stdin cannot verify a recorded \
             diff-file identity; save stdin to a named diff file and pass --diff <path> \
             when creating and reusing the artifact"
            .to_string(),
    );
    assert_eq!(
        context(&args(&[
            "--from",
            "missing-artifact.json",
            "--diff",
            "-",
            "--at",
            "probe:src_lib.rs:error_path:abcd",
        ])),
        expected
    );
}
