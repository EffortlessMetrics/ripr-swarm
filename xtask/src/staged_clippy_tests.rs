use super::{
    Pass, PassFindings, Plan, Target, compiled_since, dep_info_sources, failing_findings,
    group_areas, lib_test_pass_args, other_target_args, pass_findings, staging_covers_all_targets,
    staging_wanted,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn target(kind: &str, test: bool) -> Target {
    Target {
        kinds: vec![kind.to_string()],
        test,
    }
}

/// One Cargo JSON line for an error diagnostic at `file` bytes `start..end`.
fn error_line(lint: Option<&str>, file: &str, start: u64, end: u64, text: &str) -> String {
    serde_json::json!({
        "reason": "compiler-message",
        "message": {
            "level": "error",
            "message": text,
            "code": lint.map(|code| serde_json::json!({ "code": code })),
            "rendered": format!("error: {text}\n --> {file}"),
            "spans": [{
                "file_name": file,
                "byte_start": start,
                "byte_end": end,
                "is_primary": true,
            }],
        },
    })
    .to_string()
}

/// Cargo's closing line for a lib-test unit that finished with `count` errors.
fn closing(count: usize) -> String {
    format!("error: could not compile `ripr` (lib test) due to {count} previous errors")
}

/// Whether a pass's output is refused as unreadable.
fn refused(output: &str) -> bool {
    pass_findings(output).is_err()
}

fn failed(lines: &[String]) -> Result<Option<PassFindings>, String> {
    let mut output = lines.to_vec();
    output.push(closing(lines.len()));
    pass_findings(&output.join("\n")).map(Some)
}

/// A `dead_code` line for the item named `name` at `start..end` of `SHARED`,
/// beside an owner the diagnostic marks: `(start, end, source text)`.
fn member_line(name: &str, start: u64, end: u64, owner: (u64, u64, &str)) -> String {
    let span = |start: u64, end: u64, text: &str, primary: bool| {
        serde_json::json!({
            "file_name": SHARED,
            "byte_start": start,
            "byte_end": end,
            "is_primary": primary,
            "text": [{ "text": text, "highlight_start": 1, "highlight_end": text.chars().count() + 1 }],
        })
    };
    serde_json::json!({
        "reason": "compiler-message",
        "message": {
            "level": "error",
            "message": format!("`{name}` is never used"),
            "code": { "code": "dead_code" },
            "rendered": format!("error: `{name}` is never used"),
            "spans": [span(owner.0, owner.1, owner.2, false), span(start, end, name, true)],
        },
    })
    .to_string()
}

/// A `dead_code` line for a whole item named `name`.
fn item_line(name: &str, start: u64, end: u64) -> String {
    serde_json::json!({
        "reason": "compiler-message",
        "message": {
            "level": "error",
            "message": format!("`{name}` is never used"),
            "code": { "code": "dead_code" },
            "rendered": format!("error: `{name}` is never used"),
            "spans": [{
                "file_name": SHARED, "byte_start": start, "byte_end": end, "is_primary": true,
                "text": [{ "text": name, "highlight_start": 1, "highlight_end": name.chars().count() + 1 }],
            }],
        },
    })
    .to_string()
}

fn pass(findings: Option<PassFindings>, compiled: &[&str]) -> Pass {
    Pass {
        findings,
        compiled: Some(compiled.iter().map(|file| (*file).to_string()).collect()),
    }
}

const SHARED: &str = "crates/ripr/src/testing/helpers.rs";
const GATED: &str = "crates/ripr/src/lsp/tests/open.rs";

#[test]
fn staging_is_offered_only_for_the_target_shape_it_covers() {
    let covered = [
        target("lib", true),
        target("bin", true),
        target("example", false),
        target("test", true),
        target("custom-build", false),
    ];
    assert!(staging_covers_all_targets(&covered));
    // Each of these adds or removes a unit the staged calls do not match.
    for odd in [
        target("bench", true),
        target("example", true),
        target("bin", false),
        target("lib", false),
        target("proc-macro", true),
    ] {
        let mut targets = covered.to_vec();
        targets.push(odd.clone());
        assert!(!staging_covers_all_targets(&targets), "{odd:?}");
    }
    assert!(!staging_covers_all_targets(&covered[1..]), "no library");
    assert!(
        !staging_covers_all_targets(&[target("lib", true), target("bin", true)]),
        "`--test '*'` matches nothing without an integration test"
    );
    let two_kinds = Target {
        kinds: vec!["lib".to_string(), "cdylib".to_string()],
        test: true,
    };
    assert!(!staging_covers_all_targets(&[
        two_kinds,
        target("test", true)
    ]));
}

#[test]
fn groups_are_disjoint_cover_every_area_and_balance_by_size() {
    let sizes = [("a", 90), ("b", 50), ("c", 40), ("d", 10), ("e", 10)]
        .into_iter()
        .map(|(area, size)| (area.to_string(), size))
        .collect::<BTreeMap<_, u64>>();
    let groups = group_areas(&sizes, 2);
    assert_eq!(groups, vec![vec!["a", "d"], vec!["b", "c", "e"]]);
    let all = groups.iter().flatten().cloned().collect::<Vec<_>>();
    assert_eq!(all.len(), sizes.len());
    assert_eq!(
        all.iter().collect::<BTreeSet<_>>().len(),
        sizes.len(),
        "an area in two groups would be linted twice and skipped never"
    );
    assert_eq!(group_areas(&sizes, 9).len(), 5, "no empty group");
}

#[test]
fn each_pass_skips_exactly_the_other_groups_and_keeps_usage_lints_on() {
    let plan = Plan {
        groups: vec![
            vec!["lsp".to_string()],
            vec!["output".to_string(), "cli".to_string()],
        ],
        target_dir: PathBuf::from("target"),
    };
    let root = Path::new("repo");
    let first = lib_test_pass_args(root, &plan, 0);
    let second = lib_test_pass_args(root, &plan, 1);
    let skips = |args: &[String]| {
        args.iter()
            .filter(|arg| arg.starts_with("ripr_lib_test_skip="))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        skips(&first),
        [
            "ripr_lib_test_skip=\"output\"",
            "ripr_lib_test_skip=\"cli\""
        ]
    );
    assert_eq!(skips(&second), ["ripr_lib_test_skip=\"lsp\""]);
    for args in [&first, &second] {
        let text = args.join(" ");
        assert!(text.contains("-p ripr --lib --profile test --message-format=json -- -D warnings"));
        // `ripr_lib_tests` would switch the crate's usage lints off.
        assert!(!args.iter().any(|arg| arg == "ripr_lib_tests"), "{text}");
    }
    let [built, bin_tests] = other_target_args(root);
    assert!(
        built
            .join(" ")
            .ends_with("-p ripr --lib --bins --examples --test * -- -D warnings")
    );
    assert!(
        bin_tests
            .join(" ")
            .ends_with("-p ripr --bins --profile test -- -D warnings")
    );
}

#[test]
fn a_usage_finding_counts_only_when_every_compiling_pass_reports_it() -> Result<(), String> {
    let dead = |start, end| error_line(Some("dead_code"), SHARED, start, end, "never used");
    // Reported by one pass only: the other pass's tests use the helper.
    let artifact = [
        pass(failed(&[dead(10, 20)])?, &[SHARED]),
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&artifact), Vec::<String>::new());
    // Reported by both: the whole unit reports it.
    let real = [
        pass(failed(&[dead(10, 20)])?, &[SHARED]),
        pass(failed(&[dead(10, 20)])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&real).len(), 1);
    // The other pass reports a different item of the same file: still an
    // artifact for this one.
    let other_item = [
        pass(failed(&[dead(10, 20)])?, &[SHARED]),
        pass(failed(&[dead(40, 50)])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&other_item), Vec::<String>::new());
    // The same range under another lint does not confirm it either.
    let other_lint = [
        pass(failed(&[dead(10, 20)])?, &[SHARED]),
        pass(
            failed(&[error_line(Some("unused_imports"), SHARED, 10, 20, "unused")])?,
            &[SHARED],
        ),
    ];
    assert_eq!(failing_findings(&other_lint), Vec::<String>::new());
    Ok(())
}

