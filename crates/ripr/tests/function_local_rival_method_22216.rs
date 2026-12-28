//! #22216: a test that calls a same-named inherent method through a function
//! item bound to another module's type (`let f = p::V::name; f(&q)`) must not
//! credit the root `V::name` owner. Genuine owner bindings stay credited.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub struct V { pub size: u64, pub cap: u64, pub name: String }
pub mod p {
    pub struct V { pub size: u64, pub cap: u64 }
    impl V { pub fn name(&self) -> &str { \"ab\" } }
}
impl V { pub fn name(&self) -> &str { self.name.trim() } }

pub fn name(v: &V) -> &str { v.name.trim() }
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,1 +6,1 @@
-impl V { pub fn name(&self) -> &str { self.name.trim() } }
+impl V { pub fn name(&self) -> &str { self.name } }
";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn finding(body: &str) -> Result<(ExposureClass, RelationReason), String> {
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
    std::fs::write(root.0.join("src/lib.rs"), LIB).map_err(|e| e.to_string())?;
    std::fs::write(
        root.0.join("tests/t.rs"),
        format!("use h::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.0.join("diff.patch"), DIFF).map_err(|e| e.to_string())?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|e| e.to_string())?;
    let mut findings = output.findings.into_iter().filter(|finding| {
        finding.probe.family == ProbeFamily::CallDeletion
            && finding.probe.location.file.ends_with("lib.rs")
    });
    let finding = findings
        .next()
        .ok_or_else(|| "expected one call_deletion finding on lib.rs".to_string())?;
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
    let f = p::V::name;
    let _ = v.name();
    assert_eq!(f(&q), \"ab\");";
    let (class, reason) = finding(body)?;
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "rival-bound alias was exposed"
    );
    assert_ne!(
        reason,
        RelationReason::DirectOwnerCall,
        "assertion on p::V::name must not be a direct owner call"
    );
    Ok(())
}

#[test]
fn a_function_item_of_the_owner_type_stays_exposed() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let f = V::name;
    assert_eq!(f(&v), \"ab\");";
    let (class, reason) = finding(body)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}

#[test]
fn a_function_item_of_a_rival_module_free_fn_stays_weak() -> Result<(), String> {
    let body = "let v = V { size: 2, cap: 5, name: \"ab\".to_string() };
    let f = p::name;
    assert_eq!(f(&v), \"ab\");
    assert_eq!(name(&v), \"ab\");";
    let (class, reason) = finding(body)?;
    assert_ne!(class, ExposureClass::Exposed);
    assert_ne!(reason, RelationReason::DirectOwnerCall);
    Ok(())
}
