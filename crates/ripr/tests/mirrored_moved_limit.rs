//! A moved limit asks for the same input whichever side the limit is written
//! on (#21954, #22578): for `10 <= v` moved to `12 <= v` the inputs 10 and 11
//! tell the versions apart, and a test at 12 passes on both.

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("start git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A finding's class and the first value it misses.
type Reading = (String, Option<String>);

/// What `ripr check` reads when `before` becomes `after` in `owner`, a source
/// with `CONDITION` in it, and `limit(input) == expected` is the only test.
fn readings(
    owner: &str,
    before: &str,
    after: &str,
    input: i64,
    expected: &str,
) -> Result<Vec<Reading>, String> {
    let label = format!("{owner}{before}{after}{input}");
    let label = label.bytes().fold(5381_u64, |hash, byte| {
        hash.wrapping_mul(33) ^ u64::from(byte)
    });
    let root = std::env::temp_dir().join(format!("ripr-21954-{label:x}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).map_err(|error| error.to_string())?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &owner.replace("CONDITION", before))?;
    write(
        "tests/limit.rs",
        &format!(
            "use shop::limit;\n\n#[test]\nfn at() {{\n    assert_eq!(limit({input}), {expected});\n}}\n"
        ),
    )?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", &owner.replace("CONDITION", after))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", ".", "--json"])
        .current_dir(&root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    report["findings"]
        .as_array()
        .ok_or("the report has no findings")?
        .iter()
        .map(|finding| {
            let class = finding["classification"]
                .as_str()
                .ok_or("a finding has no class")?;
            let missing = finding["activation"]["missing_discriminators"][0]["value"].as_str();
            Ok((class.to_string(), missing.map(str::to_string)))
        })
        .collect()
}

const GUARD: &str = "pub fn limit(v: i64) -> i64 {
    if CONDITION {
        return 7;
    }
    v
}
";

const RETURNED: &str = "pub fn limit(v: i64) -> bool {
    CONDITION
}
";

/// The old and the new line, in each mix of spellings.
const MOVES: [(&str, &str); 4] = [
    ("v >= 10", "v >= 12"),
    ("10 <= v", "12 <= v"),
    ("10 <= v", "v >= 12"),
    ("v >= 10", "12 <= v"),
];

fn gap_at_the_old_limit() -> Reading {
    ("weakly_exposed".to_string(), Some("v == 10".to_string()))
}

fn credited() -> Reading {
    ("exposed".to_string(), None)
}

#[test]
fn a_moved_limit_asks_for_the_input_that_tells_the_versions_apart() -> Result<(), String> {
    // 50 and the new limit give one result before and after the edit.
    for input in [50, 12] {
        for (before, after) in MOVES {
            assert_eq!(
                readings(GUARD, before, after, input, "7")?,
                [gap_at_the_old_limit()],
                "{before} -> {after} tested at {input}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_test_at_the_asked_value_is_credited() -> Result<(), String> {
    for (before, after) in MOVES {
        assert_eq!(
            readings(GUARD, before, after, 10, "10")?,
            [credited()],
            "{before} -> {after}"
        );
    }
    Ok(())
}

/// A returned comparison has two findings, its condition and its value.
#[test]
fn a_returned_comparison_reads_the_same_in_each_spelling() -> Result<(), String> {
    for (before, after) in MOVES {
        assert_eq!(
            readings(RETURNED, before, after, 12, "true")?,
            [gap_at_the_old_limit(), gap_at_the_old_limit()],
            "{before} -> {after} tested at 12"
        );
        assert_eq!(
            readings(RETURNED, before, after, 10, "false")?,
            [credited(), credited()],
            "{before} -> {after} tested at 10"
        );
    }
    Ok(())
}

/// #22578: `limit(-10)` is -10 through the guard and through the tail.
#[test]
fn an_input_where_a_negative_return_equals_the_tail_is_not_credited() -> Result<(), String> {
    let owner = GUARD.replace("return 7;", "return -10;");
    let read = readings(&owner, "v >= -10", "v >= -9", -10, "-10")?;
    assert!(
        read.iter().all(|(class, _)| class != "exposed"),
        "both versions return -10: {read:?}"
    );
    Ok(())
}
