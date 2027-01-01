//! #5040: a test under a rebound async harness starts no repair and earns no
//! gap or "add an assertion" advice on any repo-seam surface, while a real
//! harness and an ordinary test beside a rebound one keep the ordinary result.

use super::{Scratch, run};
use serde_json::Value;
use std::path::Path;

const REAL: &str = "tokio = { version = \"1\", features = [\"macros\", \"rt\"] }";
const RENAMED: &str = "tokio = { package = \"faketokio\", version = \"1\" }";

/// Wording that tells a reader to write or strengthen a test.
const ADVICE: [&str; 7] = [
    "add a discriminating assertion",
    "add an exact",
    "add a focused test",
    "add a test",
    "strengthen",
    "assert across",
    "assert the exact",
];

const BOUNDARY: &str = "pub fn fetch_limit(capacity: i32, threshold: i32) -> i32 {\n    if capacity >= threshold { capacity - 10 } else { capacity }\n}\n";
const BOUNDARY_TEST: &str = "use demo::*;\n\n#[tokio::test]\nasync fn above() {\n    assert_eq!(fetch_limit(60, 50), 50);\n}\n";
const FIELDS: &str = "pub struct Quote { pub total: i32, pub tag: i32 }\npub fn quote(amount: i32) -> Quote {\n    Quote { total: amount * 2, tag: 7 }\n}\n";
const FIELDS_TEST: &str = "use demo::*;\n\n#[tokio::test]\nasync fn quotes() {\n    let q = quote(5);\n    assert!(q.total > 0);\n}\n";
const WRITE: &str = "pub struct Counter {\n    pub count: u32,\n    pub other: u32,\n}\n\nimpl Counter {\n    pub fn new() -> Self {\n        Counter { count: 0, other: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count = 2;\n    }\n}\n";
const WRITE_TEST: &str = "use demo::*;\n\n#[tokio::test]\nasync fn bumps() {\n    let mut c = Counter::new();\n    c.bump();\n    assert!(c.count > 0);\n}\n";
const RETURNED: &str = "pub fn total(a: i32) -> i32 {\n    a * 3\n}\n";
const RETURNED_TEST: &str =
    "use demo::*;\n\n#[tokio::test]\nasync fn harnessed() {\n    assert!(total(2) > 0);\n}\n";

fn workspace(dependency: &str, lib: &str, tests: &[&str]) -> Result<Scratch, String> {
    let scratch = Scratch::create()?;
    let write = |file: &str, text: &str| {
        std::fs::write(scratch.0.join(file), text).map_err(|error| format!("{file}: {error}"))
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir(scratch.0.join(directory)).map_err(|error| error.to_string())?;
    }
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\n{dependency}\n"
        ),
    )?;
    write(".gitignore", "/target/\nCargo.lock\n")?;
    write("src/lib.rs", lib)?;
    for (index, test) in tests.iter().enumerate() {
        write(&format!("tests/t{index}.rs"), test)?;
    }
    git(&scratch.0, &["init", "-q"])?;
    commit(&scratch.0)?;
    Ok(scratch)
}

fn git(root: &Path, arguments: &[&str]) -> Result<(), String> {
    let mut all = vec!["-C".as_ref(), root.as_os_str()];
    all.extend(
        ["-c", "user.email=a@b", "-c", "user.name=a"]
            .iter()
            .chain(arguments)
            .map(std::ffi::OsStr::new),
    );
    let output = run(Path::new("git"), &all)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

fn commit(root: &Path) -> Result<(), String> {
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-qm", "state"])
}

/// `ripr <arguments> --root <root>`: the exit code, stdout and stderr.
fn ripr(root: &Path, arguments: &[&str]) -> Result<(Option<i32>, String, String), String> {
    let mut all: Vec<&std::ffi::OsStr> = arguments.iter().map(std::ffi::OsStr::new).collect();
    all.extend(["--root".as_ref(), root.as_os_str()]);
    let output = run(Path::new(env!("CARGO_BIN_EXE_ripr")), &all)?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

fn render(root: &Path, format: &str) -> Result<String, String> {
    let (code, stdout, stderr) = ripr(root, &["check", "--format", format])?;
    if code == Some(0) {
        Ok(stdout)
    } else {
        Err(format!("{format}: {code:?}: {stderr}"))
    }
}

fn json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| format!("{error}: {text}"))
}

