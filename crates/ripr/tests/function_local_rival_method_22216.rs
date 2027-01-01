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

const TAG_LIB: &str = "pub fn tag(n: u32) -> u32 {
    n + 1
}

pub mod p {
    pub fn tag(n: u32) -> u32 {
        n + 2
    }
}
";

const TAG_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn tag(n: u32) -> u32 {
-    n + 1
+    n + 2
 }
";

const TAG_LIB_V2: &str = "pub fn tag(n: u32) -> u32 {
    n + 2
}

pub mod p {
    pub fn tag(n: u32) -> u32 {
        n + 2
    }
}
";

const TAG_DIFF_V2: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn tag(n: u32) -> u32 {
-    n + 2
+    n + 3
 }
";

const TAG_LIB_WITH_CHECK: &str = "pub fn tag(n: u32) -> u32 {
    n + 2
}

pub fn check(got: u32, want: u32) {
    assert_eq!(got, want);
}

pub mod p {
    pub fn tag(n: u32) -> u32 {
        n + 2
    }
}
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

fn finding_root_tag(
    lib: &str,
    diff: &str,
    body: &str,
) -> Result<(ExposureClass, RelationReason), String> {
    finding(lib, diff, body, |finding| {
        finding
            .probe
            .owner
            .as_ref()
            .is_some_and(|owner| owner.0.contains("tag"))
    })
}

fn finding(
    lib: &str,
    diff: &str,
    body: &str,
    select: impl Fn(&ripr::domain::Finding) -> bool,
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
    assert_eq!(class, ExposureClass::ReachableUnrevealed);
    assert_ne!(reason, RelationReason::DirectOwnerCall);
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
fn owner_method_result_binding_assertion_stays_credited() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let got = v.name();
    assert_eq!(got, \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(
        class,
        ExposureClass::NoStaticPath,
        "owner binding assertion must link the changed method"
    );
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
fn owner_method_ufcs_assertion_stays_exposed_for_method_owner() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(V::name(&v), \"ab\");";
    let (class, reason) = finding_method(METHOD_LIB, METHOD_DIFF, body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn owner_free_fn_binding_assertion_stays_exposed_beside_rival_call() -> Result<(), String> {
    let body = "let got = tag(1);
    assert_eq!(got, 3);
    assert_eq!(p::tag(1), 3);";
    let (class, reason) = finding_root_tag(TAG_LIB, TAG_DIFF, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(
        class,
        ExposureClass::ReachableUnrevealed,
        "rival assertion beside owner binding must not demote the owner (#22216)"
    );
    Ok(())
}

#[test]
fn owner_free_fn_binding_assertion_stays_exposed_with_only_owner_read() -> Result<(), String> {
    let body = "let got = tag(1);
    assert_eq!(got, 3);";
    let (class, reason) = finding_root_tag(TAG_LIB, TAG_DIFF, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn rival_free_fn_alias_assertion_stays_unrevealed() -> Result<(), String> {
    let body = "let _ = tag(1);
    let f = p::tag;
    assert_eq!(f(1), 3);";
    let (class, reason) = finding_root_tag(TAG_LIB, TAG_DIFF, body)?;
    assert_ne!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "rival free-fn alias must not credit the root owner (#22216)"
    );
    Ok(())
}

#[test]
fn owner_free_fn_type_annot_binding_stays_credited_beside_rival() -> Result<(), String> {
    let body = "let got: u64 = tag(1);
    assert_eq!(got, 4);
    assert_eq!(p::tag(1), 3);";
    let (class, reason) = finding_root_tag(TAG_LIB_V2, TAG_DIFF_V2, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn owner_free_fn_binding_stays_credited_when_rival_assertion_is_first() -> Result<(), String> {
    let body = "assert_eq!(p::tag(1), 3);
    let got = tag(1);
    assert_eq!(got, 4);";
    let (class, reason) = finding_root_tag(TAG_LIB_V2, TAG_DIFF_V2, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn owner_free_fn_split_let_and_assign_stays_credited_beside_rival() -> Result<(), String> {
    let body = "let got;
    got = tag(1);
    assert_eq!(got, 4);
    assert_eq!(p::tag(1), 3);";
    let (class, reason) = finding_root_tag(TAG_LIB_V2, TAG_DIFF_V2, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn owner_free_fn_multiline_let_init_stays_credited_beside_rival() -> Result<(), String> {
    let body = "let got =
    tag(1);
    assert_eq!(got, 4);
    assert_eq!(p::tag(1), 4);";
    let (class, reason) = finding_root_tag(TAG_LIB_V2, TAG_DIFF_V2, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn owner_free_fn_helper_assert_stays_credited_beside_rival() -> Result<(), String> {
    let body = "check(tag(1), 4);
    assert_eq!(p::tag(1), 4);";
    let (class, reason) = finding_root_tag(TAG_LIB_WITH_CHECK, TAG_DIFF_V2, body)?;
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    assert_ne!(class, ExposureClass::ReachableUnrevealed);
    Ok(())
}
