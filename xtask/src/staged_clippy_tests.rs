use super::{
    Pass, PassFindings, Plan, compiled_since, dep_info_sources, file_gate, gated_files,
    group_areas, integration_tests, lib_test_pass_args, missing_default_feature, other_target_args,
    pass_findings, staging_wanted,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn target(kind: &str, test: bool) -> serde_json::Value {
    serde_json::json!({"name": kind, "kind": [kind], "test": test})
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
    format!(
        "{{\"reason\":\"build-finished\",\"success\":false}}; error: could not compile `ripr` (lib test) due to {count} previous errors"
    )
}

/// A shared helper file: `helper` holds a nested function, `E::V` a field,
/// and `Wrapper`'s method sits in an `impl` away from the type.
const SHARED_TEXT: &str = "fn helper() {\n    fn inner() {}\n}\nenum E {\n    V { first: u8, second: u8 },\n}\nfn later() {}\nstruct S {\n    never_read: u32,\n}\nstruct Wrapper<T>(T);\nimpl<T> Wrapper<T> {\n    fn unused_m(&self) {}\n}\nstruct Wrap;\n";

/// The byte range of `name` inside the first `anchor` of `SHARED_TEXT`.
fn place(anchor: &str, name: &str) -> (u64, u64) {
    let start = SHARED_TEXT
        .find(anchor)
        .and_then(|at| anchor.find(name).map(|inside| (at + inside) as u64))
        .unwrap_or(u64::MAX - 1);
    (start, start.saturating_add(name.len() as u64))
}

/// A `dead_code` line for the item `name`, found inside `anchor`.
fn dead_item(anchor: &str, name: &str) -> String {
    let (start, end) = place(anchor, name);
    item_line(name, start, end)
}

/// The findings that fail, with `SHARED_TEXT` as the shared file's source.
fn failing_findings(passes: &[Pass]) -> Vec<String> {
    super::failing_findings(passes, &|file| {
        (file == SHARED).then(|| SHARED_TEXT.to_string())
    })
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
const BELOW: &str = "crates/ripr/src/lsp/tests/open/child.rs";

#[test]
fn staging_is_offered_only_for_the_target_shape_it_covers() {
    let covered = [
        target("lib", true),
        target("bin", true),
        target("example", false),
        target("test", true),
        target("custom-build", false),
    ];
    assert_eq!(
        integration_tests(&covered, ""),
        Some(vec!["test".to_string()])
    );
    for odd in [
        target("bench", false),
        serde_json::json!({"name":"extra","kind":["example"],"test":true}),
        serde_json::json!({"name":"extra","kind":["bin"],"test":false}),
        serde_json::json!({"name":"extra","kind":["lib"],"test":false}),
        target("proc-macro", true),
        target("test", true),
        serde_json::json!({"name":"extra","kind":["lib", "cdylib"],"test":true}),
        serde_json::json!({"name":"extra","kind":["test"],"test":true,"required-features":["x"]}),
        serde_json::json!({"name":"extra","kind":["test"]}),
        serde_json::json!({"name":"extra","kind":["test",null],"test":true}),
        serde_json::json!({"name":"extra","kind":["test"],"test":"false"}),
        serde_json::json!({"kind":["test"],"test":true}),
        serde_json::json!({"name":"*","kind":["test"],"test":true}),
        serde_json::json!({"name":"--lib","kind":["test"],"test":true}),
    ] {
        let mut targets = covered.to_vec();
        targets.push(odd.clone());
        assert_eq!(integration_tests(&targets, ""), None, "{odd:?}");
    }
    for i in [0, 1, 3] {
        let mut targets = covered.to_vec();
        targets.remove(i);
        assert_eq!(
            integration_tests(&targets, ""),
            None,
            "missing {}",
            covered[i]
        );
    }
}

#[test]
fn suite_members_are_omitted_only_with_matching_manifest_evidence() {
    let manifest = r#"test = [{ name = "member", test = false }]"#;
    let targets = [
        target("lib", true),
        target("bin", true),
        serde_json::json!({"name":"suite_one","kind":["test"],"test":true}),
        serde_json::json!({"name":"member","kind":["test"],"test":false}),
    ];
    assert_eq!(
        integration_tests(&targets, manifest),
        Some(vec!["suite_one".to_string()])
    );
    assert_eq!(integration_tests(&targets[..3], manifest), None);
    let mut changed = targets.clone();
    changed[3]["test"] = serde_json::json!(true);
    assert_eq!(integration_tests(&changed, manifest), None);
    for unsupported in [
        "",
        "[invalid",
        r#"test = [{ name = "member", test = true }]"#,
        r#"test = [{ name = "other", test = false }]"#,
        r#"test = [{name = "member", test = false}, {name = "missing"}]"#,
        r#"test = [{name = "member", test = false}, {name = "member", test = false}]"#,
        r#"test = [{ name = "member", test = false, bench = true }]"#,
        "test = [{ name = 'member', test = false }]\nexample = [{ name = 'show', bench = true }]",
    ] {
        assert_eq!(
            integration_tests(&targets, unsupported),
            None,
            "{unsupported}"
        );
    }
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
        integration_tests: vec!["ordinary".to_string(), "suite_one".to_string()],
        groups: vec![
            vec!["lsp".to_string()],
            vec!["output".to_string(), "cli".to_string()],
        ],
        gates: BTreeMap::new(),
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
    let [built, bin_tests] = other_target_args(root, &plan);
    assert!(built.join(" ").ends_with(
        "-p ripr --lib --bins --examples --test ordinary --test suite_one -- -D warnings"
    ));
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
    let member = |anchor: &str, name: &str, owner_anchor: &str, owner: &str| {
        let (start, end) = place(anchor, name);
        let (owner_start, owner_end) = place(owner_anchor, owner);
        member_line(name, start, end, (owner_start, owner_end, owner))
    };
    // Pass one builds `S` and never reads the field; pass two never builds
    // `S`. The whole unit builds `S` and never reads the field.
    let field = member("never_read", "never_read", "struct S ", "S");
    let owner = dead_item("struct S ", "S");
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
    let header = "impl<T> Wrapper<T>";
    let method = member("fn unused_m", "unused_m", header, header);
    let type_dead = dead_item("struct Wrapper", "Wrapper");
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
        pass(failed(&[dead_item("struct Wrap;", "Wrap")])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&passes), Vec::<String>::new());
    // The owner alone, flagged by one pass and used by the other, is dropped.
    let passes = [pass(failed(&[owner])?, &[SHARED]), pass(None, &[SHARED])];
    assert_eq!(failing_findings(&passes), Vec::<String>::new());
    Ok(())
}

/// rustc also stays silent about what an unused item holds without marking
/// the item in the member's diagnostic: a variant's field under an unused
/// enum, an item declared inside an unused function.
#[test]
fn a_finding_stays_when_the_other_pass_flags_an_enclosing_item() -> Result<(), String> {
    let inner = || dead_item("fn inner", "inner");
    let helper = || dead_item("fn helper", "helper");
    let later = || dead_item("fn later", "later");
    let second = || dead_item("second: u8", "second");
    let first = || dead_item("first: u8", "first");
    let whole_enum = || dead_item("enum E", "E");
    assert!(place("fn inner", "inner").0 < place("fn later", "later").0);
    for (held, holder, name) in [
        (inner(), helper(), "inner"),
        (second(), whole_enum(), "second"),
    ] {
        let passes = [
            pass(failed(&[held])?, &[SHARED]),
            pass(failed(&[holder])?, &[SHARED]),
        ];
        assert_eq!(
            failing_findings(&passes),
            [format!("error: `{name}` is never used")]
        );
    }
    // An item beside it holds nothing: the place is in use in that pass.
    for (flagged, beside) in [(later(), helper()), (second(), first())] {
        let passes = [
            pass(failed(&[flagged])?, &[SHARED]),
            pass(failed(&[beside])?, &[SHARED]),
        ];
        assert_eq!(failing_findings(&passes), Vec::<String>::new());
    }
    // An item declared inside a body stays whatever the other pass says:
    // rustc is silent about it under an unused owner and under a trait
    // method of an unused type, which marks nothing this rule could read.
    for other in [Some(later()), None] {
        let silent = match other {
            Some(line) => failed(&[line])?,
            None => None,
        };
        let passes = [
            pass(failed(&[inner()])?, &[SHARED]),
            pass(silent, &[SHARED]),
        ];
        assert!(
            failing_findings(&passes).contains(&"error: `inner` is never used".to_string()),
            "{passes:?}"
        );
    }
    // A file that cannot be read settles nothing: both findings stay.
    let passes = [
        pass(failed(&[later()])?, &[SHARED]),
        pass(failed(&[helper()])?, &[SHARED]),
    ];
    assert_eq!(super::failing_findings(&passes, &|_| None).len(), 2);
    Ok(())
}

/// Code a macro made exists only in the passes that hold the macro call.
#[test]
fn macro_made_code_counts_only_for_passes_that_hold_the_call() -> Result<(), String> {
    let (start, end) = place("fn later", "later");
    let made = |call_file: &str, call_start: u64| {
        serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "level": "error", "message": "function `later` is never used",
                "code": { "code": "dead_code" }, "rendered": "error: made by a macro",
                "spans": [{
                    "file_name": SHARED, "byte_start": start, "byte_end": end, "is_primary": true,
                    "expansion": { "span": {
                        "file_name": call_file, "byte_start": call_start, "byte_end": call_start + 12,
                        "expansion": null,
                    } },
                }],
            },
        })
        .to_string()
    };
    // The call is in a gated file only the first pass holds: the second
    // pass never made the function, so its silence shows nothing.
    let gated_call = [
        pass(failed(&[made(GATED, 0)])?, &[SHARED, GATED]),
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&gated_call), ["error: made by a macro"]);
    // Both passes hold the call: the silent one uses what the macro made.
    let module_level = place("struct Wrap;", "struct").0;
    let shared_call = [
        pass(failed(&[made(SHARED, module_level)])?, &[SHARED]),
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&shared_call), Vec::<String>::new());
    // The call sits inside a function body: what it made is local to that
    // body, so the finding stays whatever the other pass says.
    let in_body = place("fn inner() {}", "fn").0;
    let body_call = [
        pass(failed(&[made(SHARED, in_body)])?, &[SHARED]),
        pass(None, &[SHARED]),
    ];
    assert_eq!(failing_findings(&body_call), ["error: made by a macro"]);
    // The macro names the owner by an argument: the other pass flags the
    // owner inside the call, which shows nothing about what the call made.
    let (call_start, call_end) = place("struct Wrap;", "struct Wrap;");
    let owner_in_call = item_line("Wrap", call_start + 7, call_end - 1);
    let argument_owner = [
        pass(failed(&[made(SHARED, call_start)])?, &[SHARED]),
        pass(failed(&[owner_in_call])?, &[SHARED]),
    ];
    assert!(
        failing_findings(&argument_owner).contains(&"error: made by a macro".to_string()),
        "{argument_owner:?}"
    );
    // The call sits inside an item with no body around it (a constant's
    // initializer, an array length): the other pass flags that item, so
    // its silence about what the call made shows nothing.
    let in_owner = place("never_read: u32", "never_read").0;
    let (owner_start, owner_end) = place("struct S {", "S");
    let enclosing_owner = [
        pass(failed(&[made(SHARED, in_owner)])?, &[SHARED]),
        pass(
            failed(&[item_line("S", owner_start, owner_end)])?,
            &[SHARED],
        ),
    ];
    assert!(
        failing_findings(&enclosing_owner).contains(&"error: made by a macro".to_string()),
        "{enclosing_owner:?}"
    );
    Ok(())
}

