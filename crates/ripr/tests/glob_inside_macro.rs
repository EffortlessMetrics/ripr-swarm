//! A glob import in the body of a macro leaves the standard assertions of the
//! package alone, as a written glob does (#23179; RIPR-SPEC-0369). So does a
//! `#[macro_use]` in a macro's arguments, outside its own file (#23181;
//! RIPR-SPEC-0197).

use ripr::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// [`class_beside`] a module `field` that holds `body` in a macro it invokes.
fn class(body: &str, assertion: &str) -> Result<String, String> {
    class_beside(
        "",
        &format!(
            "use core::num;\nmacro_rules! one {{ ($t:ty) => {{ {body} impl crate::Value for $t {{}} }}; }}\none!(u8);\n"
        ),
        assertion,
    )
}

/// The class of `n > 5` to `n >= 5` in a package with the module `field`, with
/// a unit test that calls `assertion` in a library that starts with `head`.
fn class_beside(head: &str, field: &str, assertion: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-glob-inside-macro-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let library = format!(
        "mod field; {head}\npub trait Value {{}}\npub fn rate(n: u32) -> u32 {{\n    if n >= 5 {{ 1 }} else {{ 0 }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn boundary() {{\n        {assertion}\n    }}\n}}\n"
    );
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = 'a'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("src/lib.rs", library.as_str()),
        ("src/field.rs", field),
        (
            "change.diff",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4 +4 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\n",
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

const BOTH: &str = "assert_eq!(rate(5), 1); assert_eq!(rate(4), 0);";

#[test]
fn a_glob_in_a_macro_body_leaves_the_assertions_alone() -> Result<(), String> {
    for body in [
        "",
        "use num::*;",
        "use ::other::*;",
        "mod inner { pub use other::*; }",
    ] {
        assert_eq!(class(body, BOTH)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_macro_body_that_may_bind_the_assertion_keeps_the_doubt() -> Result<(), String> {
    for body in [
        "use num::*; use other::assert_eq;",
        "#[macro_use] extern crate other;",
        "macro_rules! assert_eq { ($($t:tt)*) => {} }",
    ] {
        assert_ne!(class(body, BOTH)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_macro_use_in_macro_arguments_reaches_its_own_file_alone() -> Result<(), String> {
    let gate = "macro_rules! gate { ($($i:item)*) => { $($i)* }; }\n";
    for item in [
        "gate! { #[macro_use] mod trace; }",
        "gate! { mod plain; #[macro_use] mod trace; }",
    ] {
        let field = format!("{gate}{item}\n");
        assert_eq!(class_beside("", &field, BOTH)?, "exposed", "{item}");
        let head = field.replace('\n', " ");
        assert_ne!(class_beside(&head, "", BOTH)?, "exposed", "{item}");
    }
    for item in [
        "gate! { #[no_implicit_prelude] mod trace; }",
        "gate! { #[macro_use] mod trace; #[no_implicit_prelude] mod plain; }",
    ] {
        let field = format!("{gate}{item}\n");
        assert_ne!(class_beside("", &field, BOTH)?, "exposed", "{item}");
    }
    Ok(())
}
