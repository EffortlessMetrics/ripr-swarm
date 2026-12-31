//! #22696: the repo-wide seam view (`--format repo-exposure-json`, the
//! evidence `ripr repair` and `ripr pilot` read) withholds direct-call
//! credit from a seam after an early-return guard when every test call
//! takes the return (#18657). It looked for the guard only in the innermost
//! block around the seam, so a value one block further in (a branch of a
//! later `if`) kept `strongly_gripped`.
//!
//! Every case is one owner and one integration test file of a single
//! package. For each `strongly_gripped` row that a comment does not mark as
//! a kept limitation, the test fails when the value is changed; each other
//! row's test passes either way. Both were checked with `cargo test` on a
//! copy of each case. The rows of `nested_item`, `inner_return` and
//! `closure_return` whose value no call reaches keep the reading they had.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

struct Case {
    owner: &'static str,
    source: &'static str,
    test: &'static str,
    /// (seam value, the grip class the repo view reports)
    seams: &'static [(&'static str, &'static str)],
}

const CASES: &[Case] = &[
    Case {
        owner: "later_branch_skipped",
        source: "pub fn later_branch_skipped(price: u32) -> u32 {\n    if price >= 100 {\n        return 11;\n    }\n    if price >= 50 {\n        12\n    } else {\n        13\n    }\n}\n",
        test: "use app::later_branch_skipped;\n\n#[test]\nfn t() {\n    assert_eq!(later_branch_skipped(100), 11);\n}\n",
        seams: &[
            ("return 11", "strongly_gripped"),
            ("12", "activation_unknown"),
            ("13", "activation_unknown"),
        ],
    },
    Case {
        owner: "later_branch_taken",
        source: "pub fn later_branch_taken(price: u32) -> u32 {\n    if price >= 100 {\n        return 21;\n    }\n    if price >= 50 {\n        22\n    } else {\n        23\n    }\n}\n",
        test: "use app::later_branch_taken;\n\n#[test]\nfn t() {\n    assert_eq!(later_branch_taken(60), 22);\n}\n",
        seams: &[
            ("return 21", "activation_unknown"),
            ("22", "strongly_gripped"),
            ("23", "activation_unknown"),
        ],
    },
    Case {
        owner: "later_else_taken",
        source: "pub fn later_else_taken(price: u32) -> u32 {\n    if price >= 100 {\n        return 31;\n    }\n    if price >= 50 {\n        32\n    } else {\n        33\n    }\n}\n",
        test: "use app::later_else_taken;\n\n#[test]\nfn t() {\n    assert_eq!(later_else_taken(5), 33);\n}\n",
        seams: &[
            ("return 31", "activation_unknown"),
            ("32", "activation_unknown"),
            ("33", "strongly_gripped"),
        ],
    },
    // The closest guard decides: `60` passes the first and takes the second.
    Case {
        owner: "second_guard",
        source: "pub fn second_guard(price: u32) -> u32 {\n    if price >= 100 {\n        return 41;\n    }\n    if price >= 50 {\n        return 42;\n    }\n    if price >= 10 {\n        43\n    } else {\n        44\n    }\n}\n",
        test: "use app::second_guard;\n\n#[test]\nfn t() {\n    assert_eq!(second_guard(60), 42);\n}\n",
        seams: &[
            ("return 41", "activation_unknown"),
            ("return 42", "strongly_gripped"),
            ("43", "activation_unknown"),
            ("44", "activation_unknown"),
        ],
    },
    Case {
        owner: "both_guards_passed",
        source: "pub fn both_guards_passed(price: u32) -> u32 {\n    if price >= 100 {\n        return 51;\n    }\n    if price >= 50 {\n        return 52;\n    }\n    if price >= 10 {\n        53\n    } else {\n        54\n    }\n}\n",
        test: "use app::both_guards_passed;\n\n#[test]\nfn t() {\n    assert_eq!(both_guards_passed(20), 53);\n}\n",
        seams: &[
            ("return 51", "activation_unknown"),
            ("return 52", "activation_unknown"),
            ("53", "strongly_gripped"),
            ("54", "activation_unknown"),
        ],
    },
    // Two blocks down.
    Case {
        owner: "two_blocks_down",
        source: "pub fn two_blocks_down(price: u32) -> u32 {\n    if price >= 100 {\n        return 61;\n    }\n    if price >= 50 {\n        if price >= 75 {\n            62\n        } else {\n            63\n        }\n    } else {\n        64\n    }\n}\n",
        test: "use app::two_blocks_down;\n\n#[test]\nfn t() {\n    assert_eq!(two_blocks_down(100), 61);\n}\n",
        seams: &[
            ("return 61", "strongly_gripped"),
            ("62", "activation_unknown"),
            ("63", "activation_unknown"),
            ("64", "activation_unknown"),
        ],
    },
    Case {
        owner: "two_blocks_reached",
        source: "pub fn two_blocks_reached(price: u32) -> u32 {\n    if price >= 100 {\n        return 71;\n    }\n    if price >= 50 {\n        if price >= 75 {\n            72\n        } else {\n            73\n        }\n    } else {\n        74\n    }\n}\n",
        test: "use app::two_blocks_reached;\n\n#[test]\nfn t() {\n    assert_eq!(two_blocks_reached(80), 72);\n}\n",
        seams: &[
            ("return 71", "activation_unknown"),
            ("72", "strongly_gripped"),
            ("73", "activation_unknown"),
            ("74", "activation_unknown"),
        ],
    },
    // The guard is the first branch of the chain the seam is in.
    Case {
        owner: "else_if_chain",
        source: "pub fn else_if_chain(price: u32) -> u32 {\n    if price >= 100 {\n        return 81;\n    } else if price >= 50 {\n        82\n    } else {\n        83\n    }\n}\n",
        test: "use app::else_if_chain;\n\n#[test]\nfn t() {\n    assert_eq!(else_if_chain(100), 81);\n}\n",
        seams: &[
            ("return 81", "strongly_gripped"),
            ("82", "activation_unknown"),
            ("83", "activation_unknown"),
        ],
    },
    Case {
        owner: "else_if_reached",
        source: "pub fn else_if_reached(price: u32) -> u32 {\n    if price >= 100 {\n        return 91;\n    } else if price >= 50 {\n        92\n    } else {\n        93\n    }\n}\n",
        test: "use app::else_if_reached;\n\n#[test]\nfn t() {\n    assert_eq!(else_if_reached(60), 92);\n}\n",
        seams: &[
            ("return 91", "activation_unknown"),
            ("92", "strongly_gripped"),
        ],
    },
    // A rebinding after the guard does not undo the return.
    Case {
        owner: "rebound_after",
        source: "pub fn rebound_after(price: u32) -> u32 {\n    if price >= 100 {\n        return 101;\n    }\n    let price = price + 100;\n    if price >= 150 {\n        102\n    } else {\n        103\n    }\n}\n",
        test: "use app::rebound_after;\n\n#[test]\nfn t() {\n    assert_eq!(rebound_after(100), 101);\n}\n",
        seams: &[
            ("return 101", "strongly_gripped"),
            ("102", "activation_unknown"),
            ("103", "activation_unknown"),
        ],
    },
    // A nested `fn` is callable from before the guard, so the owner is read
    // in the innermost block only.
    Case {
        owner: "nested_item",
        source: "pub fn nested_item(price: u32) -> u32 {\n    if price >= 100 {\n        return 111;\n    }\n    fn inner(p: u32) -> u32 {\n        p + 1\n    }\n    if price >= 50 {\n        inner(112)\n    } else {\n        113\n    }\n}\n",
        test: "use app::nested_item;\n\n#[test]\nfn t() {\n    assert_eq!(nested_item(100), 111);\n}\n",
        seams: &[
            ("return 111", "strongly_gripped"),
            ("inner(112)", "strongly_gripped"),
        ],
    },
    // A return inside an inner block is not a guard of the outer one.
    Case {
        owner: "inner_return",
        source: "pub fn inner_return(price: u32) -> u32 {\n    if price > 0 {\n        if price >= 100 {\n            return 121;\n        }\n    }\n    if price >= 50 {\n        122\n    } else {\n        123\n    }\n}\n",
        test: "use app::inner_return;\n\n#[test]\nfn t() {\n    assert_eq!(inner_return(100), 121);\n}\n",
        seams: &[
            ("return 121", "strongly_gripped"),
            ("122", "strongly_gripped"),
        ],
    },
    // A `return` in a closure leaves the closure, not the owner.
    Case {
        owner: "closure_return",
        source: "pub fn closure_return(price: u32) -> u32 {\n    let f = |p: u32| {\n        if p >= 100 {\n            return 1;\n        }\n        2\n    };\n    let v = f(price);\n    if v == 1 {\n        135\n    } else {\n        136\n    }\n}\n",
        test: "use app::closure_return;\n\n#[test]\nfn t() {\n    assert_eq!(closure_return(100), 135);\n}\n",
        seams: &[("135", "strongly_gripped"), ("136", "strongly_gripped")],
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
fn a_branch_after_an_early_return_is_gripped_only_by_a_call_that_reaches_it() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!(
        "ripr-early-return-outer-22696-{}",
        std::process::id()
    ));
    let report = repo_exposure(&root);
    let _ = std::fs::remove_dir_all(&root);
    let report = report?;
    let seams = report
        .get("seams")
        .and_then(Value::as_array)
        .ok_or("report has no seams")?;
    let mut wrong = Vec::new();
    for case in CASES {
        for (expression, expected) in case.seams {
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
                    "{} `{expression}`: {grips:?}, expected {expected}",
                    case.owner
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