/// One macro called twice makes the same tokens twice. Each pass uses one
/// call's item and flags the other's at the same definition place: the
/// whole unit uses both, so neither finding confirms the other.
#[test]
fn findings_of_different_macro_calls_do_not_confirm_each_other() -> Result<(), String> {
    let (start, end) = place("fn later", "later");
    let made = |call_start: u64| {
        serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "level": "error", "message": "function `later` is never used",
                "code": { "code": "dead_code" }, "rendered": format!("error: made at {call_start}"),
                "spans": [{
                    "file_name": SHARED, "byte_start": start, "byte_end": end, "is_primary": true,
                    "expansion": { "span": {
                        "file_name": SHARED, "byte_start": call_start, "byte_end": call_start + 12,
                        "expansion": null,
                    } },
                }],
            },
        })
        .to_string()
    };
    let first_call = place("struct Wrap;", "struct").0;
    let second_call = place("struct S {", "struct").0;
    let different_calls = [
        pass(failed(&[made(first_call)])?, &[SHARED]),
        pass(failed(&[made(second_call)])?, &[SHARED]),
    ];
    assert_eq!(failing_findings(&different_calls), Vec::<String>::new());
    // The same call flagged by both passes is unused in the whole unit.
    let same_call = [
        pass(failed(&[made(first_call)])?, &[SHARED]),
        pass(failed(&[made(first_call)])?, &[SHARED]),
    ];
    assert_eq!(
        failing_findings(&same_call),
        [format!("error: made at {first_call}")]
    );
    Ok(())
}