#[test]
fn a_usage_finding_in_a_file_only_one_pass_compiles_counts() -> Result<(), String> {
    let passes = [
        pass(
            failed(&[error_line(
                Some("unused_imports"),
                GATED,
                5,
                9,
                "unused import",
            )])?,
            &[SHARED, GATED],
        ),
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&passes).len(), 1);
    Ok(())
}

#[test]
fn a_grouped_import_counts_for_the_names_no_pass_uses() -> Result<(), String> {
    let unused = |start, end| error_line(Some("unused_imports"), SHARED, start, end, "unused");
    // One pass flags the whole `use a::{b, c};`, the other only `b`. `b` is
    // unused in both, so the finding stays.
    let shared_name = [
        pass(failed(&[unused(100, 120)])?, &[SHARED]),
        pass(failed(&[unused(108, 109)])?, &[SHARED]),
    ];
    assert_eq!(
        failing_findings(&shared_name).len(),
        1,
        "both render the same text"
    );
    // Two other passes flag `b` and `c` separately: each name is used by
    // some pass, so the whole unit reports nothing.
    let split = [
        pass(failed(&[unused(100, 120)])?, &[SHARED]),
        pass(failed(&[unused(108, 109)])?, &[SHARED]),
        pass(failed(&[unused(111, 112)])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&split), Vec::<String>::new());
    Ok(())
}

