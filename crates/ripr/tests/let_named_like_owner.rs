//! #20199: `let owner = owner(..);` stores the owner's result in a local of
//! the same name. The call in the initializer still names the function (the
//! local is in scope only after the `;`), so the test reads like any other
//! name, while a closure bound to the name and called later stays shadowed.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-let-named-like-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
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
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let test = format!("use demo::owner;\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
    std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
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
fn a_local_named_like_the_owner_reads_like_any_other_name() -> Result<(), String> {
    let control = predicate_class("let got = owner(100, 100);\n    assert_eq!(got, 90);")?;
    if control != "exposed" {
        return Err(format!(
            "premise: the boundary call pins the change; got {control}"
        ));
    }
    // Each body is run with the local named `got` and named `owner`; the
    // name must not change the reading.
    let mut under_credited = Vec::new();
    for body in [
        "let NAME = owner(100, 100);\n    assert_eq!(NAME, 90);",
        "let NAME: i32 = owner(100, 100);\n    assert_eq!(NAME, 90);",
        "let NAME = owner(100, 100) + 0;\n    assert_eq!(NAME, 90);",
        "let a = 100;\n    let NAME = owner(a, 100);\n    assert_eq!(NAME, 90);",
        "let NAME = owner(\n        100,\n        100,\n    );\n    assert_eq!(NAME, 90);",
    ] {
        let other = predicate_class(&body.replace("NAME", "got"))?;
        let same = predicate_class(&body.replace("NAME", "owner"))?;
        if other == "exposed" && same == "weakly_exposed" {
            under_credited.push(body);
        } else if same != other {
            return Err(format!("{body}: `got` reads {other}, `owner` reads {same}"));
        }
    }
    // History-sync join (#17712): the imported identity gate reads the local
    // as a shadow of the owner over its own statement. Main credits these.
    assert_eq!(
        under_credited,
        [
            "let NAME = owner(100, 100);\n    assert_eq!(NAME, 90);",
            "let NAME: i32 = owner(100, 100);\n    assert_eq!(NAME, 90);",
            "let a = 100;\n    let NAME = owner(a, 100);\n    assert_eq!(NAME, 90);"
        ]
    );
    Ok(())
}

#[test]
fn a_closure_bound_to_the_owner_name_stays_shadowed() -> Result<(), String> {
    for body in [
        "let owner = |_: i32, _: i32| 777;\n    assert_eq!(owner(100, 100), 777);",
        "let owner = |_: i32, _: i32| 777; assert_eq!(owner(100, 100), 777);",
    ] {
        let class = predicate_class(body)?;
        if class == "exposed" || class == "weakly_exposed" {
            return Err(format!(
                "{body}: the boundary call names the local closure, not the owner; got {class}"
            ));
        }
    }
    Ok(())
}
