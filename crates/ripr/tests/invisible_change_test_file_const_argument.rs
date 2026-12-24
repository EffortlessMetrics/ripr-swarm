//! Public-API controls for the equal-value reading (#8659) when the asserted
//! call's argument is an integer `const` of the test's own file (#20188).
//!
//! The owner is `pub fn price(q: u32, r: u32) -> u32 { q + r + 1 }`, changed
//! from `q * r + 1`. Each case is the rest of `src/lib.rs` after the owner.
//! `const A: u32 = 2; assert_eq!(price(A, A), 5)` is the call `price(2, 2)`:
//! it gives 5 for either version, so the finding must not read `exposed`. A
//! const that separates the versions keeps `exposed`, and so does every file
//! whose text leaves open which `A` the test names. Every case writes a small
//! crate and reads the finding through `check_workspace`.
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
            "ripr-invisible-change-test-file-const-{}-{}",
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

fn return_value_finding(rest: &str, others: &[(&str, &str)]) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!("pub fn price(q: u32, r: u32) -> u32 {{\n    q + r + 1\n}}\n{rest}");
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    for (name, text) in others {
        std::fs::write(scratch.0.join("src").join(name), text)
            .map_err(|error| error.to_string())?;
    }
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    q * r + 1\n+    q + r + 1\n";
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

/// A `#[cfg(test)] mod tests` whose items are `items` after `imports`.
fn test_module(imports: &str, items: &str) -> String {
    format!("\n#[cfg(test)]\nmod tests {{\n{imports}{items}}}\n")
}

/// The one test, as an item of a module, with `body` as its statements.
fn test_fn(body: &str) -> String {
    format!("    #[test]\n    fn t() {{\n        {body}\n    }}\n")
}

const GLOB: &str = "    use super::*;\n";

