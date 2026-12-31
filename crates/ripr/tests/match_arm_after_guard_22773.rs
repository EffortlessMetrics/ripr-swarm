//! #22773: the repo view (`--format repo-exposure-json`, the evidence `ripr
//! repair` and `ripr pilot` read) credits a value in a `match` arm only when a
//! test's call is read as selecting that arm. The reading gave up on every arm
//! after one with a guard, and after an unbraced `if` or `match` body without a
//! `,`, so a pinned value read `activation_unknown`.
//!
//! For each `strongly_gripped` row the test fails when the value is changed. The
//! other rows' values run under no call of the test, or are a kept limitation
//! that a comment names. Both were checked with `cargo test` on a copy.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

struct Case {
    owner: &'static str,
    /// The arms of `match k` in `fn <owner>(p: u32, k: u8) -> u32`.
    arms: &'static str,
    /// The tested call's arguments and result.
    call: (&'static str, u32),
    /// The `return` value read, and the grip class the repo view reports.
    seam: (&'static str, &'static str),
}

const CASES: &[Case] = &[
    Case {
        owner: "guarded_arm",
        arms: "        0 if p >= 100 => {\n            return 11;\n        }\n        _ => {\n            return 12;\n        }\n",
        call: ("100, 1", 12),
        seam: ("return 12", "strongly_gripped"),
    },
    Case {
        owner: "two_guarded_arms",
        arms: "        0 if p >= 100 => 21,\n        3 if p >= 100 => 22,\n        1 => {\n            return 23;\n        }\n        _ => 24,\n",
        call: ("100, 1", 23),
        seam: ("return 23", "strongly_gripped"),
    },
    Case {
        owner: "unbraced_if",
        arms: "        0 =>\n        if p >= 100 {\n            return 31;\n        } else {\n            return 32;\n        }\n        _ => {\n            return 33;\n        }\n",
        call: ("100, 1", 33),
        seam: ("return 33", "strongly_gripped"),
    },
    Case {
        owner: "unbraced_match",
        arms: "        0 => match p {\n            100 => return 41,\n            _ => return 42,\n        }\n        _ => {\n            return 43;\n        }\n",
        call: ("100, 1", 43),
        seam: ("return 43", "strongly_gripped"),
    },
    Case {
        owner: "block_then_method",
        arms: "        0 => if p >= 100 { 51u32 } else { 52 }.max(3),\n        _ => {\n            return 53;\n        }\n",
        call: ("100, 1", 53),
        seam: ("return 53", "strongly_gripped"),
    },
    // Guards are not evaluated, so an arm whose pattern matches may take the call.
    Case {
        owner: "guard_not_met",
        arms: "        1 if p >= 200 => 61,\n        _ => {\n            return 62;\n        }\n",
        call: ("100, 1", 62),
        seam: ("return 62", "activation_unknown"),
    },
    Case {
        owner: "guard_met",
        arms: "        1 if p >= 100 => 71,\n        _ => {\n            return 72;\n        }\n",
        call: ("100, 1", 71),
        seam: ("return 72", "activation_unknown"),
    },
    Case {
        owner: "guarded_binding",
        arms: "        n if n < 9 => 81,\n        _ => {\n            return 82;\n        }\n",
        call: ("100, 1", 81),
        seam: ("return 82", "activation_unknown"),
    },
    Case {
        owner: "arm_in_between",
        arms: "        0 if p >= 100 => 91,\n        1 => 92,\n        _ => {\n            return 93;\n        }\n",
        call: ("100, 1", 92),
        seam: ("return 93", "activation_unknown"),
    },
    Case {
        owner: "arm_after_unbraced_if",
        arms: "        0 =>\n        if p >= 100 {\n            return 101;\n        } else {\n            return 102;\n        }\n        1 => 103,\n        _ => {\n            return 104;\n        }\n",
        call: ("100, 1", 103),
        seam: ("return 104", "activation_unknown"),
    },
    Case {
        owner: "own_guard",
        arms: "        0 => 111,\n        1 if p >= 200 => {\n            return 112;\n        }\n        _ => 113,\n",
        call: ("100, 1", 113),
        seam: ("return 112", "activation_unknown"),
    },
];

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn repo_exposure(root: &Path) -> Result<Value, String> {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let mut library = String::new();
    for Case {
        owner,
        arms,
        call: (arguments, result),
        ..
    } in CASES
    {
        library.push_str(&format!(
            "pub fn {owner}(p: u32, k: u8) -> u32 {{\n    match k {{\n{arms}    }}\n}}\n\n"
        ));
        write(
            &root.join(format!("tests/{owner}.rs")),
            &format!(
                "use app::{owner};\n\n#[test]\nfn t() {{\n    assert_eq!({owner}({arguments}), {result});\n}}\n"
            ),
        )?;
    }
    write(&root.join("src/lib.rs"), &library)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(root)
        .args(["--mode", "draft", "--format", "repo-exposure-json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("parse repo exposure: {error}"))
}

#[test]
fn an_arm_after_a_guarded_or_unbraced_one_is_gripped_by_a_call_that_selects_it()
-> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-guarded-arm-22773-{}", std::process::id()));
    let report = repo_exposure(&root);
    let _ = std::fs::remove_dir_all(&root);
    let report = report?;
    let seams = report
        .get("seams")
        .and_then(Value::as_array)
        .ok_or("report has no seams")?;
    let mut wrong = Vec::new();
    for Case {
        owner,
        seam: (expression, expected),
        ..
    } in CASES
    {
        let grips: Vec<&str> = seams
            .iter()
            .filter(|seam| {
                let text = |name: &str| seam.get(name).and_then(Value::as_str);
                text("kind") == Some("return_value") && text("expression") == Some(expression)
            })
            .filter_map(|seam| seam.get("grip_class").and_then(Value::as_str))
            .collect();
        if grips != [*expected] {
            wrong.push(format!(
                "{owner} `{expression}`: {grips:?}, expected {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
