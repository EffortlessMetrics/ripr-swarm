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

/// Like [`predicate_class`], but for a fixture whose changed file is not
/// the root package's `src/lib.rs` (a binary root, an out-of-line module, a
/// workspace member). `files` includes the manifest(s).
fn class_of_files(files: &[(&str, &str)], diff_target: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(10_000);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-spelled-inherent-owner-files-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path}: {error}"))?;
        }
        std::fs::write(target, text).map_err(|error| format!("write {path}: {error}"))
    };
    for (path, text) in files {
        write(path, text)?;
    }
    let changed = files
        .iter()
        .find(|(path, _)| *path == diff_target)
        .map(|(_, text)| *text)
        .ok_or_else(|| format!("no fixture file {diff_target}"))?;
    let lines = changed.lines().collect::<Vec<_>>();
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
            "diff --git a/{diff_target} b/{diff_target}\nindex 0000000..1111111 100644\n--- a/{diff_target}\n+++ b/{diff_target}\n@@ -1,{count} +1,{count} @@\n{hunk}"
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

const DEMO_MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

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

/// Review: a generic alias target must reduce to the owner's generic-stripped
/// head. Alias-spelled calls are capped below `exposed` by the reveal layer
/// with or without generics, so the end-to-end witness is parity: the generic
/// spelling reads exactly the plain alias's class. The comparison itself is
/// pinned by the `type_path_tail` unit tests.
#[test]
fn generic_alias_matches_plain_alias_class() -> Result<(), String> {
    let generic = predicate_class(
        "\
pub struct Real;\n\
impl Real {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
pub mod n {\n    pub type C = crate::Real<std::vec::Vec<u8>>;\n}\n",
        &[("tests/t.rs", SHAPE_D_TEST)],
        &[],
    )?;
    let plain = predicate_class(
        "\
pub struct Real;\n\
impl Real {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
pub mod n {\n    pub type C = crate::Real;\n}\n",
        &[("tests/t.rs", SHAPE_D_TEST)],
        &[],
    )?;
    if generic != plain {
        return Err(format!(
            "generic alias class {generic:?} differs from plain alias class {plain:?}"
        ));
    }
    Ok(())
}

/// Review: a crate-level `cfg_attr` that only applies other attributes does
/// not gate the owner; one that introduces a `cfg` does.
#[test]
fn cfg_attr_without_cfg_keeps_owner_exposed_and_with_cfg_withholds() -> Result<(), String> {
    keeps_exposed(
        "docsrs cfg_attr crate root",
        "#![cfg_attr(docsrs, feature(doc_cfg))]\npub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n",
        POSITIVE_TEST,
    )?;
    withhold(
        "cfg_attr introducing cfg(any())",
        "\
pub struct C;\n\
#[cfg_attr(all(), cfg(any()))]\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n",
        POSITIVE_TEST,
    )
}

/// Review: an unrenamed `extern crate demo;` names the owner crate itself.
#[test]
fn unrenamed_extern_crate_owner_stays_exposed() -> Result<(), String> {
    keeps_exposed(
        "extern crate demo;",
        POSITIVE_LIB,
        "\
extern crate demo;\n\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::C::check(10), false);\n}\n",
    )
}

/// Review: a same-crate unit-test caller keeps an owner behind
/// `#[cfg(all())] pub mod api;`, and loses it behind `#[cfg(any())]`.
#[test]
fn cfg_all_out_of_line_module_admits_same_crate_caller() -> Result<(), String> {
    let api = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";
    let class = class_of_files(
        &[
            ("Cargo.toml", DEMO_MANIFEST),
            (
                "src/lib.rs",
                "#[cfg(all())]\npub mod api;\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::api::C::check(10), false);\n    }\n}\n",
            ),
            ("src/api.rs", api),
        ],
        "src/api.rs",
    )?;
    if class != ExposureClass::Exposed {
        return Err(format!(
            "cfg(all()) module: expected exposed, got {class:?}"
        ));
    }
    // A known-off gate may leave no predicate finding at all; anything but
    // `exposed` is withheld.
    let disabled = class_of_files(
        &[
            ("Cargo.toml", DEMO_MANIFEST),
            (
                "src/lib.rs",
                "#[cfg(any())]\npub mod api;\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::api::C::check(10), false);\n    }\n}\n",
            ),
            ("src/api.rs", api),
        ],
        "src/api.rs",
    );
    if matches!(disabled, Ok(ExposureClass::Exposed)) {
        return Err("cfg(any()) module: falsely read exposed".to_string());
    }
    Ok(())
}

