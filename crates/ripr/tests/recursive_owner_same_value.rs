//! #20229: a function that calls itself read `exposed` from a test at which
//! both versions return the same value. The both-versions fold now runs each
//! version's own text again at such a call; a test that tells the versions
//! apart keeps `exposed`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `n * cut(n - 1)` changed to `n + cut(n - 1)`: the versions agree at 0, 1
/// and 3 (6 on both) and differ at 2 and from 4 up.
const EARLY_RETURN: Owner<'static> = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n        return 1;\n    }\n",
    old: "    n * cut(n - 1)",
    new: "    n + cut(n - 1)",
    after: "}\n",
};
const BRANCHES: Owner<'static> = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n        1\n    } else {\n",
    old: "        n * cut(n - 1)",
    new: "        n + cut(n - 1)",
    after: "    }\n}\n",
};
/// Two exits and two calls of itself: the versions agree at 0, 1 and 2.
const TWO_CALLS: Owner<'static> = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 0;\n    }\n    if n <= 2 {\n        return 1;\n    }\n",
    old: "    cut(n - 1) + cut(n - 2)",
    new: "    cut(n - 1) + 2 * cut(n - 2)",
    after: "}\n",
};

/// `old` and `new` have the same number of lines; each line that differs is
/// one hunk of the diff.
struct Owner<'a> {
    before: &'a str,
    old: &'a str,
    new: &'a str,
    after: &'a str,
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-recursive-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for directory in ["src", "tests"] {
            std::fs::create_dir(scratch.0.join(directory)).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `exposed` when any finding is, else the first finding's class.
fn class(owner: &Owner<'_>, test_body: &str) -> Result<String, String> {
    let Owner {
        before,
        old,
        new,
        after,
    } = owner;
    let first = before.lines().count() + 1;
    let mut diff =
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n".to_string();
    for (offset, (old, new)) in old.lines().zip(new.lines()).enumerate() {
        if old != new {
            let line = first + offset;
            diff.push_str(&format!("@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"));
        }
    }
    let scratch = Scratch::create()?;
    let write = |path: &str, text: String| {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n"
            .to_string(),
    )?;
    write("src/lib.rs", format!("{before}{new}\n{after}"))?;
    write(
        "tests/t.rs",
        format!("use app::cut;\n\n#[test]\nfn t() {{\n    {test_body}\n}}\n"),
    )?;
    write("change.diff", diff)?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<&str> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter_map(|finding| finding["classification"].as_str())
        .collect();
    classes
        .iter()
        .find(|class| **class == "exposed")
        .or(classes.first())
        .map(|class| (*class).to_string())
        .ok_or_else(|| format!("no finding: {json}"))
}

fn expect_class(cases: &[(&Owner<'_>, &str)], expected: &str) -> Result<(), String> {
    for (owner, body) in cases {
        let found = class(owner, body)?;
        if found != expected {
            return Err(format!(
                "expected {expected} for `{}` under `{body}`, found {found}",
                owner.new.trim()
            ));
        }
    }
    Ok(())
}

#[test]
fn inputs_that_agree_on_both_versions_are_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            (&EARLY_RETURN, "assert_eq!(cut(1), 1);"),
            (&EARLY_RETURN, "for n in [0, 1] { assert_eq!(cut(n), 1); }"),
            // The changed line runs, and still gives 6 on both versions.
            (&EARLY_RETURN, "assert_eq!(cut(3), 6);"),
            (&BRANCHES, "assert_eq!(cut(1), 1);"),
            (&BRANCHES, "for n in [0, 1] { assert_eq!(cut(n), 1); }"),
            (&TWO_CALLS, "assert_eq!(cut(2), 1);"),
        ],
        "weakly_exposed",
    )
}

#[test]
fn an_input_that_tells_the_versions_apart_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            (&EARLY_RETURN, "assert_eq!(cut(4), 24);"),
            (
                &EARLY_RETURN,
                "for (n, w) in [(1, 1), (4, 24)] { assert_eq!(cut(n), w); }",
            ),
            (&BRANCHES, "assert_eq!(cut(4), 24);"),
            (&TWO_CALLS, "assert_eq!(cut(3), 2);"),
            (&TWO_CALLS, "assert_eq!(cut(6), 8);"),
        ],
        "exposed",
    )
}

