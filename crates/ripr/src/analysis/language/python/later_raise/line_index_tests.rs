#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Line-index semantics and scaling for [`super::no_raise_can_follow`] (#20758).

use super::super::source_utils::SourceText;
use super::no_raise_can_follow;
use rustpython_parser::ast::{Mod, Ranged, Stmt};
use rustpython_parser::{Mode, parse};

/// The pre-index newline scan that `scan_span` used before #20758.
fn reference_line_of(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |head| head.matches('\n').count())
        + 1
}

fn reference_stmt_end_line(source: &str, stmt: &Stmt) -> usize {
    let offset = stmt.end().to_usize().saturating_sub(1);
    if offset < source.len() && !source.is_char_boundary(offset) {
        return 1;
    }
    reference_line_of(source, offset)
}

#[test]
fn indexed_line_lookup_matches_the_prior_newline_scan() {
    let sources = [
        "def f(a):\n    return a\n",
        "crlf\r\nbody\r\n",
        "def f(a):\n    return (\n        a + 1\n    )\n",
        "def f(a):\n    return g(\n        a + 1,\n    )\n",
        "class Cls:\n    def m(self):\n        x = 1\n        return x\n",
    ];
    for source in sources {
        let Ok(Mod::Module(module)) = parse(source, Mode::Module, "<probe>") else {
            continue;
        };
        let indexed = SourceText::new(source);
        for stmt in walk_stmts(&module.body) {
            let start = usize::from(stmt.start());
            let end = usize::from(stmt.end()).saturating_sub(1);
            assert_eq!(
                indexed.line_for_offset(start),
                reference_line_of(source, start),
                "start in {source:?}"
            );
            assert_eq!(
                indexed.line_for_offset(end),
                reference_line_of(source, end),
                "end in {source:?}"
            );
            assert_eq!(
                indexed.line_for_offset(end),
                reference_stmt_end_line(source, stmt),
                "stmt end in {source:?}"
            );
        }
    }
}

#[test]
fn a_multibyte_statement_tail_keeps_the_conservative_no_opinion_scan() {
    let source = "def mask(n):\n    café = n - 1\n    return 1 << café\n";
    assert!(!no_raise_can_follow(source, 2));
}

#[test]
fn crlf_and_multiline_statements_keep_later_raise_semantics() {
    let crlf = "def f(a):\r\n    if not isinstance(a, int):\r\n        raise TypeError(\"x\")\r\n    x = 1\r\n    return x\r\n";
    assert!(!no_raise_can_follow(crlf, 2));
    assert!(no_raise_can_follow(crlf, 4));
    let plain_multiline = "def f(a):\n    return (\n        a + 1\n    )\n";
    assert!(no_raise_can_follow(plain_multiline, 3));
    let call_multiline = "def f(a):\n    return g(\n        a + 1,\n    )\n";
    assert!(!no_raise_can_follow(call_multiline, 3));
    let eof_no_newline = "def f(a):\n    x = 1\n    return x";
    assert!(no_raise_can_follow(eof_no_newline, 2));
}

fn walk_stmts(body: &[Stmt]) -> Vec<&Stmt> {
    let mut out = Vec::new();
    for stmt in body {
        out.push(stmt);
        match stmt {
            Stmt::FunctionDef(def) => out.extend(walk_stmts(&def.body)),
            Stmt::AsyncFunctionDef(def) => out.extend(walk_stmts(&def.body)),
            Stmt::ClassDef(def) => out.extend(walk_stmts(&def.body)),
            Stmt::If(branch) => {
                out.extend(walk_stmts(&branch.body));
                out.extend(walk_stmts(&branch.orelse));
            }
            _ => {}
        }
    }
    out
}

fn issue_style_module(functions: usize) -> String {
    let mut text = String::new();
    for index in 0..functions {
        text.push_str(&format!(
            "def f{index}(x):\n    if x > {index}:\n        return x\n    return 0\n\n"
        ));
    }
    text
}

/// Many probes over a large module stayed quadratic when every statement lookup
/// rescanned from byte 0 (#20758).
#[test]
fn many_probes_stay_near_linear_on_a_large_module() {
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "later_raise probes",
        1_000,
        2_000,
        3,
        |functions| {
            let source = issue_style_module(functions);
            let step = functions / 100;
            for batch in 0..100 {
                let index = batch * step;
                let line = index * 5 + 3;
                assert!(
                    no_raise_can_follow(&source, line),
                    "f{index} tail line {line}"
                );
            }
        },
    );
}
