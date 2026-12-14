//! #14558: a `use crate::pricing::owner as dt;` alias of a changed owner
//! credits the aliased call like the spelled path when that path settles on
//! the owner: the alias path is compared with the owner's
//! compilation-unit-relative module path (inline nesting included), never
//! with the owner's file name alone. An alias whose path ripr cannot place
//! on one function (another module's same-named function, a re-export
//! module, a dependency, a module that is not indexed, a flat bin root's
//! sibling file) keeps the reading it had before: never a direct owner call.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-crate-alias-inline-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LIB_MANIFEST: &str = "[package]\nname = \"alias_inline\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
const BIN_MANIFEST: &str = "[package]\nname = \"alias_inline\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\nautobins = false\n\n[[bin]]\nname = \"cli\"\npath = \"src/bin/cli.rs\"\n";

fn finding(files: &[(&str, &str)], diff: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    for (relative, text) in files.iter().chain([("change.diff", diff)].iter()) {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .first()
        .cloned()
        .ok_or_else(|| format!("no finding: {json}"))
}

fn relation_of<'a>(finding: &'a Value, test: &str) -> Option<&'a str> {
    finding["related_tests"]
        .as_array()?
        .iter()
        .find(|related| related["name"] == test)
        .and_then(|related| related["relation_reason"].as_str())
}

/// The call's own argument (`x = 100`, `amount = 100`) as an owner input,
/// which only a call resolved to the owner can bind.
fn observes_call_input(finding: &Value) -> bool {
    finding["activation"]["observed_values"]
        .as_array()
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row["context"] == "function_argument"
                    && row["value"].as_str().is_some_and(|v| v.ends_with("= 100"))
            })
        })
}

fn assert_credited(finding: &Value, test: &str) {
    assert_eq!(
        relation_of(finding, test),
        Some("direct_owner_call"),
        "{finding}"
    );
    assert!(observes_call_input(finding), "{finding}");
    assert_eq!(finding["classification"], "exposed", "{finding}");
}

/// The alias reads exactly as the same test spelling the path directly: the
/// credit never exceeds the direct form's, whatever limits that form has.
fn assert_reads_as_direct_form(alias: &Value, direct: &Value, test: &str) {
    assert_eq!(
        relation_of(alias, test),
        relation_of(direct, test),
        "{alias}"
    );
    assert_eq!(alias["classification"], direct["classification"], "{alias}");
    assert_eq!(
        observes_call_input(alias),
        observes_call_input(direct),
        "{alias}"
    );
}

fn assert_uncredited(finding: &Value, test: &str) {
    assert_ne!(
        relation_of(finding, test),
        Some("direct_owner_call"),
        "{finding}"
    );
    assert!(!observes_call_input(finding), "{finding}");
}

/// Inline `mod pricing` owner on line 3 of `src/lib.rs`, changed from
/// `x - 9` to `x - 10`.
fn inline_lib(mods: &str, import: &str) -> String {
    format!(
        "{mods}\n#[cfg(test)]\nmod tests {{\n    {import}\n    #[test]\n    fn aliased_inline_owner() {{\n        assert_eq!(dt(100), 90);\n    }}\n}}\n"
    )
}

const PRICING: &str =
    "mod pricing {\n    pub fn owner(x: i32) -> i32 {\n        x - 10\n    }\n}\n";
const INLINE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n mod pricing {\n     pub fn owner(x: i32) -> i32 {\n-        x - 9\n+        x - 10\n     }\n }\n";

#[test]
fn crate_alias_of_an_inline_module_owner_is_credited() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use crate::pricing::owner as dt;");
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_credited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Control: the same test spelled without an alias was already credited.
#[test]
fn unaliased_inline_module_owner_is_credited() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use crate::pricing::owner;").replace("dt(100)", "owner(100)");
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_credited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Negative: the alias names `other::owner`, not the changed `pricing::owner`.
#[test]
fn crate_alias_of_another_modules_same_named_fn_is_not_credited() -> Result<(), String> {
    let mods = format!(
        "{PRICING}mod other {{\n    pub fn owner(x: i32) -> i32 {{\n        x - 10\n    }}\n}}\n"
    );
    let lib = inline_lib(&mods, "use crate::other::owner as dt;");
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n mod pricing {\n     pub fn owner(x: i32) -> i32 {\n-        x - 9\n+        x - 10\n     }\n }\n";
    let finding = finding(&[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)], diff)?;
    assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
    assert_uncredited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Negative: sibling inline modules `a` and `b`; the diff is in `a`, the
