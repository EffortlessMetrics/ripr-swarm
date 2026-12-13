//! #15911: a test that calls a changed owner through another workspace
//! member's `pub use` re-export.
//!
//! The walk case: `pricing_core::discount` changed `total > 100` to
//! `total >= 100`. `facade` re-exports it (`pub use pricing_core::discount;`)
//! and re-exports the crate (`pub use pricing_core as pricing;`). The root
//! package's integration test asserts `discount(100) == 100` through the
//! facade. The call's argument is the owner's boundary input and the exact
//! pin notices the change, so `ripr check` reads it as noticed, as it does
//! for the same test spelled `pricing_core::discount(100)`.
//!
//! Every negative changes ONE thing from a positive and keeps the changed
//! owner and line, so none can pass for a different reason. Each case first
//! asserts the generated fixture itself: one finding, on `total >= 100` in
//! `libs/pricing-core/src/lib.rs`.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const ROOT_TOML: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"libs/pricing-core\", \"libs/facade\"]\n\n[dependencies]\npricing-core = { path = \"libs/pricing-core\" }\nfacade = { path = \"libs/facade\" }\n";
const CORE_TOML: &str =
    "[package]\nname = \"pricing-core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const FACADE_TOML: &str = "[package]\nname = \"facade\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\npricing-core = { path = \"../pricing-core\" }\n";

const CORE_OLD: &str = "pub fn discount(total: u32) -> u32 {\n    if total > 100 {\n        total - 10\n    } else {\n        total\n    }\n}\n";
const CORE_NEW: &str = "pub fn discount(total: u32) -> u32 {\n    if total >= 100 {\n        total - 10\n    } else {\n        total\n    }\n}\n";

const FACADE_ITEM: &str = "pub use pricing_core::discount;\n";
const FACADE_CRATE: &str = "pub use pricing_core as pricing;\n";

const ITEM_CALL: &str = "facade::discount(100)";
const CRATE_CALL: &str = "facade::pricing::discount(100)";

/// The plain summary fragments the check screen prints.
const NOTICED: &str = "1 appear noticed by tests";
const NOT_NOTICED: &str = "0 appear noticed by tests";
const PARTLY_NOTICED: &str = "1 partly noticed";

/// An integration test of the root package asserting `call == 100`, with
/// `prelude` (imports or items) above it.
fn test_file(prelude: &str, call: &str) -> String {
    format!("{prelude}\n#[test]\nfn boundary() {{\n    assert_eq!({call}, 100);\n}}\n")
}

/// One workspace on `main`; `libs/pricing-core/src/lib.rs` changes on
/// `feature` from `CORE_OLD` to `CORE_NEW`.
struct Case {
    files: Vec<(&'static str, String)>,
    /// The owner's file on `feature`.
    changed: String,
}

impl Case {
    fn new(facade_lib: &str, test: &str) -> Self {
        Self {
            files: vec![
                ("Cargo.toml", ROOT_TOML.to_string()),
                ("src/lib.rs", "pub fn noop() {}\n".to_string()),
                ("libs/pricing-core/Cargo.toml", CORE_TOML.to_string()),
                ("libs/pricing-core/src/lib.rs", CORE_OLD.to_string()),
                ("libs/facade/Cargo.toml", FACADE_TOML.to_string()),
                ("libs/facade/src/lib.rs", facade_lib.to_string()),
                ("tests/it.rs", test.to_string()),
            ],
            changed: CORE_NEW.to_string(),
        }
    }

