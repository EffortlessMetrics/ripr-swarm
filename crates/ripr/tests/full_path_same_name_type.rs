//! #19641: a crate with two types of one name in different modules, each
//! with an associated function of one name. A test that calls only the
//! other module's type through its full path (`demo::b::C::check(..)`) never
//! runs the changed `a::C::check`, so it is related by name only. Calls that
//! do reach the owner keep the direct relation: the owner's own path, a path
//! through a module that re-exports the owner's type (which also supplies
//! the boundary input, #19763), and a change to the other type itself.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub mod a {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            qty > 10
        }
    }
}

pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            qty > 10
        }
    }
}

pub mod r {
    pub use super::a::C;
}
";

/// The diff that changes `qty > 10` on `line` (5 in `a`, 15 in `b`).
fn diff(line: usize) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-            qty > 10
+            qty >= 10
"
    )
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The predicate finding on `line` and its one related test's relation,
/// with the unit test `unit` (a `#[cfg(test)] mod tests` body appended to
/// the library) or the integration test `integration` (`tests/t.rs`).
fn predicate(
    line: usize,
    unit: Option<&str>,
    integration: Option<&str>,
) -> Result<(ExposureClass, Vec<Option<RelationReason>>), String> {
    predicate_with(line, unit, integration, &[])
}

/// [`predicate`] with `extra` files: a path ending in `+` appends to that
/// file (`Cargo.toml+`, `src/lib.rs+`), any other path is written whole.
fn predicate_with(
    line: usize,
    unit: Option<&str>,
    integration: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<(ExposureClass, Vec<Option<RelationReason>>), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-full-path-same-name-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |path: &Path, text: &str| std::fs::write(path, text).map_err(|e| e.to_string());
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|e| e.to_string())?;
    let appended = |name: &str| {
        extra
            .iter()
            .filter(|(path, _)| path.strip_suffix('+') == Some(name))
            .map(|(_, text)| *text)
            .collect::<String>()
    };
    write(
        &root.0.join("Cargo.toml"),
        &format!(
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n{}",
            appended("Cargo.toml")
        ),
    )?;
    for (path, text) in extra.iter().filter(|(path, _)| !path.ends_with('+')) {
        let path = root.0.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        write(&path, text)?;
    }
    let mut lib = LIB.replacen("qty > 10", "qty >= 10", if line == 5 { 1 } else { 0 });
    if line == 15 {
        let at = lib.rfind("qty > 10").ok_or("premise: b's comparison")?;
        lib.replace_range(at..at + "qty > 10".len(), "qty >= 10");
    }
    lib.push_str(&appended("src/lib.rs"));
    if let Some(body) = unit {
        lib.push_str(&format!(
            "\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
        ));
    }
    write(&root.0.join("src/lib.rs"), &lib)?;
    if let Some(body) = integration {
        write(
            &root.0.join("tests/t.rs"),
            &format!("#[test]\nfn t() {{\n    {body}\n}}\n"),
        )?;
    }
    write(&root.0.join("diff.patch"), &diff(line))?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = output.findings.into_iter().filter(|finding| {
        finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == line
    });
    let (Some(finding), None) = (found.next(), found.next()) else {
        return Err(format!("premise: one predicate finding on line {line}"));
    };
    // A test may be listed once per call site; its relation is what counts.
    let mut relations: Vec<_> = finding
        .related_tests
        .iter()
        .map(|test| test.relation_reason)
        .collect();
    relations.dedup();
    Ok((finding.class, relations))
}