/// A `#[path]` with `..` keeps its spelling in diagnostics and dependency
/// files; the gate map names the file plainly.
#[test]
fn a_file_has_one_name_however_its_path_is_spelled() -> Result<(), String> {
    let spelled = "crates/ripr/src/lsp/tests/sub/../open.rs";
    assert_eq!(super::normal_name(spelled), GATED);
    assert_eq!(
        super::normal_name("crates\\ripr/./src/lib.rs"),
        "crates/ripr/src/lib.rs"
    );
    assert_eq!(super::normal_name("../outside/x.rs"), "../outside/x.rs");
    assert_eq!(super::normal_name("/abs/a/../b.rs"), "/abs/b.rs");
    let sources = dep_info_sources(&format!("out.rmeta: crates/ripr/src/lib.rs {spelled}\n"));
    assert!(sources.contains(GATED), "{sources:?}");
    let read = failed(&[error_line(Some("unused_imports"), spelled, 5, 9, "unused")])?;
    // Only the first pass holds the gated file: its finding stays.
    let passes = [pass(read, &[SHARED, GATED]), pass(None, &[SHARED])];
    assert_eq!(failing_findings(&passes).len(), 1);
    Ok(())
}

/// rustc reports neither a `_`-named item nor what it holds, so no pass's
/// silence shows a place below one in use.
#[test]
fn a_finding_below_an_underscore_owner_stays() -> Result<(), String> {
    let text = "struct _Guard {\n    x: u8,\n}\nstruct Plain {\n    y: u8,\n}\n";
    let field = |needle: &str, name: &str, owner: &str| {
        let start = text.find(needle).map_or(u64::MAX - 1, |at| at as u64);
        let owner_start = text.find(owner).map_or(u64::MAX - 1, |at| at as u64);
        member_line(
            name,
            start,
            start + 1,
            (owner_start, owner_start + owner.len() as u64, owner),
        )
    };
    let judge = |line: String| -> Result<Vec<String>, String> {
        let passes = [pass(failed(&[line])?, &[SHARED]), pass(None, &[SHARED])];
        Ok(super::failing_findings(&passes, &|_| {
            Some(text.to_string())
        }))
    };
    assert_eq!(judge(field("x: u8", "x", "_Guard"))?.len(), 1);
    assert_eq!(judge(field("y: u8", "y", "Plain"))?, Vec::<String>::new());
    Ok(())
}