fn expect_class(cases: &[String], expected: &str) -> Result<(), String> {
    for rest in cases {
        let finding = return_value_finding(rest, &[])?;
        let class = classification(&finding);
        if class != expected {
            return Err(format!(
                "expected {expected} for {rest}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_test_file_const_is_folded_like_the_literal() -> Result<(), String> {
    let twice = test_fn("assert_eq!(price(A, A), 5);");
    expect_class(
        &[
            // The const beside the test.
            test_module(GLOB, &format!("    const A: u32 = 2;\n{twice}")),
            // The const at the file's root, read through `use super::*;`.
            format!("\nconst A: u32 = 2;\n{}", test_module(GLOB, &twice)),
            // Two consts, a const beside a literal, a const beside a local.
            test_module(
                GLOB,
                &format!(
                    "    const A: u32 = 2;\n    const B: u32 = 2;\n{}",
                    test_fn("assert_eq!(price(A, B), 5);")
                ),
            ),
            test_module(
                GLOB,
                &format!(
                    "    const A: u32 = 2;\n{}",
                    test_fn("assert_eq!(price(A, 2), 5);")
                ),
            ),
            test_module(
                GLOB,
                &format!(
                    "    const A: u32 = 2;\n{}",
                    test_fn("let b = 2;\n        assert_eq!(price(A, b), 5);")
                ),
            ),
            // Attributes the compiler reads itself add no item to the module.
            format!(
                "\nconst A: u32 = 2;\n{}",
                test_module(
                    GLOB,
                    &format!(
                        "    #[derive(Clone, Debug, PartialEq)]\n    #[cfg(test)]\n    struct Q;\n{twice}"
                    )
                )
            ),
            // A suffixed literal and a longer name.
            test_module(
                GLOB,
                &format!(
                    "    const TWO_ITEMS: u32 = 2u32;\n{}",
                    test_fn("assert_eq!(price(TWO_ITEMS, TWO_ITEMS), 5);")
                ),
            ),
            // The test and the const as direct items of the file.
            "\nconst A: u32 = 2;\n\n#[test]\nfn t() {\n    assert_eq!(price(A, A), 5);\n}\n"
                .to_string(),
            // A formatting macro beside the assertion declares no item.
            test_module(
                GLOB,
                &format!(
                    "    const A: u32 = 2;\n{}",
                    test_fn("println!(\"{}\", A);\n        assert_eq!(price(A, A), 5);")
                ),
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_test_file_const_that_separates_the_versions_stays_exposed() -> Result<(), String> {
    let twice = test_fn("assert_eq!(price(A, A), 7);");
    expect_class(
        &[
            test_module(GLOB, &format!("    const A: u32 = 3;\n{twice}")),
            format!("\nconst A: u32 = 3;\n{}", test_module(GLOB, &twice)),
        ],
        "exposed",
    )
}

#[test]
fn a_name_the_file_does_not_settle_keeps_its_verdict() -> Result<(), String> {
    // Each file holds an `A` that is 2 and the test names another `A` that is
    // 3, so the test tells the versions apart. Reading the 2 would take that
    // credit away.
    let twice = test_fn("assert_eq!(price(A, A), 7);");
    expect_class(
        &[
            // A const in the test body is found before the file's.
            format!(
                "\nconst A: u32 = 2;\n{}",
                test_module(
                    GLOB,
                    &test_fn("const A: u32 = 3;\n        assert_eq!(price(A, A), 7);")
                )
            ),
            // The module's own const is found before the glob import's.
            format!(
                "\npub const A: u32 = 2;\n{}",
                test_module(GLOB, &format!("    const A: u32 = 3;\n{twice}"))
            ),
            // The module imports another module's items, not the file's.
            format!(
                "\npub const A: u32 = 2;\npub mod other {{\n    pub const A: u32 = 3;\n}}\n{}",
                test_module("    use super::other::*;\n    use super::price;\n", &twice)
            ),
            // An explicit import of the name is found before the glob's.
            format!(
                "\npub const A: u32 = 2;\npub mod other {{\n    pub const B: u32 = 3;\n}}\n{}",
                test_module("    use super::*;\n    use super::other::B as A;\n", &twice)
            ),
            // A raw identifier declares the same name.
            format!(
                "\npub const A: u32 = 2;\n{}",
                test_module(GLOB, &format!("    const r#A: u32 = 3;\n{twice}"))
            ),
            // So does a spelling that normalizes to it (KELVIN SIGN is `K`).
            format!(
                "\npub const K: u32 = 2;\n{}",
                test_module(
                    GLOB,
                    &format!(
                        "    const \u{212A}: u32 = 3;\n{}",
                        test_fn("assert_eq!(price(K, K), 7);")
                    )
                )
            ),
            // One of two declarations is compiled out.
            test_module(
                GLOB,
                &format!(
                    "    #[cfg(any())]\n    const A: u32 = 2;\n    #[cfg(all())]\n    const A: u32 = 3;\n{twice}"
                ),
            ),
        ],
        "exposed",
    )
}

/// Files beside `src/lib.rs` that hold the `A` the test really names.
const OTHER_FILES: &[(&str, &str)] = &[
    ("k.rs", "pub const A: u32 = 3;\n"),
    (
        "put.rs",
        "macro_rules! put {\n    ($name:ident) => {\n        const $name: u32 = 3;\n    };\n}\n",
    ),
    ("items.in", "const A: u32 = 3;\n"),
];

#[test]
fn an_a_from_another_file_keeps_its_verdict() -> Result<(), String> {
    // `src/lib.rs` declares one `A`, and it is 2. The test names an `A` of
    // another file that is 3, so it tells the versions apart. The file's one
    // declaration alone cannot show that: each row is refused by the rule its
    // comment names.
    let twice = test_fn("assert_eq!(price(A, A), 7);");
    let root = "\n#[macro_use]\nmod put;\npub mod k;\npub const A: u32 = 2;\n";
    let rows = [
        // No `use super::*;` in the module.
        format!(
            "{root}{}",
            test_module("    use super::price;\n    use crate::k::*;\n", &twice)
        ),
        // A `use` spells the name.
        format!(
            "{root}{}",
            test_module("    use super::*;\n    use crate::k::A;\n", &twice)
        ),
        // The file's one `A` is an item of another module than the test.
        format!(
            "\npub mod k;\nuse k::*;\npub mod other {{\n    pub const A: u32 = 2;\n}}\n\n{twice}"
        ),
        // A macro call among the module's items adds the const.
        format!(
            "{root}{}",
            test_module(GLOB, &format!("    include!(\"items.in\");\n{twice}"))
        ),
        // An attribute macro on an item of the module adds the const.
        format!(
            "{root}{}",
            test_module(GLOB, &format!("    #[make::a]\n    struct Q;\n{twice}"))
        ),
        // So does a derive macro.
        format!(
            "{root}{}",
            test_module(
                GLOB,
                &format!("    #[derive(Clone, MakeA)]\n    struct Q;\n{twice}")
            )
        ),
        // A macro in the test body adds the const.
        format!(
            "{root}{}",
            test_module(
                GLOB,
                &test_fn("put!(A);\n        assert_eq!(price(A, A), 7);")
            )
        ),
        // A `use` in the test body is found before the file's items.
        format!(
            "{root}{}",
            test_module(
                GLOB,
                &test_fn("use crate::k::*;\n        assert_eq!(price(A, A), 7);")
            )
        ),
    ];
    for rest in &rows {
        let finding = return_value_finding(rest, OTHER_FILES)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!("expected exposed for {rest}, found {class}"));
        }
    }
    // The same files with a test that names the file's own `A`: the rows
    // above are refused by their rule, not by the other files.
    let read = format!(
        "{root}{}",
        test_module(GLOB, &test_fn("assert_eq!(price(A, A), 5);"))
    );
    let finding = return_value_finding(&read, OTHER_FILES)?;
    match classification(&finding) {
        "weakly_exposed" => Ok(()),
        class => Err(format!("expected weakly_exposed for {read}, found {class}")),
    }
}