    /// Replace (or add) one file of the base commit.
    fn with(mut self, path: &'static str, text: &str) -> Self {
        match self.files.iter_mut().find(|(name, _)| *name == path) {
            Some(entry) => entry.1 = text.to_string(),
            None => self.files.push((path, text.to_string())),
        }
        self
    }
}

struct Repo(PathBuf);

impl Repo {
    fn create(case: &Case) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-member-reexport-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        for (path, text) in &case.files {
            repo.write(path, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-qb", "feature"])?;
        repo.write("libs/pricing-core/src/lib.rs", &case.changed)?;
        repo.git(&["commit", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// The `ripr check` screen against `main`.
    fn check(&self) -> Result<String, String> {
        self.check_with(&[])
    }

    /// The `ripr check` screen against `main`, with `extra` arguments.
    fn check_with(&self, extra: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "main"])
            .args(extra)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(text(&output))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The check screen of `case`, after asserting the fixture built what the
/// test says it did: one finding, on the changed comparison in the owner.
fn checked(name: &str, case: &Case) -> Result<String, String> {
    let repo = Repo::create(case)?;
    let check = repo.check()?;
    if !check.contains("File: ./libs/pricing-core/src/lib.rs:2")
        || !check.contains("Changed behavior: total >= 100")
        || !check.contains("1 changed behavior checked")
    {
        return Err(format!(
            "{name}: the finding must be the changed `total >= 100` in pricing-core:\n{check}"
        ));
    }
    Ok(check)
}

fn noticed(name: &str, case: &Case) -> Result<(), String> {
    let check = checked(name, case)?;
    if check.contains(NOTICED) {
        Ok(())
    } else {
        Err(format!("{name}: the change must read as noticed:\n{check}"))
    }
}

/// #17614: a bare call imported through the member's re-export
/// (`use facade::discount;`) is read as a same-name foreign import, so the
/// strong assertion is kept but not credited. Never stronger than partly.
fn partly_noticed(name: &str, case: &Case) -> Result<(), String> {
    let check = checked(name, case)?;
    if check.contains(PARTLY_NOTICED) && check.contains(NOT_NOTICED) {
        Ok(())
    } else {
        Err(format!(
            "{name}: the change must read as partly noticed:\n{check}"
        ))
    }
}

fn not_noticed(name: &str, case: &Case) -> Result<(), String> {
    let check = checked(name, case)?;
    if check.contains(NOT_NOTICED) {
        Ok(())
    } else {
        Err(format!(
            "{name}: the change must not read as noticed:\n{check}"
        ))
    }
}

/// The control: the same test spelled against the owner's crate was already
/// noticed, so the positives below differ from it only in the path.
#[test]
fn the_owner_crate_spelling_is_noticed() -> Result<(), String> {
    noticed(
        "direct",
        &Case::new(FACADE_ITEM, &test_file("", "pricing_core::discount(100)")),
    )
}

#[test]
fn a_call_through_the_member_item_reexport_is_noticed() -> Result<(), String> {
    noticed("item", &Case::new(FACADE_ITEM, &test_file("", ITEM_CALL)))
}

#[test]
fn a_bare_call_imported_from_the_member_reexport_is_noticed() -> Result<(), String> {
    partly_noticed(
        "bare",
        &Case::new(
            FACADE_ITEM,
            &test_file("use facade::discount;\n", "discount(100)"),
        ),
    )
}

#[test]
fn a_call_through_the_member_crate_reexport_is_noticed() -> Result<(), String> {
    noticed(
        "crate",
        &Case::new(FACADE_CRATE, &test_file("", CRATE_CALL)),
    )?;
    noticed(
        "crate, imported",
        &Case::new(
            FACADE_CRATE,
            &test_file("use facade::pricing;\n", "pricing::discount(100)"),
        ),
    )?;
    noticed(
        "crate, unrenamed",
        &Case::new(
            "pub use pricing_core;\n",
            &test_file("", "facade::pricing_core::discount(100)"),
        ),
    )
}

/// The member's `discount` is its own function: the path names nothing of
/// the owner, whether the member re-exports a local module's item, declares
/// a module under the dependency's name, or defines the function itself.
#[test]
fn a_member_item_of_the_same_name_is_not_the_owner() -> Result<(), String> {
    not_noticed(
        "local module item",
        &Case::new(
            "mod own {\n    pub fn discount(total: u32) -> u32 {\n        total\n    }\n}\npub use own::discount;\n",
            &test_file("", ITEM_CALL),
        ),
    )?;
    not_noticed(
        "module named as the dependency",
        &Case::new(
            "mod pricing_core {\n    pub fn discount(total: u32) -> u32 {\n        total\n    }\n}\npub use pricing_core::discount;\n",
            &test_file("", ITEM_CALL),
        ),
    )?;
    not_noticed(
        "raw-spelled module named as the dependency",
        &Case::new(
            "mod r#pricing_core {\n    pub fn discount(total: u32) -> u32 {\n        total\n    }\n}\npub use pricing_core::discount;\n",
            &test_file("", ITEM_CALL),
        ),
    )?;
    not_noticed(
        "own function",
        &Case::new(
            "pub fn discount(total: u32) -> u32 {\n    total\n}\n",
            &test_file("", ITEM_CALL),
        ),
    )
}

/// The member re-exports another function of the owner's crate under the
/// owner's name.
#[test]
fn a_renamed_reexport_of_another_item_is_not_the_owner() -> Result<(), String> {
    let core = |body: &str| format!("{body}pub fn other(total: u32) -> u32 {{\n    total\n}}\n");
    let mut case = Case::new(
        "pub use pricing_core::other as discount;\n",
        &test_file("", ITEM_CALL),
    )
    .with("libs/pricing-core/src/lib.rs", &core(CORE_OLD));
    case.changed = core(CORE_NEW);
    not_noticed("renamed", &case)
}

/// A re-export the reader does not follow leaves the verdict where it was:
/// a `cfg`-gated one, one that is not `pub`, and a root holding a glob.
#[test]
fn an_unread_reexport_shape_grants_nothing() -> Result<(), String> {
    not_noticed(
        "cfg",
        &Case::new(
            "#[cfg(feature = \"core\")]\npub use pricing_core::discount;\n",
            &test_file("", ITEM_CALL),
        ),
    )?;
    not_noticed(
        "crate-private",
        &Case::new(
            "pub(crate) use pricing_core::discount;\n",
            &test_file("", ITEM_CALL),
        ),
    )?;
    not_noticed(
        "glob root",
        &Case::new("pub use pricing_core::*;\n", &test_file("", ITEM_CALL)),
    )?;
    not_noticed(
        "glob beside the crate re-export",
        &Case::new(
            "pub use pricing_core as pricing;\npub use std::cmp::*;\n",
            &test_file("", CRATE_CALL),
        ),
    )
}

/// The test file binds `facade` itself, so the path is not the member.
#[test]
fn a_test_module_named_as_the_member_is_not_the_member() -> Result<(), String> {
    not_noticed(
        "test module",
        &Case::new(
            FACADE_ITEM,
            &test_file(
                "mod facade {\n    pub fn discount(total: u32) -> u32 {\n        total\n    }\n}\n",
                ITEM_CALL,
            ),
        ),
    )?;
    // The module re-exports another function under the owner's name, so no
    // same-named definition in the test file settles it.
    const ALIAS_MODULE: &str = "pub fn alternate(n: u32) -> u32 {\n    n\n}\nmod facade {\n    pub use crate::alternate as discount;\n    pub mod pricing {\n        pub use crate::alternate as discount;\n    }\n}\n";
    not_noticed(
        "test module, imported item",
        &Case::new(
            FACADE_ITEM,
            &test_file(
                &format!("{ALIAS_MODULE}use facade::discount;\n"),
                "discount(100)",
            ),
        ),
    )?;
    not_noticed(
        "test module, item imported in the test body",
        &Case::new(
            FACADE_ITEM,
            &format!(
                "{ALIAS_MODULE}\n#[test]\nfn boundary() {{\n    use facade::discount;\n    assert_eq!(discount(100), 100);\n}}\n"
            ),
        ),
    )?;
    not_noticed(
        "test module, imported through the crate name",
        &Case::new(
            FACADE_CRATE,
            &test_file(
                &format!("{ALIAS_MODULE}use facade::pricing::discount;\n"),
                "discount(100)",
            ),
        ),
    )?;
    not_noticed(
        "test module, qualified through the crate name",
        &Case::new(FACADE_CRATE, &test_file(ALIAS_MODULE, CRATE_CALL)),
    )
}

/// A crate re-export says which crate a path enters, not which function it
/// ends at: `alt::discount` is the owner crate's `other` under another name.
#[test]
fn a_crate_reexport_path_into_another_module_is_not_the_owner() -> Result<(), String> {
    let core = |body: &str| {
        format!(
            "{body}pub fn other(total: u32) -> u32 {{\n    total\n}}\npub mod alt {{\n    pub use super::other as discount;\n}}\n"
        )
    };
    for (name, test) in [
        (
            "imported",
            test_file("use facade::pricing::alt::discount;\n", "discount(100)"),
        ),
        (
            "qualified",
            test_file("", "facade::pricing::alt::discount(100)"),
        ),
    ] {
        let mut case =
            Case::new(FACADE_CRATE, &test).with("libs/pricing-core/src/lib.rs", &core(CORE_OLD));
        case.changed = core(CORE_NEW);
        not_noticed(name, &case)?;
    }
    Ok(())
}

/// The test's package depends on the member alone: the member's re-export
/// is its only route to the owner.
#[test]
fn a_package_that_depends_on_the_member_alone_is_noticed() -> Result<(), String> {
    const MEMBER_ONLY: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"libs/pricing-core\", \"libs/facade\"]\n\n[dependencies]\nfacade = { path = \"libs/facade\" }\n";
    noticed(
        "item",
        &Case::new(FACADE_ITEM, &test_file("", ITEM_CALL)).with("Cargo.toml", MEMBER_ONLY),
    )?;
    partly_noticed(
        "imported item",
        &Case::new(
            FACADE_ITEM,
            &test_file("use facade::discount;\n", "discount(100)"),
        )
        .with("Cargo.toml", MEMBER_ONLY),
    )?;
    noticed(
        "crate",
        &Case::new(FACADE_CRATE, &test_file("", CRATE_CALL)).with("Cargo.toml", MEMBER_ONLY),
    )
}

/// The re-exporting member is the test's own package: an integration test,
/// and a module file beside it, both name that library by its crate name.
#[test]
fn an_integration_test_of_the_reexporting_package_is_noticed() -> Result<(), String> {
    const OWN_LIB: &str = "pub use pricing_core::discount;\n";
    noticed(
        "root",
        &Case::new(FACADE_ITEM, &test_file("", "shop::discount(100)")).with("src/lib.rs", OWN_LIB),
    )?;
    noticed(
        "module file",
        &Case::new(FACADE_ITEM, "mod cases;\n")
            .with("src/lib.rs", OWN_LIB)
            .with("tests/cases.rs", &test_file("", "shop::discount(100)")),
    )
}

/// An import the build leaves out binds nothing: the glob beside it
/// supplies the test's own function.
#[test]
fn a_disabled_import_of_the_reexport_grants_nothing() -> Result<(), String> {
    not_noticed(
        "cfg-disabled import",
        &Case::new(
            FACADE_ITEM,
            &test_file(
                "mod local {\n    pub fn discount(total: u32) -> u32 {\n        total\n    }\n}\n#[cfg(any())]\nuse facade::discount;\nuse local::*;\n",
                "discount(100)",
            ),
        ),
    )
}

/// Committed-history mode reads the committed tree: an uncommitted edit that
/// retargets the member's dependency at the owner does not credit a test
/// whose committed call reaches another crate.
#[test]
fn an_uncommitted_dependency_retarget_grants_nothing_in_committed_mode() -> Result<(), String> {
    const ROOT: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"libs/pricing-core\", \"libs/facade\", \"libs/decoy\"]\n\n[dependencies]\nfacade = { path = \"libs/facade\" }\n";
    let facade_toml = |package: &str| {
        format!(
            "[package]\nname = \"facade\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\npricing_api = {{ package = \"{package}\", path = \"../{package}\" }}\n"
        )
    };
    let case = Case::new(
        "pub use pricing_api::discount;\n",
        &test_file("", ITEM_CALL),
    )
    .with("Cargo.toml", ROOT)
    .with("libs/facade/Cargo.toml", &facade_toml("decoy"))
    .with(
        "libs/decoy/Cargo.toml",
        "[package]\nname = \"decoy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .with(
        "libs/decoy/src/lib.rs",
        "pub fn discount(total: u32) -> u32 {\n    total\n}\n",
    );
    let repo = Repo::create(&case)?;
    repo.write("libs/facade/Cargo.toml", &facade_toml("pricing-core"))?;
    let check = repo.check_with(&["--committed"])?;
    if !check.contains("Changed behavior: total >= 100") {
        return Err(format!(
            "the finding must be the changed comparison:\n{check}"
        ));
    }
    if check.contains(NOT_NOTICED) {
        Ok(())
    } else {
        Err(format!("the change must not read as noticed:\n{check}"))
    }
}

/// A second hop is never followed: `outer` re-exports `facade`'s re-export.
#[test]
fn a_two_hop_reexport_is_not_followed() -> Result<(), String> {
    let case = Case::new(FACADE_ITEM, &test_file("", "outer::discount(100)"))
        .with(
            "Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"libs/pricing-core\", \"libs/facade\", \"libs/outer\"]\n\n[dependencies]\nouter = { path = \"libs/outer\" }\n",
        )
        .with(
            "libs/outer/Cargo.toml",
            "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nfacade = { path = \"../facade\" }\n",
        )
        .with("libs/outer/src/lib.rs", "pub use facade::discount;\n");
    not_noticed("two hops", &case)
}