#[test]
fn a_full_path_call_of_another_modules_same_named_type_is_name_only() -> Result<(), String> {
    let (class, relations) = predicate(5, None, Some("assert_eq!(demo::b::C::check(10), false);"))?;
    assert_eq!(relations, vec![Some(RelationReason::WeakTokenSubstring)]);
    assert_ne!(class, ExposureClass::Exposed);
    let (class, relations) =
        predicate(5, Some("assert_eq!(crate::b::C::check(10), false);"), None)?;
    assert_eq!(relations, vec![Some(RelationReason::WeakTokenSubstring)]);
    assert_ne!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn calls_that_reach_the_owner_keep_the_direct_relation() -> Result<(), String> {
    for (line, unit, integration, expected) in [
        // The owner's own path.
        (
            5,
            None,
            Some("assert_eq!(demo::a::C::check(10), false);"),
            ExposureClass::Exposed,
        ),
        // A module that re-exports the owner's type supplies the boundary
        // input as the owner's own path does (#19763), from the crate or
        // from an integration test.
        (
            5,
            Some("assert_eq!(crate::r::C::check(10), false);"),
            None,
            ExposureClass::Exposed,
        ),
        (
            5,
            None,
            Some("assert_eq!(demo::r::C::check(10), false);"),
            ExposureClass::Exposed,
        ),
        // The other type is the changed owner.
        (
            15,
            None,
            Some("assert_eq!(demo::b::C::check(10), false);"),
            ExposureClass::Exposed,
        ),
        // One call of the owner beside the other type's call. Two spellings
        // of the name in one test: this composed tree's identity gate cannot
        // tell which one the relation speaks for, so the class stays weak
        // (under-credit tracked in #17712).
        (
            5,
            None,
            Some(
                "assert_eq!(demo::a::C::check(10), false);\n    assert_eq!(demo::b::C::check(10), false);",
            ),
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let (class, relations) = predicate(line, unit, integration)?;
        assert_eq!(
            relations,
            vec![Some(RelationReason::DirectOwnerCall)],
            "{unit:?} {integration:?}"
        );
        assert_eq!(class, expected, "{unit:?} {integration:?}");
    }
    Ok(())
}

/// #19763: a module that re-exports the rival's type (`pub use
/// super::b::C;`) does not supply the owner's boundary input, so the #19648
/// refusal still holds for a call through it.
#[test]
fn a_module_reexporting_the_rivals_type_supplies_no_boundary_input() -> Result<(), String> {
    let (class, _) = predicate_with(
        5,
        Some("assert_eq!(crate::s::C::check(10), false);"),
        None,
        &[(
            "src/lib.rs+",
            "\npub mod s {\n    pub use super::b::C;\n}\n",
        )],
    )?;
    assert_ne!(class, ExposureClass::Exposed);
    Ok(())
}

const OTHER_C: &str = "pub struct C;

impl C {
    pub fn check(qty: u32) -> bool {
        qty > 10
    }
}
";

/// Review of #19760: a module of the same name in another workspace
/// package, or a file a `#[path]` mounts under another name, is no rival of
/// the owner's re-exporting module, so the call through it keeps the direct
/// relation.
#[test]
fn a_rival_outside_the_owners_crate_or_behind_a_path_remap_does_not_count() -> Result<(), String> {
    let other_package = [
        ("Cargo.toml+", "members = [\"other\"]\n"),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        (
            "other/src/lib.rs",
            "pub mod r {\n    pub struct C;\n\n    impl C {\n        pub fn check(qty: u32) -> bool {\n            qty > 10\n        }\n    }\n}\n",
        ),
    ];
    let remapped = [
        ("src/lib.rs+", "\n#[path = \"r.rs\"]\npub mod c;\n"),
        ("src/r.rs", OTHER_C),
    ];
    for extra in [&other_package[..], &remapped[..]] {
        let (class, relations) = predicate_with(
            5,
            Some("assert_eq!(crate::r::C::check(10), false);"),
            None,
            extra,
        )?;
        assert_eq!(
            relations,
            vec![Some(RelationReason::DirectOwnerCall)],
            "{extra:?}"
        );
        // A `#[path]` remap leaves the re-exporting module's file unsettled,
        // so the boundary input stays withheld there (#19763).
        let expected = if extra == &remapped[..] {
            ExposureClass::WeaklyExposed
        } else {
            ExposureClass::Exposed
        };
        assert_eq!(class, expected, "{extra:?}");
    }
    Ok(())
}