/// Owners in a shape the fold must not run, so the reading stays what it
/// was. Reading past the attribute of the second would find an exit at 4 that
/// is not compiled, and lose a test that tells the versions apart.
#[test]
fn an_owner_the_fold_cannot_run_keeps_its_verdict() -> Result<(), String> {
    // The argument and the result have two integer types. The reading of the
    // owner's body still runs it: both versions give 6 at 3, and 24 and 10 at 4.
    const TWO_TYPES: Owner<'static> = Owner {
        before: "pub fn cut(n: u8) -> u32 {\n    if n <= 1 {\n        return 1;\n    }\n",
        old: "    n as u32 * cut(n - 1)",
        new: "    n as u32 + cut(n - 1)",
        after: "}\n",
    };
    // A compiled-out exit is not an exit.
    const GATED_EXIT: Owner<'static> = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    #[cfg(any())]\n    if n == 4 {\n        return 1;\n    }\n    if n <= 1 {\n        return 1;\n    }\n",
        old: "    n * cut(n - 1)",
        new: "    n + cut(n - 1)",
        after: "}\n",
    };
    // It calls itself until it overflows the stack, so it has no value.
    const NO_EXIT: Owner<'static> = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 1;\n    }\n",
        old: "    n * cut(n)",
        new: "    n + cut(n)",
        after: "}\n",
    };
    expect_class(&[(&TWO_TYPES, "assert_eq!(cut(3), 6);")], "weakly_exposed")?;
    expect_class(
        &[
            (&TWO_TYPES, "assert_eq!(cut(4), 10);"),
            (&GATED_EXIT, "assert_eq!(cut(4), 24);"),
            (&NO_EXIT, "assert_eq!(cut(3), 1);"),
        ],
        "exposed",
    )
}

/// With another line of the owner changed, the owner with one line put back
/// is not its old version: here it returns 4 at 2 as the new one does, and
/// the real old version returns 2, so the assertion tells them apart.
#[test]
fn an_owner_with_two_changed_lines_keeps_its_verdict() -> Result<(), String> {
    let owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n",
        old: "        return 1;\n    }\n    n * cut(n - 1)",
        new: "        return 2;\n    }\n    n + cut(n - 1)",
        after: "}\n",
    };
    expect_class(&[(&owner, "assert_eq!(cut(2), 4);")], "exposed")
}

/// The integer reading takes no owner that calls a helper. The reading of the
/// owner's body runs the helper too, when the diff leaves it alone: both
/// versions give 4 at 2, and 12 and 7 at 3.
#[test]
fn an_owner_that_also_calls_a_helper_is_run_with_it() -> Result<(), String> {
    let owner = Owner {
        before: "fn base(n: u32) -> u32 {\n    n * 2\n}\n\npub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n        return base(n);\n    }\n",
        old: "    n * cut(n - 1)",
        new: "    n + cut(n - 1)",
        after: "}\n",
    };
    expect_class(&[(&owner, "assert_eq!(cut(2), 4);")], "weakly_exposed")?;
    expect_class(&[(&owner, "assert_eq!(cut(3), 7);")], "exposed")
}

/// Even inputs reach the exit at 0 on both versions, one call per two. The
/// reading stops at 12 nested calls and then says nothing.
#[test]
fn a_call_past_the_depth_limit_keeps_its_verdict() -> Result<(), String> {
    let owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 0;\n    }\n    if n == 1 {\n        return 1;\n    }\n",
        old: "    2 * cut(n - 2)",
        new: "    3 * cut(n - 2)",
        after: "}\n",
    };
    expect_class(&[(&owner, "assert_eq!(cut(24), 0);")], "weakly_exposed")?;
    expect_class(&[(&owner, "assert_eq!(cut(26), 0);")], "exposed")
}

/// The calls double at each step: 62 of them at 10, 126 at 12, where the
/// integer reading stops and the reading of the body goes on. At 40 that one
/// stops too.
#[test]
fn an_owner_call_past_the_call_limit_keeps_its_verdict() -> Result<(), String> {
    let owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 0;\n    }\n    if n == 1 {\n        return 1;\n    }\n",
        old: "    cut(n - 2) + cut(n - 2)",
        new: "    cut(n - 2) + 2 * cut(n - 2)",
        after: "}\n",
    };
    expect_class(&[(&owner, "assert_eq!(cut(10), 0);")], "weakly_exposed")?;
    expect_class(&[(&owner, "assert_eq!(cut(12), 0);")], "weakly_exposed")?;
    expect_class(&[(&owner, "assert_eq!(cut(40), 0);")], "exposed")
}