/// alias names `b`.
#[test]
fn crate_alias_of_a_sibling_inline_module_is_not_credited() -> Result<(), String> {
    let mods = "mod a {\n    pub fn owner(x: i32) -> i32 {\n        x - 10\n    }\n}\nmod b {\n    pub fn owner(x: i32) -> i32 {\n        x - 10\n    }\n}\n";
    let lib = inline_lib(mods, "use crate::b::owner as dt;");
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n mod a {\n     pub fn owner(x: i32) -> i32 {\n-        x - 9\n+        x - 10\n     }\n }\n";
    let finding = finding(&[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)], diff)?;
    assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
    assert_uncredited(&finding, "aliased_inline_owner");
    // The same alias spelled at `a` credits the changed owner.
    let lib_a = inline_lib(mods, "use crate::a::owner as dt;");
    let finding = self::finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib_a)],
        diff,
    )?;
    assert_credited(&finding, "aliased_inline_owner");
    Ok(())
}

const BIN_CLI: &str = "mod pricing;\nuse crate::pricing::owner as dt;\n\n#[test]\nfn t() {\n    assert_eq!(dt(100), 90);\n}\n\nfn main() {}\n";
const BIN_OWNER: &str = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
const BIN_DIFF: &str = "diff --git a/src/bin/pricing.rs b/src/bin/pricing.rs\n--- a/src/bin/pricing.rs\n+++ b/src/bin/pricing.rs\n@@ -1,3 +1,3 @@\n pub fn owner(amount: i32) -> i32 {\n-    if amount > 100 {\n+    if amount >= 100 {\n         amount - 10\n";

/// A flat bin root's sibling file is not placed by call identity, so its
/// spelled path does not settle and the alias keeps its earlier reading.
/// (The spelled form `crate::pricing::owner(100)` is credited by name there
/// today; the alias does not borrow a reading ripr could not resolve.)
#[test]
fn crate_alias_of_a_flat_bin_sibling_module_owner_is_not_credited() -> Result<(), String> {
    let alias = finding(
        &[
            ("Cargo.toml", BIN_MANIFEST),
            ("src/bin/cli.rs", BIN_CLI),
            ("src/bin/pricing.rs", BIN_OWNER),
        ],
        BIN_DIFF,
    )?;
    assert_uncredited(&alias, "t");
    Ok(())
}

/// The alias names `crate::other::owner`, a sibling module of the bin root;
/// the diff is in `pricing`. The spelled path is credited by name there
/// today (#19001); the alias is not.
#[test]
fn crate_alias_of_another_flat_bin_module_is_not_credited() -> Result<(), String> {
    let cli = BIN_CLI
        .replace("mod pricing;", "mod pricing;\nmod other;")
        .replace("crate::pricing::owner", "crate::other::owner");
    let alias = finding(
        &[
            ("Cargo.toml", BIN_MANIFEST),
            ("src/bin/cli.rs", &cli),
            ("src/bin/pricing.rs", BIN_OWNER),
            ("src/bin/other.rs", BIN_OWNER),
        ],
        BIN_DIFF,
    )?;
    assert_uncredited(&alias, "t");
    Ok(())
}

/// A file-module owner aliased by `crate::` path binds the call's input and
/// reads as the same test spelling `crate::pricing::owner(100)`. The pin
/// reader credits a qualified call only for an owner in the target root
/// file, so both read `weakly_exposed` (a limit of the direct form, not of
/// the alias).
#[test]
fn crate_alias_of_a_file_module_owner_reads_as_the_direct_form() -> Result<(), String> {
    let lib = "mod pricing;\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::owner as dt;\n    #[test]\n    fn aliased_inline_owner() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let direct_lib = "mod pricing;\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn aliased_inline_owner() {\n        assert_eq!(crate::pricing::owner(100), 90);\n    }\n}\n";
    let owner = "pub fn owner(x: i32) -> i32 {\n    x - 10\n}\n";
    let diff = "diff --git a/src/pricing.rs b/src/pricing.rs\n--- a/src/pricing.rs\n+++ b/src/pricing.rs\n@@ -1,3 +1,3 @@\n pub fn owner(x: i32) -> i32 {\n-    x - 9\n+    x - 10\n }\n";
    let run = |lib: &str| {
        finding(
            &[
                ("Cargo.toml", LIB_MANIFEST),
                ("src/lib.rs", lib),
                ("src/pricing.rs", owner),
            ],
            diff,
        )
    };
    let alias = run(lib)?;
    assert_eq!(
        relation_of(&alias, "aliased_inline_owner"),
        Some("direct_owner_call"),
        "{alias}"
    );
    assert!(observes_call_input(&alias), "{alias}");
    assert_reads_as_direct_form(&alias, &run(direct_lib)?, "aliased_inline_owner");
    Ok(())
}

