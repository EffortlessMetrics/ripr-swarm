//! #22216: function-item aliases to a rival same-named item must not credit the
//! root owner. Genuine owner bindings and direct owner assertions stay credited.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const METHOD_LIB: &str = "pub struct V { pub size: u64, pub cap: u64, pub name: String }
pub mod p {
    pub struct V { pub size: u64, pub cap: u64 }
    impl V { pub fn name(&self) -> &str { \"ab\" } }
}
impl V { pub fn name(&self) -> &str { self.name.trim() } }
";

const METHOD_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,1 +6,1 @@
-impl V { pub fn name(&self) -> &str { self.name.trim() } }
+impl V { pub fn name(&self) -> &str { self.name } }
";

const FREE_FN_LIB: &str = "pub struct V { pub size: u64, pub cap: u64, pub name: String }
pub mod p {
    pub fn name(v: &super::V) -> &str { \"ab\" }
}
impl V { pub fn name(&self) -> &str { self.name.trim() } }
pub fn name(v: &V) -> &str { v.name.trim() }
";

const FREE_FN_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,1 +6,1 @@
-pub fn name(v: &V) -> &str { v.name.trim() }
+pub fn name(v: &V) -> &str { v.name }
";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn finding_method(
    lib: &str,
    diff: &str,
    body: &str,
) -> Result<(ExposureClass, RelationReason), String> {
    finding(lib, diff, body, |finding| {
        finding.probe.family == ProbeFamily::CallDeletion
            && finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("impl"))
    })
}

fn finding_root_free_name(
    lib: &str,
    diff: &str,
    body: &str,
) -> Result<(ExposureClass, RelationReason), String> {
    finding(lib, diff, body, |finding| {
        finding.probe.location.file.ends_with("lib.rs")
            && finding.probe.expression.contains("pub fn name")
    })
}

fn finding(
    lib: &str,
    diff: &str,
    body: &str,
    select: impl FnMut(&ripr::domain::Finding) -> bool,
) -> Result<(ExposureClass, RelationReason), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-function-local-rival-22216-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.0.join("Cargo.toml"),
        "[package]\nname = \"h\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.0.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
    std::fs::write(
        root.0.join("tests/t.rs"),
        format!("use h::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.0.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|e| e.to_string())?;
    let finding = output
        .findings
        .into_iter()
        .find(select)
        .ok_or_else(|| "expected a matching finding on the changed owner".to_string())?;
    let reason = finding
        .related_tests
        .first()
        .and_then(|related| related.relation_reason)
        .ok_or_else(|| format!("missing relation: {finding:#?}"))?;
    Ok((finding.class, reason))
}

#[test]
fn a_function_item_of_a_rival_type_method_stays_weak() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let q = p::V { size: 2, cap: 5 };
    let _ = v.name();
    let f = p::V::name;
    assert_eq!(f(&q), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "rival-bound alias was exposed"
    );
    assert_ne!(
        reason,
        RelationReason::DirectOwnerCall,
        "assertion on p::V::name alias must not be a direct owner call"
    );
    Ok(())
}

#[test]
fn a_function_item_of_the_owner_type_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let f = V::name;
    assert_eq!(f(&v), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn owner_method_result_binding_assertion_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let got = v.name();
    assert_eq!(got, \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn crate_qualified_owner_method_binding_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let f = h::V::name;
    assert_eq!(f(&v), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn a_function_item_of_a_rival_module_free_fn_stays_weak() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let _ = name(&v);
    let f = p::name;
    assert_eq!(f(&v), \"ab\");";
    let (class, reason) = finding_root_free_name(FREE_FN_LIB, FREE_FN_DIFF, body)?;
    assert_ne!(class, ExposureClass::Exposed);
    assert_ne!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn a_function_item_of_the_owner_free_fn_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let f = name;
    assert_eq!(f(&v), \"ab\");";
    let (class, reason) = finding_root_free_name(FREE_FN_LIB, FREE_FN_DIFF, body)?;
    assert_ne!(class, ExposureClass::WeaklyExposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn owner_and_rival_assertions_in_one_test_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let q = p::V { size: 2, cap: 5 };
    let got = v.name();
    assert_eq!(got, \"ab\");
    let f = p::V::name;
    assert_eq!(f(&q), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn owner_method_ufcs_assertion_stays_exposed_for_method_owner() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(V::name(&v), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}
