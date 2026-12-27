//! End-to-end witness for #19634: a test that calls a changed inherent
//! associated function through a renaming import of its type
//! (`use demo::C as D; D::check(10)`) is credited exactly when the spelled
//! call `demo::C::check(10)` is, even beside a same-named `fn check` of the
//! test file, and is not credited when the alias is not one plain import of
//! the owner's own type.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The owner `C::check` at the crate root; `qty >= 10` replaces `qty > 10`.
const LIB: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

/// The owner in a nested module of the crate.
const LIB_MOD: &str = "pub mod m {\n    pub struct C;\n\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n";

/// The owner `C::check` beside an unchanged `Other::check`.
const LIB_OTHER: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\npub struct Other;\n\nimpl Other {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n";

/// The owner `a::C::check` beside an unchanged `b::C::check`.
const LIB_TWO: &str = "pub mod a {\n    pub struct C;\n\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n\npub mod b {\n    pub struct C;\n\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty > 10\n        }\n    }\n}\n";

/// A free function a test file declares beside the call.
const FREE: &str = "fn check(q: u32) -> bool {\n    q > 10\n}\n\n";

/// A method of a type unrelated to the owner's.
const METHOD: &str =
    "struct X;\n\nimpl X {\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n";

/// The test file's own `struct C` with an `impl C { fn check }`.
const OWN_TYPE: &str =
    "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n";

/// The same type and method declared in a module of the test file.
fn local_module(name: &str) -> String {
    format!(
        "mod {name} {{\n    pub struct C;\n\n    impl C {{\n        pub fn check(q: u32) -> bool {{\n            q > 10\n        }}\n    }}\n}}\n\n"
    )
}

/// One `#[test]` asserting `call` is false, after `inner` (a statement).
fn test_fn(inner: &str, call: &str) -> String {
    format!("#[test]\nfn t() {{\n{inner}    assert_eq!({call}, false);\n}}\n")
}

/// The class of the predicate finding of the changed line of `lib` (whose
/// changed line holds `>= 10`, from `> 10`) when the integration test is
/// `test`.
fn predicate_class(lib: &str, test: &str) -> Result<ExposureClass, String> {
    predicate_class_in(&[("src/lib.rs", lib), ("tests/t.rs", test)])
}

/// [`predicate_class`] over the crate `files`; the first file holding
/// `qty >= 10` carries the changed line.
fn predicate_class_in(files: &[(&str, &str)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-renamed-type-import-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir of {path}: {error}"))?;
        }
        std::fs::write(target, text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    for (path, text) in files {
        write(path, text)?;
    }
    let (path, lib) = files
        .iter()
        .find(|(_, text)| text.contains("qty >= 10"))
        .ok_or_else(|| "no file has the changed line".to_string())?;
    // A whole-file hunk: every line is context except the changed one.
    let lines = lib.lines().collect::<Vec<_>>();
    let mut hunk = String::new();
    let mut changed = 0;
    for line in &lines {
        if line.contains("qty >= 10") && changed == 0 {
            hunk.push_str(&format!("-{}\n+{line}\n", line.replace(">= 10", "> 10")));
            changed += 1;
        } else {
            hunk.push_str(&format!(" {line}\n"));
        }
    }
    let count = lines.len();
    write(
        "diff.patch",
        &format!(
            "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n{hunk}"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family.as_str() == "predicate")
        .map(|finding| finding.class)
        .ok_or_else(|| "no predicate finding".to_string())
}

fn assert_credited(lib: &str, test: &str, what: &str) -> Result<(), String> {
    let class = predicate_class(lib, test)?;
    assert_eq!(class, ExposureClass::Exposed, "{what}:\n{test}");
    Ok(())
}

fn assert_not_credited(lib: &str, test: &str, what: &str) -> Result<(), String> {
    let class = predicate_class(lib, test)?;
    assert_ne!(class, ExposureClass::Exposed, "{what}:\n{test}");
    Ok(())
}

const USE_C_AS_D: &str = "use demo::C as D;";

#[test]
fn a_renamed_type_import_keeps_the_credit_beside_a_same_named_function() -> Result<(), String> {
    // Controls: without a same-named `fn check` in the file, and with the
    // spelled path, the call is credited today.
    let plain = test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)");
    assert_credited(LIB, &plain, "no rival in the file")?;
    for rival in [FREE, METHOD, OWN_TYPE] {
        let spelled = format!("{rival}{}", test_fn("", "demo::C::check(10)"));
        assert_credited(LIB, &spelled, "the spelled path beside a rival")?;
        // The renamed import is the same call.
        let aliased = format!(
            "{rival}{}",
            test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
        );
        assert_credited(LIB, &aliased, "the renamed import beside a rival")?;
    }
    Ok(())
}

#[test]
fn a_renamed_type_import_in_a_module_or_a_brace_group_keeps_the_credit() -> Result<(), String> {
    let module_level = format!("{FREE}{USE_C_AS_D}\n\n{}", test_fn("", "D::check(10)"));
    assert_credited(LIB, &module_level, "module-level rename")?;
    let brace = format!(
        "{FREE}{}",
        test_fn("    use demo::{C as D};\n", "D::check(10)")
    );
    assert_credited(LIB, &brace, "rename in a brace group")?;
    let brace_beside_other = format!(
        "{FREE}{}",
        test_fn("    use demo::{Other as O, C as D};\n", "D::check(10)")
    );
    assert_credited(LIB_OTHER, &brace_beside_other, "rename beside another leaf")?;
    let in_tests_module = format!(
        "mod tests {{\n    use demo::C as D;\n\n{}    #[test]\n    fn t() {{\n        assert_eq!(D::check(10), false);\n    }}\n}}\n",
        "    fn check(q: u32) -> bool {\n        q > 10\n    }\n\n"
    );
    assert_credited(LIB, &in_tests_module, "rename in the tests module")?;
    Ok(())
}

#[test]
fn a_renamed_type_import_of_a_nested_module_owner_keeps_the_credit() -> Result<(), String> {
    for import in [
        "use demo::m::C as D;",
        "use demo::m::{C as D};",
        "use demo::{m::C as D};",
    ] {
        let test = format!(
            "{FREE}{}",
            test_fn(&format!("    {import}\n"), "D::check(10)")
        );
        assert_credited(LIB_MOD, &test, import)?;
    }
    // The twin in another module is told apart by the spelled path.
    let wanted = format!(
        "{OWN_TYPE}{}",
        test_fn("    use demo::a::C as D;\n", "D::check(10)")
    );
    assert_credited(LIB_TWO, &wanted, "the changed module's type")?;
    let twin = format!(
        "{FREE}{}",
        test_fn("    use demo::b::C as D;\n", "D::check(10)")
    );
    assert_not_credited(LIB_TWO, &twin, "the unchanged module's type")?;
    Ok(())
}

#[test]
fn an_alias_that_resolves_to_a_test_file_type_is_not_credited() -> Result<(), String> {
    // A module of the test file named like the crate takes `demo::C`.
    let local_demo = format!(
        "{}{}",
        local_module("demo"),
        test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
    );
    assert_not_credited(LIB, &local_demo, "local module named like the crate")?;
    for import in ["use self::other::C as D;", "use crate::other::C as D;"] {
        let test = format!(
            "{}{}",
            local_module("other"),
            test_fn(&format!("    {import}\n"), "D::check(10)")
        );
        assert_not_credited(LIB, &test, import)?;
    }
    for import in ["use self::C as D;", "use crate::C as D;"] {
        let test = format!(
            "{OWN_TYPE}{}",
            test_fn(&format!("    {import}\n"), "D::check(10)")
        );
        assert_not_credited(LIB, &test, import)?;
    }
    Ok(())
}

#[test]
fn an_alias_that_is_not_one_plain_import_is_not_credited() -> Result<(), String> {
    let rows = [
        (
            "alias bound twice (module and test)",
            format!(
                "{FREE}use demo::Other as D;\n\n{}",
                test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
            ),
            LIB_OTHER,
        ),
        (
            "rename in a nested block",
            format!(
                "{FREE}#[test]\nfn t() {{\n    {{\n        {USE_C_AS_D}\n        assert_eq!(D::check(10), false);\n    }}\n}}\n"
            ),
            LIB,
        ),
        (
            "rename in a nested fn",
            format!(
                "{FREE}#[test]\nfn t() {{\n    fn inner() -> bool {{\n        {USE_C_AS_D}\n        D::check(10)\n    }}\n    assert_eq!(inner(), false);\n}}\n"
            ),
            LIB,
        ),
        (
            "rename in another fn",
            format!(
                "{FREE}fn helper() -> bool {{\n    {USE_C_AS_D}\n    D::check(10)\n}}\n\n#[test]\nfn t() {{\n    assert_eq!(helper(), false);\n}}\n"
            ),
            LIB,
        ),
        (
            "rename in a macro argument",
            format!(
                "{FREE}#[test]\nfn t() {{\n    assert_eq!({{ {USE_C_AS_D} D::check(10) }}, false);\n}}\n"
            ),
            LIB,
        ),
        (
            "rename under cfg(any())",
            format!(
                "{FREE}#[test]\nfn t() {{\n    #[cfg(any())]\n    {USE_C_AS_D}\n    assert_eq!(D::check(10), false);\n}}\n"
            ),
            LIB,
        ),
        (
            "rename under another attribute",
            format!(
                "{FREE}#[rustfmt::skip]\n{USE_C_AS_D}\n\n{}",
                test_fn("", "D::check(10)")
            ),
            LIB,
        ),
        (
            "alias of an alias",
            format!(
                "{FREE}{}",
                test_fn("    use demo::C as D;\n    use D as E;\n", "E::check(10)")
            ),
            LIB,
        ),
        (
            "local type alias",
            format!(
                "{FREE}type Dd = demo::C;\n\n{}",
                test_fn("", "Dd::check(10)")
            ),
            LIB,
        ),
        (
            "item declared with the alias name",
            format!(
                "{FREE}struct D;\n\n{}",
                test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
            ),
            LIB,
        ),
        (
            "macro_rules! in the file",
            format!(
                "{FREE}macro_rules! noop {{\n    () => {{}};\n}}\n\n{}",
                test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
            ),
            LIB,
        ),
        (
            "glob import beside the rename",
            format!(
                "{FREE}use demo::*;\n\n{}",
                test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
            ),
            LIB,
        ),
        (
            "absolute path",
            format!(
                "{FREE}{}",
                test_fn("    use ::demo::C as D;\n", "D::check(10)")
            ),
            LIB,
        ),
    ];
    for (what, test, lib) in &rows {
        assert_not_credited(lib, test, what)?;
    }
    Ok(())
}

#[test]
fn an_alias_of_another_type_or_a_local_call_is_not_credited() -> Result<(), String> {
    // `Other::check` is a different function of the crate.
    let other = format!(
        "{FREE}{}",
        test_fn("    use demo::Other as D;\n", "D::check(10)")
    );
    assert_not_credited(LIB_OTHER, &other, "a different crate type")?;
    // The alias is imported but the call is the test file's own type.
    let local = format!(
        "{OWN_TYPE}{}",
        test_fn(&format!("    {USE_C_AS_D}\n"), "check(10)")
    );
    assert_not_credited(LIB, &local, "a bare local call beside the import")?;
    // An alias call beside the pinned local call lends the local call no credit.
    let pinned = format!(
        "{FREE}{}",
        test_fn(
            &format!("    {USE_C_AS_D}\n    let _ = D::check(10);\n"),
            "check(10)"
        )
    );
    assert_not_credited(LIB, &pinned, "the assertion pins the local function")?;
    Ok(())
}

#[test]
fn a_nested_function_or_a_turbofish_call_reads_as_before() -> Result<(), String> {
    // The classes are the ones the unmodified analyzer gives: an assertion in
    // a nested function is not credited by a direct call, so settling the
    // alias there would only lower the reading the test has.
    let nested = format!(
        "{FREE}#[test]\nfn t() {{\n    {USE_C_AS_D}\n    fn helper() {{\n        assert_eq!(D::check(10), false);\n    }}\n    helper();\n}}\n"
    );
    assert_eq!(
        predicate_class(LIB, &nested)?,
        ExposureClass::WeaklyExposed,
        "an alias call inside a nested function:\n{nested}"
    );
    let turbofish = format!(
        "{FREE}{}",
        test_fn(&format!("    {USE_C_AS_D}\n"), "D::check::<>(10)")
    );
    assert_eq!(
        predicate_class(LIB, &turbofish)?,
        ExposureClass::ReachableUnrevealed,
        "a turbofish alias call:\n{turbofish}"
    );
    // A spaced turbofish call of another type's `check`, which the call
    // scanner does not read as a call site, keeps the earlier reading too
    // (reading the alias would raise it to the spelled twin's
    // `weakly_exposed`; the refusal is a fail-closed precondition).
    let spaced = format!(
        "{FREE}struct X;\n\nimpl X {{\n    fn check<T>(q: u32) -> bool {{\n        q > 10\n    }}\n}}\n\n#[test]\nfn t() {{\n    {USE_C_AS_D}\n    let _ = D::check(11);\n    assert_eq!(X::check :: <u8>(10), false);\n}}\n"
    );
    assert_no_exposure(
        &[("src/lib.rs", LIB), ("tests/t.rs", &spaced)],
        "a spaced turbofish call",
    )?;
    Ok(())
}

/// The owner `model::C::check` in an `impl crate::model::C` that sits in
/// `api`, where `api::C` re-exports `legacy::C` with its own `check`.
const LIB_REEXPORTED_RIVAL: &str = "pub mod model {\n    pub struct C;\n}\n\npub mod legacy {\n    pub struct C;\n\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty > 10\n        }\n    }\n}\n\npub mod api {\n    pub use crate::legacy::C;\n\n    impl crate::model::C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n";

#[test]
fn an_alias_of_a_module_whose_impl_names_another_type_is_not_credited() -> Result<(), String> {
    // `demo::api::C` is `legacy::C`: the call never runs the owner, though
    // its `impl` block sits in `api`.
    let test = format!(
        "{FREE}{}",
        test_fn("    use demo::api::C as D;\n", "D::check(10)")
    );
    assert_not_credited(
        LIB_REEXPORTED_RIVAL,
        &test,
        "alias of the re-exported rival",
    )?;
    Ok(())
}

#[test]
fn a_macro_argument_that_may_rebind_the_alias_is_not_credited() -> Result<(), String> {
    let block = "assert_eq!({ use demo::Other as D; D::check(10) }, false);";
    let rows = [
        (
            "module-level alias, rebound in a macro block",
            format!("{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    {block}\n}}\n"),
            LIB_OTHER,
        ),
        (
            "test-level alias, rebound in a macro block",
            format!("{FREE}#[test]\nfn t() {{\n    {USE_C_AS_D}\n    {block}\n}}\n"),
            LIB_OTHER,
        ),
        (
            "alias shadowed by a struct in a macro block",
            format!(
                "{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    assert_eq!({{ struct D; impl D {{ fn check(_q: u32) -> bool {{ false }} }} D::check(10) }}, false);\n}}\n"
            ),
            LIB,
        ),
    ];
    for (what, test, lib) in &rows {
        assert_not_credited(lib, test, what)?;
    }
    Ok(())
}

#[test]
fn a_lib_and_bin_twin_of_the_owner_withholds_the_alias_credit() -> Result<(), String> {
    // Lost credit, recorded: the twin scan does not tell `src/main.rs`'s
    // `C::check` from the library's, so the alias reads as before while the
    // spelled path is credited.
    const MAIN: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n\nfn main() {}\n";
    let aliased = format!(
        "{FREE}{}",
        test_fn(&format!("    {USE_C_AS_D}\n"), "D::check(10)")
    );
    let spelled = format!("{FREE}{}", test_fn("", "demo::C::check(10)"));
    let class = |test: &str| {
        predicate_class_in(&[
            ("src/lib.rs", LIB),
            ("src/main.rs", MAIN),
            ("tests/t.rs", test),
        ])
    };
    assert_eq!(class(&aliased)?, ExposureClass::ReachableUnrevealed);
    assert_eq!(class(&spelled)?, ExposureClass::Exposed);
    Ok(())
}

/// `api::C` with a `check` of visibility `vis` beside a trait default
/// `Check::check`, then `unit` (a unit-test module).
fn lib_with_trait_default(vis: &str, unit: &str) -> String {
    format!(
        "pub mod api {{\n    pub struct C;\n\n    impl C {{\n        {vis}fn check(qty: u32) -> bool {{\n            qty >= 10\n        }}\n    }}\n\n    pub trait Check {{\n        fn check(_qty: u32) -> bool {{\n            false\n        }}\n    }}\n\n    impl Check for C {{}}\n}}\n{unit}"
    )
}

#[test]
fn an_alias_call_of_a_non_pub_owner_is_not_credited() -> Result<(), String> {
    // A sibling module cannot see a private `check`, so `D::check` is the
    // trait default; only a plain `pub` owner is read.
    let unit = "\n#[cfg(test)]\nmod tests {\n    use crate::api::{C as D, Check};\n\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n\n    #[test]\n    fn t() {\n        assert_eq!(D::check(10), false);\n    }\n}\n";
    for vis in ["", "pub(crate) "] {
        let class = predicate_class_in(&[("src/lib.rs", &lib_with_trait_default(vis, unit))])?;
        assert_ne!(class, ExposureClass::Exposed, "owner visibility {vis:?}");
    }
    // Control: a `pub` inherent function wins over the trait default.
    let class = predicate_class_in(&[("src/lib.rs", &lib_with_trait_default("pub ", unit))])?;
    assert_eq!(class, ExposureClass::Exposed, "pub owner");
    Ok(())
}

/// Whether the predicate finding reads neither `exposed` nor
/// `weakly_exposed` (the alias must never read higher than the truth).
fn assert_no_exposure(files: &[(&str, &str)], what: &str) -> Result<(), String> {
    let class = predicate_class_in(files)?;
    assert!(
        !matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
        "{what}: {class:?}"
    );
    Ok(())
}

#[test]
fn a_macro_call_spaced_from_its_bang_that_may_rebind_the_alias_is_not_credited()
-> Result<(), String> {
    let rows = [
        (
            "spaced `dbg !`",
            "    let v = dbg !({ use demo::Other as D; D::check(10) });\n    assert_eq!(v, false);\n",
        ),
        (
            "`assert_eq` and `!` on separate lines",
            "    assert_eq\n!({ use demo::Other as D; D::check(10) }, false);\n",
        ),
        (
            "a comment between `dbg` and `!`",
            "    let v = dbg /* x */ !({ use demo::Other as D; D::check(10) });\n    assert_eq!(v, false);\n",
        ),
    ];
    for (what, inner) in rows {
        let test = format!("{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n{inner}}}\n");
        assert_no_exposure(&[("src/lib.rs", LIB_OTHER), ("tests/t.rs", &test)], what)?;
    }
    Ok(())
}

#[test]
fn a_library_macro_call_that_may_rebind_the_alias_is_not_credited() -> Result<(), String> {
    // `demo::rebind!();` expands to `use demo::Other as D;` in the test's
    // block, which shadows the file-level alias with no token at the call.
    let lib = format!(
        "{LIB_OTHER}\n#[macro_export]\nmacro_rules! rebind {{\n    ($($t:tt)*) => {{\n        use $crate::Other as D;\n    }};\n}}\n"
    );
    for assertion in [
        "assert!(!D::check(10));",
        "assert_eq!(D::check(10), false);",
    ] {
        let test = format!(
            "{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    demo::rebind!();\n    {assertion}\n}}\n"
        );
        assert_no_exposure(&[("src/lib.rs", &lib), ("tests/t.rs", &test)], assertion)?;
    }
    // The same macro imported under an allow-listed std name.
    let test = format!(
        "{FREE}{USE_C_AS_D}\nuse demo::rebind as dbg;\n\n#[test]\nfn t() {{\n    dbg!();\n    assert!(!D::check(10));\n}}\n"
    );
    assert_no_exposure(
        &[("src/lib.rs", &lib), ("tests/t.rs", &test)],
        "a library macro imported as `dbg`",
    )?;
    // Control: a plain alias call in an allow-listed std macro is credited.
    let plain = format!(
        "{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    assert_eq!(D::check(10), false);\n}}\n"
    );
    assert_credited(LIB_OTHER, &plain, "plain alias call")?;
    Ok(())
}

/// `api::C` whose `pub fn check` sits in `owner_impl`, beside a trait
/// default `Check::check`.
fn lib_with_placed_owner(owner_impl: &str) -> String {
    format!(
        "pub mod api {{\n    pub struct C;\n\n{owner_impl}\n\n    pub trait Check {{\n        fn check(_qty: u32) -> bool {{\n            false\n        }}\n    }}\n\n    impl Check for C {{}}\n}}\n"
    )
}

const OWNER_IMPL: &str =
    "impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }";

#[test]
fn an_alias_call_of_a_gated_or_nested_owner_impl_is_not_credited() -> Result<(), String> {
    let test = format!(
        "{FREE}{}",
        test_fn("    use demo::api::{C as D, Check};\n", "D::check(10)")
    );
    let rows = [
        // An integration test links the library without `cfg(test)`, so
        // `D::check` is the trait default.
        ("`#[cfg(test)]` impl", format!("    #[cfg(test)]\n    {OWNER_IMPL}")),
        (
            "`#[cfg(feature)]` impl",
            format!("    #[cfg(feature = \"x\")]\n    {OWNER_IMPL}"),
        ),
        (
            "`#[cfg_attr]` on the owner",
            "    impl C {\n        #[cfg_attr(test, inline)]\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }".to_string(),
        ),
        (
            "`#[cfg]` on the owner",
            "    impl C {\n        #[cfg(feature = \"x\")]\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }".to_string(),
        ),
        (
            "inner `#![cfg]` in the impl",
            "    impl C {\n        #![cfg(feature = \"x\")]\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }".to_string(),
        ),
        (
            "inner `#![cfg]` in the owner's body",
            "    impl C {\n        pub fn check(qty: u32) -> bool {\n            #![cfg(feature = \"x\")]\n            qty >= 10\n        }\n    }".to_string(),
        ),
        (
            "raw-identifier `#[r#cfg]` impl",
            format!("    #[r#cfg(any())]\n    {OWNER_IMPL}"),
        ),
        (
            "raw-identifier `#[r#cfg_attr]` on the owner",
            "    impl C {\n        #[r#cfg_attr(all(), r#cfg(any()))]\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }".to_string(),
        ),
        (
            "fn-local impl",
            format!("    pub fn setup() {{\n        {OWNER_IMPL}\n    }}"),
        ),
        (
            "const-block impl",
            format!("    const _: () = {{\n        {OWNER_IMPL}\n    }};"),
        ),
    ];
    for (what, owner_impl) in &rows {
        let lib = lib_with_placed_owner(owner_impl);
        assert_no_exposure(&[("src/lib.rs", &lib), ("tests/t.rs", &test)], what)?;
    }
    // An inline module gated by its own inner `#![cfg]`, beside a mock that
    // stands in for it in the default build.
    let gated = lib_with_placed_owner(&format!("    {OWNER_IMPL}")).replacen(
        "pub mod api {\n",
        "pub mod api {\n    #![cfg(feature = \"x\")]\n",
        1,
    );
    let lib = format!("{gated}\n#[cfg(not(feature = \"x\"))]\n{MOCK_API}");
    assert_no_exposure(
        &[("src/lib.rs", &lib), ("tests/t.rs", &test)],
        "inner `#![cfg]` in the inline module",
    )?;
    // Control: a module-level ungated impl is credited.
    let lib = lib_with_placed_owner(&format!("    {OWNER_IMPL}"));
    assert_eq!(
        predicate_class_in(&[("src/lib.rs", &lib), ("tests/t.rs", &test)])?,
        ExposureClass::Exposed,
        "module-level ungated impl"
    );
    Ok(())
}

/// `src/api.rs` of round-3 review: the owner `C::check` beside a trait
/// `Check` with a same-named default.
const API_FILE: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\npub trait Check {\n    fn check(_q: u32) -> bool {\n        false\n    }\n}\n";

/// An inline `api` that stands in for the owner's file in another build: no
/// inherent `check`, so `D::check` is the trait default there.
const MOCK_API: &str = "pub mod api {\n    pub struct C;\n\n    pub trait Check {\n        fn check(_q: u32) -> bool {\n            false\n        }\n    }\n\n    impl Check for C {}\n}\n";

/// An integration test calling `D::check` through `use <path>::{C as D, Check}`.
fn chain_test(path: &str) -> String {
    format!(
        "{FREE}use {path}::{{C as D, Check}};\n\n#[test]\nfn t() {{\n    assert_eq!(D::check(10), false);\n}}\n"
    )
}

#[test]
fn an_alias_call_of_an_owner_under_a_gated_module_declaration_is_not_credited() -> Result<(), String>
{
    let test = chain_test("demo::api");
    let nested_test = chain_test("demo::outer::api");
    let unit = "\n#[cfg(test)]\nmod tests {\n    use crate::api::{C as D, Check};\n\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n\n    #[test]\n    fn t() {\n        assert_eq!(D::check(10), false);\n    }\n}\n";
    let rows: [(&str, Vec<(&str, String)>); 7] = [
        (
            "`mod api;` and an inline mock under opposite feature cfgs",
            vec![
                (
                    "src/lib.rs",
                    format!(
                        "#[cfg(feature = \"fast\")]\npub mod api;\n\n#[cfg(not(feature = \"fast\"))]\n{MOCK_API}"
                    ),
                ),
                ("src/api.rs", API_FILE.to_string()),
                ("tests/t.rs", test.clone()),
            ],
        ),
        (
            "`#[cfg(not(test))] mod api;` beside a `cfg(test)` mock and a unit test",
            vec![
                (
                    "src/lib.rs",
                    format!("#[cfg(not(test))]\npub mod api;\n\n#[cfg(test)]\n{MOCK_API}{unit}"),
                ),
                ("src/api.rs", API_FILE.to_string()),
            ],
        ),
        (
            "a gated inline `outer` declaring `mod api;`",
            vec![
                (
                    "src/lib.rs",
                    "#[cfg(feature = \"fast\")]\npub mod outer {\n    pub mod api;\n}\n"
                        .to_string(),
                ),
                ("src/outer/api.rs", API_FILE.to_string()),
                ("tests/t.rs", nested_test.clone()),
            ],
        ),
        (
            "a gated `mod outer;` file declaring `mod api;`",
            vec![
                (
                    "src/lib.rs",
                    "#[cfg(feature = \"fast\")]\npub mod outer;\n".to_string(),
                ),
                ("src/outer.rs", "pub mod api;\n".to_string()),
                ("src/outer/api.rs", API_FILE.to_string()),
                ("tests/t.rs", nested_test.clone()),
            ],
        ),
        (
            "an intermediate file's inner `#![cfg]`",
            vec![
                ("src/lib.rs", "pub mod outer;\n".to_string()),
                (
                    "src/outer.rs",
                    "#![cfg(feature = \"fast\")]\n\npub mod api;\n".to_string(),
                ),
                ("src/outer/api.rs", API_FILE.to_string()),
                ("tests/t.rs", nested_test.clone()),
            ],
        ),
        // A raw-identifier `cfg` gates like `cfg` but does not parse as a cfg
        // meta; only the package scan sees it on the module chain.
        (
            "a raw `#[r#cfg]` `mod api;` beside a re-exported mock",
            vec![
                (
                    "src/lib.rs",
                    "#[r#cfg(feature = \"fast\")]\npub mod api;\n\n#[cfg(not(feature = \"fast\"))]\npub use mock as api;\n\npub mod mock {\n    pub struct C;\n\n    pub trait Check {\n        fn check(_q: u32) -> bool {\n            false\n        }\n    }\n\n    impl Check for C {}\n}\n".to_string(),
                ),
                ("src/api.rs", API_FILE.to_string()),
                ("tests/t.rs", test.clone()),
            ],
        ),
        (
            "an intermediate file's raw inner `#![r#cfg]`",
            vec![
                ("src/lib.rs", "pub mod outer;\n".to_string()),
                (
                    "src/outer.rs",
                    "#![r#cfg(feature = \"fast\")]\n\npub mod api;\n".to_string(),
                ),
                ("src/outer/api.rs", API_FILE.to_string()),
                ("tests/t.rs", nested_test.clone()),
            ],
        ),
    ];
    for (what, files) in &rows {
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
        assert_no_exposure(&files, what)?;
    }
    // Controls: the same chains, ungated, are credited.
    let controls: [(&str, Vec<(&str, String)>); 2] = [
        (
            "ungated `mod api;`",
            vec![
                ("src/lib.rs", "pub mod api;\n".to_string()),
                ("src/api.rs", API_FILE.to_string()),
                ("tests/t.rs", test),
            ],
        ),
        (
            "ungated inline `outer` declaring `mod api;`",
            vec![
                (
                    "src/lib.rs",
                    "pub mod outer {\n    pub mod api;\n}\n".to_string(),
                ),
                ("src/outer/api.rs", API_FILE.to_string()),
                ("tests/t.rs", nested_test),
            ],
        ),
    ];
    for (what, files) in &controls {
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
        assert_eq!(
            predicate_class_in(&files)?,
            ExposureClass::Exposed,
            "{what}"
        );
    }
    Ok(())
}

#[test]
fn an_alias_call_of_an_owner_in_a_gated_inline_module_or_file_is_not_credited() -> Result<(), String>
{
    let test = chain_test("demo::api");
    let gated_inline = format!(
        "#[cfg(feature = \"x\")]\n{}",
        lib_with_placed_owner(&format!("    {OWNER_IMPL}"))
    );
    assert_no_exposure(
        &[("src/lib.rs", &gated_inline), ("tests/t.rs", &test)],
        "`#[cfg]` on the inline module enclosing the owner impl",
    )?;
    let gated_file = format!("#![cfg(feature = \"x\")]\n\n{API_FILE}");
    assert_no_exposure(
        &[
            ("src/lib.rs", "pub mod api;\n"),
            ("src/api.rs", &gated_file),
            ("tests/t.rs", &test),
        ],
        "an inner `#![cfg]` on the owner's file",
    )?;
    Ok(())
}

#[test]
fn a_rebindable_macro_name_or_a_body_attribute_withholds_the_alias_credit() -> Result<(), String> {
    let plain = format!(
        "{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    assert_eq!(D::check(10), false);\n}}\n"
    );
    let exported_assert_eq = format!(
        "{LIB}\n#[macro_export]\nmacro_rules! assert_eq {{\n    ($($t:tt)*) => {{}};\n}}\n"
    );
    let foreign_glob = format!("use rayon::prelude::*;\n\n{LIB}");
    let extern_test = format!("#[macro_use]\nextern crate demo;\n\n{plain}");
    let attributed_body = format!(
        "{FREE}{USE_C_AS_D}\n\n#[test]\nfn t() {{\n    #[demo::rebind]\n    let v = D::check(10);\n    assert_eq!(v, false);\n}}\n"
    );
    let rows: [(&str, &str, &str); 4] = [
        (
            "`#[macro_export] macro_rules! assert_eq` in the library",
            &exported_assert_eq,
            &plain,
        ),
        (
            "a foreign glob import in the library",
            &foreign_glob,
            &plain,
        ),
        (
            "an attributed `extern crate` in the test file",
            LIB,
            &extern_test,
        ),
        (
            "a non-lint attribute inside the test body",
            LIB,
            &attributed_body,
        ),
    ];
    for (what, lib, test) in rows {
        assert_no_exposure(&[("src/lib.rs", lib), ("tests/t.rs", test)], what)?;
    }
    // A unit test after a `#[macro_use]` module or `extern crate`: the
    // `assert_eq!` it calls may be that macro, not std's.
    let unit = "\n#[cfg(test)]\nmod tests {\n    use crate::C as D;\n\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n\n    #[test]\n    fn t() {\n        assert_eq!(D::check(10), false);\n    }\n}\n";
    let macro_use_module = format!("#[macro_use]\nmod macros;\n\n{LIB}{unit}");
    let swallow = "macro_rules! assert_eq {\n    ($($t:tt)*) => {};\n}\n";
    assert_no_exposure(
        &[
            ("src/lib.rs", &macro_use_module),
            ("src/macros.rs", swallow),
        ],
        "`macro_rules! assert_eq` in a `#[macro_use]` module before a unit test",
    )?;
    let macro_use_crate = format!("#[macro_use]\nextern crate other;\n\n{LIB}{unit}");
    assert_no_exposure(
        &[("src/lib.rs", &macro_use_crate)],
        "`#[macro_use] extern crate` before a unit test",
    )?;
    // An item-position macro call in the library (here from another crate)
    // may expand to a `dbg!` definition whose textual scope reaches a later
    // unit-test module. The library defines no macro of its own, so only the
    // item-position call withholds the credit.
    let install = format!("{LIB_OTHER}\nother::install_dbg!();\n\n#[cfg(test)]\nmod cases;\n");
    let cases = "use crate::C as D;\n\nfn check(q: u32) -> bool {\n    q > 10\n}\n\n#[test]\nfn t() {\n    dbg!();\n    assert_eq!(D::check(10), false);\n}\n";
    assert_no_exposure(
        &[("src/lib.rs", &install), ("src/cases.rs", cases)],
        "an item-position library macro call before a unit-test module",
    )?;
    // The same call in an inline module.
    let inline = format!(
        "{LIB_OTHER}\n#[macro_use]\nmod inner {{\n    other::install_dbg!();\n}}\n\n#[cfg(test)]\nmod cases;\n"
    );
    assert_no_exposure(
        &[("src/lib.rs", &inline), ("src/cases.rs", cases)],
        "an item-position macro call in an inline module",
    )?;
    // Control: without the call the unit test is credited.
    let control = format!("{LIB_OTHER}\n#[cfg(test)]\nmod cases;\n");
    assert_eq!(
        predicate_class_in(&[("src/lib.rs", &control), ("src/cases.rs", cases)])?,
        ExposureClass::Exposed,
        "unit-test alias call beside an empty `dbg!()`"
    );
    // Controls: the plain alias calls over the plain library are credited.
    assert_credited(LIB, &plain, "plain alias call")?;
    assert_eq!(
        predicate_class_in(&[("src/lib.rs", &format!("{LIB}{unit}"))])?,
        ExposureClass::Exposed,
        "plain unit-test alias call"
    );
    Ok(())
}
