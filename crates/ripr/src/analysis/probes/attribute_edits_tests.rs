use super::*;
use std::cell::Cell;

thread_local! {
    /// Nodes this thread has read the attributes of to find test code.
    pub(super) static GATE_CHECKS: Cell<usize> = const { Cell::new(0) };
}

/// The test-code walk is the part that grew with the square of the file:
/// it does not run when the diff touches no attribute, and otherwise reads
/// each node once.
#[test]
fn the_test_code_walk_reads_each_node_at_most_once() {
    let functions = (0..500)
        .map(|at| format!("pub fn f{at}() -> u32 {{ {at} }}\n"))
        .collect::<String>();
    let old = format!("#[repr(C)]\npub struct S;\n{functions}");
    let run = |new: &str, line: usize| {
        GATE_CHECKS.with(|checks| checks.set(0));
        let lines = BTreeSet::from([line]);
        let found = unjudged_attribute_edits(new, &old, &lines, &lines);
        (found.len(), GATE_CHECKS.with(Cell::get))
    };
    let body = old.replace("{ 7 }", "{ 8 }");
    assert_eq!(run(&body, 10), (0, 0));
    let (found, checks) = run(&old.replace("repr(C)", "repr(u8)"), 1);
    assert_eq!(found, 1);
    // On each side the walk reads the file and its 501 items, once each.
    // Without the memo every item walks up to the file again.
    assert_eq!(checks, 2 * 502);
}