/// Negative: a local `let dt` rebinds the alias before the call, so the call
/// runs the closure, never the imported owner. Only the rebinding differs
/// from the credited inline case.
#[test]
fn rebound_alias_is_not_credited() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use crate::pricing::owner as dt;").replace(
        "        assert_eq!(dt(100), 90);",
        "        let dt = |x: i32| x - 10;\n        assert_eq!(dt(100), 90);",
    );
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
    assert_uncredited(&finding, "aliased_inline_owner");
    Ok(())
}

const OTHER: &str = "mod other {\n    pub fn owner(x: i32) -> i32 {\n        x - 10\n    }\n}\n";

/// A path through a re-export module names no placed definition, so it does
/// not settle: the alias keeps its earlier reading whether the facade
/// re-exports the changed owner by glob, by name, or another module's
/// same-named function.
#[test]
fn alias_through_a_reexport_module_is_not_credited() -> Result<(), String> {
    let run = |mods: &str| {
        let lib = inline_lib(mods, "use crate::facade::owner as dt;");
        finding(
            &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
            INLINE_DIFF,
        )
    };
    for facade in [
        "pub use crate::pricing::*;",
        "pub use crate::pricing::owner;",
        "pub use crate::other::owner;",
    ] {
        let mods = format!("{PRICING}{OTHER}mod facade {{\n    {facade}\n}}\n");
        let finding = run(&mods)?;
        assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
        assert_uncredited(&finding, "aliased_inline_owner");
    }
    Ok(())
}

/// A dependency's same-named function and a module ripr does not index are
/// paths that settle on nothing: the alias is not the changed owner's call.
#[test]
fn alias_of_a_path_ripr_cannot_place_is_not_credited() -> Result<(), String> {
    for import in [
        "use extdep::owner as dt;",
        "use extdep::pricing::owner as dt;",
        "use crate::nowhere::owner as dt;",
    ] {
        let lib = inline_lib(PRICING, import);
        let finding = finding(
            &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
            INLINE_DIFF,
        )?;
        assert_uncredited(&finding, "aliased_inline_owner");
    }
    Ok(())
}

/// A library function with a same-named twin in the package's binary
/// target: the twin has no rival identity that could refuse the written
/// call, so the library test's alias is not written and the changed twin
/// gains no direct call from it.
#[test]
fn alias_beside_a_same_named_fn_in_the_other_target_is_not_credited() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use crate::pricing::owner as dt;");
    let main = format!("{PRICING}fn main() {{}}\n");
    let diff = INLINE_DIFF.replace("src/lib.rs", "src/main.rs");
    let finding = finding(
        &[
            ("Cargo.toml", LIB_MANIFEST),
            ("src/lib.rs", &lib),
            ("src/main.rs", &main),
        ],
        &diff,
    )?;
    assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
    assert_uncredited(&finding, "aliased_inline_owner");
    Ok(())
}

/// A test is rewritten whole or not at all. With a second alias the test
/// calls that does not settle, the settled alias keeps its earlier reading
/// too; without that second call the same test is credited.
#[test]
fn an_unsettled_second_alias_keeps_the_whole_test_unwritten() -> Result<(), String> {
    let imports = "use crate::pricing::owner as dt;\n    use extdep::helper as h;";
    let mixed = inline_lib(PRICING, imports).replace(
        "assert_eq!(dt(100), 90);",
        "let _ = h(1);\n        assert_eq!(dt(100), 90);",
    );
    let run = |lib: &str| {
        finding(
            &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", lib)],
            INLINE_DIFF,
        )
    };
    assert_uncredited(&run(&mixed)?, "aliased_inline_owner");
    // The unsettled alias imported but never called decides nothing.
    assert_credited(&run(&inline_lib(PRICING, imports))?, "aliased_inline_owner");
    Ok(())
}