/// Review: the declaration walk starts at the owner's own target root, so a
/// binary-root owner and a workspace-member library owner stay reachable.
#[test]
fn binary_and_workspace_member_owner_roots_stay_exposed() -> Result<(), String> {
    let class = class_of_files(
        &[
            ("Cargo.toml", DEMO_MANIFEST),
            (
                "src/main.rs",
                "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\
#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(crate::C::check(10), false);\n    }\n}\n",
            ),
        ],
        "src/main.rs",
    )?;
    if class != ExposureClass::Exposed {
        return Err(format!(
            "binary root owner: expected exposed, got {class:?}"
        ));
    }
    let class = class_of_files(
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/demo\"]\nresolver = \"2\"\n",
            ),
            ("crates/demo/Cargo.toml", DEMO_MANIFEST),
            ("crates/demo/src/lib.rs", POSITIVE_LIB),
            (
                "crates/demo/tests/t.rs",
                "\
fn check(q: u32) -> bool {\n    q > 10\n}\n\
#[test]\nfn t() {\n    assert_eq!(demo::C::check(10), false);\n}\n",
            ),
        ],
        "crates/demo/src/lib.rs",
    )?;
    if class != ExposureClass::Exposed {
        return Err(format!(
            "workspace member owner: expected exposed, got {class:?}"
        ));
    }
    Ok(())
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

/// The owner's type and its one method, at the crate root.
const TYPE_C: &str = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

/// Another crate's or module's `C`, whose method the change does not touch.
const RIVAL_C: &str = "\
pub struct C;\n\
impl C {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n";

/// A trait that answers `C::check` when the inherent method cannot.
const TRAIT_K: &str = "\
pub trait K {\n    fn check(_q: u32) -> bool {\n        false\n    }\n}\nimpl K for C {}\n";

fn module(name: &str, body: &str) -> String {
    format!("pub mod {name} {{\n{body}}}\n")
}

fn test_calling(prelude: &str, call: &str) -> String {
    format!("{prelude}#[test]\nfn t() {{\n    assert_eq!({call}, false);\n}}\n")
}

fn with_unit_test(lib: &str, prelude: &str, call: &str) -> String {
    let body = test_calling(prelude, call);
    format!("{lib}#[cfg(test)]\nmod tests {{\n{body}}}\n")
}

