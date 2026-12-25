//! #20727: `idx * 64` and `idx / 64` agree at zero. When the owner reads
//! `idx` from its receiver's state, ripr cannot see whether the test's state
//! gives zero, so an exact pin on the result is not credited.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// One owner on `Bits`, its changed tail, and whether an exact pin keeps the
/// `exposed` reading.
struct Row {
    name: &'static str,
    parameters: &'static str,
    before_tail: &'static str,
    old: &'static str,
    new: &'static str,
    arguments: &'static str,
    expected: &'static str,
    exposed: bool,
}

const FIND: &str =
    "        let (idx, block) = self.blocks.iter().enumerate().find(|&(_, b)| *b != 0)?;\n";

/// `Bits { blocks: vec![8, 0] }`: the first set block is at index 0.
const ROWS: [Row; 7] = [
    Row {
        name: "product",
        parameters: "",
        before_tail: FIND,
        old: "Some(idx * 64 + *block as usize)",
        new: "Some(idx / 64 + *block as usize)",
        arguments: "",
        expected: "Some(8)",
        exposed: false,
    },
    Row {
        name: "difference",
        parameters: "",
        before_tail: FIND,
        old: "Some(*block as usize - idx)",
        new: "Some(*block as usize + idx)",
        arguments: "",
        expected: "Some(8)",
        exposed: false,
    },
    Row {
        name: "shift",
        parameters: "",
        before_tail: FIND,
        old: "Some((*block as usize) << idx)",
        new: "Some((*block as usize) >> idx)",
        arguments: "",
        expected: "Some(8)",
        exposed: false,
    },
    // `+` for `*` differs at zero: 64 against 0.
    Row {
        name: "sum_for_product",
        parameters: "",
        before_tail: FIND,
        old: "Some(idx * 64 + *block as usize)",
        new: "Some(idx + 64 + *block as usize)",
        arguments: "",
        expected: "Some(8)",
        exposed: true,
    },
    // `idx` is 0, so the product subtracted or added is 0.
    Row {
        name: "zero_product",
        parameters: "",
        before_tail: FIND,
        old: "Some(*block as usize - idx * 64)",
        new: "Some(*block as usize + idx * 64)",
        arguments: "",
        expected: "Some(8)",
        exposed: false,
    },
    // The operand that decides is the literal 1.
    Row {
        name: "literal_operand",
        parameters: "",
        before_tail: FIND,
        old: "Some(*block as usize + idx - 1)",
        new: "Some(*block as usize + idx + 1)",
        arguments: "",
        expected: "Some(7)",
        exposed: true,
    },
    // The test spells the operand.
    Row {
        name: "parameter_operand",
        parameters: ", at: usize",
        before_tail: "",
        old: "at * 64",
        new: "at / 64",
        arguments: "2",
        expected: "128",
        exposed: true,
    },
];

#[test]
fn a_state_local_that_may_be_zero_hides_the_operator() -> Result<(), String> {
    for row in &ROWS {
        let class = return_value_class(row)?;
        assert_eq!(class == "exposed", row.exposed, "{}: {class}", row.name);
    }
    Ok(())
}

/// A method of `St { idx, low }`, its changed tail, the test, and whether the
/// test's own values show that the changed operand is not zero.
struct StateRow {
    name: &'static str,
    binding: &'static str,
    old: &'static str,
    new: &'static str,
    test: &'static str,
    exposed: bool,
}

const fn state(
    name: &'static str,
    binding: &'static str,
    (old, new): (&'static str, &'static str),
    test: &'static str,
    exposed: bool,
) -> StateRow {
    StateRow {
        name,
        binding,
        old,
        new,
        test,
        exposed,
    }
}

const IDX: &str = "let idx = self.idx;";
const PRODUCT: (&str, &str) = ("idx * 64", "idx / 64");
const QUOTIENT: (&str, &str) = ("idx / 64", "idx * 64");

