//! Rust row evidence on the real grid-delete-none change (RIPR-SPEC-0224).
use super::{assert_success, run_command, run_git, workspace_root};
use serde_json::Value;
use std::{error::Error, fs, path::Path};

const BY_NAME: &str = "no established call path to the changed code; linked by name only";
const BY_FILE: &str = "no established call path to the changed code; linked by file location only";

fn check(root: &Path, format: &str) -> Result<String, Box<dyn Error>> {
    let args = [
        "check",
        "--root",
        ".",
        "--diff",
        "change.diff",
        "--format",
        format,
    ];
    let output = run_command(env!("CARGO_BIN_EXE_ripr"), Some(root), &args)?;
    assert_success(&output);
    Ok(String::from_utf8(output.stdout)?)
}

fn check_row(
    finding: &Value,
    human: &str,
    name: &str,
    relation: &str,
    miss: Option<(&str, &str)>,
) -> Result<(), Box<dyn Error>> {
    let rows = finding["related_tests"]
        .as_array()
        .ok_or("no related tests")?;
    let row = rows
        .iter()
        .find(|r| r["name"] == name)
        .ok_or_else(|| format!("missing JSON row {name}"))?;
    assert_eq!(row["relation_reason"], relation, "{row}");
    let marker = format!(" {name} uses ");
    let line = human
        .lines()
        .find(|line| line.trim_start().starts_with("- related test ") && line.contains(&marker))
        .ok_or_else(|| format!("missing human-full row {name}"))?;
    if let Some((token, why)) = miss {
        assert_eq!(row["miss"], token, "{row}");
        assert_eq!(row["why"], why, "{row}");
        assert!(line.ends_with(&format!("misses: {why}")), "{line}");
    } else {
        assert!(
            row.get("miss").is_none() && row.get("why").is_none(),
            "{row}"
        );
        assert_eq!(row["oracle"], "assert_eq!(stats.evictions, 1);");
        assert!(
            line.ends_with("uses strong exact value oracle: assert_eq!(stats.evictions, 1);"),
            "{line}"
        );
    }
    Ok(())
}

#[test]
fn rust_grid_rows_keep_static_reach_and_assertion_evidence_in_both_reports()
-> Result<(), Box<dyn Error>> {
    let corpus = workspace_root().join("fixtures/rust-verdict-corpus");
    let subject = corpus.join("subjects/authored-grid-delete");
    let patch = corpus.join("cases/grid-delete-none.diff");

    // #5567's entry trap showed both indirect callers enter record_eviction.
    // Their hit assertions survive deletion of the write. The reported relation
    // describes current Rust linkage (#9478). In the exposed control only the
    // smoke caller enters the writer; the same hit test is genuinely unrelated.
    for (case, before, after, class, neighbour_relation, neighbour_why) in [
        (
            "pointer",
            "stats.record_hit();",
            "let cb: fn(&mut Stats) = Stats::record_eviction;\n        cb(&mut stats);\n        stats.record_hit();",
            "static_unknown",
            "weak_token_substring",
            BY_NAME,
        ),
        (
            "module",
            "stats.record_hit();",
            "super::broker::run(&mut stats);\n        stats.record_hit();",
            "static_unknown",
            "same_test_file",
            BY_FILE,
        ),
        (
            "observed-smoke",
            "stats.record_eviction();",
            "stats.record_eviction();\n        assert_eq!(stats.evictions, 1);",
            "exposed",
            "same_test_file",
            BY_FILE,
        ),
    ] {
        let scratch = tempfile::tempdir()?;
        let root = scratch.path();
        run_git(root, &["init", "-q"])?;
        let src = root.join("src");
        fs::create_dir(&src)?;
        fs::copy(subject.join("Cargo.toml"), root.join("Cargo.toml"))?;
        let lib = src.join("lib.rs");
        fs::copy(subject.join("src/lib.rs.txt"), &lib)?;
        fs::copy(&patch, root.join("change.diff"))?;
        run_git(root, &["apply", "change.diff"])?;
        let source = fs::read_to_string(&lib)?;
        assert_eq!(source.matches(before).count(), 1, "{case} fixture anchor");
        let mut source = source.replace(before, after);
        if case == "module" {
            source.push_str("\nmod broker;\n");
            fs::write(
                src.join("broker.rs"),
                "pub(super) fn run(s: &mut super::Stats) { s.record_eviction(); }\n",
            )?;
        }
        fs::write(&lib, source)?;

        let json: Value = serde_json::from_str(&check(root, "json")?)?;
        let [finding] = json["findings"].as_array().ok_or("no findings")?.as_slice() else {
            return Err(format!("{case}: expected one grid finding").into());
        };
        assert_eq!(finding["probe"]["expression"], "self.evictions += 1");
        assert_eq!(finding["classification"], class, "{case}");
        let human = check(root, "human-full")?;
        check_row(
            finding,
            &human,
            "one_hit_counts_one",
            neighbour_relation,
            Some(("no_call_path", neighbour_why)),
        )?;
        let smoke_miss = (case != "observed-smoke").then_some(("no_assertion", "has no assertion"));
        check_row(
            finding,
            &human,
            "eviction_smoke",
            "direct_owner_call",
            smoke_miss,
        )?;
    }
    Ok(())
}
