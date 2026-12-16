//! #17825: two more shapes of a changed `let` that reaches the owner's
//! return (RIPR-SPEC-0357). The binding is one field value of a
//! struct-literal tail, or the owner indexes a `&[u8; N]` table the test
//! passes, as the `hex` crate's `byte2hex` does. An exact equality on the
//! owner call that differs at the changed value reads `exposed`; an input
//! at which both versions agree, a struct whose `==` is not plain field
//! equality, a name the test resolves to another item, and a test outside
//! the owner's file stay non-exposed. Each case was compared with a real
//! `cargo test` run when it was written; the comment on a case is that run.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"scratch\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";

const TABLES: &str = "const HEX_CHARS_LOWER: &[u8; 16] = b\"0123456789abcdef\";\nconst HEX_CHARS_UPPER: &[u8; 16] = b\"0123456789ABCDEF\";\n";

/// `byte2hex` as the `hex` crate writes it.
const BYTE2HEX: &str = "// the inverse of `val`.\n#[inline]\n#[must_use]\nfn byte2hex(byte: u8, table: &[u8; 16]) -> (u8, u8) {\n    let high = table[((byte & 0xf0) >> 4) as usize];\n    let low = table[(byte & 0x0f) as usize];\n\n    (high, low)\n}\n";

const TABLE_EDIT: (&str, &str) = ("(byte & 0x0f)", "(byte & 0x07)");

const PAIR: &str =
    "#[derive(Debug, PartialEq)]\npub struct Pair {\n    pub high: u8,\n    pub low: u8,\n}\n";

const SPLIT: &str = "pub fn split(byte: u8) -> Pair {\n    let high = (byte & 0xf0) >> 4;\n    let low = byte & 0x0f;\n\n    Pair { high, low }\n}\n";

const SPLIT_EDIT: (&str, &str) = ("byte & 0x0f;", "byte & 0x07;");

const PAIR_PIN: &str = "assert_eq!(split(0x6b), Pair { high: 6, low: 11 });";

const LOWER_PIN: &str = "assert_eq!(byte2hex(0x6b, HEX_CHARS_LOWER), (b'6', b'b'));";

/// A named case: the base source and the edits the diff applies.
type Case = (&'static str, String, Vec<(&'static str, &'static str)>);

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The items, then a `tests` module that glob-imports them and holds
/// `module_items` and one test per body.
fn source(items: &[&str], module_items: &str, tests: &[&str]) -> String {
    let mut text = items.join("\n");
    text.push_str("\n#[cfg(test)]\nmod tests {\n    use super::*;\n");
    text.push_str(module_items);
    for (at, body) in tests.iter().enumerate() {
        text.push_str(&format!(
            "\n    #[test]\n    fn case_{at}() {{\n        {body}\n    }}\n"
        ));
    }
    text.push_str("}\n");
    text
}

/// One hunk over the whole file; both versions have the same line count.
fn whole_file_diff(old: &str, new: &str) -> Result<String, String> {
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (old.lines().collect(), new.lines().collect());
    if old_lines.len() != new_lines.len() {
        return Err("both versions must have the same line count".to_string());
    }
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{0} +1,{0} @@\n",
        old_lines.len()
    );
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            diff.push_str(&format!(" {old_line}\n"));
        } else {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    Ok(diff)
}

