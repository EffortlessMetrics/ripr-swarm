use super::super::{InvisibilityReason, change_is_invisible_to_every_assertion};
use super::ChangedOperand;
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

const LEVEL: &str =
    "pub fn level(n: usize) -> Option<usize> {\n    if n <= 5 { Some(n) } else { None }\n}";

fn reason(
    owner: &str,
    before: &str,
    after: &str,
    test: &str,
) -> Result<Option<InvisibilityReason>, String> {
    let source = format!("{LEVEL}\n\n{owner}\n\n{test}\n");
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "to_level")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    Ok(change_is_invisible_to_every_assertion(
        owner, before, after, &tests,
    ))
}

fn test_calling(inputs: &[(&str, &str)]) -> String {
    let asserts: String = inputs
        .iter()
        .map(|(input, expected)| format!("    assert_eq!({expected}, to_level({input}));\n"))
        .collect();
    format!("#[test]\nfn pins() {{\n{asserts}}}")
}

const MIN: &str = "pub fn to_level(n: usize) -> Option<usize> {\n    level(n.min(4))\n}";

#[test]
fn a_clamped_argument_equal_at_every_asserted_input_is_invisible() -> Result<(), String> {
    let test = test_calling(&[("1", "Some(1)"), ("3", "Some(3)")]);
    assert_eq!(
        reason(MIN, "level(n)", "level(n.min(4))", &test)?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn an_asserted_input_where_the_argument_differs_keeps_the_credit() -> Result<(), String> {
    // `5.min(4)` is `4`, so `to_level(5)` separates the versions.
    let test = test_calling(&[("1", "Some(1)"), ("5", "Some(4)")]);
    assert_eq!(reason(MIN, "level(n)", "level(n.min(4))", &test)?, None);
    Ok(())
}

#[test]
fn max_and_clamp_are_read_like_min() -> Result<(), String> {
    let max = "pub fn to_level(n: usize) -> Option<usize> {\n    level(n.max(2))\n}";
    let clamp = "pub fn to_level(n: usize) -> Option<usize> {\n    level(n.clamp(1, 4))\n}";
    let inside = test_calling(&[("2", "Some(2)"), ("4", "Some(4)")]);
    assert!(reason(max, "level(n)", "level(n.max(2))", &inside)?.is_some());
    assert!(reason(clamp, "level(n)", "level(n.clamp(1, 4))", &inside)?.is_some());
    let below = test_calling(&[("0", "Some(1)")]);
    assert_eq!(reason(max, "level(n)", "level(n.max(2))", &below)?, None);
    assert_eq!(
        reason(clamp, "level(n)", "level(n.clamp(1, 4))", &below)?,
        None
    );
    Ok(())
}

#[test]
fn a_rebound_or_mutable_parameter_is_not_read() -> Result<(), String> {
    // The operand reads the rebound `n`, not the argument: `to_level(3)`
    // passes `6` to `level` on the base and `4` on the change.
    let rebound =
        "pub fn to_level(n: usize) -> Option<usize> {\n    let n = n * 2;\n    level(n.min(4))\n}";
    let test = test_calling(&[("3", "Some(4)")]);
    assert_eq!(reason(rebound, "level(n)", "level(n.min(4))", &test)?, None);
    let mutable =
        "pub fn to_level(mut n: usize) -> Option<usize> {\n    n += 3;\n    level(n.min(4))\n}";
    assert_eq!(reason(mutable, "level(n)", "level(n.min(4))", &test)?, None);
    let closure = "pub fn to_level(n: usize) -> Option<usize> {\n    [7].iter().map(|n| level(n.min(4))).next().flatten()\n}";
    assert_eq!(reason(closure, "level(n)", "level(n.min(4))", &test)?, None);
    Ok(())
}

#[test]
fn the_operand_reader_admits_one_parameter_operand_only() {
    let read = |current: &str, baseline: &str| ChangedOperand::read(current, baseline).is_some();
    let base = "fn to_level(n: usize) -> Option<usize> { level(n) }";
    assert!(read(
        "fn to_level(n: usize) -> Option<usize> { level(n.min(4)) }",
        base
    ));
    // Two changed sites widen the operand to the whole call, which calls.
    let pair = ChangedOperand::read(
        "fn to_level(n: usize) -> usize { pick(n.min(4), n.max(1)) }",
        "fn to_level(n: usize) -> usize { pick(n, n) }",
    );
    assert!(pair.is_some_and(|operand| !operand.agrees_at(&["3".to_string()])));
    // An unrecognized width (`T`) and a cast are not read.
    assert!(!read(
        "fn to_level<T>(n: T) -> Option<T> { level(n.min(4)) }",
        "fn to_level<T>(n: T) -> Option<T> { level(n) }",
    ));
    let cast = ChangedOperand::read(
        "fn to_level(n: u8) -> Option<usize> { level((n as usize).min(4)) }",
        "fn to_level(n: u8) -> Option<usize> { level(n as usize) }",
    );
    assert!(cast.is_none_or(|operand| !operand.agrees_at(&["1".to_string()])));
    // A cast outside the changed operand is the same on both versions.
    let outer = ChangedOperand::read(
        "fn to_level(n: u8) -> Option<usize> { level(n.min(4) as usize) }",
        "fn to_level(n: u8) -> Option<usize> { level(n as usize) }",
    );
    assert!(outer.is_some_and(|operand| operand.agrees_at(&["1".to_string()])));
    // Identical versions have no changed operand.
    assert!(!read(base, base));
}

#[test]
fn an_argument_outside_the_parameter_width_is_not_an_agreement() -> Result<(), String> {
    let operand = ChangedOperand::read(
        "fn to_level(n: u8) -> Option<u8> { level(n.min(4)) }",
        "fn to_level(n: u8) -> Option<u8> { level(n) }",
    )
    .ok_or("operand reads")?;
    assert!(operand.agrees_at(&["3".to_string()]));
    assert!(!operand.agrees_at(&["5".to_string()]));
    assert!(!operand.agrees_at(&["300".to_string()]));
    assert!(!operand.agrees_at(&["-1".to_string()]));
    assert!(!operand.agrees_at(&["x".to_string()]));
    assert!(!operand.agrees_at(&[]));
    assert!(operand.differs_on_small_inputs());
    Ok(())
}

#[test]
fn an_equivalent_operand_rewrite_does_not_differ() -> Result<(), String> {
    let operand = ChangedOperand::read(
        "fn to_level(n: u32) -> Option<u32> { level(n + 0) }",
        "fn to_level(n: u32) -> Option<u32> { level(n) }",
    )
    .ok_or("operand reads")?;
    assert!(!operand.differs_on_small_inputs());
    Ok(())
}
