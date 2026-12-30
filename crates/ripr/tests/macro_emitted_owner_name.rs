//! End-to-end witness for #14087 shape C: an item-position macro invocation
//! in the test's scope may emit a `fn` or a `use` of the owner's name, so a
//! bare call of that name may run the macro's item and not the owner.
//!
//! The call is then no confirmed use of the owner: the test keeps no
//! `exposed` reading. A macro that cannot spell the name (a std expression
//! macro, a definition or input that never declares it) changes nothing.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } }\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,1 +1,1 @@
-pub fn render(x: i32) -> i32 { if x >= 100 { 10 } else { 0 } }
+pub fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } }
";

const CALLS: &str = "assert_eq!(render(100), 10);\n        assert_eq!(render(99), 0);";

/// The class of the one finding on line 1 for a `tests` module holding
/// `items` and then a test whose body is `body`, beside `extra` after the
/// owner.
fn class_of(extra: &str, items: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-macro-emitted-owner-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let lib = format!(
        "{OWNER}{extra}
#[cfg(test)]
mod tests {{
    use super::*;
{items}
    #[test]
    fn t() {{
        {body}
    }}
}}
"
    );
    let written = (|| -> Result<ExposureClass, String> {
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"macro-owner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|error| error.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.location.line == 1)
            .ok_or_else(|| format!("premise: a finding on line 1 of {lib}"))?;
        Ok(finding.class.clone())
    })();
    let _ = std::fs::remove_dir_all(&root);
    written
}

const DEFINES_RENDER: &str = "    macro_rules! def { () => { fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } } } }\n    def!();\n";

#[test]
fn a_control_without_a_macro_is_exposed() -> Result<(), String> {
    assert_eq!(class_of("", "", CALLS)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_macro_that_emits_a_fn_of_the_owner_name_is_not_exposed() -> Result<(), String> {
    assert_eq!(
        class_of("", DEFINES_RENDER, CALLS)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_macro_in_the_test_body_that_emits_the_name_is_not_exposed() -> Result<(), String> {
    let body = format!(
        "macro_rules! def {{ () => {{ fn render(x: i32) -> i32 {{ x }} }} }}\n        def!();\n        {CALLS}"
    );
    // The body-local `fn render` rival is caught by the existing block
    // bindings route, which reads the call as an unsettled rival.
    assert_eq!(class_of("", "", &body)?, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn a_macro_that_emits_a_use_of_another_render_is_not_exposed() -> Result<(), String> {
    let extra = "pub mod b { pub fn render(x: i32) -> i32 { x } }\n";
    let items = "    macro_rules! imp { () => { use crate::b::render; } }\n    imp!();\n";
    assert_eq!(
        class_of(extra, items, CALLS)?,
        ExposureClass::InfectionUnknown
    );
    Ok(())
}

#[test]
fn a_macro_handed_the_name_as_an_argument_is_not_exposed() -> Result<(), String> {
    let items = "    macro_rules! def { ($n:ident) => { fn $n(x: i32) -> i32 { x } } }\n    def!(render);\n";
    assert_eq!(class_of("", items, CALLS)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_local_macro_reaching_the_name_through_another_macro_is_not_exposed() -> Result<(), String> {
    let items = "    macro_rules! inner { () => { fn render(x: i32) -> i32 { x } } }\n    macro_rules! outer { () => { inner!(); } }\n    outer!();\n";
    assert_eq!(class_of("", items, CALLS)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn an_unseen_macro_with_no_input_is_not_exposed() -> Result<(), String> {
    assert_eq!(
        class_of("", "    emit_helpers!();\n", CALLS)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn std_and_unrelated_macros_keep_the_credit() -> Result<(), String> {
    // A std expression macro cannot declare an item; a local macro whose
    // definition and input never spell `render` cannot emit one either; an
    // unseen macro whose input does not hand the name over is not read.
    let items = "    macro_rules! helper { () => { fn other(x: i32) -> i32 { x } } }\n    helper!();\n    thread_local! { static COUNT: std::cell::Cell<u32> = std::cell::Cell::new(0); }\n";
    let body = format!("let v = vec![1, 2];\n        assert!(!v.is_empty());\n        {CALLS}");
    assert_eq!(class_of("", items, &body)?, ExposureClass::Exposed);
    assert_eq!(class_of("", "", &body)?, ExposureClass::Exposed);
    Ok(())
}

/// Over-refusal controls: each macro below cannot bind the owner's name, so
/// the call keeps its credit and the finding stays `exposed`.
#[test]
fn a_file_level_include_keeps_the_credit() -> Result<(), String> {
    // The owner is declared in the same scope as the `include!`, so a macro
    // cannot also emit it. Nor can the included file rebind the test's
    // `assert_eq!`: rustc refuses that call as ambiguous (E0659, #16197), so
    // in a crate that compiles these calls tell the versions apart.
    let extra = "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n";
    assert_eq!(class_of(extra, "", CALLS)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_include_in_a_non_test_module_keeps_the_credit() -> Result<(), String> {
    let extra = "mod generated { include!(\"gen.rs\"); }\n";
    assert_eq!(class_of(extra, "", CALLS)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_unseen_macro_handed_another_name_keeps_the_credit() -> Result<(), String> {
    // A function pointer of an unrelated name handed to a macro in the test
    // module: the input never spells `render`.
    let items = "    fn helper() {}\n    run_with!(helper);\n";
    assert_eq!(class_of("", items, CALLS)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn macro_calls_in_the_test_body_keep_the_class_the_body_scan_gives_them() -> Result<(), String> {
    // A path-qualified or non-std statement macro in the body is already
    // opaque to the generated-body handling (#12320), independent of this
    // guard. Nothing in it spells an exit, so it is an unknown that names the
    // macro, not a gap (#20465). Pinned so a drift in either direction shows.
    let qualified = format!("std::println!();\n        {CALLS}");
    assert_eq!(class_of("", "", &qualified)?, ExposureClass::StaticUnknown);
    let handed = format!("run_with!(helper);\n        {CALLS}");
    assert_eq!(
        class_of("", "    fn helper() {}\n", &handed)?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn a_proptest_shaped_macro_stays_unknown_as_before() -> Result<(), String> {
    // A test declared inside an unseen item macro was already withheld by the
    // macro-generated-test handling; this change neither adds nor lifts that.
    let items = "    proptest! { #[test] fn p(x in 0..9) { assert_eq!(render(x), render(x)); } }\n";
    assert_eq!(class_of("", items, CALLS)?, ExposureClass::StaticUnknown);
    Ok(())
}
