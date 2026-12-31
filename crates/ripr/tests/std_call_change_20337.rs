//! Public-API controls for a changed literal in a std method argument or a
//! format spec (#20337).
//!
//! Each row is an owner's signature, the changed and the baseline tail, a test
//! that passes on both versions (the finding must not read `exposed`) and one
//! that fails on the baseline (it must keep `exposed`). Every pair was compiled
//! and run on both versions.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-std-call-change-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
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

/// The owner `f`, with anything else its file declares and the text of the
/// crate's `ext` module.
struct Owner<'a> {
    prelude: &'a str,
    module: &'a str,
    signature: &'a str,
    changed: &'a str,
    baseline: &'a str,
}

/// The `return_value` finding for `owner` under a test whose body is `test`.
fn finding(owner: &Owner<'_>, test: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let write = |path: &str, text: &str| {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())
    };
    let Owner {
        prelude,
        module,
        signature,
        changed,
        baseline,
    } = owner;
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )?;
    write(
        "src/lib.rs",
        &format!("pub fn f{signature} {{\n    {changed}\n}}\n{prelude}"),
    )?;
    write("src/ext.rs", module)?;
    write(
        "tests/t.rs",
        &format!("use demo::f;\n\n#[test]\nfn t() {{\n    {test}\n}}\n"),
    )?;
    write(
        "change.diff",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    {baseline}\n+    {changed}\n"
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .cloned()
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

fn check_class(owner: &Owner<'_>, test: &str, expected: &str) -> Result<(), String> {
    let finding = finding(owner, test)?;
    let class = finding["classification"].as_str().unwrap_or_default();
    if class != expected {
        return Err(format!(
            "expected {expected} for `{}` under `{test}`, found {class}: {finding}",
            owner.changed
        ));
    }
    let same_value = finding.to_string().contains("evaluate to the same value");
    if same_value != (expected == "weakly_exposed") {
        return Err(format!("the reason does not match {expected}: {finding}"));
    }
    Ok(())
}

/// Signature, changed tail, baseline tail, agreeing test, separating test.
type Pair<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str);

fn expect_pairs(pairs: &[Pair<'_>]) -> Result<(), String> {
    for (signature, changed, baseline, agreeing, separating) in pairs {
        let owner = Owner {
            prelude: "",
            module: "",
            signature,
            changed,
            baseline,
        };
        check_class(
            &owner,
            &format!("assert_eq!({agreeing});"),
            "weakly_exposed",
        )?;
        check_class(&owner, &format!("assert_eq!({separating});"), "exposed")?;
    }
    Ok(())
}

const TAKE: Owner<'_> = Owner {
    prelude: "",
    module: "",
    signature: "(v: &[i32]) -> Vec<i32>",
    changed: "v.iter().copied().take(3).collect()",
    baseline: "v.iter().copied().take(2).collect()",
};

#[test]
fn a_changed_slice_or_iterator_argument_needs_an_input_that_shows_it() -> Result<(), String> {
    expect_pairs(&[
        (
            TAKE.signature,
            TAKE.changed,
            TAKE.baseline,
            "f(&[1]), vec![1]",
            "f(&[1, 2, 3]), vec![1, 2, 3]",
        ),
        (
            "(v: &[i32]) -> Vec<i32>",
            "v.iter().copied().skip(3).collect()",
            "v.iter().copied().skip(2).collect()",
            "f(&[1]), vec![]",
            "f(&[1, 2, 3]), vec![]",
        ),
        (
            "(v: &[i32]) -> Vec<i32>",
            "v.iter().copied().step_by(3).collect()",
            "v.iter().copied().step_by(2).collect()",
            "f(&[1]), vec![1]",
            "f(&[1, 2, 3]), vec![1]",
        ),
        (
            "(v: &[i32]) -> Option<i32>",
            "v.iter().copied().nth(3)",
            "v.iter().copied().nth(2)",
            "f(&[1]), None",
            "f(&[1, 2, 3, 4]), Some(4)",
        ),
        (
            "(v: &[i32]) -> Option<i32>",
            "v.get(3).copied()",
            "v.get(2).copied()",
            "f(&[1]), None",
            "f(&[1, 2, 3, 4]), Some(4)",
        ),
        (
            "(v: &[i32]) -> i32",
            "v.iter().take(3).sum()",
            "v.iter().take(2).sum()",
            "f(&[1, 1, 0]), 2",
            "f(&[1, 1, 1]), 3",
        ),
    ])
}

