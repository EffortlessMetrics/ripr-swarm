//! #19948: sibling-module withhold stands down when the rival method forwards
//! to the owner, and stays for a closed non-forwarding rival body (#19641).

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MODULE_A: &str = "pub mod a {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            qty > 10
        }
    }
}
";

fn diff_a_line() -> &'static str {
    "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,1 +5,1 @@
-            qty > 10
+            qty >= 10
"
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check_owner(
    lib: &str,
    test_body: &str,
    integration: bool,
) -> Result<(ExposureClass, Vec<Option<RelationReason>>), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-sibling-forward-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |path: &Path, text: &str| std::fs::write(path, text).map_err(|e| e.to_string());
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|e| e.to_string())?;
    write(
        &root.0.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    let mut source = String::from(MODULE_A);
    source.push_str(lib);
    write(&root.0.join("src/lib.rs"), &source)?;
    if integration {
        write(
            &root.0.join("tests/t.rs"),
            &format!("#[test]\nfn t() {{\n    {test_body}\n}}\n"),
        )?;
    } else {
        let mut with_unit = source;
        with_unit.push_str(&format!(
            "\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{\n        {test_body}\n    }}\n}}\n"
        ));
        write(&root.0.join("src/lib.rs"), &with_unit)?;
    }
    write(&root.0.join("diff.patch"), diff_a_line())?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = output.findings.into_iter().filter(|finding| {
        finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 5
    });
    let (Some(finding), None) = (found.next(), found.next()) else {
        return Err("premise: one predicate finding on line 5".to_string());
    };
    let mut relations: Vec<_> = finding
        .related_tests
        .iter()
        .map(|test| test.relation_reason)
        .collect();
    relations.dedup();
    Ok((finding.class, relations))
}

const CLOSED_RIVAL: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            qty > 99
        }
    }
}
";

const FORWARD_SUPER: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            super::a::C::check(qty)
        }
    }
}
";

const FORWARD_FREE_FN: &str = "pub mod b {
    fn forward(qty: u32) -> bool {
        super::a::C::check(qty)
    }

    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            forward(qty)
        }
    }
}
";

const FORWARD_CLOSURE: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            let call = |q: u32| super::a::C::check(q);
            call(qty)
        }
    }
}
";

const FORWARD_FILE_MODULE: &str = "pub mod b {
    mod inner {
        pub fn forward(qty: u32) -> bool {
            super::super::a::C::check(qty)
        }
    }

    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            inner::forward(qty)
        }
    }
}
";

const NON_FORWARDING_IF: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            if qty > 0 {
                qty > 99
            } else {
                false
            }
        }
    }
}
";

const FORWARD_CFG: &str = "pub mod b {
    pub struct C;

    #[cfg(any())]
    impl C {
        pub fn check(qty: u32) -> bool {
            qty > 99
        }
    }

    #[cfg(not(any()))]
    impl C {
        pub fn check(qty: u32) -> bool {
            super::a::C::check(qty)
        }
    }
}
";

#[test]
fn non_forwarding_control_flow_sibling_still_withholds_credit() -> Result<(), String> {
    let (class, relations) = check_owner(
        NON_FORWARDING_IF,
        "assert_eq!(demo::b::C::check(10), false);",
        true,
    )?;
    assert_eq!(relations, vec![Some(RelationReason::WeakTokenSubstring)]);
    assert_ne!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn closed_sibling_rival_still_withholds_credit() -> Result<(), String> {
    let (class, relations) = check_owner(
        CLOSED_RIVAL,
        "assert_eq!(demo::b::C::check(10), false);",
        true,
    )?;
    assert_eq!(relations, vec![Some(RelationReason::WeakTokenSubstring)]);
    assert_ne!(class, ExposureClass::Exposed);
    Ok(())
}

const NESTED_MOD_A: &str = "pub mod b {
    mod a {
        pub struct C;

        impl C {
            pub fn check(qty: u32) -> bool {
                qty > 99
            }
        }
    }

    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            a::C::check(qty)
        }
    }
}
";

const DROPPED_OWNER_RESULT: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            let _ = super::a::C::check(qty);
            qty > 99
        }
    }
}
";

const CONSTANT_OWNER_ARG: &str = "pub mod b {
    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            super::a::C::check(5) && qty > 99
        }
    }
}
";

const SHADOWED_HELPER: &str = "pub mod b {
    fn forward(qty: u32) -> bool {
        super::a::C::check(qty)
    }

    pub struct C;

    impl C {
        pub fn check(qty: u32) -> bool {
            let forward = |q: u32| q > 99;
            forward(qty)
        }
    }
}
";

fn assert_withholds_credit(lib: &str, label: &str) -> Result<(), String> {
    let (class, relations) = check_owner(lib, "assert_eq!(demo::b::C::check(10), false);", true)?;
    assert_eq!(
        relations,
        vec![Some(RelationReason::WeakTokenSubstring)],
        "{label}"
    );
    assert_ne!(class, ExposureClass::Exposed, "{label}");
    Ok(())
}

#[test]
fn false_forward_mentions_still_withhold_credit() -> Result<(), String> {
    for (label, lib) in [
        ("nested mod a", NESTED_MOD_A),
        ("dropped owner result", DROPPED_OWNER_RESULT),
        ("constant owner arg", CONSTANT_OWNER_ARG),
        ("shadowed helper", SHADOWED_HELPER),
    ] {
        assert_withholds_credit(lib, label)?;
    }
    Ok(())
}

#[test]
fn forwarding_sibling_restores_direct_owner_credit() -> Result<(), String> {
    for (label, lib) in [
        ("super path", FORWARD_SUPER),
        ("free fn", FORWARD_FREE_FN),
        ("closure", FORWARD_CLOSURE),
        ("file module", FORWARD_FILE_MODULE),
        ("cfg sibling impl", FORWARD_CFG),
    ] {
        let (class, relations) =
            check_owner(lib, "assert_eq!(demo::b::C::check(10), false);", true)?;
        assert_eq!(
            relations,
            vec![Some(RelationReason::DirectOwnerCall)],
            "{label}"
        );
        if label == "cfg sibling impl" {
            assert!(
                matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
                "cfg sibling impl: {class:?}"
            );
        } else {
            assert_eq!(class, ExposureClass::Exposed, "{label}");
        }
        let (class, relations) =
            check_owner(lib, "assert_eq!(crate::b::C::check(10), false);", false)?;
        assert_eq!(
            relations,
            vec![Some(RelationReason::DirectOwnerCall)],
            "unit {label}"
        );
        if label == "cfg sibling impl" {
            assert!(
                matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
                "unit cfg sibling impl: {class:?}"
            );
        } else {
            assert_eq!(class, ExposureClass::Exposed, "unit {label}");
        }
    }
    Ok(())
}
