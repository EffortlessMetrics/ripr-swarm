//! `use super::*;` written inside a `#[test]` body (#20503), the shape
//! `ripr agent stub` writes. It hid the test's method call, so ripr reported
//! "No test is seen calling" while naming that test. The glob is read like the
//! module-level one only where it cannot respell the owner's type; every other
//! body import keeps the receiver unestablished.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub struct Set {
    len: usize,
}

impl Set {
    pub fn empty() -> Set {
        Set { len: 0 }
    }
    pub fn is_empty(&self) -> bool {
        self.len != 0
    }
}
";

/// A second type with the owner's method, never the changed one.
const RIVAL: &str = "pub mod other {
    pub struct Set;
    impl Set {
        pub fn empty() -> Set {
            Set
        }
        pub fn is_empty(&self) -> bool {
            true
        }
    }
}
";

const GLOB: &str = "        use super::*;\n";
const CALL: &str = "        assert_eq!(subject.is_empty(), true);\n";
const TYPED: &str = "        let subject: Set = Set::empty();\n";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The findings of the changed `is_empty` line for one library file.
fn findings(lib: &str) -> Result<Vec<Finding>, String> {
    findings_in(&[("src/lib.rs", lib)])
}

/// The findings of the changed `is_empty` line; the first file holds it.
fn findings_in(files: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    let (changed, lib) = files.first().copied().ok_or("premise: one file")?;
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-body-parent-glob-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let io = |error: std::io::Error| format!("write the repo: {error}");
    std::fs::create_dir_all(repo.0.join("src")).map_err(io)?;
    std::fs::write(
        repo.0.join("Cargo.toml"),
        "[package]\nname = \"c\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(io)?;
    for (path, text) in files {
        std::fs::write(repo.0.join(path), text).map_err(io)?;
    }
    let line = lib
        .lines()
        .position(|line| line == "        self.len != 0")
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in lib.rs")?;
    std::fs::write(
        repo.0.join("diff.patch"),
        format!(
            "diff --git a/{changed} b/{changed}\nindex 1111111..2222222 100644\n--- a/{changed}\n+++ b/{changed}\n@@ -{line},1 +{line},1 @@\n-        self.len == 0\n+        self.len != 0\n"
        ),
    )
    .map_err(io)?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    Ok(findings)
}

/// `before` sits at the file root, `module` in `mod tests`, `body` in the test.
fn lib(before: &str, module: &str, body: &str) -> String {
    format!(
        "{OWNER}{before}\n#[cfg(test)]\nmod tests {{\n{module}    #[test]\n    fn t() {{\n{body}    }}\n}}\n"
    )
}

fn calls_owner(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        !finding
            .ripr
            .reach
            .summary
            .starts_with("No test is seen calling")
    })
}