/// An unsettled alias beside a spelled owner call leaves the test's text as
/// the source has it, and the assertion on the spelled call keeps its pin:
/// the assertion-context reader answers for the unwritten text too.
#[test]
fn an_unsettled_alias_does_not_cost_a_spelled_owner_call_its_pin() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use extdep::helper as h;").replace(
        "assert_eq!(dt(100), 90);",
        "let _ = h(1);\n        assert_eq!(crate::pricing::owner(100), 90);",
    );
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_credited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Negative: a second binding of the alias name makes it ambiguous.
#[test]
fn doubly_imported_alias_is_not_credited() -> Result<(), String> {
    let mods = format!(
        "{PRICING}mod other {{\n    pub fn owner(x: i32) -> i32 {{\n        x - 10\n    }}\n}}\n"
    );
    let lib = inline_lib(
        &mods,
        "use crate::pricing::owner as dt;\n    use crate::other::owner as dt;",
    );
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_uncredited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Whether an owner input of the finding is the method call's argument.
fn observes_input_five(finding: &Value) -> bool {
    finding["activation"]["observed_values"]
        .as_array()
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row["context"] == "function_argument"
                    && row["value"].as_str().is_some_and(|v| v.ends_with("= 5"))
            })
        })
}

/// Negative (#14558 review): `h.dt(5)` on another line is a method of an
/// unrelated type, not the alias. Only the bare `dt(100)` is the owner's
/// call; the method call's argument is never an owner input.
#[test]
fn a_method_named_like_the_alias_is_not_the_owner_call() -> Result<(), String> {
    let lib = inline_lib(PRICING, "use crate::pricing::owner as dt;\n    struct Helper;\n    impl Helper {\n        fn dt(&self, x: i32) -> i32 {\n            x\n        }\n    }").replace(
        "        assert_eq!(dt(100), 90);",
        "        let helper = Helper;\n        assert_eq!(helper.dt(5), 5);\n        assert_eq!(dt(100), 90);",
    );
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_credited(&finding, "aliased_inline_owner");
    assert!(!observes_input_five(&finding), "{finding}");
    Ok(())
}

/// Negative (#14558 review): the import is read at the file, the rewritten
/// path would be read inside the test, where the test's own `mod pricing`
/// answers the first segment. The alias is refused, not credited.
#[test]
fn a_test_local_module_capturing_the_first_segment_is_not_credited() -> Result<(), String> {
    let lib = format!(
        "{PRICING}use pricing::owner as dt;\n#[cfg(test)]\n#[test]\nfn aliased_inline_owner() {{\n    mod pricing {{\n        pub fn owner(x: i32) -> i32 {{\n            x - 10\n        }}\n    }}\n    assert_eq!(dt(100), 90);\n}}\n"
    );
    let finding = finding(
        &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", &lib)],
        INLINE_DIFF,
    )?;
    assert_eq!(finding["probe"]["expression"], "x - 10", "{finding}");
    assert_uncredited(&finding, "aliased_inline_owner");
    Ok(())
}

/// Control for the capture negative: the same file without the local module
/// reads as the spelled path, so the refusal above is the capture's doing.
#[test]
fn a_file_level_alias_with_no_capturing_item_reads_as_the_direct_form() -> Result<(), String> {
    let file = |import: &str, call: &str| {
        format!(
            "{PRICING}{import}#[cfg(test)]\n#[test]\nfn aliased_inline_owner() {{\n    assert_eq!({call}(100), 90);\n}}\n"
        )
    };
    let run = |lib: &str| {
        finding(
            &[("Cargo.toml", LIB_MANIFEST), ("src/lib.rs", lib)],
            INLINE_DIFF,
        )
    };
    let alias = run(&file("use pricing::owner as dt;\n", "dt"))?;
    let direct = run(&file("", "pricing::owner"))?;
    assert_eq!(
        relation_of(&alias, "aliased_inline_owner"),
        Some("direct_owner_call"),
        "{alias}"
    );
    assert!(observes_call_input(&alias), "{alias}");
    assert_reads_as_direct_form(&alias, &direct, "aliased_inline_owner");
    Ok(())
}