fn items<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value[key]
        .as_array()
        .ok_or_else(|| format!("no `{key}` array: {value}"))
}

/// The seam whose changed expression is `expression`, and its repair card.
fn seam_and_card(root: &Path, expression: &str) -> Result<(Value, Value), String> {
    let report = json(&render(root, "repo-exposure-json")?)?;
    let seam = items(&report, "seams")?
        .iter()
        .find(|seam| seam["expression"] == expression)
        .ok_or_else(|| format!("no `{expression}` seam: {report}"))?
        .clone();
    let id = seam["seam_id"].as_str().ok_or("seam id")?;
    let (code, stdout, stderr) = ripr(root, &["agent", "card", "--seam-id", id, "--json"])?;
    if code != Some(0) {
        return Err(format!("card: {code:?}: {stderr}"));
    }
    Ok((seam, json(&stdout)?))
}

fn assert_no_advice(label: &str, text: &str) {
    let lower = text.to_lowercase();
    for advice in ADVICE {
        assert!(!lower.contains(advice), "{label}: `{advice}` in {text}");
    }
}

/// Every seam is an unresolved `opaque` one, and neither the packets nor the
/// SARIF results nor the Markdown report advise a test change.
fn assert_withheld(label: &str, root: &Path) -> Result<(), String> {
    let report = json(&render(root, "repo-exposure-json")?)?;
    let seams = items(&report, "seams")?;
    assert!(!seams.is_empty(), "{label}: {report}");
    for seam in seams {
        assert_eq!(seam["grip_class"], "opaque", "{label}: {seam}");
        assert_eq!(
            seam["missing_discriminators"],
            Value::Array(Vec::new()),
            "{label}: {seam}"
        );
        let id = seam["seam_id"].as_str().ok_or("seam id")?;
        let (_, card, _) = ripr(root, &["agent", "card", "--seam-id", id, "--json"])?;
        let card = json(&card)?;
        // With no admitted test target the card refuses to name the gap.
        assert_eq!(
            card["error"]["kind"], "identity_unnameable",
            "{label}: {card}"
        );
    }
    assert_no_advice(label, &render(root, "repo-exposure-md")?);
    let packets = render(root, "agent-seam-packets-json")?;
    assert_no_advice(label, &packets);
    for packet in items(&json(&packets)?, "packets")? {
        assert_eq!(
            packet["task"], "inspect_static_limitation",
            "{label}: {packet}"
        );
    }
    let sarif = json(&render(root, "repo-sarif")?)?;
    let run = &sarif["runs"][0];
    let results = items(run, "results")?;
    assert_eq!(results.len(), seams.len(), "{label}: {sarif}");
    let rules = items(&run["tool"]["driver"], "rules")?;
    for result in results {
        assert_eq!(result["ruleId"], "ripr.seam.opaque", "{label}: {result}");
        assert_no_advice(label, &result.to_string());
        let rule = rules
            .iter()
            .find(|rule| rule["id"] == result["ruleId"])
            .ok_or("opaque rule")?;
        assert_no_advice(label, &rule.to_string());
    }
    Ok(())
}