/// One unknown file list settles nothing, even when another pass with a
/// known list is silent.
#[test]
fn one_unknown_file_list_among_three_passes_keeps_the_finding() -> Result<(), String> {
    let dead = error_line(Some("dead_code"), SHARED, 10, 20, "never used");
    let passes = [
        pass(failed(&[dead])?, &[SHARED]),
        pass(None, &[SHARED]),
        Pass {
            findings: None,
            compiled: None,
        },
    ];
    assert_eq!(failing_findings(&passes).len(), 1);
    Ok(())
}

/// A gate's area, needed feature and relaxed flag.
type GateParts<'a> = (&'a str, Option<&'a str>, bool);

/// The area, needed feature and relaxed flag `file_gate` reads, if any.
fn gate_of(text: &str) -> Result<Option<GateParts<'_>>, String> {
    Ok(file_gate(text)?.map(|gate| (gate.area, gate.feature, gate.relaxed)))
}

#[test]
fn a_gate_is_read_in_known_forms_only() {
    let gate = "#![cfg(not(ripr_lib_test_skip = \"lsp\"))]";
    assert_eq!(
        gate_of(&format!("{gate}\nfn f() {{}}\n")),
        Ok(Some(("lsp", None, false)))
    );
    // The gate may follow comments or other inner attributes.
    assert_eq!(
        gate_of(&format!("//! doc\n\n{gate}\n")),
        Ok(Some(("lsp", None, false)))
    );
    assert_eq!(gate_of("fn f() {}\n"), Ok(None));
    // Text that only mentions the setting is not a use of it.
    assert_eq!(
        gate_of("let x = line.starts_with(\"#![cfg(not(ripr_lib_test_skip\");\n"),
        Ok(None)
    );
    // A gate may also need a feature; the plan checks that it is a default.
    assert_eq!(
        gate_of("#![cfg(all(not(ripr_lib_test_skip = \"mcp\"), feature = \"lang-rust\"))]\n"),
        Ok(Some(("mcp", Some("lang-rust"), false)))
    );
    // A file that stays in the unit with lints relaxed while its area is
    // skipped: a pass skipping the area must not count as judging it.
    let relaxed = "//! Dormant.\n#![cfg_attr(\n    any(not(test), ripr_lib_test_skip = \"go\"),\n    expect(\n        dead_code,\n        reason = \"dormant\"\n    )\n)]\nmod a;\n";
    assert_eq!(gate_of(relaxed), Ok(Some(("go", None, true))));
    // Any other use could take a file out, or quiet it, unseen: staging is
    // declined.
    for odd in [
        "#[cfg(not(ripr_lib_test_skip = \"lsp\"))]\nmod tests;\n",
        "#![cfg(all(test, not(ripr_lib_test_skip = \"lsp\")))]\n",
        "#![cfg(not(ripr_lib_test_skip=\"lsp\"))]\n",
        "#![cfg(all(not(ripr_lib_test_skip = \"mcp\"), not(feature = \"lang-rust\")))]\n",
        "#![cfg(all(not(ripr_lib_test_skip = \"mcp\"), feature = \"a\", feature = \"b\"))]\n",
        // The relaxing predicate outside an inner `cfg_attr` of a lint level.
        "#[cfg_attr(\n    any(not(test), ripr_lib_test_skip = \"go\"),\n    expect(\n",
        "#![cfg_attr(\n    any(not(test), ripr_lib_test_skip = \"go\"),\n    path = \"x.rs\"\n)]\n",
        "#![cfg_attr(\n    any(test, ripr_lib_test_skip = \"go\"),\n    expect(\n",
    ] {
        assert_eq!(gate_of(odd).ok(), None, "{odd}");
    }
    let two = format!("{gate}\n#![cfg(not(ripr_lib_test_skip = \"cli\"))]\n");
    assert_eq!(gate_of(&two).ok(), None);
    // A gated file that also relaxes lints is not a shape read here.
    assert_eq!(gate_of(&format!("{gate}\n{relaxed}")).ok(), None);
}

