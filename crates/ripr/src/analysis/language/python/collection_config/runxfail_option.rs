//! Whether a `conftest.py` may turn on pytest's `--runxfail` (#19032).
//!
//! Setting it (`config.option.runxfail = True`, `args.append("--runxfail")`)
//! makes pytest run expected failures as ordinary cases. A comment, a
//! docstring or a read (`config.getoption("runxfail")`) changes nothing
//! (#21977).

use super::super::module_constants::visit_exprs_in_statements;
use super::super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod};
use std::path::Path;

const OPTION: &str = "runxfail";

/// Calls that only look an option up.
const LOOKUPS: [&str; 5] = ["getoption", "getvalue", "getini", "getattr", "hasattr"];

pub(super) fn may_be_set(source: &str) -> bool {
    if !source.contains(OPTION) {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("conftest.py"), source) else {
        return true;
    };
    let mut set = false;
    let (mut spelled, mut looked_up) = (0usize, 0usize);
    visit_exprs_in_statements(&module.body, &mut |expr| match expr {
        Expr::Attribute(attribute) => {
            set |= attribute.attr.as_str() == OPTION && attribute.ctx != ExprContext::Load;
        }
        Expr::Constant(_) => spelled += usize::from(spells_option(expr)),
        Expr::Call(call) => {
            set |= call
                .keywords
                .iter()
                .any(|keyword| keyword.arg.as_deref() == Some(OPTION));
            if is_lookup(call) {
                looked_up += call.args.iter().filter(|arg| spells_option(arg)).count();
            }
        }
        _ => {}
    });
    set || spelled > looked_up
}

/// Whether the string is the option's name or a command line that holds it. A
/// sentence that mentions it is neither.
fn spells_option(expr: &Expr) -> bool {
    let Expr::Constant(ast::ExprConstant {
        value: Constant::Str(text),
        ..
    }) = expr
    else {
        return false;
    };
    let text = text.trim();
    text == OPTION || text.starts_with('-') && text.contains(OPTION)
}

fn is_lookup(call: &ast::ExprCall) -> bool {
    let name = match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => return false,
    };
    LOOKUPS.contains(&name)
}
