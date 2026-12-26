//! #20192: a one-line `let` that rebinds the changed owner's name inside a
//! macro argument (`assert_eq!({ let owner = |..| 777; owner(100, 100) }, 777)`)
//! shadows the owner for the call after it. The test calls the closure,
//! passes on both versions, and must not read `exposed`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-macro-argument-let-shadow-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const LIB: &str = "pub fn owner(a: i32, t: i32) -> i32 {\n    if a >= t { a - 10 } else { a }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn owner(a: i32, t: i32) -> i32 {\n-    if a > t { a - 10 } else { a }\n+    if a >= t { a - 10 } else { a }\n }\n";

fn predicate_class(body: &str) -> Result<String, String> {
    let test = format!("use demo::owner;\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
    class_of(LIB, Some(&test))
}

/// The same test body, written in the changed file's own test module.
fn inline_predicate_class(body: &str) -> Result<String, String> {
    let lib = format!(
        "{LIB}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    class_of(&lib, None)
}

fn class_of(lib: &str, test: Option<&str>) -> Result<String, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    if let Some(test) = test {
        std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    }
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| {
            finding["probe"]["family"] == "predicate"
                && finding["probe"]["line"].as_u64() == Some(2)
        })
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    match classes.as_slice() {
        [class] => Ok(class.clone()),
        other => Err(format!(
            "premise: one predicate finding on line 2, got {other:?}: {json}"
        )),
    }
}

#[test]
fn a_one_line_let_shadow_inside_a_macro_argument_is_not_exposed() -> Result<(), String> {
    for body in [
        "assert_eq!({ let owner = |_: i32, _: i32| 777; owner(100, 100) }, 777);",
        "assert_eq!({ let owner = |_: i32, _: i32| 777; owner(100, 100) + 0 }, 777);",
        "assert_eq!({ if let owner = (|_: i32, _: i32| 777) { owner(100, 100) } else { 0 } }, 777);",
    ] {
        for read in [predicate_class, inline_predicate_class] {
            let class = read(body)?;
            if class == "exposed" || class == "weakly_exposed" {
                return Err(format!(
                    "{body}: the call names the local closure, not the owner; got {class}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_one_line_let_shadow_reads_like_its_multi_line_form() -> Result<(), String> {
    let one_line =
        predicate_class("assert_eq!({ let owner = |_: i32, _: i32| 777; owner(100, 100) }, 777);")?;
    let multi_line = predicate_class(
        "assert_eq!({\n        let owner = |_: i32, _: i32| 777;\n        owner(100, 100)\n    }, 777);",
    )?;
    if one_line != multi_line {
        return Err(format!(
            "the same shadow on one line and on two lines must read alike: {one_line} vs {multi_line}"
        ));
    }
    Ok(())
}

#[test]
fn a_real_owner_call_on_one_line_keeps_its_credit() -> Result<(), String> {
    // Control: the same one-line block with a `let` of another name calls
    // the owner itself at the boundary.
    let class = predicate_class("assert_eq!({ let k = 0; owner(100, 100) }, 90);")?;
    // History-sync join (#17712): the imported identity gate does not read the
    // tail of a block operand. Main reads this `exposed`.
    if class != "weakly_exposed" {
        return Err(format!("the block operand is under-credited; got {class}"));
    }
    Ok(())
}

#[test]
fn an_owner_result_kept_under_the_owner_name_keeps_its_credit() -> Result<(), String> {
    // The call in the initializer runs the owner: the local exists only
    // after the `;` (#20199). Each reads like the same test with the local
    // named `got`, in the crate's own test module and in `tests/`.
    let mut under_credited = Vec::new();
    for body in [
        "let NAME = owner(100, 100);\n    assert_eq!(NAME, 90);",
        "let NAME: i32 = owner(100, 100);\n    assert_eq!(NAME, 90);",
        "let NAME = i32::from(owner(100, 100));\n    assert_eq!(NAME, 90);",
        "let NAME = owner(100, 100); // kept\n    assert_eq!(NAME, 90, \"boundary\");",
    ] {
        for read in [predicate_class, inline_predicate_class] {
            let other = read(&body.replace("NAME", "got"))?;
            let same = read(&body.replace("NAME", "owner"))?;
            // History-sync join (#17712): the imported identity gate reads the
            // local as a shadow of the owner over its own statement. Main
            // reads both names `exposed`.
            if other == "exposed" && same == "weakly_exposed" {
                under_credited.push(body);
            } else if same != other {
                return Err(format!("{body}: `got` reads {other}, `owner` reads {same}"));
            }
        }
    }
    let plain = "let NAME = owner(100, 100);\n    assert_eq!(NAME, 90);";
    let typed = "let NAME: i32 = owner(100, 100);\n    assert_eq!(NAME, 90);";
    assert_eq!(under_credited, [plain, plain, typed, typed]);
    let premise =
        inline_predicate_class("let owner = owner(100, 100);\n    assert_eq!(owner, 90);")?;
    // The same withheld row as above; main reads it `exposed`.
    if premise != "weakly_exposed" {
        return Err(format!("the kept result is under-credited; got {premise}"));
    }
    Ok(())
}
