//! End-to-end witness for #19954: spelled `path::Type::name(..)` calls that
//! rustc resolves to a different function must not read `exposed` for the
//! changed owner. Shapes A–E from the issue; positive controls keep genuine
//! owner paths `exposed`.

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

fn predicate_class(
    lib: &str,
    tests: &[(&str, &str)],
    extra: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-spelled-inherent-owner-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path}: {error}"))?;
        }
        std::fs::write(target, text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    for (path, text) in tests {
        write(path, text)?;
    }
    for (path, text) in extra {
        write(path, text)?;
    }
    let lines = lib.lines().collect::<Vec<_>>();
    let hunk = lines
        .iter()
        .map(|line| {
            if line.contains("qty >= 10") {
                format!("-{}\n+{line}\n", line.replace(">= 10", "> 10"))
            } else {
                format!(" {line}\n")
            }
        })
        .collect::<String>();
    let count = lines.len();
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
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

fn withhold(label: &str, lib: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(lib, &[("tests/t.rs", test)], &[])?;
    if matches!(class, ExposureClass::Exposed) {
        return Err(format!("{label}: falsely read exposed\n{test}"));
    }
    Ok(())
}

fn keeps_exposed(label: &str, lib: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(lib, &[("tests/t.rs", test)], &[])?;
    if class != ExposureClass::Exposed {
        return Err(format!("{label}: expected exposed, got {class:?}\n{test}"));
    }
    Ok(())
}

/// Shape A: re-exported `C` in `api` runs `legacy::C::check`, not a
/// path-qualified `impl crate::model::C` sitting in the same module.
const SHAPE_A_LIB: &str = "\
pub mod model {\n    pub struct C;\n}\n\
pub mod legacy {\n    pub struct C;\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty > 10\n        }\n    }\n}\n\
pub mod api {\n    pub use crate::legacy::C;\n    impl crate::model::C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n";

const SHAPE_A_TEST: &str = "\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::api::C::check(10), false);\n}\n";

/// Shape B: private inherent `check`; trait default wins at the call site.
const SHAPE_B_LIB: &str = "\
pub mod api {\n    pub struct C;\n    impl C {\n        fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n    pub trait Check {\n        fn check(_qty: u32) -> bool {\n            false\n        }\n    }\n    impl Check for C {}\n}\n";

const SHAPE_B_TEST: &str = "\
use demo::api::Check;\n\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::api::C::check(10), false);\n}\n";

/// Shape C: `#[cfg(test)]` inherent `check` is out for integration tests;
/// trait default runs.
const SHAPE_C_LIB: &str = "\
pub struct C;\n\
pub trait Check {\n    fn check(_qty: u32) -> bool {\n        false\n    }\n}\n\
impl Check for C {}\n\
#[cfg(test)]\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

const SHAPE_C_TEST: &str = "\
use demo::Check;\n\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::C::check(10), false);\n}\n";

/// Shape D: `n::C` is a type alias to `Real`; a changed `Shadow::check` must
/// not be credited through `demo::n::C::check(10)`.
const SHAPE_D_LIB_SHADOW_OWNER: &str = "\
pub struct Real;\n\
impl Real {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n\
pub mod n {\n    pub type C = crate::Real;\n    struct Shadow;\n    impl Shadow {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n";

const SHAPE_D_TEST: &str = "\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::n::C::check(10), false);\n}\n";

/// Shape E: `extern crate other as demo` makes `demo::C::check` the dependency.
const SHAPE_E_MANIFEST: &str = "\
[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
[dev-dependencies]\nother = { path = \"other\" }\n\
[workspace]\nmembers = [\".\", \"other\"]\n";

const SHAPE_E_OTHER_LIB: &str = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n";

const SHAPE_E_DEMO_LIB: &str = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

const SHAPE_E_TEST: &str = "\
extern crate other as demo;\n\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::C::check(10), false);\n}\n";

const POSITIVE_LIB: &str = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

const POSITIVE_TEST: &str = "\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::C::check(10), false);\n}\n";

#[test]
fn shape_a_reexport_path_qualified_impl_is_not_owner_exposed() -> Result<(), String> {
    withhold("shape A", SHAPE_A_LIB, SHAPE_A_TEST)
}

#[test]
fn shape_b_private_inherent_with_trait_default_is_not_owner_exposed() -> Result<(), String> {
    withhold("shape B", SHAPE_B_LIB, SHAPE_B_TEST)
}

#[test]
fn shape_c_cfg_test_impl_missing_for_integration_is_not_owner_exposed() -> Result<(), String> {
    withhold("shape C", SHAPE_C_LIB, SHAPE_C_TEST)
}

#[test]
fn shape_d_type_alias_routes_past_shadow_impl_owner() -> Result<(), String> {
    withhold(
        "shape D shadow owner",
        SHAPE_D_LIB_SHADOW_OWNER,
        SHAPE_D_TEST,
    )
}

#[test]
fn shape_e_extern_crate_rename_is_not_demo_owner_exposed() -> Result<(), String> {
    let class = predicate_class(
        SHAPE_E_DEMO_LIB,
        &[("tests/t.rs", SHAPE_E_TEST)],
        &[
            ("Cargo.toml", SHAPE_E_MANIFEST),
            (
                "other/Cargo.toml",
                "[package]\nname = \"other\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            ),
            ("other/src/lib.rs", SHAPE_E_OTHER_LIB),
        ],
    )?;
    if matches!(class, ExposureClass::Exposed) {
        return Err("shape E: falsely read exposed for demo owner".to_string());
    }
    Ok(())
}

#[test]
fn shape_b_private_inherent_from_sibling_unit_test_is_not_owner_exposed() -> Result<(), String> {
    withhold(
        "shape B unit sibling",
        "\
pub mod api {\n    pub struct C;\n    impl C {\n        fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n    pub trait Check {\n        fn check(_qty: u32) -> bool {\n            false\n        }\n    }\n    impl Check for C {}\n}\n\
#[cfg(test)]\nmod tests {\n    use crate::api::Check;\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n    #[test]\n    fn t() {\n        assert_eq!(crate::api::C::check(10), false);\n    }\n}\n",
        "",
    )
}

#[test]
fn shape_d_type_alias_from_unit_test_is_not_owner_exposed() -> Result<(), String> {
    withhold(
        "shape D unit",
        "\
pub struct Real;\nimpl Real {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n\
pub mod n {\n    pub type C = crate::Real;\n    pub struct Shadow;\n    impl Shadow {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::n::C::check(10), false);\n    }\n}\n",
        "",
    )
}

#[test]
fn shape_c_not_test_impl_from_unit_test_is_not_owner_exposed() -> Result<(), String> {
    withhold(
        "shape C unit not(test)",
        "\
pub struct C;\n\
pub trait Check {\n    fn check(_qty: u32) -> bool {\n        false\n    }\n}\n\
impl Check for C {}\n\
#[cfg(not(test))]\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    use crate::Check;\n    #[test]\n    fn t() {\n        assert_eq!(crate::C::check(10), false);\n    }\n}\n",
        "",
    )
}

#[test]
fn genuine_spelled_crate_paths_stay_exposed() -> Result<(), String> {
    keeps_exposed("demo::C::check", POSITIVE_LIB, POSITIVE_TEST)?;
    keeps_exposed(
        "demo::api::C::check",
        "\
pub mod api {\n    pub struct C;\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n",
        "\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::api::C::check(10), false);\n}\n",
    )?;
    keeps_exposed(
        "crate::api::C::check in lib unit test",
        "\
pub mod api {\n    pub struct C;\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::api::C::check(10), false);\n    }\n}\n",
        "",
    )?;
    keeps_exposed(
        "crate::C::check on a private inherent fn in a unit test",
        "\
pub struct C;\n\
impl C {\n    fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::C::check(10), false);\n    }\n}\n",
        "",
    )?;
    keeps_exposed(
        "crate::api::C::check on a private inherent fn from a descendant unit test",
        "\
pub mod api {\n    pub struct C;\n    impl C {\n        fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n    #[cfg(test)]\n    mod tests {\n        #[test]\n        fn t() {\n            assert_eq!(crate::api::C::check(10), false);\n        }\n    }\n}\n",
        "",
    )?;
    keeps_exposed(
        "crate::C::check on pub(crate) inherent in cfg(test) impl",
        "\
pub struct C;\n\
#[cfg(test)]\nimpl C {\n    pub(crate) fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::C::check(10), false);\n    }\n}\n",
        "",
    )?;
    Ok(())
}