/// Each test turns red on the edit, and nothing else could answer the call,
/// so the spelling of the path must not cost the credit.
#[test]
fn a_path_nothing_else_can_answer_keeps_the_owner_exposed() -> Result<(), String> {
    let api = module("api", TYPE_C);
    let private = TYPE_C.replace("pub fn", "fn");
    let unix = TYPE_C.replace("impl C", "#[cfg(unix)]\nimpl C");
    let elsewhere = "\
pub struct C;\n\
mod imp {\n    use super::C;\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty >= 10\n        }\n    }\n}\n";
    let docs_gate = TYPE_C.replace(
        "    pub fn",
        "    #[cfg_attr(docsrs, doc(cfg(feature = \"x\")))]\n    pub fn",
    );
    let unrelated_trait = "\
pub trait Z {\n    fn check(q: u32) -> bool {\n        q > 1\n    }\n}\npub struct Q;\nimpl Z for Q {}\n";
    let same_name_without_method = module("b", "pub struct C;\n") + &api;
    for (label, lib, prelude, call) in [
        ("super", TYPE_C, "", "super::C::check(10)"),
        ("super, private", &private, "", "super::C::check(10)"),
        ("super module", &api, "", "super::api::C::check(10)"),
        (
            "imported module",
            &api,
            "use crate::api;\n",
            "api::C::check(10)",
        ),
        ("glob import", &api, "use super::*;\n", "api::C::check(10)"),
        (
            "another type of the name without the method",
            &same_name_without_method,
            "",
            "super::api::C::check(10)",
        ),
        (
            "a trait of the method name beside a public owner",
            &(unrelated_trait.to_string() + TYPE_C),
            "",
            "super::C::check(10)",
        ),
        (
            "cfg on the module",
            &format!("#[cfg(unix)]\n{api}"),
            "",
            "crate::api::C::check(10)",
        ),
    ] {
        keeps_exposed(label, &with_unit_test(lib, prelude, call), "")?;
    }
    for (label, lib, prelude, call) in [
        (
            "imported module",
            api.as_str(),
            "use demo::api;\n",
            "api::C::check(10)",
        ),
        (
            "renamed module",
            &api,
            "use demo::api as x;\n",
            "x::C::check(10)",
        ),
        (
            "renamed crate",
            TYPE_C,
            "use demo as d;\n",
            "d::C::check(10)",
        ),
        (
            "extern crate as",
            TYPE_C,
            "extern crate demo as d;\n",
            "d::C::check(10)",
        ),
        (
            "impl in another module",
            elsewhere,
            "",
            "demo::C::check(10)",
        ),
        ("cfg on the impl", &unix, "", "demo::C::check(10)"),
        ("cfg inside doc", &docs_gate, "", "demo::C::check(10)"),
        (
            "unrelated macro",
            TYPE_C,
            "macro_rules! ok {\n    () => {\n        assert!(!demo::C::check(3))\n    };\n}\n",
            "demo::C::check(10)",
        ),
        (
            "include_str",
            TYPE_C,
            "const SOURCE: &str = include_str!(\"t.rs\");\n",
            "demo::C::check(10)",
        ),
    ] {
        keeps_exposed(label, lib, &test_calling(prelude, call))?;
    }
    Ok(())
}

/// Each test stays green on the edit: another function answers the call.
#[test]
fn a_path_something_else_answers_is_not_owner_exposed() -> Result<(), String> {
    let hidden = TYPE_C.replace("pub fn", "fn");
    let hidden_api = module("api", &format!("{hidden}{TRAIT_K}"));
    let feature_off = TYPE_C.replace("impl C", "#[cfg(feature = \"x\")]\nimpl C") + TRAIT_K;
    let aliased = "pub struct Q;\nimpl Q {\n    pub fn check(qty: u32) -> bool {\n        qty > 10\n    }\n}\n"
        .to_string()
        + &module("n", "pub type C = super::Q;\n")
        + &module("api", TYPE_C);
    for (label, lib, prelude, call) in [
        (
            "private owner behind a trait default",
            &hidden_api,
            "use crate::api::K;\n",
            "super::api::C::check(10)",
        ),
        (
            "alias of another type",
            &aliased,
            "",
            "super::n::C::check(10)",
        ),
    ] {
        withhold(label, &with_unit_test(lib, prelude, call), "")?;
    }
    withhold(
        "feature that is off",
        &feature_off,
        &test_calling("use demo::K;\n", "demo::C::check(10)"),
    )?;
    let local = |spelled: &str| format!("mod {spelled} {{\n{RIVAL_C}}}\n");
    for (label, prelude) in [
        ("module named like the crate", local("demo")),
        ("raw module name", local("r#demo")),
        ("two spaces", local(" demo")),
        ("import as the crate", local("z") + "use z as demo;\n"),
        (
            "self import as the crate",
            local("z") + "use z::{self as demo};\n",
        ),
        (
            "macro-made module",
            format!(
                "macro_rules! g {{\n    ($n:ident) => {{\n        mod $n {{\n{RIVAL_C}        }}\n    }};\n}}\ng!(demo);\n"
            ),
        ),
    ] {
        withhold(label, TYPE_C, &test_calling(&prelude, "demo::C::check(10)"))?;
    }
    Ok(())
}