/// The class of the finding on the changed `let low` line. `integration`
/// is the text of a `tests/it.rs` to write beside the library.
fn class_of(
    old: &str,
    edits: &[(&str, &str)],
    integration: Option<&str>,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-aggregate-binding-return-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let mut new = old.to_string();
    for (from, to) in edits {
        if !new.contains(from) {
            return Err(format!("fixture edit {from:?} does not apply"));
        }
        new = new.replacen(from, to, 1);
    }
    std::fs::create_dir_all(fixture.0.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(fixture.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(fixture.0.join("src/lib.rs"), &new).map_err(|error| error.to_string())?;
    if let Some(integration) = integration {
        std::fs::create_dir_all(fixture.0.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(fixture.0.join("tests/it.rs"), integration)
            .map_err(|error| error.to_string())?;
    }
    std::fs::write(fixture.0.join("diff.patch"), whole_file_diff(old, &new)?)
        .map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.starts_with("let low"))
        .ok_or("missing the changed `let low` finding")?;
    Ok(finding.class)
}

fn is_credited(class: &ExposureClass) -> bool {
    matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed)
}

#[test]
fn an_exact_struct_pin_that_differs_at_the_changed_field_is_exposed() -> Result<(), String> {
    // Real run for each: `cargo test` fails, `low: 3` against `low: 11`.
    let multi_line = SPLIT.replace(
        "Pair { high, low }",
        "Pair {\n        high,\n        low,\n    }",
    );
    let named = SPLIT.replace("Pair { high, low }", "Pair { low: low, high: high }");
    let wider = SPLIT.replace("byte & 0x0f;", "(byte & 0x0f) as u16;");
    let wider_pair = PAIR.replace("pub low: u8", "pub low: u16");
    let cases: [Case; 6] = [
        (
            "shorthand fields",
            source(&[PAIR, SPLIT], "", &[PAIR_PIN]),
            vec![SPLIT_EDIT],
        ),
        (
            "the expectation lists the fields in another order",
            source(
                &[PAIR, SPLIT],
                "",
                &["assert_eq!(split(0x6b), Pair { low: 0xb, high: 6 });"],
            ),
            vec![SPLIT_EDIT],
        ),
        (
            "named fields",
            source(&[PAIR, &named], "", &[PAIR_PIN]),
            vec![SPLIT_EDIT],
        ),
        (
            "a literal over several lines",
            source(&[PAIR, &multi_line], "", &[PAIR_PIN]),
            vec![SPLIT_EDIT],
        ),
        (
            "a field wider than the parameter",
            source(&[&wider_pair, &wider], "", &[PAIR_PIN]),
            vec![TABLE_EDIT],
        ),
        (
            "an inequality the new value breaks",
            source(
                &[PAIR, SPLIT],
                "",
                &["assert_ne!(split(0x6b), Pair { high: 6, low: 3 });"],
            ),
            vec![SPLIT_EDIT],
        ),
    ];
    for (name, old, edits) in cases {
        assert_eq!(
            class_of(&old, &edits, None)?,
            ExposureClass::Exposed,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_struct_input_at_which_both_versions_agree_is_not_a_discriminator() -> Result<(), String> {
    // Real run: `cargo test` passes; `0x3 & 0x07 == 0x3 & 0x0f`.
    let old = source(
        &[PAIR, SPLIT],
        "",
        &["assert_eq!(split(0x63), Pair { high: 6, low: 3 });"],
    );
    assert_eq!(
        class_of(&old, &[SPLIT_EDIT], None)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn struct_shapes_the_reading_does_not_decide_stay_unexposed() -> Result<(), String> {
    let manual_eq = "#[derive(Debug)]\npub struct Pair {\n    pub high: u8,\n    pub low: u8,\n}\n\nimpl PartialEq for Pair {\n    fn eq(&self, other: &Self) -> bool {\n        self.high == other.high\n    }\n}\n";
    let generic = PAIR
        .replace("Pair {", "Pair<T> {")
        .replace("pub low: u8", "pub low: T");
    let cases: [Case; 8] = [
        (
            // Real run passes: the hand-written `eq` ignores `low`.
            "a hand-written PartialEq",
            source(&[manual_eq, SPLIT], "", &[PAIR_PIN]),
            vec![SPLIT_EDIT],
        ),
        (
            // Real run passes.
            "a pin of the other field only",
            source(&[PAIR, SPLIT], "", &["assert_eq!(split(0x6b).high, 6);"]),
            vec![SPLIT_EDIT],
        ),
        (
            "a transformed field",
            source(
                &[
                    PAIR,
                    &SPLIT.replace("Pair { high, low }", "Pair { high, low: low + 1 }"),
                ],
                "",
                &["assert_eq!(split(0x6b), Pair { high: 6, low: 12 });"],
            ),
            vec![SPLIT_EDIT],
        ),
        (
            "a functional update",
            source(
                &[
                    PAIR,
                    &SPLIT.replace(
                        "Pair { high, low }",
                        "Pair { low, ..Pair { high, low: 0 } }",
                    ),
                ],
                "",
                &[PAIR_PIN],
            ),
            vec![SPLIT_EDIT],
        ),
        (
            "a generic struct",
            source(
                &[&generic, &SPLIT.replace("-> Pair", "-> Pair<u8>")],
                "",
                &[PAIR_PIN],
            ),
            vec![SPLIT_EDIT],
        ),
        (
            "another field's line also changes",
            source(&[PAIR, SPLIT], "", &[PAIR_PIN]),
            vec![SPLIT_EDIT, ("byte & 0xf0", "byte & 0x70")],
        ),
        (
            "the struct declaration also changes",
            source(&[PAIR, SPLIT], "", &[PAIR_PIN]),
            vec![
                SPLIT_EDIT,
                ("derive(Debug, PartialEq)", "derive(PartialEq, Debug)"),
            ],
        ),
        (
            "a shadowed binding",
            source(
                &[
                    PAIR,
                    &SPLIT.replace("\n\n    Pair {", "\n    let low = low;\n    Pair {"),
                ],
                "",
                &[PAIR_PIN],
            ),
            vec![SPLIT_EDIT],
        ),
    ];
    for (name, old, edits) in cases {
        let class = class_of(&old, &edits, None)?;
        assert!(!is_credited(&class), "{name}: {class:?}");
    }
    // A test in another file may mean another `Pair`: unread, though the
    // real run fails. A known missed credit, not a wrong one.
    let library = format!("{PAIR}\n{SPLIT}");
    let integration = format!("use scratch::*;\n\n#[test]\nfn pins() {{\n    {PAIR_PIN}\n}}\n");
    let class = class_of(&library, &[SPLIT_EDIT], Some(&integration))?;
    assert!(!is_credited(&class), "integration test: {class:?}");
    Ok(())
}

#[test]
fn an_exact_pin_through_a_table_the_test_passes_is_exposed() -> Result<(), String> {
    // Real run for each: `cargo test` fails at the low nibble.
    for (name, pin) in [
        ("the lower table by name", LOWER_PIN),
        (
            "the upper table by name",
            "assert_eq!(byte2hex(0x6b, HEX_CHARS_UPPER), (b'6', b'B'));",
        ),
        (
            "a byte string written in the call",
            "assert_eq!(byte2hex(0x6b, b\"0123456789abcdef\"), (b'6', b'b'));",
        ),
    ] {
        let old = source(&[TABLES, BYTE2HEX], "", &[pin]);
        assert_eq!(
            class_of(&old, &[TABLE_EDIT], None)?,
            ExposureClass::Exposed,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_table_input_at_which_both_versions_agree_is_not_a_discriminator() -> Result<(), String> {
    // Real run: `cargo test` passes.
    let old = source(
        &[TABLES, BYTE2HEX],
        "",
        &["assert_eq!(byte2hex(0x63, HEX_CHARS_LOWER), (b'6', b'3'));"],
    );
    assert_eq!(
        class_of(&old, &[TABLE_EDIT], None)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_table_name_the_test_resolves_elsewhere_is_not_read() -> Result<(), String> {
    // In both cases the name is another table whose bytes 3 and 11 are
    // equal, so the real run passes on the old and the new owner. Reading
    // the file's top-level table instead would call the edit exposed.
    let other =
        "pub mod other {\n    pub const HEX_CHARS_LOWER: &[u8; 16] = b\"012b456789abcdef\";\n}\n";
    let imported = format!("use crate::other::HEX_CHARS_LOWER;\n        {LOWER_PIN}");
    let cases: [Case; 3] = [
        (
            "the test module declares its own table",
            source(
                &[TABLES, BYTE2HEX],
                "    const HEX_CHARS_LOWER: &[u8; 16] = b\"012b456789abcdef\";\n",
                &[LOWER_PIN],
            ),
            vec![TABLE_EDIT],
        ),
        (
            "the test imports another module's table",
            source(&[TABLES, other, BYTE2HEX], "", &[&imported]),
            vec![TABLE_EDIT],
        ),
        (
            // The real run fails here; the table line is part of the diff.
            "the table line also changes",
            source(&[TABLES, BYTE2HEX], "", &[LOWER_PIN]),
            vec![TABLE_EDIT, ("89abcdef\"", "89abcdex\"")],
        ),
    ];
    for (name, old, edits) in cases {
        let class = class_of(&old, &edits, None)?;
        assert!(!is_credited(&class), "{name}: {class:?}");
    }
    // A test in another file is not resolved against this file's tables:
    // unread, though the real run fails. A known missed credit.
    let library = format!(
        "{}\n{}",
        TABLES.replace("const ", "pub const "),
        BYTE2HEX.replace("fn byte2hex", "pub fn byte2hex")
    );
    let integration = format!("use scratch::*;\n\n#[test]\nfn pins() {{\n    {LOWER_PIN}\n}}\n");
    let class = class_of(&library, &[TABLE_EDIT], Some(&integration))?;
    assert!(!is_credited(&class), "integration test: {class:?}");
    Ok(())
}

/// A caller of `byte2hex`, as `hex`'s `encode_to_slice_inner` is.
const CALLER: &str = "pub fn encode_inner(input: &[u8], output: &mut [u8], table: &[u8; 16]) {\n    for (byte, out) in input.iter().zip(output.chunks_exact_mut(2)) {\n        let (high, low) = byte2hex(*byte, table);\n        out[0] = high;\n        out[1] = low;\n    }\n}\n";

fn through_caller(byte: &str, expected: &str) -> String {
    format!(
        "let mut out = [0u8; 2];\n        encode_inner(&[{byte}], &mut out, HEX_CHARS_LOWER);\n        assert_eq!(&out, b\"{expected}\");"
    )
}

#[test]
fn a_test_that_reaches_the_owner_through_a_caller_does_not_hide_a_direct_pin() -> Result<(), String>
{
    // Real run: both tests fail. The direct pin alone is the evidence; the
    // test through `encode_inner` is not read.
    let old = source(
        &[TABLES, BYTE2HEX, CALLER],
        "",
        &[LOWER_PIN, &through_caller("0x6b", "6b")],
    );
    assert_eq!(class_of(&old, &[TABLE_EDIT], None)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_unread_indirect_test_keeps_agreeing_direct_tests_from_a_verdict() -> Result<(), String> {
    // The direct test agrees on both versions. The test through the caller
    // is not read, so nothing says every related assertion holds: in the
    // first real run it fails, in the second it passes.
    let agreeing = "assert_eq!(byte2hex(0x63, HEX_CHARS_LOWER), (b'6', b'3'));";
    for (byte, expected) in [("0x6b", "6b"), ("0x63", "63")] {
        let old = source(
            &[TABLES, BYTE2HEX, CALLER],
            "",
            &[agreeing, &through_caller(byte, expected)],
        );
        let class = class_of(&old, &[TABLE_EDIT], None)?;
        assert!(!is_credited(&class), "{byte}: {class:?}");
    }
    Ok(())
}

const WIDEN: &str = "pub fn widen(byte: u32) -> u32 {\n    let low = byte * 9;\n\n    low\n}\n";

const WIDEN_EDIT: (&str, &str) = ("byte * 9", "byte * 8");

const WIDEN_PIN: &str = "assert_eq!(widen(2), 18);";

/// A named shape: its items, the exact pin and the edit.
type Shape<'a> = (&'a str, &'a [&'a str], &'a str, (&'a str, &'a str));

/// #18859: the pin that reads `exposed` when it runs is not read when it
/// cannot run. Real `cargo test`, per shape: the running pin passes on the
/// base and fails on the edit; every other placement passes on both.
#[test]
fn a_pin_that_never_runs_is_not_a_discriminator_in_any_shape() -> Result<(), String> {
    let pair_items = [PAIR, SPLIT];
    let table_items = [TABLES, BYTE2HEX];
    let widen_items = [WIDEN];
    let shapes: [Shape<'_>; 3] = [
        ("struct field", &pair_items, PAIR_PIN, SPLIT_EDIT),
        ("table parameter", &table_items, LOWER_PIN, TABLE_EDIT),
        ("whole binding", &widen_items, WIDEN_PIN, WIDEN_EDIT),
    ];
    for (shape, items, pin, edit) in shapes {
        let running = class_of(&source(items, "", &[pin]), &[edit], None)?;
        assert_eq!(running, ExposureClass::Exposed, "{shape}: a running pin");

        let attributed = |attribute: &str, body: &str| {
            source(items, "", &[body]).replace(
                "#[test]\n    fn case_0",
                &format!("#[test]\n    {attribute}\n    fn case_0"),
            )
        };
        let placements: [(&str, String); 6] = [
            (
                "an uncalled closure",
                source(items, "", &[&format!("let _check = || {pin}")]),
            ),
            (
                "a literal-false block",
                source(items, "", &[&format!("if false {{ {pin} }}")]),
            ),
            (
                "after a return",
                source(items, "", &[&format!("return;\n        {pin}")]),
            ),
            (
                "a should_panic test",
                attributed(
                    "#[should_panic]",
                    &format!("{pin}\n        panic!(\"done\");"),
                ),
            ),
            ("an ignored test", attributed("#[ignore]", pin)),
            (
                "a statement compiled out",
                source(items, "", &[&format!("#[cfg(any())]\n        {pin}")]),
            ),
        ];
        for (placement, old) in placements {
            let class = class_of(&old, &[edit], None)?;
            assert_ne!(class, ExposureClass::Exposed, "{shape}: {placement}");
        }
    }
    Ok(())
}
