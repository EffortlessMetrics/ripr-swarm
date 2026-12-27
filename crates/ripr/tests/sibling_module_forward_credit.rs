//! #19948: a test that calls `demo::b::C::check(..)` is a test of the changed
//! `a::C::check` when `b`'s method only passes its arguments on to it. Any
//! other body keeps the credit withheld (#19641), also when it spells a call
//! of the owner: the call may name another item, never run, take another
//! input, or have its result dropped.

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

/// The predicate finding on `a`'s comparison and its test's relation, with
/// `lib` appended to `mod a` in `src/lib.rs`, the `files` beside it, and the
/// one test in `tests/t.rs` or in a `#[cfg(test)]` module of the library.
fn check_owner(
    lib: &str,
    files: &[(&str, &str)],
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
    for (path, text) in files {
        write(&root.0.join(path), text)?;
    }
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

const OWNER_CALL: &str = "super::a::C::check";

/// `pub mod b` with `items` beside a `C` whose `check(qty)` has `body`.
fn sibling(items: &str, body: &str) -> String {
    format!(
        "pub mod b {{
{items}
    pub struct C;

    impl C {{
        pub fn check(qty: u32) -> bool {{
            {body}
        }}
    }}
}}
"
    )
}

/// A module whose every item answers `qty > 99` and never runs the owner.
const MODULE_Z: &str = "pub mod z {
    pub fn forward(qty: u32) -> bool {
        qty > 99
    }

    pub mod a {
        pub struct C;

        impl C {
            pub fn check(qty: u32) -> bool {
                qty > 99
            }
        }
    }
}
";

const FORWARD_FN: &str = "    pub fn forward(qty: u32) -> bool { super::a::C::check(qty) }";

/// Both tests fail when `a`'s `>` becomes `>=`: `b` hands `10` on and hands
/// the answer back.
#[test]
fn a_method_that_only_forwards_to_the_owner_keeps_the_direct_relation() -> Result<(), String> {
    let in_file = |items: &str, body: &str| (sibling(items, body), Vec::new());
    let cases = [
        ("super path", in_file("", "super::a::C::check(qty)")),
        ("crate path", in_file("", "crate::a::C::check(qty)")),
        (
            "imported module",
            in_file("    use super::a;", "a::C::check(qty)"),
        ),
        (
            "renamed type",
            in_file("    use super::a::C as A;", "A::check(qty)"),
        ),
        ("free fn", in_file(FORWARD_FN, "forward(qty)")),
        (
            "fn of an inner module",
            in_file(
                "    mod inner {
        pub fn forward(q: u32) -> bool { super::super::a::C::check(q) }
    }",
                "inner::forward(qty)",
            ),
        ),
        (
            "imported fn",
            (
                format!(
                    "{}pub mod h {{\n{FORWARD_FN}\n}}\n",
                    sibling("    use super::h::forward;", "forward(qty)")
                ),
                Vec::new(),
            ),
        ),
        (
            "file module",
            (
                "pub mod b;\n".to_string(),
                vec![(
                    "src/b.rs",
                    "pub struct C;

impl C {
    #[inline]
    pub fn check(qty: u32) -> bool {
        super::a::C::check(qty)
    }
}
",
                )],
            ),
        ),
    ];
    for (label, (lib, files)) in &cases {
        for (test, integration) in [
            ("assert_eq!(demo::b::C::check(10), false);", true),
            ("assert_eq!(crate::b::C::check(10), false);", false),
        ] {
            let (class, relations) = check_owner(lib, files, test, integration)?;
            assert_eq!(
                (class, relations),
                (
                    ExposureClass::Exposed,
                    vec![Some(RelationReason::DirectOwnerCall)]
                ),
                "{label}: {test}"
            );
        }
    }
    Ok(())
}

fn assert_withheld(label: &str, lib: &str, test: &str) -> Result<(), String> {
    let (class, relations) = check_owner(lib, &[], test, true)?;
    assert_eq!(
        (class, relations),
        (
            ExposureClass::ReachableUnrevealed,
            vec![Some(RelationReason::WeakTokenSubstring)]
        ),
        "{label}"
    );
    Ok(())
}