#[test]
fn a_changed_text_argument_needs_an_input_that_shows_it() -> Result<(), String> {
    expect_pairs(&[
        (
            "(v: &[&str]) -> String",
            "v.join(\";\")",
            "v.join(\",\")",
            "f(&[\"a\"]), \"a\"",
            "f(&[\"a\", \"b\"]), \"a;b\"",
        ),
        (
            "(s: &str) -> Vec<String>",
            "s.split(';').map(String::from).collect()",
            "s.split(',').map(String::from).collect()",
            "f(\"a\"), vec![\"a\"]",
            "f(\"a;b\"), vec![\"a\", \"b\"]",
        ),
        (
            "(s: &str) -> String",
            "s.replace('y', \"\")",
            "s.replace('x', \"\")",
            "f(\"a\"), \"a\"",
            "f(\"ya\"), \"a\"",
        ),
        (
            "(s: &str) -> String",
            "s.replace('x', \"2\")",
            "s.replace('x', \"1\")",
            "f(\"a\"), \"a\"",
            "f(\"xa\"), \"2a\"",
        ),
        (
            "(s: &str) -> &str",
            "s.trim_matches('y')",
            "s.trim_matches('x')",
            "f(\"a\"), \"a\"",
            "f(\"ya\"), \"a\"",
        ),
        (
            "(s: &str) -> String",
            "s.repeat(3)",
            "s.repeat(2)",
            "f(\"\"), \"\"",
            "f(\"a\"), \"aaa\"",
        ),
    ])
}

#[test]
fn a_changed_integer_method_argument_needs_an_input_that_shows_it() -> Result<(), String> {
    expect_pairs(&[
        (
            "(n: i32) -> Option<i32>",
            "n.checked_mul(3)",
            "n.checked_mul(2)",
            "f(0), Some(0)",
            "f(1), Some(3)",
        ),
        (
            "(n: i32) -> i32",
            "n.wrapping_mul(3)",
            "n.wrapping_mul(2)",
            "f(0), 0",
            "f(1), 3",
        ),
        (
            "(n: i32) -> Option<i32>",
            "n.checked_div(30)",
            "n.checked_div(20)",
            "f(5), Some(0)",
            "f(60), Some(2)",
        ),
    ])
}

#[test]
fn a_changed_format_spec_needs_a_value_that_shows_it() -> Result<(), String> {
    expect_pairs(&[
        (
            "(n: i32) -> String",
            "format!(\"{n:>4}\")",
            "format!(\"{n:>3}\")",
            "f(12345), \"12345\"",
            "f(1), \"   1\"",
        ),
        (
            "(n: i32) -> String",
            "format!(\"{:04}\", n)",
            "format!(\"{:03}\", n)",
            "f(12345), \"12345\"",
            "f(1), \"0001\"",
        ),
        (
            "(x: &str) -> String",
            "format!(\"{x:.4}\")",
            "format!(\"{x:.3}\")",
            "f(\"ab\"), \"ab\"",
            "f(\"abcde\"), \"abcd\"",
        ),
        (
            "(n: u32) -> String",
            "format!(\"{:*<4}\", n)",
            "format!(\"{:*<3}\", n)",
            "f(12345), \"12345\"",
            "f(1), \"1***\"",
        ),
    ])
}