/// rustc reports an unused type once and says nothing about its members, so
/// a pass that flags the owner does not show the member in use.
#[test]
fn a_member_finding_stays_when_the_other_pass_flags_its_owner() -> Result<(), String> {
    // Pass one builds `S` and never reads the field; pass two never builds
    // `S`. The whole unit builds `S` and never reads the field.
    let field = member_line("never_read", 57, 67, (41, 42, "S"));
    let owner = item_line("S", 41, 42);
    let passes = [
        pass(failed(std::slice::from_ref(&field))?, &[SHARED]),
        pass(failed(std::slice::from_ref(&owner))?, &[SHARED]),
    ];
    assert_eq!(
        failing_findings(&passes),
        ["error: `never_read` is never used"]
    );
    // A method's diagnostic marks its `impl` header; the type is flagged at
    // its definition elsewhere, so the header's words are what ties them.
    let method = member_line("unused_m", 145, 153, (84, 99, "impl<T> Wrapper<T>"));
    let type_dead = item_line("Wrapper", 300, 307);
    let passes = [
        pass(failed(std::slice::from_ref(&method))?, &[SHARED]),
        pass(failed(&[type_dead])?, &[SHARED]),
    ];
    assert_eq!(
        failing_findings(&passes),
        ["error: `unused_m` is never used"]
    );
    // An unrelated flagged item in the other pass hides nothing: the member
    // is used there.
    let passes = [
        pass(failed(&[method, field])?, &[SHARED]),
        pass(failed(&[item_line("Wrap", 500, 504)])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&passes), Vec::<String>::new());
    // The owner alone, flagged by one pass and used by the other, is dropped.
    let passes = [pass(failed(&[owner])?, &[SHARED]), pass(None, &[SHARED])];
    assert_eq!(failing_findings(&passes), Vec::<String>::new());
    Ok(())
}