/// A pass that skipped an area with a lint-relaxing file would be silent
/// about that file's dead code and everything only it reaches, so such an
/// area is in no group and its test files are ordinary files of every pass.
#[test]
fn an_area_with_a_lint_relaxing_file_is_never_skipped() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-staged-pinned-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    let source = root.join("crates/ripr/src");
    std::fs::create_dir_all(source.join("go")).map_err(|error| error.to_string())?;
    let write = |name: &str, text: &str| {
        std::fs::write(source.join(name), text).map_err(|error| error.to_string())
    };
    write("lib.rs", "mod go;\n")?;
    write(
        "go/mod.rs",
        "#![cfg_attr(\n    any(not(test), ripr_lib_test_skip = \"go\"),\n    expect(\n        dead_code,\n        reason = \"dormant\"\n    )\n)]\nmod tests;\n",
    )?;
    write("go/tests.rs", "#![cfg(not(ripr_lib_test_skip = \"go\"))]\n")?;
    write(
        "lsp_tests.rs",
        "#![cfg(not(ripr_lib_test_skip = \"lsp\"))]\n",
    )?;
    write(
        "mcp_tests.rs",
        "#![cfg(all(not(ripr_lib_test_skip = \"mcp\"), feature = \"lang-rust\"))]\n",
    )?;
    let found = gated_files(&root);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let found = found?;
    let names = |areas: &[&str]| -> BTreeSet<String> {
        areas.iter().map(|area| (*area).to_string()).collect()
    };
    assert_eq!(
        found.sizes.keys().cloned().collect::<BTreeSet<_>>(),
        names(&["lsp", "mcp"]),
        "no group holds the pinned area, so no pass is given its setting"
    );
    assert_eq!(
        found.gates.keys().cloned().collect::<BTreeSet<_>>(),
        names(&[
            "crates/ripr/src/lsp_tests.rs",
            "crates/ripr/src/mcp_tests.rs"
        ]),
        "the pinned area's files stay in every pass's file list"
    );
    assert_eq!(found.features, names(&["lang-rust"]));
    Ok(())
}

