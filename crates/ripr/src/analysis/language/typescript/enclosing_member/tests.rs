#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::function_names_at;

#[test]
fn the_changed_line_is_named_by_the_functions_that_hold_it() {
    let cases: [(&str, &[&str]); 16] = [
        (
            "const impl = (a) => (set, api) => {\n  api.persist = {\n    setOptions: (next) => {\n      if (\n        next.name",
            &["setOptions"],
        ),
        (
            "function outer() {\n  return {\n    async load<T>(id: T): Promise<void> {\n      go()",
            &["load", "outer"],
        ),
        ("const o = {\n  ready: () => done,", &["ready"]),
        ("const o = {\n  size: item => item.length,", &["size"]),
        ("const o = {\n  clear: () => { store.clear() },", &["clear"]),
        (
            "const o = {\n  run: async function () {\n    go()",
            &["run"],
        ),
        (
            "const o = {\n  first: () => {\n    go()\n  },\n  second: () => {\n    go()",
            &["second"],
        ),
        (
            "function useCount() {\n  const add = () => {\n    set((n) => {\n      return n",
            &["add", "useCount"],
        ),
        (
            "function f() {\n  if (a) {\n    for (const b of c) {\n      go()",
            &["f"],
        ),
        ("const o = {\n  get size() {\n    return 1", &[]),
        ("class A {\n  constructor(a) {\n    go()", &[]),
        ("const v = ready ? run : () => {\n  go()", &[]),
        ("const add: Adder = (a) => {\n  go()", &[]),
        (
            "const o = {\n  // fake: () => {\n  real: () => {\n    go('}')",
            &["real"],
        ),
        ("function f() {\n  done()\n}\n}\nnext", &[]),
        ("plain text", &[]),
    ];
    for (text, expected) in cases {
        assert_eq!(function_names_at(text), expected, "{text}");
    }
}
