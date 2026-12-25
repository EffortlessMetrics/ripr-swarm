//! #20378: a test that calls a method on a `const` or `static`
//! (`CROCKFORD.encode(4)`, `super::CROCKFORD.encode(4)`) reaches that method.
//! The item's written type names the receiver, exactly as a `let` binding
//! with a written type does.
//!
//! A receiver whose fields hide the change (`shift: 0` under `+` to `-`)
//! passes on both versions, so each such twin must stay below `exposed`, and
//! a name that might hold another type must keep the refusal.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const ENCODING: &str = "pub struct Encoding {
    pub shift: u8,
}
impl Encoding {
    pub const fn new(shift: u8) -> Self {
        Encoding { shift }
    }
    pub fn encode(&self, data: u8) -> u8 {
        data + self.shift
    }
}
";
const OLD: &str = "        data + self.shift";
const NEW: &str = "        data - self.shift";

/// A type whose own `encode` never runs the changed line.
const FAKE: &str = "pub struct Fake;
impl Fake {
    pub fn encode(&self, d: u8) -> u8 {
        d
    }
}
";

/// The class of the return-value finding on the changed line. `items` is the
/// source after the owner; `body` is the source of the test module.
fn return_value_class(name: &str, items: &str, body: &str) -> Result<String, String> {
    changed_line_class(name, (ENCODING, OLD, NEW), items, body)
}

/// [`return_value_class`] for an owner of its own: its source, and the changed
/// line before and after.
fn changed_line_class(
    name: &str,
    (owner, old, new): (&str, &str, &str),
    items: &str,
    body: &str,
) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("item_receiver_pin")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"item_receiver_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let source =
        format!("{owner}{items}\n#[cfg(test)]\nmod tests {{\n{body}}}\n").replacen(old, new, 1);
    let line = source
        .lines()
        .position(|text| text == new)
        .ok_or_else(|| format!("{name}: the changed line is missing"))?
        + 1;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
    );
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = report.findings.iter().filter(|finding| {
        finding.probe.family.as_str() == "return_value" && finding.probe.location.line == line
    });
    match (found.next(), found.next()) {
        (Some(finding), None) => Ok(finding.class.as_str().to_string()),
        (None, _) => Err(format!("{name}: no return_value finding on the new tail")),
        _ => Err(format!("{name}: more than one return_value finding")),
    }
}

/// A test module holding `uses` and one test with `statements`.
fn module(uses: &str, statements: &str) -> String {
    format!("{uses}    #[test]\n    fn encodes() {{\n{statements}    }}\n")
}

const GLOB: &str = "    use super::*;\n";
const ONE: &str = "pub const CROCKFORD: Encoding = Encoding { shift: 1 };\n";
const ZERO: &str = "pub const CROCKFORD: Encoding = Encoding { shift: 0 };\n";

#[test]
fn a_pin_on_a_constant_or_static_receiver_reads_exposed() -> Result<(), String> {
    let pin = "        assert_eq!(CROCKFORD.encode(4), 5);\n";
    let cases = [
        ("glob", ONE, module(GLOB, pin)),
        ("named_use", ONE, module("    use super::CROCKFORD;\n", pin)),
        (
            "super_path",
            ONE,
            module("", "        assert_eq!(super::CROCKFORD.encode(4), 5);\n"),
        ),
        (
            "crate_path",
            ONE,
            module("", "        assert_eq!(crate::CROCKFORD.encode(4), 5);\n"),
        ),
        (
            "static_item",
            "pub static CROCKFORD: Encoding = Encoding { shift: 1 };\n",
            module(GLOB, pin),
        ),
        (
            "static_reference",
            "pub static CROCKFORD: &Encoding = &Encoding { shift: 1 };\n",
            module(GLOB, pin),
        ),
        (
            "let_from_item",
            ONE,
            module(
                GLOB,
                "        let e = CROCKFORD;\n        assert_eq!(e.encode(4), 5);\n",
            ),
        ),
        (
            "item_in_test_module",
            "",
            module(
                "    use super::*;\n    const CROCKFORD: Encoding = Encoding { shift: 1 };\n",
                pin,
            ),
        ),
    ];
    for (name, items, body) in cases {
        assert_eq!(
            return_value_class(name, items, &body)?,
            "exposed",
            "{name}: the pin sees the changed sum"
        );
    }
    Ok(())
}