#[test]
fn a_rebound_harness_starts_no_repair_from_any_raw_assertion_fact() -> Result<(), String> {
    // (lib, test, changed expression, the real control's class and readiness)
    for (lib, test, expression, class, ready) in [
        // Activation's boundary facts.
        (
            BOUNDARY,
            BOUNDARY_TEST,
            "capacity >= threshold",
            "weakly_gripped",
            true,
        ),
        // `missing_field_value_facts`.
        (
            FIELDS,
            FIELDS_TEST,
            "total: amount * 2",
            "weakly_gripped",
            true,
        ),
        // A written field read weakly; no start under any `async` test today.
        (WRITE, WRITE_TEST, "self.count = 2", "weakly_gripped", false),
    ] {
        let renamed = workspace(RENAMED, lib, &[test])?;
        assert_withheld(expression, &renamed.0)?;
        let real = workspace(REAL, lib, &[test])?;
        let (seam, card) = seam_and_card(&real.0, expression)?;
        assert_eq!(seam["grip_class"], class, "{seam}");
        assert_eq!(card["readiness"]["repair_ready"], ready, "{card}");
    }
    Ok(())
}

#[test]
fn an_ordinary_test_beside_a_rebound_one_keeps_the_ordinary_repair() -> Result<(), String> {
    let plain_boundary = "use demo::*;\n\n#[test]\nfn plain_above() {\n    assert_eq!(fetch_limit(70, 50), 60);\n}\n";
    let plain_returned =
        "use demo::*;\n\n#[test]\nfn plain_total() {\n    assert!(total(2) > 0);\n}\n";
    for (lib, harnessed, plain, expression) in [
        (
            BOUNDARY,
            BOUNDARY_TEST,
            plain_boundary,
            "capacity >= threshold",
        ),
        // The return-value start reads raw test summaries of its own.
        (RETURNED, RETURNED_TEST, plain_returned, "a * 3"),
    ] {
        let mut seen = Vec::new();
        for dependency in [REAL, RENAMED] {
            let mixed = workspace(dependency, lib, &[harnessed, plain])?;
            let (seam, card) = seam_and_card(&mixed.0, expression)?;
            assert_eq!(card["readiness"]["repair_ready"], true, "{card}");
            if dependency == RENAMED {
                assert_eq!(card["selected_target"]["file"], "tests/t1.rs", "{card}");
            }
            seen.push(seam["grip_class"].clone());
        }
        assert_eq!(seen[0], seen[1], "{expression}: the ordinary class");
    }
    Ok(())
}

#[test]
fn the_gate_blocks_the_real_harness_gap_and_not_the_rebound_one() -> Result<(), String> {
    for (dependency, blocks) in [(REAL, true), (RENAMED, false)] {
        let subject = workspace(dependency, BOUNDARY, &[BOUNDARY_TEST])?;
        let changed = BOUNDARY.replace("capacity >= threshold", "capacity > threshold");
        std::fs::write(subject.0.join("src/lib.rs"), changed).map_err(|error| error.to_string())?;
        commit(&subject.0)?;
        let (code, stdout, stderr) = ripr(&subject.0, &["gate", "check", "--base", "HEAD~1"])?;
        assert_eq!(
            code,
            Some(if blocks { 3 } else { 0 }),
            "{dependency}: {stdout}{stderr}"
        );
        if blocks {
            continue;
        }
        assert_no_advice("gate output", &format!("{stdout}{stderr}"));
        for file in [
            "review/comments.json",
            "review/comments.md",
            "reports/gate-decision.json",
            "reports/gate-decision.md",
        ] {
            let text = std::fs::read_to_string(subject.0.join("target/ripr").join(file))
                .map_err(|error| format!("{file}: {error}"))?;
            assert_no_advice(file, &text);
        }
    }
    Ok(())
}

#[test]
fn a_rebound_test_with_no_assertion_to_withhold_keeps_its_ordinary_row() -> Result<(), String> {
    let smoke = BOUNDARY_TEST.replace(
        "assert_eq!(fetch_limit(60, 50), 50);",
        "let _ = fetch_limit(60, 50);",
    );
    let subject = workspace(RENAMED, BOUNDARY, &[&smoke])?;
    let report = render(&subject.0, "repo-exposure-json")?;
    assert!(!report.contains("oracle not credited"), "{report}");
    Ok(())
}