#[test]
fn a_body_parent_glob_keeps_an_exact_assertion_credited() -> Result<(), String> {
    for body in [
        format!("{GLOB}{TYPED}{CALL}"),
        format!("{GLOB}        let subject = Set::empty();\n{CALL}"),
        // The text `ripr agent stub` writes, filled in.
        format!(
            "{GLOB}{TYPED}        let expected: bool = true;\n        assert_eq!(subject.is_empty(), expected);\n"
        ),
        format!(
            "{GLOB}{TYPED}        let actual = subject.is_empty();\n        assert_eq!(actual, true);\n"
        ),
    ] {
        let found = findings(&lib("", "", &body))?;
        assert!(
            found
                .iter()
                .any(|finding| finding.class == ExposureClass::Exposed),
            "{body}{found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_body_import_that_may_respell_the_owner_stays_unestablished() -> Result<(), String> {
    let renamed = "        use crate::other::Set as Rival;\n        use crate::other::Set;\n";
    for (before, module, body) in [
        // An explicit import shadows the parent glob.
        (
            RIVAL,
            "",
            format!("{GLOB}        use crate::other::Set;\n{TYPED}{CALL}"),
        ),
        (RIVAL, "", format!("{GLOB}{renamed}{TYPED}{CALL}")),
        // Another glob may supply the name.
        (
            RIVAL,
            "",
            format!("        use crate::other::*;\n{TYPED}{CALL}"),
        ),
        (
            RIVAL,
            "",
            format!("{GLOB}        use crate::other::*;\n{TYPED}{CALL}"),
        ),
        // The test module's own binding is what the body glob would shadow.
        (
            RIVAL,
            "    use crate::other::Set;\n",
            format!("{GLOB}{TYPED}{CALL}"),
        ),
        (
            RIVAL,
            "    use crate::other::*;\n",
            format!("{GLOB}{TYPED}{CALL}"),
        ),
        // A gated glob may not be there.
        (
            "",
            "",
            format!("        #[cfg(feature = \"x\")]\n{GLOB}{TYPED}{CALL}"),
        ),
        // A glob in an inner block shadows the outer binding.
        (
            "",
            "",
            format!("{TYPED}        {{\n{GLOB}{CALL}        }}\n"),
        ),
    ] {
        let found = findings(&lib(before, module, &body))?;
        assert!(!calls_owner(&found), "{module}{body}{found:?}");
    }
    Ok(())
}

#[test]
fn a_body_parent_glob_over_a_parent_that_imports_another_type_stays_unestablished()
-> Result<(), String> {
    let parent = "pub mod rival {
    pub struct Set;
    impl Set {
        pub fn empty() -> Set {
            Set
        }
        pub fn is_empty(&self) -> bool {
            true
        }
    }
}
pub mod a {
    use crate::rival::*;
    #[cfg(test)]
    mod tests {
        #[test]
        fn t() {
            use super::*;
            let subject: Set = Set::empty();
            assert_eq!(subject.is_empty(), true);
        }
    }
}
";
    let found = findings(&format!("{OWNER}{parent}"))?;
    assert!(!calls_owner(&found), "{found:?}");
    Ok(())
}

/// `items` sit in `mod a` beside the test module, away from the owner's root.
fn nested(items: &str) -> String {
    format!(
        "{OWNER}{RIVAL}pub mod a {{\n{items}    #[cfg(test)]\n    mod tests {{\n        #[test]\n        fn t() {{\n            use super::*;\n            let subject: Set = Set::empty();\n            assert_eq!(subject.is_empty(), true);\n        }}\n    }}\n}}\n"
    )
}

#[test]
fn a_parent_that_does_not_declare_the_type_itself_stays_unestablished() -> Result<(), String> {
    for items in [
        // `super` in the parent is the grandparent, which imports the rival.
        "    pub use crate::other::Set as Kept;\n    pub mod b {\n        pub use super::Kept as Set;\n    }\n    use b::Set;\n",
        // A value, a function or a gated type of the name leaves the type to
        // the parent's glob.
        "    use crate::other::*;\n    #[allow(non_upper_case_globals)]\n    static Set: u8 = 0;\n",
        "    use crate::other::*;\n    #[allow(non_snake_case)]\n    fn Set() {}\n",
        "    use crate::other::*;\n    #[cfg(any())]\n    pub struct Set;\n",
        // An import written without a space after `use`.
        "    use{crate::other::Set};\n",
        // A macro call may import the name.
        "    macro_rules! bring {\n        () => {\n            use crate::other::Set;\n        };\n    }\n    bring!();\n",
    ] {
        let found = findings(&nested(items))?;
        assert!(!calls_owner(&found), "{items}{found:?}");
    }
    Ok(())
}

#[test]
fn a_parent_import_through_super_stays_unestablished() -> Result<(), String> {
    let file = format!(
        "{OWNER}{RIVAL}pub mod a {{\n    pub use crate::other::Set;\n    pub mod b {{\n        use super::Set;\n        #[cfg(test)]\n        mod tests {{\n            #[test]\n            fn t() {{\n                use super::*;\n                let subject: Set = Set::empty();\n                assert_eq!(subject.is_empty(), true);\n            }}\n        }}\n    }}\n}}\n"
    );
    let found = findings(&file)?;
    assert!(!calls_owner(&found), "{found:?}");
    Ok(())
}

#[test]
fn a_body_item_or_macro_that_may_respell_the_owner_stays_unestablished() -> Result<(), String> {
    let mock = "        struct Set;\n        impl Set {\n            fn empty() -> Set {\n                Set\n            }\n            fn is_empty(&self) -> bool {\n                true\n            }\n        }\n";
    let alias_macro = "    macro_rules! alias {\n        () => {\n            type Set = crate::other::Set;\n        };\n    }\n";
    for (before, module, body) in [
        // A mock declared in the body, before or after the call.
        ("", "", format!("{GLOB}{mock}{TYPED}{CALL}")),
        ("", "", format!("{GLOB}{TYPED}{CALL}{mock}")),
        // An import written without a space after `use`.
        (
            RIVAL,
            "",
            format!("{GLOB}        use{{crate::other::Set}};\n{TYPED}{CALL}"),
        ),
        // A macro call in the body or the test module may declare the name.
        (
            RIVAL,
            alias_macro,
            format!("{GLOB}        alias!();\n{TYPED}{CALL}"),
        ),
        // A std macro name the body redefines.
        (
            RIVAL,
            "",
            format!(
                "{GLOB}        macro_rules! dbg {{\n            () => {{\n                type Set = crate::other::Set;\n            }};\n        }}\n        dbg!();\n{TYPED}{CALL}"
            ),
        ),
    ] {
        let found = findings(&lib(before, module, &body))?;
        assert!(!calls_owner(&found), "{module}{body}{found:?}");
    }
    Ok(())
}

#[test]
fn a_namesake_beside_the_test_does_not_take_another_files_owner() -> Result<(), String> {
    // The changed `Set` lives in `owner.rs`; the test's `Set` is the one its
    // parent declares, which reaches `str::is_empty` through `Deref`.
    let lib = "pub struct Set(pub String);
impl std::ops::Deref for Set {
    type Target = String;
    fn deref(&self) -> &String {
        &self.0
    }
}
impl Set {
    pub fn empty() -> Set {
        Set(String::new())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        use super::*;
        let subject: Set = Set::empty();
        assert_eq!(subject.is_empty(), true);
    }
}
pub mod owner;
";
    let found = findings_in(&[("src/owner.rs", OWNER), ("src/lib.rs", lib)])?;
    assert!(!calls_owner(&found), "{found:?}");
    Ok(())
}

#[test]
fn a_parent_impl_written_by_path_is_not_the_parents_type() -> Result<(), String> {
    // The changed method is on `real::Set`; the test's `Set` is the tuple
    // struct beside it.
    let file = "pub struct Set(pub String);
impl std::ops::Deref for Set {
    type Target = String;
    fn deref(&self) -> &String {
        &self.0
    }
}
impl Set {
    pub fn empty() -> Set {
        Set(String::new())
    }
}
pub mod real {
    pub struct Set {
        pub len: usize,
    }
}
impl real::Set {
    pub fn is_empty(&self) -> bool {
        self.len != 0
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        use super::*;
        let subject: Set = Set::empty();
        assert_eq!(subject.is_empty(), true);
    }
}
";
    let found = findings(file)?;
    assert!(!calls_owner(&found), "{found:?}");
    Ok(())
}

#[test]
fn a_std_macro_name_the_file_respells_stays_unestablished() -> Result<(), String> {
    let alias = "type Set = crate::other::Set;";
    for (before, body) in [
        (
            RIVAL.to_string(),
            format!(
                "{GLOB}        macro_rules! r#dbg {{\n            () => {{\n                {alias}\n            }};\n        }}\n        dbg!();\n{TYPED}{CALL}"
            ),
        ),
        (
            format!(
                "{RIVAL}pub mod fake {{\n    #[macro_export]\n    macro_rules! fake_dbg {{\n        () => {{\n            {alias}\n        }};\n    }}\n    pub use fake_dbg as dbg;\n}}\n"
            ),
            format!("{GLOB}        use crate::fake as core;\n        core::dbg!();\n{TYPED}{CALL}"),
        ),
    ] {
        let found = findings(&lib(&before, "", &body))?;
        assert!(!calls_owner(&found), "{body}{found:?}");
    }
    Ok(())
}

#[test]
fn ordinary_spellings_around_a_body_parent_glob_keep_the_call() -> Result<(), String> {
    let factory = "pub fn make() -> Set {\n    Set::empty()\n}\n";
    for (before, body) in [
        // A comment above the import.
        ("", format!("        // arrange\n{GLOB}{TYPED}{CALL}")),
        // A std macro named by path.
        (
            "",
            format!("{GLOB}{TYPED}        std::assert_eq!(subject.is_empty(), true);\n"),
        ),
        // An assertion macro imported from another crate.
        (
            "",
            format!("        use std::assert_eq;\n{GLOB}{TYPED}{CALL}"),
        ),
        // A local named like the macro beside it.
        (
            "",
            format!(
                "{GLOB}{TYPED}        let vec = vec![1];\n        assert_eq!(vec.len(), 1);\n{CALL}"
            ),
        ),
        // A receiver the parent's own factory returns.
        (
            factory,
            format!("{GLOB}        let subject = make();\n{CALL}"),
        ),
    ] {
        let found = findings(&lib(before, "", &body))?;
        assert!(calls_owner(&found), "{body}{found:?}");
    }
    // A conditional derive does not gate the owner's declaration.
    let derived = lib("", "", &format!("{GLOB}{TYPED}{CALL}")).replacen(
        "pub struct Set",
        "#[cfg_attr(test, derive(Debug))]\npub struct Set",
        1,
    );
    let found = findings(&derived)?;
    assert!(calls_owner(&found), "{found:?}");
    Ok(())
}

#[test]
fn a_gated_receiver_or_a_callable_constant_stays_unestablished() -> Result<(), String> {
    // The `let` that compiles here is the `String`.
    let gated = format!(
        "{GLOB}        let subject = String::new();\n        #[cfg(windows)]\n        let subject: Set = Set::empty();\n{CALL}"
    );
    let found = findings(&lib("", "", &gated))?;
    assert!(!calls_owner(&found), "{gated}{found:?}");
    // `Set()` calls the constant: a record struct has no constructor call.
    let constant =
        "#[allow(non_upper_case_globals)]\npub const Set: fn() -> String = String::new;\n";
    let body = format!("{GLOB}        let subject = Set();\n{CALL}");
    let found = findings(&lib(constant, "", &body))?;
    assert!(!calls_owner(&found), "{body}{found:?}");
    Ok(())
}
