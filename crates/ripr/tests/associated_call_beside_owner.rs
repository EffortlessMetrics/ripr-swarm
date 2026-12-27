//! Public-API cases for `T::name(..)` called from a test beside the type's
//! declaration in the owner's own file (#17892).
//!
//! The owner is an associated function of `Size` whose tail changes from
//! `* 1000` to `* 1024`. Each case is one whole `src/lib.rs`: the library
//! text, then the test module. A test in `mod tests { use super::*; }` that
//! compares `Size::kb(2)` with the new value pins the owner's return value,
//! so the finding reads `exposed`. Where the bare `Size` in the test may be
//! another type, or the assertion does not hold the owner call's value, the
//! finding must not read `exposed`.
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
            "ripr-associated-beside-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The `return_value` finding for `diff` over a one-file crate whose
/// `src/lib.rs` is `lib`.
fn return_value_finding_in(lib: &str, diff: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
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

fn classification(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

/// The related row for the one test, with the assertion ripr selected.
fn related_oracle(finding: &Value) -> String {
    finding["related_tests"]
        .as_array()
        .and_then(|rows| rows.first())
        .map(|row| {
            format!(
                "{} via {}",
                row["oracle"].as_str().unwrap_or(""),
                row["relation_reason"].as_str().unwrap_or("")
            )
        })
        .unwrap_or_default()
}

const SCALAR: &str = "pub struct Size(pub u64);\n\nimpl Size {\n    pub fn kb(n: u64) -> u64 {\n        n * 1024\n    }\n}\n";
const TUPLE: &str = "#[derive(Debug, PartialEq)]\npub struct Size(pub u64);\n\nimpl Size {\n    pub fn kb(n: u64) -> Self {\n        Self(n * 1024)\n    }\n\n    pub fn mb(n: u64) -> Self {\n        Size(n * 1_000_000)\n    }\n}\n";
const DURATION: &str = "pub struct Duration(pub u64);\n\nimpl Duration {\n    pub fn from_secs(n: u64) -> u64 {\n        n * 1024\n    }\n}\n";

/// The finding for the `* 1000` to `* 1024` edit of `kb` in `library`, with
/// one test module whose imports are `uses` and whose one test is `body`.
fn finding(library: &str, extra: &str, uses: &str, body: &str) -> Result<Value, String> {
    let lib = format!(
        "{library}{extra}\n#[cfg(test)]\nmod tests {{\n    {uses}\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    let (line, after) = lib
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains("n * 1024"))
        .map(|(at, text)| (at + 1, text.to_string()))
        .ok_or("the library must hold the changed line")?;
    let before = after.replace("1024", "1000");
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    return_value_finding_in(&lib, &diff)
}

#[test]
fn an_associated_call_beside_the_type_pins_the_return_value() -> Result<(), String> {
    let cases = [
        // The issue's row: a scalar tail through the parent glob.
        (SCALAR, "use super::*;", "assert_eq!(Size::kb(2), 2048);"),
        // One plain import of the type from the parent.
        (SCALAR, "use super::Size;", "assert_eq!(Size::kb(2), 2048);"),
        // The whole tuple value.
        (
            TUPLE,
            "use super::*;",
            "assert_eq!(Size::kb(2), Size(2048));",
        ),
        // The #12796 projection of a `Self(..)` tail, inline and bound.
        (TUPLE, "use super::*;", "assert_eq!(Size::kb(2).0, 2048);"),
        (
            TUPLE,
            "use super::*;",
            "let s = Size::kb(2);\n        assert_eq!(s.0, 2048);",
        ),
    ];
    for (library, uses, body) in cases {
        let finding = finding(library, "", uses, body)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!(
                "expected exposed for `{uses}` / {body}, found {class} ({}): {finding}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn a_type_name_that_may_be_another_type_is_not_a_pin() -> Result<(), String> {
    let other_module = "\npub mod other {\n    pub struct Sz;\n\n    impl Sz {\n        pub fn kb(_: u64) -> u64 {\n            2048\n        }\n    }\n}\n";
    let other_type = "\npub struct Other;\n\nimpl Other {\n    pub fn kb(_: u64) -> u64 {\n        2048\n    }\n}\n";
    let cases = [
        // The test module declares its own `Size`, which beats the glob.
        (
            SCALAR,
            "",
            "use super::*;\n    struct Size;\n    impl Size {\n        fn kb(_: u64) -> u64 {\n            2048\n        }\n    }",
            "assert_eq!(Size::kb(2), 2048);",
        ),
        // The name is a rename of another type.
        (
            SCALAR,
            other_module,
            "use super::other::Sz as Size;",
            "assert_eq!(Size::kb(2), 2048);",
        ),
        // The test body declares its own `Size`.
        (
            SCALAR,
            "",
            "use super::*;",
            "struct Size;\n        impl Size {\n            fn kb(_: u64) -> u64 {\n                2048\n            }\n        }\n        assert_eq!(Size::kb(2), 2048);",
        ),
        // A module-level macro in the test module may emit the declaration.
        (
            SCALAR,
            "",
            "use super::*;\n    macro_rules! shadow {\n        ($n:ident) => {\n            struct $n;\n            impl $n {\n                fn kb(_: u64) -> u64 {\n                    2048\n                }\n            }\n        };\n    }\n    shadow!(Size);",
            "assert_eq!(Size::kb(2), 2048);",
        ),
        // An explicit import of a nested module's `Size` beats the glob.
        (
            SCALAR,
            "",
            "use super::*;\n    mod deep {\n        pub struct Size;\n        impl Size {\n            pub fn kb(_: u64) -> u64 {\n                2048\n            }\n        }\n    }\n    use deep::Size;",
            "assert_eq!(Size::kb(2), 2048);",
        ),
        // An explicit import gives the name to the standard library's type.
        (
            DURATION,
            "",
            "use std::time::Duration;",
            "assert_eq!(Duration::from_secs(2), Duration::new(2, 0));",
        ),
        // No parent glob: the name can only come from the other glob.
        (
            DURATION,
            "",
            "use std::time::*;",
            "assert_eq!(Duration::from_secs(2), Duration::new(2, 0));",
        ),
        // The parent glob is conditional; without it the name is std's.
        (
            DURATION,
            "",
            "#[cfg(feature = \"own\")]\n    use super::*;\n    #[cfg(not(feature = \"own\"))]\n    use std::time::*;",
            "assert_eq!(Duration::from_secs(2), Duration::new(2, 0));",
        ),
        // The asserted call is another type's function of the same name.
        (
            SCALAR,
            other_type,
            "use super::*;",
            "let _ = Size::kb(2);\n        assert_eq!(Other::kb(2), 2048);",
        ),
        // The owner's value is dropped; the assertion shares the type name.
        (
            TUPLE,
            "",
            "use super::*;",
            "let _ = Size::kb(1);\n        assert_eq!(Size::mb(5).0, 5_000_000);",
        ),
    ];
    for (library, extra, uses, body) in cases {
        let finding = finding(library, extra, uses, body)?;
        let class = classification(&finding);
        if class == "exposed" {
            return Err(format!(
                "a `Size` that may be another type read exposed for `{uses}` / {body} ({}): {finding}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}
