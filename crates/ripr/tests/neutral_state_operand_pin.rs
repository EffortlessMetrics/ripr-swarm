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

fn return_value_class(row: &Row) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("neutral_state_operand")
        .join(row.name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"neutral_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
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
    let tail = format!("        {}", row.new);
    let line = source
        .lines()
        .position(|text| text == tail)
        .ok_or_else(|| format!("{}: the changed line is missing", row.name))?
        + 1;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        {}\n+{tail}\n",
        row.old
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
        _ => Err(format!("{}: expected one return_value finding", row.name)),
    }
}
