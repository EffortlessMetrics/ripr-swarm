//! #20682: the repo-wide seam view (`--format repo-exposure-json`, the
//! evidence `ripr repair` and `ripr pilot` read) credits a value returned in
//! one `if` branch only when a test's call takes that branch. It read that
//! from a bare `owner(..)` call alone, so a call spelled through the package
//! (`app::cut(100)`), or one passing `true` or `false`, kept
//! `strongly_gripped` for the branch it never enters.
//!
//! Every case is one owner and one integration test file of a single
//! package. The "other branch" tests pass whether the seam's value is right
//! or wrong; the "reaching" ones do not.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

struct Case {
    owner: &'static str,
    source: &'static str,
    test: &'static str,
    /// (seam value, whether the test notices a change to it)
    seams: &'static [(&'static str, bool)],
}

const CASES: &[Case] = &[
    Case {
        owner: "root_path",
        source: "pub fn root_path(price: u32) -> u32 {\n    if price >= 100 {\n        11\n    } else {\n        12\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::root_path(100), 11);\n}\n",
        seams: &[("11", true), ("12", false)],
    },
    Case {
        owner: "both_branches",
        source: "pub fn both_branches(price: u32) -> u32 {\n    if price >= 100 {\n        21\n    } else {\n        22\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::both_branches(100), 21);\n    assert_eq!(app::both_branches(99), 22);\n}\n",
        seams: &[("21", true), ("22", true)],
    },
    Case {
        owner: "let_bound",
        source: "pub fn let_bound(price: u32) -> u32 {\n    if price >= 100 {\n        31\n    } else {\n        32\n    }\n}\n",
        test: "#[test]\nfn t() {\n    let got = app::let_bound(5);\n    assert_eq!(got, 32);\n}\n",
        seams: &[("31", false), ("32", true)],
    },
    Case {
        owner: "early_return",
        source: "pub fn early_return(price: u32) -> u32 {\n    if price >= 100 {\n        return 41;\n    }\n    42\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::early_return(5), 42);\n}\n",
        seams: &[("return 41", false), ("42", true)],
    },
    Case {
        owner: "module_path",
        source: "pub mod fees {\n    pub fn module_path(price: u32) -> u32 {\n        if price >= 100 {\n            51\n        } else {\n            52\n        }\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::fees::module_path(100), 51);\n}\n",
        seams: &[("51", true), ("52", false)],
    },
    Case {
        owner: "flag_path",
        source: "pub fn flag_path(price: u32, flag: bool) -> u32 {\n    if flag || price >= 100 {\n        61\n    } else {\n        62\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::flag_path(100, true), 61);\n}\n",
        seams: &[("61", true), ("62", false)],
    },
    Case {
        owner: "flag_bare",
        source: "pub fn flag_bare(price: u32, flag: bool) -> u32 {\n    if flag && price >= 100 {\n        71\n    } else {\n        72\n    }\n}\n",
        test: "use app::flag_bare;\n\n#[test]\nfn t() {\n    assert_eq!(flag_bare(100, false), 72);\n}\n",
        seams: &[("71", false), ("72", true)],
    },
    Case {
        owner: "flag_negated",
        source: "pub fn flag_negated(flag: bool) -> u32 {\n    if !flag {\n        81\n    } else {\n        82\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::flag_negated(true), 82);\n}\n",
        seams: &[("81", false), ("82", true)],
    },
    // A rebound flag is not the test's argument, so the call may enter
    // either branch and the credit stays.
    Case {
        owner: "flag_rebound",
        source: "pub fn flag_rebound(flag: bool) -> u32 {\n    let flag = !flag;\n    if flag {\n        91\n    } else {\n        92\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::flag_rebound(false), 91);\n}\n",
        seams: &[("91", true)],
    },
    // A method may change the flag through `&mut self`.
    Case {
        owner: "flag_flipped",
        source: "pub trait Flip {\n    fn flip(&mut self);\n}\n\nimpl Flip for bool {\n    fn flip(&mut self) {\n        *self = !*self;\n    }\n}\n\npub fn flag_flipped(mut flag: bool) -> u32 {\n    flag.flip();\n    if flag {\n        101\n    } else {\n        102\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::flag_flipped(false), 101);\n}\n",
        seams: &[("101", true)],
    },
    Case {
        owner: "flag_flipped_in_parens",
        source: "pub fn flag_flipped_in_parens(mut flag: bool) -> u32 {\n    (flag).flip();\n    if flag {\n        111\n    } else {\n        112\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::flag_flipped_in_parens(false), 111);\n}\n",
        seams: &[("111", true)],
    },
    // The owner calls itself with another argument, so the test's call may
    // enter the branch its own argument does not take.
    Case {
        owner: "recursive",
        source: "pub fn recursive(price: u32) -> u32 {\n    if price >= 100 {\n        return 121;\n    }\n    if price > 5 {\n        return recursive(price + 100);\n    }\n    122\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::recursive(50), 121);\n}\n",
        seams: &[("return 121", true)],
    },
    Case {
        owner: "recursive_else",
        source: "pub fn recursive_else(flag: bool) -> u32 {\n    if flag {\n        131\n    } else {\n        self::recursive_else(true)\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::recursive_else(false), 131);\n}\n",
        seams: &[("131", true)],
    },
    // A local that shares the owner's name is not a call.
    Case {
        owner: "shared_name",
        source: "pub fn shared_name(price: u32) -> u32 {\n    let shared_name = 1;\n    if price >= 100 {\n        141 + shared_name\n    } else {\n        142\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::shared_name(5), 142);\n}\n",
        seams: &[("141 + shared_name", false), ("142", true)],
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
    let library: Vec<&str> = CASES.iter().map(|case| case.source).collect();
    write(&root.join("src/lib.rs"), &library.join("\n"))?;
    for case in CASES {
        write(&root.join(format!("tests/{}.rs", case.owner)), case.test)?;
    }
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
fn a_returned_value_is_gripped_only_by_a_call_that_takes_its_branch() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-branch-seam-20682-{}", std::process::id()));
    let report = repo_exposure(&root);
    let _ = std::fs::remove_dir_all(&root);
    let report = report?;
    let seams = report
        .get("seams")
        .and_then(Value::as_array)
        .ok_or("report has no seams")?;
    let mut wrong = Vec::new();
    for case in CASES {
        for (expression, noticed) in case.seams {
            let grips: Vec<&str> = seams
                .iter()
                .filter(|seam| {
                    let text = |name: &str| seam.get(name).and_then(Value::as_str);
                    text("kind") == Some("return_value") && text("expression") == Some(expression)
                })
                .filter_map(|seam| seam.get("grip_class").and_then(Value::as_str))
                .collect();
            let expected: &[&str] = if *noticed {
                &["strongly_gripped"]
            } else {
                &["weakly_gripped"]
            };
            if grips != expected {
                wrong.push(format!(
                    "{} `{expression}`: {grips:?}, expected {expected:?}",
                    case.owner
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