#[test]
fn places_of_one_diagnostic_are_judged_separately() -> Result<(), String> {
    // Pass one: "methods `m` and `unused_m` are never used"; pass two only
    // `unused_m`. `m` is used by pass two's tests, `unused_m` by nobody.
    let both = serde_json::json!({
        "reason": "compiler-message",
        "message": {
            "level": "error", "message": "methods `m` and `unused_m` are never used",
            "code": { "code": "dead_code" }, "rendered": "error: methods `m` and `unused_m`",
            "spans": [
                { "file_name": SHARED, "byte_start": 108, "byte_end": 109, "is_primary": true },
                { "file_name": SHARED, "byte_start": 145, "byte_end": 153, "is_primary": true },
            ],
        },
    })
    .to_string();
    let read = failed(std::slice::from_ref(&both))?;
    let one = error_line(Some("dead_code"), SHARED, 145, 153, "method `unused_m`");
    let passes = [
        pass(read.clone(), &[SHARED]),
        pass(failed(&[one])?, &[SHARED]),
    ];
    assert_eq!(
        failing_findings(&passes).len(),
        2,
        "both renderings name it"
    );
    let passes = [pass(read, &[SHARED]), pass(None, &[SHARED])];
    assert_eq!(failing_findings(&passes), Vec::<String>::new());
    Ok(())
}

#[test]
fn any_other_error_fails_whichever_pass_reports_it() -> Result<(), String> {
    let clippy = error_line(Some("clippy::needless_return"), SHARED, 1, 2, "needless");
    let compile = error_line(Some("E0433"), SHARED, 1, 2, "cannot find");
    let no_code = error_line(None, SHARED, 1, 2, "mismatched something");
    for line in [clippy, compile, no_code] {
        let passes = [pass(failed(&[line])?, &[SHARED]), pass(None, &[SHARED])];
        assert_eq!(failing_findings(&passes).len(), 1);
    }
    Ok(())
}

#[test]
fn an_unknown_file_list_keeps_the_finding() -> Result<(), String> {
    let dead = error_line(Some("dead_code"), SHARED, 10, 20, "never used");
    // The reporting pass's own list is unread: keep.
    let own_unread = [
        Pass {
            findings: failed(std::slice::from_ref(&dead))?,
            compiled: None,
        },
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&own_unread).len(), 1);
    // The reporting pass did not compile the file it names: keep.
    let foreign = [pass(failed(&[dead])?, &[GATED]), pass(None, &[SHARED])];
    assert_eq!(failing_findings(&foreign).len(), 1);
    // The silent pass's list is unread: its silence shows nothing.
    let silent_unread = [
        pass(
            failed(&[error_line(Some("dead_code"), SHARED, 10, 20, "never used")])?,
            &[SHARED],
        ),
        Pass {
            findings: None,
            compiled: None,
        },
    ];
    assert_eq!(failing_findings(&silent_unread).len(), 1);
    Ok(())
}

#[test]
fn staging_needs_a_known_low_memory_host_and_no_opt_out() {
    use std::ffi::OsStr;
    let low = Some(crate::cargo_job_cap::LOW_MEMORY_BYTES - 1);
    assert!(staging_wanted(low, None));
    assert!(staging_wanted(low, Some(OsStr::new(""))));
    assert!(staging_wanted(low, Some(OsStr::new("0"))));
    assert!(!staging_wanted(low, Some(OsStr::new("1"))));
    assert!(!staging_wanted(low, Some(OsStr::new("yes"))));
    assert!(!staging_wanted(
        Some(crate::cargo_job_cap::LOW_MEMORY_BYTES),
        None
    ));
    assert!(!staging_wanted(Some(32 << 30), None));
    assert!(
        !staging_wanted(None, None),
        "unknown memory lints the unit whole"
    );
}