#[test]
fn every_call_of_the_test_is_read_through_its_bindings() -> Result<(), String> {
    for agreeing in [
        "let v = vec![1];\n    assert_eq!(f(&v), vec![1]);",
        "let got = f(&[1]);\n    assert_eq!(got, vec![1]);",
        "assert_eq!(f(&[1]), vec![1]);\n    assert_eq!(f(&[]), vec![]);",
        "assert_eq!(f(&[7; 2]), vec![7, 7]);",
        // A comment or a message that spells a separating call is prose.
        "// f(&[1, 2, 3])\n    assert_eq!(f(&[1]), vec![1], \"f(&[1, 2, 3])\");",
    ] {
        check_class(&TAKE, agreeing, "weakly_exposed")?;
    }
    for unread in [
        // One of two calls separates the versions.
        "assert_eq!(f(&[1]), vec![1]);\n    assert_eq!(f(&[1, 2, 3]), vec![1, 2, 3]);",
        // The binding may have changed before the call.
        "let mut v = vec![1];\n    v.push(2);\n    v.push(3);\n    assert_eq!(f(&v), vec![1, 2, 3]);",
        "let v = vec![1];\n    let v = [v, vec![2, 3]].concat();\n    assert_eq!(f(&v), vec![1, 2, 3]);",
    ] {
        check_class(&TAKE, unread, "exposed")?;
    }
    Ok(())
}

#[test]
fn a_rewrite_or_a_local_meaning_of_the_name_is_left_alone() -> Result<(), String> {
    let equivalent = Owner {
        prelude: "",
        module: "",
        signature: "(n: u32) -> String",
        // Integers align right by default.
        changed: "format!(\"{:>4}\", n)",
        baseline: "format!(\"{:4}\", n)",
    };
    check_class(&equivalent, "assert_eq!(f(1), \"   1\");", "exposed")?;
    // `String` by value reaches the file's own `repeat` before `str::repeat`.
    let rival = Owner {
        prelude: "trait Rep {\n    fn repeat(self, n: usize) -> String;\n}\nimpl Rep for String {\n    fn repeat(self, n: usize) -> String {\n        n.to_string()\n    }\n}\n",
        module: "",
        signature: "(s: &str) -> String",
        changed: "s.to_string().repeat(3)",
        baseline: "s.to_string().repeat(2)",
    };
    check_class(&rival, "assert_eq!(f(\"\"), \"3\");", "exposed")
}

#[test]
fn a_method_std_does_not_give_the_receiver_is_a_trait_of_another_file() -> Result<(), String> {
    // Read as `Iterator::skip`, `take` or `nth`, both versions of each would
    // return the same value. The trait's own method does not, and the test
    // fails on the baseline.
    for (receiver, method, body, signature, tail, test) in [
        (
            "[i32]",
            "skip(&self, n: usize) -> Vec<i32>",
            "self.iter().map(|x| x * n as i32).collect()",
            "(v: &[i32]) -> Vec<i32>",
            "v.skip",
            "assert_eq!(f(&[7]), vec![21]);",
        ),
        (
            "Vec<i32>",
            "take(&self, n: usize) -> Vec<i32>",
            "let mut all = self.clone();\n        all.resize(n, 0);\n        all",
            "(v: &Vec<i32>) -> Vec<i32>",
            "v.take",
            "assert_eq!(f(&vec![7]), vec![7, 0, 0]);",
        ),
        (
            "[i32]",
            "nth(&self, n: usize) -> Option<i32>",
            "Some(self.get(n).copied().unwrap_or(n as i32))",
            "(v: &[i32]) -> Option<i32>",
            "v.nth",
            "assert_eq!(f(&[7]), Some(3));",
        ),
    ] {
        let module = format!(
            "pub trait Tail {{\n    fn {method};\n}}\nimpl Tail for {receiver} {{\n    fn {method} {{\n        {body}\n    }}\n}}\n"
        );
        let owner = Owner {
            prelude: "mod ext;\nuse ext::Tail;\n",
            module: &module,
            signature,
            changed: &format!("{tail}(3)"),
            baseline: &format!("{tail}(2)"),
        };
        check_class(&owner, test, "exposed")?;
    }
    Ok(())
}

