//! Unit tests for dropped `&&` / `||` operand detection (#16969, #20455).

use super::*;
use crate::analysis::language::typescript::probe_shape::typescript_if_condition;

#[test]
fn if_condition_reads_a_disjunct_guard_with_an_early_return() {
    let line = "\tif (!freezeShallow(obj) || !deep) return obj";
    assert_eq!(
        typescript_if_condition(line).as_deref(),
        Some("!freezeShallow(obj) || !deep")
    );
}

#[test]
fn dropped_disjunct_is_not_read_as_a_value_fallback() {
    let old = "\tif (!freezeShallow(obj) || !deep) return obj";
    let new = "\tif (!freezeShallow(obj)) return obj";
    let dropped = ts_dropped_boolean_operand(old, new);
    assert_eq!(
        dropped.as_ref().map(|d| (d.operator, d.operand.as_str())),
        Some(("||", "!deep"))
    );
    let limitation = dropped.map(|d| d.limitation("freeze"));
    assert_eq!(
        limitation.as_ref().map(|text| text.contains("`!deep`")),
        Some(true)
    );
    assert_eq!(
        limitation
            .as_ref()
            .map(|text| text.contains("missing or falsy")),
        Some(false)
    );
}