#[test]
fn a_gate_on_a_feature_outside_the_defaults_is_named() {
    let needed: BTreeSet<String> = ["lang-go".to_string(), "lang-rust".to_string()]
        .into_iter()
        .collect();
    let default = |names: &[&str]| -> Vec<serde_json::Value> {
        names.iter().map(|name| serde_json::json!(name)).collect()
    };
    let both = default(&["lang-rust", "lang-go"]);
    assert_eq!(missing_default_feature(&needed, Some(&both)), None);
    // `extras` may enable it, but only a direct entry is read.
    let one = default(&["lang-rust", "extras"]);
    assert_eq!(
        missing_default_feature(&needed, Some(&one)).map(String::as_str),
        Some("lang-go")
    );
    assert_eq!(
        missing_default_feature(&needed, None).map(String::as_str),
        Some("lang-go")
    );
    assert_eq!(missing_default_feature(&BTreeSet::new(), None), None);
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
        "{dead}\n{{\"reason\":\"build-finished\",\"success\":false}}; error: could not compile `ripr` (lib test)\n\nCaused by:\n  process didn't exit successfully: `clippy-driver` (signal: 9, SIGKILL: kill)"
    );
    assert!(refused(&stopped));
    // Cargo names a count for a stopped compiler as well.
    let stopped_with_count = format!(
        "{dead}\n{}\n\nCaused by:\n  process didn't exit successfully: `clippy-driver` (signal: 9, SIGKILL: kill)",
        closing(1)
    );
    assert!(refused(&stopped_with_count));
    // The same words inside a diagnostic's source snippet are not Cargo's.
    let quoted = error_line(
        Some("dead_code"),
        SHARED,
        1,
        2,
        "process didn't exit successfully (signal: 9)",
    );
    assert!(!refused(&[quoted, closing(1)].join("\n")));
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
fn the_pass_file_list_is_the_fresh_dependency_file_less_skipped_gates() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-staged-clippy-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    let plan = Plan {
        integration_tests: vec!["ordinary".to_string(), "suite_one".to_string()],
        groups: vec![vec!["lsp".to_string()], vec!["output".to_string()]],
        gates: [(GATED.to_string(), "lsp".to_string())]
            .into_iter()
            .collect(),
        target_dir: root.clone(),
    };
    // Cargo 1.100 keeps the file beside the unit's other outputs.
    let unit = root.join("debug/build/ripr/0f46/out");
    let deps = root.join("debug/deps");
    for dir in [&unit, &deps] {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let before = super::pass_start(&root)?;
    let write = |dir: &Path, name: &str, sources: &str| {
        std::fs::write(dir.join(name), format!("out.rmeta: {sources}\n"))
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        compiled_since(&plan, 0, before).ok(),
        None,
        "nothing written"
    );
    write(
        &unit,
        "ripr-0f46.d",
        &format!("crates/ripr/src/lib.rs {SHARED} {GATED} {BELOW}"),
    )?;
    // Another target of the package and another package do not count.
    write(&unit, "ripr-bbbb.d", "crates/ripr/src/main.rs")?;
    write(&deps, "ripr_contract-cccc.d", "crates/ripr/src/lib.rs")?;
    // rustc lists a gated file it opened and left out: the pass that keeps
    // the area held it, the pass that skips the area did not.
    let kept = compiled_since(&plan, 0, before)?;
    assert!(kept.contains(GATED) && kept.contains(SHARED), "{kept:?}");
    let skipped = compiled_since(&plan, 1, before)?;
    assert!(
        !skipped.contains(GATED) && skipped.contains(SHARED),
        "{skipped:?}"
    );
    // A module file below the gated file is listed when something only
    // reads it (`include_str!`): the skipping pass did not lint it.
    assert!(
        kept.contains(BELOW) && !skipped.contains(BELOW),
        "{skipped:?}"
    );
    // A file from before the pass started is not this pass's.
    let later = SystemTime::now() + Duration::from_secs(60);
    assert_eq!(compiled_since(&plan, 0, later).ok(), None);
    // The older layout is read too, and two candidates settle nothing.
    write(&deps, "ripr-dddd.d", "crates/ripr/src/lib.rs")?;
    assert_eq!(compiled_since(&plan, 0, before).ok(), None, "ambiguous");
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}
