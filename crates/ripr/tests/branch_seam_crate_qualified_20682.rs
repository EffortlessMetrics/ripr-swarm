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
    // Nor is a parameter, a record field, a field access or a method on
    // another receiver. Both spellings of the call stay weak.
    Case {
        owner: "own_parameter",
        source: "pub fn own_parameter(own_parameter: u32) -> u32 {\n    if own_parameter >= 100 {\n        151\n    } else {\n        152\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::own_parameter(5), 152);\n}\n",
        seams: &[("151", false), ("152", true)],
    },
    Case {
        owner: "fee",
        source: "pub struct Fee {\n    pub fee: u32,\n}\n\npub fn fee(price: u32) -> u32 {\n    let made = Fee { fee: 1 };\n    if price >= 100 {\n        161\n    } else {\n        161 + made.fee\n    }\n}\n",
        test: "use app::fee;\n\n#[test]\nfn t() {\n    assert_eq!(fee(5), 162);\n}\n",
        seams: &[("161", false)],
    },
    Case {
        owner: "toll",
        source: "pub struct Toll {\n    pub toll: u32,\n}\n\npub fn toll(price: u32) -> u32 {\n    let made = Toll { toll: 1 };\n    if price >= 100 {\n        171\n    } else {\n        171 + made.toll\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::toll(5), 172);\n}\n",
        seams: &[("171", false)],
    },
    Case {
        owner: "min",
        source: "pub fn min(price: u32, floor: u32) -> u32 {\n    if price >= 100 {\n        181\n    } else {\n        floor.min(price) + 7\n    }\n}\n",
        test: "use app::min;\n\n#[test]\nfn t() {\n    assert_eq!(min(5, 9), 12);\n}\n",
        seams: &[("181", false)],
    },
    Case {
        owner: "max",
        source: "pub fn max(price: u32, floor: u32) -> u32 {\n    if price >= 100 {\n        191\n    } else {\n        floor.max(price) + 7\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::max(5, 9), 16);\n}\n",
        seams: &[("191", false)],
    },
    // A bare call with integer arguments was read before #20682, whatever
    // the owner calls. That reading stays weak.
    Case {
        owner: "recursive_blind",
        source: "pub fn recursive_blind(price: u32) -> u32 {\n    if price >= 100 {\n        201\n    } else if price > 50 {\n        recursive_blind(price - 1)\n    } else {\n        202\n    }\n}\n",
        test: "use app::recursive_blind;\n\n#[test]\nfn t() {\n    assert_eq!(recursive_blind(5), 202);\n}\n",
        seams: &[("201", false), ("202", true)],
    },
    Case {
        owner: "recursive_live",
        source: "pub fn recursive_live(price: u32) -> u32 {\n    if price >= 100 {\n        211\n    } else if price > 50 {\n        recursive_live(price - 1)\n    } else {\n        212\n    }\n}\n",
        test: "use app::recursive_live;\n\n#[test]\nfn t() {\n    assert_eq!(recursive_live(100), 211);\n}\n",
        seams: &[("211", true), ("212", false)],
    },
    Case {
        owner: "mut_method_blind",
        source: "pub fn mut_method_blind(mut price: i32) -> i32 {\n    if price >= 100 {\n        221\n    } else {\n        price.abs() + 7\n    }\n}\n",
        test: "use app::mut_method_blind;\n\n#[test]\nfn t() {\n    assert_eq!(mut_method_blind(5), 12);\n}\n",
        seams: &[("221", false)],
    },
    // Real calls of the owner inside a macro and as a value.
    Case {
        owner: "recursive_macro",
        source: "pub fn recursive_macro(flag: bool) -> u32 {\n    if flag {\n        231\n    } else {\n        vec![self::recursive_macro(true)][0]\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::recursive_macro(false), 231);\n}\n",
        seams: &[("231", true)],
    },
    Case {
        owner: "recursive_value",
        source: "pub fn recursive_value(flag: bool) -> u32 {\n    if flag {\n        241\n    } else {\n        Some(true).map_or(0, recursive_value)\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::recursive_value(false), 241);\n}\n",
        seams: &[("241", true)],
    },
];

/// #22622: rows whose package-path call the guard reading (#18636, #18657)
/// now reads, as it reads the bare call: one integer parameter compared with
/// a literal, and no test input enters the seam's block. They name the
/// unentered block (`activation_unknown`) rather than `weakly_gripped`.
const UNENTERED: &[(&str, &str)] = &[
    ("root_path", "12"),
    ("let_bound", "31"),
    ("early_return", "return 41"),
    ("module_path", "52"),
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
            } else if UNENTERED.contains(&(case.owner, *expression)) {
                &["activation_unknown"]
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