/// Every row was run with `cargo test` on both versions: the `true` rows fail
/// on the old one, the `false` rows pass on both or are not read.
const STATE_ROWS: [StateRow; 16] = [
    state(
        "pinned_product",
        IDX,
        QUOTIENT,
        "let s = St::new(3, 1);\n        assert_eq!(s.f(), 192);",
        true,
    ),
    state(
        "pinned_zero_product",
        IDX,
        QUOTIENT,
        "let s = St::new(0, 1);\n        assert_eq!(s.f(), 0);",
        false,
    ),
    // The pin on 192 decides, beside one that cannot.
    state(
        "two_pins",
        IDX,
        QUOTIENT,
        "assert_eq!(St::new(0, 1).f(), 0);\n        assert_eq!(St::new(3, 1).f(), 192);",
        true,
    ),
    state(
        "literal_receiver_small_quotient",
        IDX,
        PRODUCT,
        "let s = St { idx: 3, low: 1 };\n        assert_eq!(s.f(), 0);",
        true,
    ),
    state(
        "literal_receiver_at_zero",
        IDX,
        PRODUCT,
        "let s = St { idx: 0, low: 1 };\n        assert_eq!(s.f(), 0);",
        false,
    ),
    state(
        "built_receiver_small_quotient",
        IDX,
        PRODUCT,
        "let s = St::new(3, 1);\n        assert_eq!(s.f(), 0);",
        false,
    ),
    state(
        "sum_from_a_hundred",
        IDX,
        ("100 - idx", "100 + idx"),
        "assert_eq!(St::new(5, 1).f(), 105);",
        true,
    ),
    state(
        "sum_of_zero",
        IDX,
        ("100 - idx", "100 + idx"),
        "assert_eq!(St::new(0, 1).f(), 100);",
        false,
    ),
    state(
        "shifted_one",
        IDX,
        ("1 >> idx", "1 << idx"),
        "assert_eq!(St::new(3, 1).f(), 8);",
        true,
    ),
    state(
        "shifted_by_zero",
        IDX,
        ("1 >> idx", "1 << idx"),
        "assert_eq!(St::new(0, 1).f(), 1);",
        false,
    ),
    state(
        "destructured",
        "let St { idx, low } = self;",
        ("idx - low", "idx + low"),
        "let s = St { idx: 5, low: 1 };\n        assert_eq!(s.f(), 6);",
        true,
    ),
    state(
        "destructured_zero",
        "let St { idx, low } = self;",
        ("idx - low", "idx + low"),
        "let s = St { idx: 5, low: 0 };\n        assert_eq!(s.f(), 5);",
        false,
    ),
    state(
        "sum_of_fields",
        "let n = self.idx + self.low;",
        ("n / 2", "n * 2"),
        "assert_eq!(St::new(3, 1).f(), 8);",
        true,
    ),
    state(
        "never_zero",
        "let idx = self.idx.max(1);",
        QUOTIENT,
        "assert_eq!(St::new(0, 1).f(), 64);",
        true,
    ),
    // `3 / 64` is 0, so both versions return 100.
    state(
        "quotient_operand_is_zero",
        IDX,
        ("100 - idx / 64", "100 + idx / 64"),
        "let s = St { idx: 3, low: 1 };\n        assert_eq!(s.f(), 100);",
        false,
    ),
    // The early exit returns the pinned value on both versions.
    state(
        "early_exit",
        "let idx = self.idx;\n        if idx == 0 {\n            return 7;\n        }",
        QUOTIENT,
        "assert_eq!(St::new(0, 1).f(), 7);",
        false,
    ),
];

#[test]
fn a_test_that_shows_the_local_is_not_zero_keeps_its_credit() -> Result<(), String> {
    for row in &STATE_ROWS {
        let source = format!(
            "pub struct St {{
    pub idx: u32,
    pub low: u32,
}}
impl St {{
    pub fn new(idx: u32, low: u32) -> Self {{
        St {{ idx, low }}
    }}
    pub fn f(&self) -> u32 {{
        {}
        {}
    }}
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn f() {{
        {}
    }}
}}
",
            row.binding, row.new, row.test
        );
        let class = class_of("state", row.name, &source, row.old, row.new)?;
        assert_eq!(class == "exposed", row.exposed, "{}: {class}", row.name);
    }
    Ok(())
}

fn return_value_class(row: &Row) -> Result<String, String> {
    let returns = if row.before_tail.is_empty() {
        "usize"
    } else {
        "Option<usize>"
    };
    let source = format!(
        "pub struct Bits {{
    blocks: Vec<u64>,
}}
impl Bits {{
    pub fn new(blocks: Vec<u64>) -> Self {{
        Bits {{ blocks }}
    }}
    pub fn first(&self{}) -> {returns} {{
{}        {}
    }}
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn first() {{
        let bits = Bits::new(vec![8, 0]);
        assert_eq!(bits.first({}), {});
    }}
}}
",
        row.parameters, row.before_tail, row.new, row.arguments, row.expected
    );
    class_of("bits", row.name, &source, row.old, row.new)
}

/// The class of the `return_value` finding on the changed tail of `source`.
fn class_of(table: &str, name: &str, source: &str, old: &str, new: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("neutral_state_operand")
        .join(table)
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"neutral_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let tail = format!("        {new}");
    let line = source
        .lines()
        .position(|text| text == tail)
        .ok_or_else(|| format!("{}: the changed line is missing", name))?
        + 1;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        {}\n+{tail}\n",
        old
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
        _ => Err(format!("{}: expected one return_value finding", name)),
    }
}
