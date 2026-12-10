//! A field printed by its type's `Display` impl (#18826).
//!
//! `assert_eq!(Version::new(1, 2, 3).to_string(), "1.2.3")` observes the
//! `minor` the constructor stores when `Display::fmt` writes `self.minor`
//! through a `{}` placeholder, unconditionally. This module reads only the
//! formatter side: whether the one `Display` impl of `type_name` is
//! `fn fmt(&self, f) { write!(f, "<template>", .., self.field, ..) }` with
//! plain `{}` placeholders and no other statement, for a field whose integer
//! rendering names its value. Whether a test calls the constructor, and
//! whether the two versions of the constructor give the field different
//! values, are the pin's other gates.
//!
//! Anything else fails closed: a second `fmt`, a conditional or delegated
//! body, a field read through an expression or a method, a width, precision,
//! name or position in the template, a `Display` that is not the standard
//! library's, a rebound `write!`, a cfg-gated impl or a derived or
//! hand-written `Debug` (a `{:?}` rendering is not read here).

use super::{
    FunctionContainer, FunctionSummary, INTEGER_TYPES, RustIndex, declaring_file_rebinds,
    indexed_item_nesting, parse_clean_source_file, workspace_declares_trait,
};
use crate::analysis::classify::related_tests::{
    display_dispatch_is_unambiguous, impl_self_type_name, impl_trait_name,
};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

/// Whether `type_name`'s one `Display` impl prints `field`, an integer of
/// declared type `field_ty`, unconditionally and by value.
pub(super) fn display_prints_field(
    type_name: &str,
    field: &str,
    field_ty: &str,
    index: &RustIndex,
) -> bool {
    if !INTEGER_TYPES.contains(&field_ty) || field.starts_with("r#") {
        return false;
    }
    let mut formatters = index.functions().iter().filter(|function| {
        function.name == "fmt"
            && impl_trait_name(&function.id.0).as_deref() == Some("Display")
            && impl_self_type_name(&function.id.0).as_deref() == Some(type_name)
    });
    let (Some(fmt), None) = (formatters.next(), formatters.next()) else {
        return false;
    };
    fmt_is_standard_display(fmt, type_name, index)
        && display_dispatch_is_unambiguous(index, fmt)
        && !workspace_declares_trait(index, "Display")
        && body_prints_field(&fmt.body, field)
}

/// The impl is `impl Display for T` or `impl fmt::Display for T` of the
/// standard library, in a parser-backed file, and is not cfg-gated.
fn fmt_is_standard_display(fmt: &FunctionSummary, type_name: &str, index: &RustIndex) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
    } = &fmt.item.container
    else {
        return false;
    };
    let Some(facts) = index
        .files()
        .get(&fmt.file)
        .filter(|facts| !facts.used_lexical_fallback)
    else {
        return false;
    };
    let path_ok = match trait_path.trim() {
        "std::fmt::Display" | "core::fmt::Display" => true,
        "fmt::Display" => !declaring_file_rebinds(&facts.source, "fmt", false, index),
        "Display" => !declaring_file_rebinds(&facts.source, "Display", false, index),
        _ => false,
    };
    path_ok
        && self_ty.trim() == type_name
        && fmt.item.has_body
        && fmt.item.has_self_param
        && indexed_item_nesting(index, &fmt.file, &fmt.name, fmt.start_line, true)
            .is_some_and(|nesting| !nesting.cfg_gated)
}

/// `fn fmt(&self, f: ..) -> .. { write!(f, "<template>", ..) }` whose one
/// `{}` placeholder at the position of an argument spelled `self.<field>`
/// (or `&self.<field>`) renders the field.
fn body_prints_field(body: &str, field: &str) -> bool {
    let Some(parse) = parse_clean_source_file(body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(block) = function.body() else {
        return false;
    };
    let Some(list) = block.stmt_list() else {
        return false;
    };
    if list.statements().next().is_some() {
        return false;
    }
    let Some(ast::Expr::MacroExpr(tail)) = list.tail_expr() else {
        return false;
    };
    let Some(call) = tail.macro_call() else {
        return false;
    };
    if call
        .path()
        .is_none_or(|path| path.syntax().text() != "write")
    {
        return false;
    }
    let Some(tokens) = call.token_tree() else {
        return false;
    };
    let text = tokens.syntax().text().to_string();
    let Some(inner) = text
        .trim()
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let Some(formatter) = function
        .param_list()
        .and_then(|params| params.params().next())
        .and_then(|param| param.pat())
        .map(|pat| pat.syntax().text().to_string())
    else {
        return false;
    };
    let Some(arguments) = macro_arguments(inner) else {
        return false;
    };
    let [first, template, values @ ..] = arguments.as_slice() else {
        return false;
    };
    let Some(placeholders) = plain_placeholders(template) else {
        return false;
    };
    if first.trim() != formatter || placeholders != values.len() {
        return false;
    }
    let read = format!("self.{field}");
    let mut named = values.iter().filter(|value| {
        let value = value.trim();
        value.strip_prefix('&').map_or(value, str::trim_start) == read
    });
    named.next().is_some()
}

/// The comma-separated arguments of a macro call, each as source text. A
/// named argument (`name = value`) refuses.
fn macro_arguments(inner: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(&format!("fn ripr_args() {{ ripr({inner}); }}"))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let mut statements = function.body()?.stmt_list()?.statements();
    let (Some(ast::Stmt::ExprStmt(statement)), None) = (statements.next(), statements.next())
    else {
        return None;
    };
    let ast::Expr::CallExpr(call) = statement.expr()? else {
        return None;
    };
    call.arg_list()?
        .args()
        .map(|argument| {
            let named = matches!(
                &argument,
                ast::Expr::BinExpr(binary)
                    if matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
            );
            (!named).then(|| argument.syntax().text().to_string())
        })
        .collect()
}

/// The number of `{}` placeholders of a plain string-literal template whose
/// only braces are `{}` and the escapes `{{` and `}}`; anything else (a
/// flag, name, position or inline capture) is `None`.
fn plain_placeholders(template: &str) -> Option<usize> {
    let literal = template.trim();
    if !literal.starts_with('"') || !literal.ends_with('"') || literal.len() < 2 {
        return None;
    }
    let inner = &literal[1..literal.len() - 1];
    if inner.contains(['"', '\\']) {
        return None;
    }
    let mut count = 0;
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek().copied()) {
            ('{', Some('{')) | ('}', Some('}')) => {
                chars.next();
            }
            ('{', Some('}')) => {
                chars.next();
                count += 1;
            }
            ('{' | '}', _) => return None,
            _ => {}
        }
    }
    Some(count)
}