#[test]
fn pass_output_is_read_from_cargo_json_lines_or_refused() -> Result<(), String> {
    let summary = serde_json::json!({
        "reason": "compiler-message",
        "message": { "level": "error", "message": "aborting due to 1 previous error",
                     "code": null, "rendered": "error: aborting", "spans": [] },
    })
    .to_string();
    let warning = serde_json::json!({
        "reason": "compiler-message",
        "message": { "level": "warning", "message": "w", "code": null, "rendered": "w", "spans": [] },
    })
    .to_string();
    let artifact = r#"{"reason":"compiler-artifact","target":{"name":"x"}}"#.to_string();
    // The runner prefixes the first stdout line with its own failure text.
    let first = format!(
        "cargo clippy failed with exit status: 101: {}",
        error_line(Some("dead_code"), SHARED, 1, 2, "never used")
    );
    let dead = error_line(Some("dead_code"), SHARED, 1, 2, "never used");
    let read = pass_findings(&[first, summary.clone(), warning, artifact, closing(1)].join("\n"))?;
    assert_eq!((read.usage.len(), read.hard.len()), (1, 0));

    // A stopped or summary-only pass names no error: it is not a clean pass.
    assert!(refused("cargo clippy failed with signal: 9"));
    assert!(refused(&[summary, closing(1)].join("\n")));
    assert!(refused("{\"reason\":\"compiler-message\",\"message\":{"));
    let truncated = format!(
        "{dead}\n[ripr-xtask: stdout drain exceeded post-kill grace (5s) for x; output truncated]\n{}",
        closing(1)
    );
    assert!(refused(&truncated));
    // A compiler stopped after it printed a finding has not printed its
    // whole list: Cargo then names no error count.
    let stopped = format!(
        "{dead}\nerror: could not compile `ripr` (lib test)\n\nCaused by:\n  process didn't exit successfully: `clippy-driver` (signal: 9, SIGKILL: kill)"
    );
    assert!(refused(&stopped));
    assert!(refused(&dead), "no closing line");
    // The printed diagnostics and Cargo's count must agree.
    assert!(refused(&[dead.clone(), closing(2)].join("\n")));
    assert!(refused(&[dead.clone(), dead, closing(1)].join("\n")));
    // A usage lint without a primary range cannot be matched: it is hard.
    let spanless = serde_json::json!({
        "reason": "compiler-message",
        "message": { "level": "error", "message": "never used", "code": { "code": "dead_code" },
                     "rendered": "error: never used", "spans": [] },
    })
    .to_string();
    let read = pass_findings(&[spanless, closing(1)].join("\n"))?;
    assert_eq!((read.usage.len(), read.hard.len()), (0, 1));
    Ok(())
}

#[test]
fn dependency_file_sources_are_read_with_escaped_spaces() {
    let text = "/t/debug/deps/libripr-1.rmeta: crates/ripr/src/lib.rs crates/ripr/src/a\\ b.rs\n\ncrates/ripr/src/lib.rs:\n";
    assert_eq!(
        dep_info_sources(text),
        ["crates/ripr/src/a b.rs", "crates/ripr/src/lib.rs"]
            .into_iter()
            .map(str::to_string)
            .collect::<BTreeSet<_>>()
    );
    assert!(dep_info_sources("").is_empty());
}

#[test]
fn the_pass_file_list_is_the_one_fresh_ripr_dependency_file() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-staged-clippy-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    let deps = root.join("debug").join("deps");
    std::fs::create_dir_all(&deps).map_err(|error| error.to_string())?;
    let before = super::pass_start(&root)?;
    let write = |name: &str, sources: &str| {
        std::fs::write(deps.join(name), format!("out.rmeta: {sources}\n"))
            .map_err(|error| error.to_string())
    };
    assert!(compiled_since(&root, before).is_err(), "nothing written");
    write("ripr-aaaa.d", "crates/ripr/src/lib.rs crates/ripr/src/x.rs")?;
    // Another target of the package and another package do not count.
    write("ripr-bbbb.d", "crates/ripr/src/main.rs")?;
    write("ripr_contract-cccc.d", "crates/ripr/src/lib.rs")?;
    let sources = compiled_since(&root, before)?;
    assert!(sources.contains("crates/ripr/src/x.rs"));
    // A file from before the pass started is not this pass's.
    assert!(compiled_since(&root, SystemTime::now() + Duration::from_secs(60)).is_err());
    write("ripr-dddd.d", "crates/ripr/src/lib.rs")?;
    assert!(compiled_since(&root, before).is_err(), "ambiguous");
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}
