//! Finding-level controls for #18800: an assertion on the owner-bound local
//! inside a `match` arm body.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn tax(amount: u32) -> u32 {\n    amount - 10\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn tax(amount: u32) -> u32 {
-    amount - 9
+    amount - 10
 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(body: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-owner-result-match-arm-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let this = Self { root };
        std::fs::create_dir_all(this.root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            this.root.join("Cargo.toml"),
            "[package]\nname = \"owner-result-match-arm\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let source = format!(
            "{OWNER}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn taxed() {{\n{body}\n    }}\n}}\n"
        );
        std::fs::write(this.root.join("src/lib.rs"), source)
            .map_err(|error| format!("write lib.rs failed: {error}"))?;
        std::fs::write(this.root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(this)
    }

    fn finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut found = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
        });
        match (found.next(), found.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one return_value finding, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the changed `amount - 10` return value for a test body that
/// binds `amount = tax(100)` and `x = Some(1)` first.
fn class(tail: &str) -> Result<ExposureClass, String> {
    let body = format!(
        "        let amount = tax(100);\n        let other = 5;\n        let x = Some(1);\n        let y = Some(2);\n{tail}"
    );
    Ok(TempRepo::create(&body)?.finding()?.class)
}

fn assert_class(label: &str, tail: &str, want: ExposureClass) -> Result<(), String> {
    let got = class(tail)?;
    if got == want {
        Ok(())
    } else {
        Err(format!("{label}: expected {want:?}, got {got:?}"))
    }
}

#[test]
fn premise_top_level_assertion_is_exposed() -> Result<(), String> {
    assert_class(
        "top",
        "        assert_eq!(amount, 90);",
        ExposureClass::Exposed,
    )
}

#[test]
fn arm_that_is_the_only_way_to_finish_is_credited() -> Result<(), String> {
    for (label, tail) in [
        (
            "expression arm",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => panic!(\"no\"),\n        }",
        ),
        (
            "block arm",
            "        match x {\n            Some(_) => { assert_eq!(amount, 90); }\n            None => { unreachable!() }\n        }",
        ),
        (
            "owner call in the arm",
            "        match x {\n            Some(_) => assert_eq!(tax(100), 90),\n            None => todo!(),\n        }",
        ),
        (
            "arm listed last",
            "        match x {\n            None => unimplemented!(),\n            Some(_) => assert_eq!(amount, 90),\n        }",
        ),
        (
            "nested, every level the only way through",
            "        match x {\n            Some(_) => match y {\n                Some(_) => assert_eq!(amount, 90),\n                None => panic!(),\n            },\n            None => panic!(),\n        }",
        ),
        (
            "or-pattern and unit variant heads",
            "        match x {\n            Some(1 | 2) | None if false => panic!(),\n            Some(_) => assert_eq!(amount, 90),\n            None => panic!(),\n        }",
        ),
    ] {
        // The last shape has a guard on a sibling, which is allowed; the arm
        // that holds the assertion itself has none.
        // This composed tree's owner-return pin follows a direct owner call
        // into the arm but not the bound local, so the local's rows stay weak
        // (under-credit tracked in #17712; `exposed` without that
        // requirement). They stay apart from the `reachable_unrevealed` rows
        // of an arm the test may not take, below.
        let want = if label == "owner call in the arm" {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_class(label, tail, want)?;
    }
    Ok(())
}

#[test]
fn arm_the_test_may_not_take_stays_unrevealed() -> Result<(), String> {
    for (label, tail) in [
        (
            "the issue shape: the other arm finishes silently",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => {}\n        }",
        ),
        (
            "the other arm returns",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => return,\n        }",
        ),
        (
            "the other arm calls an unknown function",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => fail(),\n        }",
        ),
        (
            "the other arm panics only on one path",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => if other > 3 { panic!() },\n        }",
        ),
        (
            "a panic whose arguments can leave first",
            "        match x {\n            Some(_) => assert_eq!(amount, 90),\n            None => panic!(\"{}\", return),\n        }",
        ),
        (
            "nested: the inner other arm finishes silently",
            "        match x {\n            Some(_) => match y {\n                Some(_) => assert_eq!(amount, 90),\n                None => {}\n            },\n            None => panic!(),\n        }",
        ),
        // The loop bound is a variable: a `for` over a non-empty literal
        // range always runs its body and is credited (#17829).
        (
            "if branch, for loop and if let stay refused",
            "        if x.is_some() { assert_eq!(amount, 90); }\n        for _ in 0..other { assert_eq!(amount, 90); }\n        if let Some(_) = x { assert_eq!(amount, 90); }",
        ),
    ] {
        assert_class(label, tail, ExposureClass::ReachableUnrevealed)?;
    }
    Ok(())
}

#[test]
fn arm_head_that_binds_a_name_never_credits_the_owner_result() -> Result<(), String> {
    for (label, tail) in [
        (
            "the arm's own `amount` shadows the owner result",
            "        match x {\n            Some(amount) => assert_eq!(amount, 90),\n            None => panic!(),\n        }",
        ),
        (
            "tuple head binds the name",
            "        match (x, y) {\n            (Some(amount), other) => assert_eq!(amount, 90),\n            _ => panic!(),\n        }",
        ),
        (
            "a binding other than the asserted name still refuses",
            "        match x {\n            Some(inner) => assert_eq!(amount, 90),\n            None => panic!(),\n        }",
        ),
        (
            "whole-value binding",
            "        match x {\n            amount @ Some(_) => assert_eq!(amount, Some(90)),\n            None => panic!(),\n        }",
        ),
        (
            "ref binding",
            "        match x {\n            Some(ref amount) => assert_eq!(*amount, 90),\n            None => panic!(),\n        }",
        ),
        (
            "guarded arm",
            "        match x {\n            Some(_) if other > 3 => assert_eq!(amount, 90),\n            _ => panic!(),\n        }",
        ),
        (
            "nested: the first arm of the inner match binds the name",
            "        match x {\n            Some(_) => match y {\n                Some(amount) => assert_eq!(amount, 90),\n                None => panic!(),\n            },\n            None => panic!(),\n        }",
        ),
        (
            "nested: the outer arm binds the name",
            "        match x {\n            Some(amount) => match y {\n                Some(_) => assert_eq!(amount, 90),\n                None => panic!(),\n            },\n            None => panic!(),\n        }",
        ),
    ] {
        assert_class(label, tail, ExposureClass::ReachableUnrevealed)?;
    }
    Ok(())
}

#[test]
fn arm_assertion_on_another_value_does_not_credit_the_owner() -> Result<(), String> {
    let top = class("        assert_eq!(other, 5);")?;
    assert_eq!(top, ExposureClass::WeaklyExposed, "premise");
    assert_class(
        "asserts `other`, not the owner result",
        "        match x {\n            Some(_) => assert_eq!(other, 5),\n            None => panic!(),\n        }",
        top,
    )
}
