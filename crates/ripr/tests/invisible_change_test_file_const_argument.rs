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
//! #21740 adds the same reading for a `const` the test brings in by an item
//! (`{ use k::x; assert_eq!(price(x, x), 5) }`).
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

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

fn return_value_finding(rest: &str, others: &[(&str, &str)]) -> Result<Value, String> {
    finding_under(MANIFEST, rest, others)
}

fn finding_under(manifest: &str, rest: &str, others: &[(&str, &str)]) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let lib = format!("pub fn price(q: u32, r: u32) -> u32 {{\n    q + r + 1\n}}\n{rest}");
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    for (name, text) in others {
        let path = scratch.0.join("src").join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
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
    ("items.in", "const A: u32 = 3;\n"),
];

#[test]
fn an_a_from_another_file_keeps_its_verdict() -> Result<(), String> {
    // `src/lib.rs` declares one `A`, and it is 2. The test names an `A` of
    // another file that is 3, so it tells the versions apart. The file's one
    // declaration alone cannot show that: each row is refused by the rule its
    // comment names.
    let twice = test_fn("assert_eq!(price(A, A), 7);");
    let root = "\npub mod k;\npub const A: u32 = 2;\n";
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
            "\npub mod k;\npub use k::*;\npub mod other {{\n    pub const A: u32 = 2;\n}}\n{}",
            test_module(GLOB, &twice)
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
    ];
    let mut wrong = Vec::new();
    for rest in &rows {
        let finding = return_value_finding(rest, OTHER_FILES)?;
        let class = classification(&finding);
        if class != "exposed" {
            wrong.push(format!("expected exposed for {rest}, found {class}"));
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("\n"));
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

/// A test module holding `mod k { x }` and `mod j { x }` beside one test.
fn imported(k: u32, j: u32, body: &str) -> String {
    test_module(
        GLOB,
        &format!(
            "    mod k {{\n        pub const x: u32 = {k};\n    }}\n    mod j {{\n        pub const x: u32 = {j};\n    }}\n{}",
            test_fn(body)
        ),
    )
}

#[test]
fn a_const_brought_in_by_an_item_is_folded_like_the_literal() -> Result<(), String> {
    // #21740: `x` is 2, so `price(x, x)` is 5 for either version.
    let pin = "assert_eq!(price(x, x), 5);";
    let bodies = [
        format!("{{ use k::x; {pin} }}"),
        format!("use k::x;\n        {pin}"),
        "{ use k::x as y; assert_eq!(price(y, y), 5); }".to_string(),
        format!("{{ use k::*; {pin} }}"),
        format!("{{ use self::k::x; {pin} }}"),
        format!("{{ use k::x; {{ {pin} }} }}"),
        format!("{{ const x: u32 = 2; {pin} }}"),
        format!("const x: u32 = 2;\n        {pin}"),
    ];
    let mut cases: Vec<String> = bodies.iter().map(|body| imported(2, 3, body)).collect();
    // The inner block's import is found before the outer one's.
    cases.push(imported(
        2,
        3,
        &format!("{{ use j::x; {{ use k::x; {pin} }} }}"),
    ));
    // The file's const through `use super::x;`, and one the module imports.
    cases.push(format!(
        "\nconst x: u32 = 2;\n{}",
        test_module(GLOB, &test_fn(&format!("{{ use super::x; {pin} }}")))
    ));
    cases.push(format!(
        "\npub mod k {{\n    pub const x: u32 = 2;\n}}\n{}",
        test_module("    use super::*;\n    use super::k::x;\n", &test_fn(pin))
    ));
    // The owner's `*` glob is refused elsewhere for `use k::*;`, which reads
    // `reachable_unrevealed`; no case here may read `exposed`.
    let mut wrong = Vec::new();
    for rest in &cases {
        let finding = return_value_finding(rest, &[])?;
        let class = classification(&finding);
        let expected = if rest.contains("use k::*;") {
            class != "exposed"
        } else {
            class == "weakly_exposed"
        };
        if !expected {
            wrong.push(format!("found {class} for {rest}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn an_imported_const_that_separates_the_versions_stays_exposed() -> Result<(), String> {
    // Each test reads an `x` that is 3, so `price(x, x)` is 7 and the old
    // owner gives 10. A 2 stands beside it, so reading the wrong `x` would
    // take that credit away.
    let pin = "assert_eq!(price(x, x), 7);";
    let cases = [
        imported(3, 2, &format!("{{ use k::x; {pin} }}")),
        imported(2, 3, &format!("{{ use j::x; {pin} }}")),
        // The inner import or const shadows the outer one.
        imported(2, 3, &format!("{{ use k::x; {{ use j::x; {pin} }} }}")),
        imported(
            2,
            3,
            &format!("use k::x;\n        {{ const x: u32 = 3; {pin} }}"),
        ),
        // Two reads of the name that mean two consts.
        imported(
            2,
            3,
            &format!("{{ use k::x; assert_eq!(price(x, x), 5); }}\n        {{ use j::x; {pin} }}"),
        ),
        // A binding takes the name.
        imported(
            2,
            2,
            &format!("{{ use k::x; let _ = x; }}\n        for x in [3] {{ {pin} }}"),
        ),
        // The import is out of scope at the assertion.
        format!(
            "\nconst x: u32 = 3;\n{}",
            test_module(
                GLOB,
                &format!(
                    "    mod k {{\n        pub const x: u32 = 2;\n    }}\n{}",
                    test_fn(&format!("{{ use k::x; let _ = x; }}\n        {pin}"))
                )
            )
        ),
    ];
    expect_class(&cases, "exposed")
}

#[test]
fn an_imported_value_the_fold_does_not_read_keeps_its_verdict() -> Result<(), String> {
    // Nothing here is a literal const, so the reading stands aside.
    let pin = "{ use k::x; assert_eq!(price(x, x), 7); }";
    let cases: Vec<String> = [
        "pub static x: u32 = 3;",
        "const fn three() -> u32 {\n            3\n        }\n        pub const x: u32 = three();",
        "pub const x: u32 = 1 + 2;",
        "#[cfg(any())]\n        pub const x: u32 = 2;\n        #[cfg(all())]\n        pub const x: u32 = 3;",
        "mod j {\n            pub const x: u32 = 3;\n        }\n        pub use self::j::x;",
    ]
    .iter()
    .map(|items| {
        test_module(
            GLOB,
            &format!("    mod k {{\n        {items}\n    }}\n{}", test_fn(pin)),
        )
    })
    .collect();
    expect_class(&cases, "exposed")
}

/// `src/lib.rs` after the owner: a file-level `mod k { x = file }` compiled
/// for tests, then a test module of `items` beside one test.
fn conditional(file: u32, items: &str, body: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod k {{\n    pub const x: u32 = {file};\n}}\n{}",
        test_module(GLOB, &format!("{items}{}", test_fn(body)))
    )
}

#[test]
fn an_import_a_condition_may_redirect_keeps_its_verdict() -> Result<(), String> {
    // In each case the `x` the test reads is 3, so it tells the versions
    // apart. A module or item holding 2 is compiled out, and reading it
    // would take that credit away.
    let pin = "{ use k::x; assert_eq!(price(x, x), 7); }";
    let j3 = "    mod j {\n        pub const x: u32 = 3;\n    }\n";
    let k2 = "mod k {\n        pub const x: u32 = 2;\n    }\n";
    let mut cases = Vec::new();
    for condition in ["cfg(feature = \"fake\")", "cfg(any())", "cfg(not(test))"] {
        // The file's `k` is the real one.
        cases.push(conditional(
            3,
            &format!("    #[{condition}]\n    {k2}"),
            pin,
        ));
        // An alias of another module is.
        let aliased =
            format!("{j3}    #[{condition}]\n    {k2}    #[cfg(test)]\n    use j as k;\n");
        cases.push(conditional(3, &aliased, pin));
        cases.push(conditional(
            3,
            &aliased.replace("use j as k", "use self::j as k"),
            pin,
        ));
        cases.push(conditional(
            3,
            &aliased,
            "{ use self::k::x; assert_eq!(price(x, x), 7); }",
        ));
    }
    // The same one level down.
    cases.push(conditional(
        2,
        "    mod j {\n        pub const x: u32 = 3;\n    }\n    mod m {\n        #[cfg(not(test))]\n        pub mod k {\n            pub const x: u32 = 2;\n        }\n        #[cfg(test)]\n        pub use super::j as k;\n    }\n",
        "use m::k::x;\n        assert_eq!(price(x, x), 7);",
    ));
    // A block's own `mod k` is compiled out.
    cases.push(conditional(
        2,
        "    mod k {\n        pub const x: u32 = 3;\n    }\n",
        "{\n            #[cfg(any())]\n            mod k {\n                pub const x: u32 = 2;\n            }\n            use k::x;\n            assert_eq!(price(x, x), 7);\n        }",
    ));
    // So is a module by its inner attribute.
    cases.push(conditional(
        3,
        "    mod k {\n        #![cfg(any())]\n        pub const x: u32 = 2;\n    }\n",
        pin,
    ));
    // A restricted const is not read through a glob.
    cases.push(format!(
        "\nconst x: u32 = 3;\n{}",
        test_module(
            GLOB,
            &format!(
                "    mod k {{\n        pub(self) const x: u32 = 2;\n        pub const y: u32 = 0;\n    }}\n{}",
                test_fn("{ use k::*; let _ = y; assert_eq!(crate::price(x, x), 7); }")
            )
        )
    ));
    let mut wrong = Vec::new();
    for rest in &cases {
        let finding = return_value_finding(rest, &[])?;
        let class = classification(&finding);
        // The `pub(self)` glob case reads `reachable_unrevealed` without
        // this reading; no case may be lowered to `weakly_exposed`.
        if class == "weakly_exposed" || (class != "exposed" && !rest.contains("use k::*;")) {
            wrong.push(format!("found {class} for {rest}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn a_cfg_test_module_and_a_glob_import_of_the_file_are_read() -> Result<(), String> {
    let k = "mod k {\n        pub const x: u32 = 2;\n    }\n";
    let pin = "{ use k::x; assert_eq!(price(x, x), 5); }";
    expect_class(
        &[
            conditional(3, &format!("    #[cfg(test)]\n    {k}"), pin),
            // The file's `k` through `use super::*;`.
            conditional(2, "", pin),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_use_path_from_a_plain_name_needs_edition_2018_or_later() -> Result<(), String> {
    // Edition 2015 starts `use k::x;` at the crate root, where `x` is 3, so
    // `price(x, x)` is 7 and the old owner gives 10. Reading the test
    // module's own `k`, as 2018 does, would take that credit away.
    let file_k = "\nmod k {\n    pub const x: u32 = 3;\n}\n";
    let own_k = "    mod k {\n        pub const x: u32 = 2;\n    }\n";
    let rooted = |body: &str| {
        format!(
            "{file_k}{}",
            test_module(GLOB, &format!("{own_k}{}", test_fn(body)))
        )
    };
    let bodies = [
        "use k::x;\n        assert_eq!(price(x, x), 7);",
        "{ use k::x; assert_eq!(price(x, x), 7); }",
        "{ use k::x as y; assert_eq!(price(y, y), 7); }",
    ];
    let package = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    let manifests = [
        package.to_string(),
        format!("{package}edition = \"2015\"\n"),
        // Inherited from a workspace that does not say.
        format!("{package}edition.workspace = true\n[workspace]\n"),
        // The library target is on an older edition than the package.
        format!("{package}edition = \"2021\"\n[lib]\nedition = \"2015\"\n"),
    ];
    let mut wrong = Vec::new();
    for manifest in &manifests {
        for body in bodies {
            let rest = rooted(body);
            let class = classification(&finding_under(manifest, &rest, &[])?).to_string();
            if class != "exposed" {
                wrong.push(format!("found {class} under {manifest} for {rest}"));
            }
        }
    }
    // A manifest nearer the file need not be the package that compiles it:
    // the 2015 crate mounts `src/vendor/` as a module, and the 2021 manifest
    // lying in that directory says nothing about the edition in force.
    let mounted = format!("{file_k}\n#[cfg(test)]\nmod vendor;\n");
    let vendor = format!(
        "use super::*;\n{}\n#[test]\nfn t() {{\n    {{ use k::x; assert_eq!(price(x, x), 7); }}\n}}\n",
        "mod k {\n    pub const x: u32 = 2;\n}"
    );
    let nested = finding_under(
        package,
        &mounted,
        &[("vendor/Cargo.toml", MANIFEST), ("vendor/mod.rs", &vendor)],
    )?;
    if classification(&nested) != "exposed" {
        wrong.push(format!(
            "found {} under a nested manifest",
            classification(&nested)
        ));
    }
    // Under 2018 and later the same path names the module's own `k`, 2.
    let agree = rooted("{ use k::x; assert_eq!(price(x, x), 5); }");
    let inherited = format!(
        "{package}edition.workspace = true\n[workspace]\n[workspace.package]\nedition = \"2021\"\n"
    );
    for manifest in [
        MANIFEST.to_string(),
        MANIFEST.replace("2021", "2018"),
        inherited,
    ] {
        let class = classification(&finding_under(&manifest, &agree, &[])?).to_string();
        if class != "weakly_exposed" {
            wrong.push(format!("found {class} under {manifest} for {agree}"));
        }
    }
    // `self::`, `super::` and a `const` in the block mean the same in 2015.
    let file_two = "\n#[cfg(test)]\nmod k {\n    pub const x: u32 = 2;\n}\n";
    for body in [
        "{ use self::k::x; assert_eq!(price(x, x), 5); }",
        "{ use super::k::x; assert_eq!(price(x, x), 5); }",
        "{ const x: u32 = 2; assert_eq!(price(x, x), 5); }",
    ] {
        let rest = format!(
            "{file_two}{}",
            test_module(GLOB, &format!("{own_k}{}", test_fn(body)))
        );
        let class = classification(&finding_under(package, &rest, &[])?).to_string();
        if class != "weakly_exposed" {
            wrong.push(format!("found {class} in edition 2015 for {rest}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn an_extern_crate_name_is_not_read_as_a_module() -> Result<(), String> {
    // `extern crate self as k;` makes `k::x` the crate root's `x`, 3, so the
    // test tells the versions apart. A `mod k` holding 2 stands further out.
    let pin = "use k::x; assert_eq!(price(x, x), 7);";
    let root = "\npub const x: u32 = 3;\n";
    let k = "mod k {\n    pub const x: u32 = 2;\n}\n";
    let alias = "extern crate self as k;";
    let in_block = test_fn(&format!("{{ {alias} {pin} }}"));
    expect_class(
        &[
            format!(
                "{root}{k}{}",
                test_module(
                    GLOB,
                    &format!("    {alias}\n{}", test_fn(&format!("{{ {pin} }}")))
                )
            ),
            format!("{root}{k}{}", test_module(GLOB, &in_block)),
            format!("{root}{}", test_module(GLOB, &format!("    {k}{in_block}"))),
        ],
        "exposed",
    )
}