#[test]
fn an_item_receiver_that_hides_the_change_is_not_credited() -> Result<(), String> {
    // `4 + 0` and `4 - 0` agree, so every one of these passes on both versions.
    let pin = "        assert_eq!(CROCKFORD.encode(4), 4);\n";
    let cases = [
        ("zero", ZERO, module(GLOB, pin)),
        (
            "zero_super",
            ZERO,
            module("", "        assert_eq!(super::CROCKFORD.encode(4), 4);\n"),
        ),
        (
            "zero_let",
            ZERO,
            module(
                GLOB,
                "        let e = CROCKFORD;\n        assert_eq!(e.encode(4), 4);\n",
            ),
        ),
        (
            "zero_constructor",
            "pub const CROCKFORD: Encoding = Encoding::new(0);\n",
            module(GLOB, pin),
        ),
        (
            "zero_through_constant",
            "const SHIFT: u8 = 0;\npub const CROCKFORD: Encoding = Encoding { shift: SHIFT };\n",
            module(GLOB, pin),
        ),
        (
            "zero_beside_a_separating_item",
            "pub const CROCKFORD: Encoding = Encoding { shift: 0 };\npub const ONE: Encoding = Encoding { shift: 1 };\n",
            module(
                GLOB,
                "        assert_eq!(CROCKFORD.encode(4), 4);\n        let _ = ONE;\n",
            ),
        ),
        (
            "mutated_copy",
            ONE,
            module(
                GLOB,
                "        let mut e = CROCKFORD;\n        e.shift = 0;\n        assert_eq!(e.encode(4), 4);\n",
            ),
        ),
        (
            "smoke",
            ONE,
            module(GLOB, "        let _ = CROCKFORD.encode(4);\n"),
        ),
    ];
    for (name, items, body) in cases {
        assert_ne!(
            return_value_class(name, items, &body)?,
            "exposed",
            "{name}: this test passes on both versions"
        );
    }
    Ok(())
}

#[test]
fn a_receiver_whose_value_is_not_settled_is_not_credited() -> Result<(), String> {
    // Every test here passes on both versions.
    let two_blocks = "        { let e = CROCKFORD; assert_eq!(e.encode(4), 4); }\n        { let e = CROCKFORD; assert_eq!(e.encode(5), 5); }\n";
    let rebound = "        let e = ONE;\n        let _ = e.encode(1);\n        let e = CROCKFORD;\n        assert_eq!(e.encode(4), 4);\n";
    let one_beside = format!("{ZERO}pub const ONE: Encoding = Encoding {{ shift: 1 }};\n");
    for (name, items, statements) in [
        ("two_blocks", ZERO, two_blocks),
        ("rebound", one_beside.as_str(), rebound),
    ] {
        assert_eq!(
            return_value_class(name, items, &module(GLOB, statements))?,
            "weakly_exposed",
            "{name}: the local is bound twice"
        );
    }
    let owner = "pub struct Encoding {
    pub shift: u8,
}
impl Encoding {
    pub fn encode(&self, data: u8) -> String {
        format!(\"{}\", data + self.shift)
    }
}
";
    let change = (
        owner,
        "        format!(\"{}\", data + self.shift)",
        "        format!(\"{}\", data - self.shift)",
    );
    for (name, statements) in [
        (
            "formatted",
            "        assert_eq!(CROCKFORD.encode(4), \"4\");\n",
        ),
        (
            "formatted_let",
            "        let e = CROCKFORD;\n        assert_eq!(e.encode(4), \"4\");\n",
        ),
    ] {
        assert_eq!(
            changed_line_class(name, change, ZERO, &module(GLOB, statements))?,
            "weakly_exposed",
            "{name}: ripr does not evaluate this owner, and it reads the receiver"
        );
    }
    Ok(())
}

#[test]
fn a_name_that_may_hold_another_type_is_not_credited() -> Result<(), String> {
    let pin = "        assert_eq!(CROCKFORD.encode(4), 4);\n";
    let maker =
        "macro_rules! make {\n    ($n:ident) => {\n        const $n: Fake = Fake;\n    };\n}\n";
    let cases = [
        (
            "other_type",
            format!("{FAKE}pub const CROCKFORD: Fake = Fake;\n"),
            module(GLOB, pin),
        ),
        (
            "function_local_item",
            format!("{FAKE}{ONE}"),
            module(
                GLOB,
                "        const CROCKFORD: Fake = Fake;\n        assert_eq!(CROCKFORD.encode(4), 4);\n",
            ),
        ),
        (
            "imported_from_another_module",
            format!("{ONE}pub mod other {{\n{FAKE}pub const CROCKFORD: Fake = Fake;\n}}\n"),
            module("    use super::*;\n    use super::other::CROCKFORD;\n", pin),
        ),
        (
            "macro_made_module_item",
            format!("{FAKE}{ONE}{maker}"),
            module("    use super::*;\n    make!(CROCKFORD);\n", pin),
        ),
        (
            "macro_made_local_item",
            format!("{FAKE}{ONE}{maker}"),
            module(
                GLOB,
                "        make!(CROCKFORD);\n        assert_eq!(CROCKFORD.encode(4), 4);\n",
            ),
        ),
        (
            "type_name_rebound_in_test_module",
            "pub mod other {\n    pub struct Encoding;\n    impl Encoding {\n        pub fn encode(&self, d: u8) -> u8 {\n            d\n        }\n    }\n    pub const CROCKFORD: Encoding = Encoding;\n}\n"
                .to_string(),
            module(
                "    use super::Encoding;\n    use super::other::CROCKFORD;\n",
                "        let _ = Encoding::new(1);\n        assert_eq!(CROCKFORD.encode(4), 4);\n",
            ),
        ),
    ];
    for (name, items, body) in cases {
        assert_ne!(
            return_value_class(name, &items, &body)?,
            "exposed",
            "{name}: this receiver never runs the changed line"
        );
    }
    Ok(())
}
