#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::{FileExits, StdProcessNames, panic_guard};
use ra_ap_syntax::ast::{self, AstNode, HasName};
use ra_ap_syntax::{Edition, SourceFile};

fn guarded_call(statement: &str) -> Option<String> {
    let source = format!("fn t() {{ {statement} }}");
    let parse = SourceFile::parse(&source, Edition::Edition2024);
    parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::IfExpr::cast)
        .and_then(|guard| panic_guard(&guard, 1))
        .map(|guard| guard.call)
}

#[test]
fn a_whole_call_condition_with_a_lone_panic_is_a_guard() {
    for (statement, call) in [
        ("if !gate(10) { panic!(\"old\"); }", "gate(10)"),
        ("if (gate(10)) == false { panic!() }", "gate(10)"),
        (
            "if !m::gate(10) { panic!(\"{}\", m::gate(10)); }",
            "m::gate(10)",
        ),
        ("if gate(9) { todo!() }", "gate(9)"),
    ] {
        assert_eq!(
            guarded_call(statement).as_deref(),
            Some(call),
            "{statement}"
        );
    }
}

#[test]
fn any_other_condition_body_or_panic_argument_is_no_guard() {
    for statement in [
        "if !gate(10) { panic!(\"old\"); } else { }",
        "if !gate(10) { log(); panic!(\"old\"); }",
        "if !gate(10) { println!(\"old\"); }",
        "if !gate(10) { my::panic!(\"old\"); }",
        "if !gate(10) && on { panic!(\"old\"); }",
        "if !got { panic!(\"old\"); }",
        "if gate(10) != gate(9) { panic!(\"old\"); }",
        "if !gate(10) { panic!(\"{:?}\", quit(0)); }",
        "if !gate(10) { panic!(\"{:?}\", other::gate(10)); }",
        "if !gate(10) { panic!(\"{:?}\", { quit() }); }",
        "if !gate(10) { panic!(\"{:?}\", gate(11)); }",
    ] {
        assert_eq!(guarded_call(statement), None, "{statement}");
    }
}

#[test]
fn an_exit_is_reached_through_the_files_own_functions_and_macros() {
    let source = "fn quit(n: i32) { if n > 0 { std::process::exit(0) } }
fn leave() { quit(1) }
macro_rules! stop { () => { return } }
fn direct() { if on() { std::process::exit(1) } }
fn helper() { leave() }
fn method() { it.leave() }
fn expands() { stop!() }
fn clean() { on(); assert!(true); }
";
    let parse = SourceFile::parse(source, Edition::Edition2024);
    let tree = parse.tree();
    let process = StdProcessNames::of_file(tree.syntax());
    let exits = FileExits::of_file(tree.syntax(), &process);
    let reached = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| exits.reached_from(function, &process))
        .filter_map(|function| Some(function.name()?.text().to_string()))
        .collect::<Vec<_>>();
    assert_eq!(
        reached,
        ["quit", "leave", "direct", "helper", "method", "expands"]
    );
}