/// Each size limit of the integer reading alone: the largest body it lets
/// through, and one step more, which the reading of the body takes over. At 3
/// the changed line runs and gives 6 on both versions, at 4 it gives 24 and 10.
#[test]
fn an_owner_past_each_size_limit_is_still_run() -> Result<(), String> {
    let exits = |count: usize| {
        let more: String = (1..count)
            .map(|n| format!("    if n == {} {{\n        return 7;\n    }}\n", 50 + n))
            .collect();
        format!("pub fn cut(n: u32) -> u32 {{\n    if n <= 1 {{\n        return 1;\n    }}\n{more}")
    };
    let call = |parens: usize, zeros: usize| {
        format!(
            "{}cut(n - 1){}{}",
            "(".repeat(parens),
            ")".repeat(parens),
            " + 0".repeat(zeros)
        )
    };
    // `if`s, brackets nested, and tokens (19 and two for each `+ 0`).
    for (at_three, before, call) in [
        ("weakly_exposed", exits(8), call(0, 0)),
        ("weakly_exposed", exits(9), call(0, 0)),
        ("weakly_exposed", exits(1), call(6, 0)),
        ("weakly_exposed", exits(1), call(7, 0)),
        ("weakly_exposed", exits(1), call(0, 70)),
        // Too many operators in one expression for either reading.
        ("exposed", exits(1), call(0, 71)),
    ] {
        let owner = Owner {
            before: &before,
            old: &format!("    n * {call}"),
            new: &format!("    n + {call}"),
            after: "}\n",
        };
        expect_class(&[(&owner, "assert_eq!(cut(3), 6);")], at_three)?;
        expect_class(&[(&owner, "assert_eq!(cut(4), 10);")], "exposed")?;
    }
    for exit in ["!(n > 1)", "!!(n <= 1)"] {
        let owner = Owner {
            before: &format!(
                "pub fn cut(n: u32) -> u32 {{\n    if {exit} {{\n        return 1;\n    }}\n"
            ),
            ..EARLY_RETURN
        };
        expect_class(&[(&owner, "assert_eq!(cut(3), 6);")], "weakly_exposed")?;
        expect_class(&[(&owner, "assert_eq!(cut(4), 10);")], "exposed")?;
    }
    Ok(())
}

/// The owner doubles its whole value, so its calls of itself are doubled too:
/// 16 on the old version and 12 on the new. Run without the wrapper, both
/// versions would give the same value.
#[test]
fn a_wrapped_result_keeps_its_verdict() -> Result<(), String> {
    let owner = Owner {
        before: "mod m {\n    pub fn double(x: u32) -> u32 {\n        x * 2\n    }\n}\nuse m::double;\npub fn cut(n: u32) -> u32 {\n",
        old: "    double(if n <= 1 { 2 } else { n * cut(n - 1) })",
        new: "    double(if n <= 1 { 2 } else { n + cut(n - 1) })",
        after: "}\n",
    };
    expect_class(&[(&owner, "assert_eq!(cut(2), 16);")], "exposed")
}

/// The bare call in an associated function runs the free function of that
/// name: 300 on the old version and 103 on the new, where a self call would
/// give 6 on both.
#[test]
fn an_associated_function_keeps_its_verdict() -> Result<(), String> {
    let owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    n + 98\n}\n\npub struct S;\n\nimpl S {\n    pub fn cut(n: u32) -> u32 {\n        if n <= 1 {\n            return 1;\n        }\n",
        old: "        n * cut(n - 1)",
        new: "        n + cut(n - 1)",
        after: "    }\n}\n",
    };
    expect_class(&[(&owner, "assert_eq!(app::S::cut(3), 300);")], "exposed")
}

/// Bodies far past the size limits do not exhaust the stack. The tests get
/// past every exit.
#[test]
fn a_large_owner_keeps_its_verdict() -> Result<(), String> {
    let exits: String = (0..80)
        .map(|n| format!("    if n == {n} {{\n        return {n};\n    }}\n"))
        .collect();
    let exits = format!("pub fn cut(n: u32) -> u32 {{\n{exits}");
    let nested = (0..100).fold("cut(n - 1)".to_string(), |inner, _| {
        format!("(1 + {inner}).min(9)")
    });
    let (nested_old, nested_new) = (format!("    {nested}"), format!("    1 + {nested}"));
    expect_class(
        &[
            (
                &Owner {
                    before: &exits,
                    old: "    cut(n - 1)",
                    new: "    cut(n - 1) + 1",
                    after: "}\n",
                },
                "assert_eq!(cut(80), 80);",
            ),
            (
                &Owner {
                    before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 0;\n    }\n",
                    old: &nested_old,
                    new: &nested_new,
                    after: "}\n",
                },
                "assert_eq!(cut(1), 10);",
            ),
        ],
        "exposed",
    )
}