/// Each test passes with `a`'s `>` and with its `>=`, though every body but
/// the first two spells a call that looks like one of the owner.
#[test]
fn a_method_that_does_not_pass_the_owners_answer_on_stays_withheld() -> Result<(), String> {
    let owner_call = |rest: &str| rest.replace("OWNER", OWNER_CALL);
    let answers_false = [
        ("closed body", "", "qty > 99"),
        ("control flow", "", "if qty > 0 { qty > 99 } else { false }"),
        // The path names something else.
        (
            "nested module of the owner's name",
            "    mod a {
        pub struct C;
        impl C { pub fn check(qty: u32) -> bool { qty > 99 } }
    }",
            "a::C::check(qty)",
        ),
        (
            "other module under the owner's name",
            "    use super::z as a;",
            "a::C::check(qty)",
        ),
        (
            "glob that supplies the owner's module name",
            "    use super::z::*;",
            "a::C::check(qty)",
        ),
        (
            "gated import",
            "    #[cfg(any())]
    use super::a;
    #[cfg(all())]
    use super::z as a;",
            "a::C::check(qty)",
        ),
        (
            "path that ends like the owner's",
            "",
            "super::z::a::C::check(qty)",
        ),
        (
            "helper of another module",
            FORWARD_FN,
            "super::z::forward(qty)",
        ),
        (
            "local that shadows the helper",
            FORWARD_FN,
            "let forward = |q: u32| q > 99; forward(qty)",
        ),
        (
            "helper of an inner module",
            "    pub mod inner {
        pub fn forward(q: u32) -> bool { super::super::a::C::check(q) }
    }
    fn forward(q: u32) -> bool { q > 99 }",
            "forward(qty)",
        ),
        (
            "gated helper",
            "    #[cfg(any())]
    fn forward(q: u32) -> bool { super::a::C::check(q) }
    #[cfg(all())]
    fn forward(q: u32) -> bool { q > 99 }",
            "forward(qty)",
        ),
        // The owner never runs for this input.
        (
            "closure nothing calls",
            "",
            "let _f = |q: u32| OWNER(q); qty > 99",
        ),
        (
            "nested fn nothing calls",
            "",
            "fn inner(q: u32) -> bool { super::a::C::check(q) } qty > 99",
        ),
        (
            "dead branch",
            "",
            "if false { return OWNER(qty); } qty > 99",
        ),
        (
            "statement compiled out",
            "",
            "#[cfg(any())] return OWNER(qty); qty > 99",
        ),
        (
            "early return",
            "",
            "if qty < 50 { return false; } OWNER(qty)",
        ),
        (
            "other match arm",
            "",
            "match qty { 10 => false, _ => OWNER(qty) }",
        ),
        (
            "other branch",
            "",
            "if qty > 0 { qty > 99 } else { OWNER(qty) }",
        ),
        ("short circuit", "", "qty > 99 && OWNER(qty)"),
        // The owner runs, but its answer is dropped or its input is another.
        ("dropped result", "", "let _ = OWNER(qty); qty > 99"),
        (
            "result only branched on",
            "",
            "if OWNER(qty) { let _n = 1; } qty > 99",
        ),
        ("constant argument", "", "OWNER(5) && qty > 99"),
    ];
    for (label, items, body) in answers_false {
        let lib = format!("{}{MODULE_Z}", sibling(items, &owner_call(body)));
        assert_withheld(label, &lib, "assert_eq!(demo::b::C::check(10), false);")?;
    }
    for (label, body) in [
        ("shifted argument", "OWNER(qty + 5)"),
        ("rebound parameter", "let qty = qty + 5; OWNER(qty)"),
    ] {
        let lib = sibling("", &owner_call(body));
        assert_withheld(label, &lib, "assert_eq!(demo::b::C::check(10), true);")?;
    }
    Ok(())
}

/// The call may run another function than the forwarding method: a trait's,
/// because the method is private or compiled out.
#[test]
fn a_forwarding_method_the_call_does_not_reach_stays_withheld() -> Result<(), String> {
    for (label, gate, visibility) in [
        ("private method", "", ""),
        ("gated impl", "#[cfg(any())]", "pub "),
    ] {
        let lib = format!(
            "pub trait Check {{
    fn check(qty: u32) -> bool {{
        qty > 99
    }}
}}

pub mod b {{
    pub struct C;

    {gate}
    impl C {{
        {visibility}fn check(qty: u32) -> bool {{
            super::a::C::check(qty)
        }}
    }}

    impl super::Check for C {{}}
}}
"
        );
        assert_withheld(
            label,
            &lib,
            "use demo::Check as _;\n    assert_eq!(demo::b::C::check(10), false);",
        )?;
    }
    Ok(())
}

/// These tests do notice the change, but the body is outside the form that is
/// read, so the credit stays withheld (#19948 residuals).
#[test]
fn a_forward_outside_the_read_form_stays_withheld() -> Result<(), String> {
    for (label, items, body) in [
        (
            "called closure",
            "",
            "let call = |q: u32| super::a::C::check(q); call(qty)",
        ),
        (
            "fn pointer",
            "    const F: fn(u32) -> bool = super::a::C::check;",
            "F(qty)",
        ),
        (
            "live branch",
            "",
            "if qty > 0 { super::a::C::check(qty) } else { false }",
        ),
    ] {
        assert_withheld(
            label,
            &sibling(items, body),
            "assert_eq!(demo::b::C::check(10), false);",
        )?;
    }
    Ok(())
}