#[test]
fn a_literal_type_or_attribute_that_changes_the_run_is_heeded() -> Result<(), String> {
    let owner = |signature, changed, baseline| Owner {
        prelude: "",
        module: "",
        signature,
        changed,
        baseline,
    };
    // The baseline's sum passes 128 on the way to 127 and panics.
    check_class(
        &owner(
            "(n: usize) -> i8",
            "[127, 1, -1, 2].iter().skip(n).take(1).sum()",
            "[127, 1, -1, 2].iter().skip(n).take(3).sum()",
        ),
        "assert_eq!(f(0), 127);",
        "exposed",
    )?;
    // The compiler leaves the first `7` out.
    check_class(
        &owner(
            "(v: &[i32]) -> Option<i32>",
            "v.iter().copied().nth(3)",
            "v.iter().copied().nth(2)",
        ),
        "assert_eq!(f(&[0, 0, #[cfg(any())] 7, 7, 8]), Some(8));",
        "exposed",
    )?;
    // No array of one item tells the two apart.
    check_class(
        &owner(
            "(v: &[i32; 1]) -> Vec<i32>",
            "v.iter().copied().take(3).collect()",
            "v.iter().copied().take(2).collect()",
        ),
        "assert_eq!(f(&[7]), vec![7]);",
        "exposed",
    )?;
    // The alias hides what `collect` builds, not that both build the same.
    let mut alias = owner(
        "(v: &[i32]) -> Out",
        "v.iter().copied().take(3).collect()",
        "v.iter().copied().take(2).collect()",
    );
    alias.prelude = "pub type Out = std::collections::BTreeSet<i32>;\n";
    check_class(&alias, "assert_eq!(f(&[1]), [1].into());", "weakly_exposed")?;
    expect_pairs(&[
        (
            "(v: &[&str]) -> String",
            "v.iter().copied().take(3).collect()",
            "v.iter().copied().take(2).collect()",
            "f(&[\"a\", \"b\", \"\"]), \"ab\"",
            "f(&[\"a\", \"b\", \"c\"]), \"abc\"",
        ),
        (
            "(n: u64) -> Option<u64>",
            "n.checked_div(200_000)",
            "n.checked_div(100_000)",
            "f(10), Some(0)",
            "f(100_000), Some(0)",
        ),
        (
            "(o: Option<&str>) -> String",
            "o.unwrap_or(\"170141183460469231731687303715884105727\").to_string()",
            "o.unwrap_or(\"170141183460469231731687303715884105726\").to_string()",
            "f(Some(\"a\")), \"a\"",
            "f(None), \"170141183460469231731687303715884105727\"",
        ),
    ])
}

/// #21476: a loop over literal rows calls the owner once for each row.
#[test]
fn a_table_of_texts_is_read_row_by_row() -> Result<(), String> {
    let owner = Owner {
        prelude: "",
        module: "",
        signature: "(s: &str) -> String",
        changed: "s.replace('-', \"\")",
        baseline: "s.replace('-', \" \")",
    };
    let agreeing = "(\"b\", \"b\"), (\"ab\", \"ab\")";
    let separating = "(\"b\", \"b\"), (\"a-b\", \"ab\")";
    for (rows, class) in [(agreeing, "weakly_exposed"), (separating, "exposed")] {
        for test in [
            format!("for (a, want) in [{rows}] {{ assert_eq!(f(a), want); }}"),
            format!("for (a, want) in vec![{rows}] {{ assert_eq!(f(a), want); }}"),
            format!("for &(a, want) in &[{rows}] {{ assert_eq!(f(a), want); }}"),
            format!(
                "let rows = [{rows}];\n    for (a, want) in rows.iter() {{ assert_eq!(f(a), *want); }}"
            ),
        ] {
            check_class(&owner, &test, class)?;
        }
    }
    Ok(())
}
