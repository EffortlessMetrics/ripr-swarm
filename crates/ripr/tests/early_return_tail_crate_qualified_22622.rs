//! #22622: the repo-wide seam view (`--format repo-exposure-json`, the
//! evidence `ripr repair` and `ripr pilot` read) withholds direct-call
//! credit from a value after an early-return guard when every test call
//! takes the return (#18657), and from a value inside an `if` block no call
//! enters (#18636). Both read a test's calls as `owner(..)`, so a call an
//! integration test spells through the package (`app::cut(100)`) left the
//! test unread and the value kept `strongly_gripped`.
//!
//! Every case is one owner and one integration test file of a single
//! package. A `strongly_gripped` row is one where the test fails when the
//! value is changed; each other row's test passes either way. Both were
//! checked with `cargo test` on a copy of each case.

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
        owner: "tail_skipped",
        source: "pub fn tail_skipped(price: u32) -> u32 {\n    if price >= 100 {\n        return 11;\n    }\n    12\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::tail_skipped(100), 11);\n}\n",
        seams: &[
            ("return 11", "strongly_gripped"),
            ("12", "activation_unknown"),
        ],
    },
    Case {
        owner: "tail_reached",
        source: "pub fn tail_reached(price: u32) -> u32 {\n    if price >= 100 {\n        return 21;\n    }\n    22\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::tail_reached(5), 22);\n}\n",
        seams: &[
            ("return 21", "activation_unknown"),
            ("22", "strongly_gripped"),
        ],
    },
    Case {
        owner: "both_sides",
        source: "pub fn both_sides(price: u32) -> u32 {\n    if price >= 100 {\n        return 31;\n    }\n    32\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::both_sides(100), 31);\n    assert_eq!(app::both_sides(5), 32);\n}\n",
        seams: &[
            ("return 31", "strongly_gripped"),
            ("32", "strongly_gripped"),
        ],
    },
    Case {
        owner: "module_tail",
        source: "pub mod fees {\n    pub fn module_tail(price: u32) -> u32 {\n        if price >= 100 {\n            return 41;\n        }\n        42\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::fees::module_tail(100), 41);\n}\n",
        seams: &[
            ("return 41", "strongly_gripped"),
            ("42", "activation_unknown"),
        ],
    },
    Case {
        owner: "let_bound_tail",
        source: "pub fn let_bound_tail(price: u32) -> u32 {\n    if price >= 100 {\n        return 51;\n    }\n    52\n}\n",
        test: "#[test]\nfn t() {\n    let got = app::let_bound_tail(100);\n    assert_eq!(got, 51);\n}\n",
        seams: &[
            ("return 51", "strongly_gripped"),
            ("52", "activation_unknown"),
        ],
    },
    Case {
        owner: "named_input",
        source: "pub fn named_input(price: u32) -> u32 {\n    if price >= 100 {\n        return 61;\n    }\n    62\n}\n",
        test: "#[test]\nfn t() {\n    let price = 100;\n    assert_eq!(app::named_input(price), 61);\n}\n",
        seams: &[
            ("return 61", "strongly_gripped"),
            ("62", "activation_unknown"),
        ],
    },
    // A path inside a string is not a call.
    Case {
        owner: "in_a_message",
        source: "pub fn in_a_message(price: u32) -> u32 {\n    if price >= 100 {\n        return 71;\n    }\n    72\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::in_a_message(100), 71, \"app::in_a_message(5) is not run\");\n}\n",
        seams: &[
            ("return 71", "strongly_gripped"),
            ("72", "activation_unknown"),
        ],
    },
    // One test spells the path and takes the return; another calls bare and
    // falls through.
    Case {
        owner: "two_files",
        source: "pub fn two_files(price: u32) -> u32 {\n    if price >= 100 {\n        return 81;\n    }\n    82\n}\n",
        test: "use app::two_files;\n\n#[test]\nfn t() {\n    assert_eq!(app::two_files(100), 81);\n}\n\n#[test]\nfn u() {\n    assert_eq!(two_files(5), 82);\n}\n",
        seams: &[
            ("return 81", "strongly_gripped"),
            ("82", "strongly_gripped"),
        ],
    },
    // A bare call beside the path names the test file's own function, which
    // falls through the guard. The test is read as written.
    Case {
        owner: "namesake",
        source: "pub fn namesake(price: u32) -> u32 {\n    if price >= 100 {\n        return 91;\n    }\n    92\n}\n",
        test: "fn namesake(_price: u32) -> u32 {\n    app::namesake(5)\n}\n\n#[test]\nfn t() {\n    assert_eq!(namesake(100), 92);\n    assert_eq!(app::namesake(100), 91);\n}\n",
        seams: &[
            ("return 91", "strongly_gripped"),
            ("92", "strongly_gripped"),
        ],
    },
    // A helper passes an input no read call shows.
    Case {
        owner: "through_helper",
        source: "pub fn through_helper(price: u32) -> u32 {\n    if price >= 100 {\n        return 101;\n    }\n    102\n}\n",
        test: "fn helper(price: u32) -> u32 {\n    app::through_helper(price)\n}\n\n#[test]\nfn t() {\n    assert_eq!(helper(5), 102);\n    assert_eq!(app::through_helper(100), 101);\n}\n",
        seams: &[
            ("return 101", "strongly_gripped"),
            ("102", "strongly_gripped"),
        ],
    },
    Case {
        owner: "renamed_crate",
        source: "pub fn renamed_crate(price: u32) -> u32 {\n    if price >= 100 {\n        return 111;\n    }\n    112\n}\n",
        test: "use app as a;\n\n#[test]\nfn t() {\n    assert_eq!(a::renamed_crate(5), 112);\n    assert_eq!(a::renamed_crate(100), 111);\n}\n",
        seams: &[
            ("return 111", "strongly_gripped"),
            ("112", "strongly_gripped"),
        ],
    },
    // A test-file module named like the package: `app::..` is not the
    // library's function.
    Case {
        owner: "shadowed_crate",
        source: "pub fn shadowed_crate(price: u32) -> u32 {\n    if price >= 100 {\n        return 121;\n    }\n    122\n}\n",
        test: "mod app {\n    pub fn shadowed_crate(price: u32) -> u32 {\n        ::app::shadowed_crate(price - 95)\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(app::shadowed_crate(100), 122);\n    assert_eq!(::app::shadowed_crate(100), 121);\n}\n",
        seams: &[
            ("return 121", "strongly_gripped"),
            ("122", "strongly_gripped"),
        ],
    },
    // Another library function reaches the tail.
    Case {
        owner: "through_wrapper",
        source: "pub fn through_wrapper(price: u32) -> u32 {\n    if price >= 100 {\n        return 131;\n    }\n    132\n}\n\npub fn wrapper(price: u32) -> u32 {\n    through_wrapper(price)\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::wrapper(5), 132);\n    assert_eq!(app::through_wrapper(100), 131);\n}\n",
        seams: &[
            ("return 131", "strongly_gripped"),
            ("132", "strongly_gripped"),
        ],
    },
    // The path used as a value is a mention that is not a readable call.
    Case {
        owner: "as_a_value",
        source: "pub fn as_a_value(price: u32) -> u32 {\n    if price >= 100 {\n        return 141;\n    }\n    142\n}\n",
        test: "#[test]\nfn t() {\n    let got: Vec<u32> = [5].into_iter().map(app::as_a_value).collect();\n    assert_eq!(got, [142]);\n    assert_eq!(app::as_a_value(100), 141);\n}\n",
        seams: &[
            ("return 141", "strongly_gripped"),
            ("142", "strongly_gripped"),
        ],
    },
    Case {
        owner: "later_branch",
        source: "pub fn later_branch(price: u32) -> u32 {\n    if price >= 100 {\n        return 151;\n    }\n    if price >= 50 {\n        152\n    } else {\n        153\n    }\n}\n",
        test: "#[test]\nfn t() {\n    assert_eq!(app::later_branch(60), 152);\n}\n",
        seams: &[
            ("return 151", "activation_unknown"),
            ("152", "strongly_gripped"),
            ("153", "activation_unknown"),
        ],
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
fn a_value_after_an_early_return_is_gripped_only_by_a_call_that_falls_through() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!("ripr-early-return-22622-{}", std::process::id()));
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
