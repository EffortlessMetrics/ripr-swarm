//! Reach through a typed receiver inside admitted `block_on(async { .. })`
//! blocks (#17398). Assertions inside those blocks were admitted in #14106
//! and #17509; method calls on receivers typed as the owner's `self` type must
//! credit `direct_owner_call` the same way they do in the synchronous test body.

use ripr::domain::RelationReason;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-block-on-typed-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"block_on_typed_receiver\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,3 @@\n     pub fn over(&self) -> bool {\n-        self.qty > 10\n+        self.qty >= 10\n     }\n";

const OWNER: &str = "pub struct Meter {\n    qty: u32,\n}\n\nimpl Meter {\n    pub fn over(&self) -> bool {\n        self.qty >= 10\n    }\n}\n";

fn source(preamble: &str, body: &str) -> String {
    format!(
        "{OWNER}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{preamble}\n    #[test]\n    fn subject() {{\n{body}\n    }}\n}}\n"
    )
}

fn blocked_on(call: &str, inner: &str) -> String {
    let block = format!("async {{\n            {inner}\n        }}");
    format!("        {};", call.replace("{}", &block))
}

fn finding(source: &str) -> Result<Finding, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let count = output.findings.len();
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == ripr::ProbeFamily::Predicate)
        .ok_or_else(|| format!("missing predicate finding (had {count} findings)"))
}

fn direct_reach(finding: &Finding) -> bool {
    finding.related_tests.iter().any(|test| {
        test.name == "subject" && test.relation_reason == Some(RelationReason::DirectOwnerCall)
    })
}

#[test]
fn a_typed_receiver_outside_the_async_block_reaches_the_owner() -> Result<(), String> {
    let body = "        let meter = Meter { qty: 10 };\n        assert_eq!(meter.over(), true);\n        assert_eq!(meter.over(), false);";
    let finding = finding(&source("", body))?;
    assert!(
        direct_reach(&finding),
        "control: direct call must reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn a_typed_receiver_inside_block_on_reaches_the_owner() -> Result<(), String> {
    let inner = "let meter = Meter { qty: 10 };\n            assert_eq!(meter.over(), true);\n            assert_eq!(meter.over(), false);";
    let body = blocked_on("futures::executor::block_on({})", inner);
    let finding = finding(&source("", &body))?;
    assert!(
        direct_reach(&finding),
        "typed receiver inside admitted block_on must reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn a_receiver_declared_inside_the_async_block_reaches_too() -> Result<(), String> {
    let inner = "let meter = Meter { qty: 9 };\n            assert_eq!(meter.over(), true);\n            assert_eq!(meter.over(), false);";
    let body = blocked_on("pollster::block_on({})", inner);
    let finding = finding(&source("", &body))?;
    assert!(
        direct_reach(&finding),
        "receiver declared inside the block must reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn an_unlisted_block_on_keeps_the_call_out_of_reach() -> Result<(), String> {
    let inner = "let meter = Meter { qty: 10 };\n            assert_eq!(meter.over(), true);\n            assert_eq!(meter.over(), false);";
    let body = blocked_on("futures_lite::block_on({})", inner);
    let finding = finding(&source("", &body))?;
    assert!(
        !direct_reach(&finding),
        "unlisted executor must not trace reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn a_renamed_crate_import_keeps_block_on_out_of_reach() -> Result<(), String> {
    let inner = "let meter = Meter { qty: 10 };\n            assert_eq!(meter.over(), true);\n            assert_eq!(meter.over(), false);";
    let body = blocked_on("pollster::block_on({})", inner);
    let finding = finding(&source("    use other as pollster;", body.as_str()))?;
    assert!(
        !direct_reach(&finding),
        "renamed import must not admit reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn an_unpolled_async_block_keeps_the_call_out_of_reach() -> Result<(), String> {
    let body = "        let meter = Meter { qty: 10 };\n        let _pending = async {\n            assert_eq!(meter.over(), true);\n            assert_eq!(meter.over(), false);\n        };";
    let finding = finding(&source("", body))?;
    assert!(
        !direct_reach(&finding),
        "unpolled async block must not trace reach: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn a_different_receiver_type_stays_out_of_reach() -> Result<(), String> {
    let inner = "struct Other { qty: u32 }\n            impl Other { fn over(&self) -> bool { self.qty > 10 } }\n            let other = Other { qty: 10 };\n            assert_eq!(other.over(), true);";
    let body = blocked_on("smol::block_on({})", inner);
    let finding = finding(&source("", &body))?;
    assert!(
        !direct_reach(&finding),
        "another type's method must not reach Meter::over: {:?}",
        finding.related_tests
    );
    Ok(())
}
