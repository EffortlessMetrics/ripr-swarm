//! A top-level test statement that fails whatever the owner returns (#19186).
//!
//! A pin that sits beside such a statement cannot be the reason the test
//! fails or passes: the test fails on the old source and on the changed one,
//! so crediting the pin as a discriminator would read `exposed` for a test
//! that cannot notice a wrong value. The reading is purely lexical and
//! deliberately narrow. Only the test body's own top-level statements and
//! `let` initializers are read, never an `if`, a loop, a closure or a nested
//! block, and only these closed literal forms count:
//!
//! - a statement-position `panic!`, `todo!`, `unimplemented!` or
//!   `unreachable!` (a `let` initializer macro is the unfinished-stub shape);
//! - `assert_eq!(a, b)` over two unequal plain literals, `assert_ne!(a, b)`
//!   over two equal ones, and `assert!(false)` or `assert!(!true)`;
//! - `None.unwrap()` and `None.expect(..)`;
//! - indexing an empty `vec![]` or `[]` literal by an integer literal,
//!   directly or through an immutable top-level `let` of that literal that no
//!   later top-level `let` rebinds.
//!
//! The scan stops at the first top-level statement that can leave the test
//! early (`return`, `?`, `let ... else`, `break`/`continue`, a `return` or `?`
//! token inside a macro (the failing statement's own operands included), a
//! macro outside the standard non-exiting set, a call
//! named `exit` or `abort`, a call of a same-file `-> !` function): a later
//! statement may never run. A statement under `#[cfg]`/`#[cfg_attr]` is not
//! counted as failing. `None.unwrap()` is not read when the file declares or
//! imports its own `None`.
//!
//! The reading matches macro names as text, so nothing is read in a file that
//! could bind one of those names to something else: a file with any
//! `macro_rules!`/`macro` definition, a `macro_use` or `no_implicit_prelude`
//! token, or an import that binds one of the read macro names. A rebinding
//! from another file is refused earlier by the shared binding authority.
//!
//! #20115: `pretty_assertions::assert_eq!` and `assert_ne!` fail on the same
//! operands as the standard macros, so an unrenamed import of exactly
//! `pretty_assertions::assert_eq` or `pretty_assertions::assert_ne` is not a
//! rebinding for this reading, and the path-qualified spelling is read as the
//! standard macro is. Whether that crate is the registry package is the
//! binding authority's question, as for any other file's binding. A file
//! that declares a module or alias named `pretty_assertions` (`mod`, `use ..
//! as`, `extern crate .. as`) keeps the earlier refusal for both spellings.
//! Nothing is read either in a file that names `exit` or `abort` anywhere
//! outside a string or comment: an alias or a same-file helper could end the
//! test early with a passing status.
//!
//! `debug_assert*` is not read: whether it runs depends on the build profile.
use super::operand_tokens;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasArgList, HasName},
};
use std::collections::BTreeSet;

/// The text of the first top-level statement of `body` that always fails.
///
/// `also_non_exiting` names further macros the caller has already established
/// cannot leave the test (the nested comparison macros of #10389).
pub(super) fn always_failing_statement(
    body: &ast::BlockExpr,
    also_non_exiting: &[&str],
) -> Option<String> {
    scan_statements(body, also_non_exiting).filter(|_| !file_may_rebind_read_macro(body.syntax()))
}

/// The standard-macro name `call` spells: its bare path, or the leaf of a
/// `std::`/`core::` path whose root the file does not rebind. A glob import
/// cannot rebind the root: rustc calls such a path ambiguous (E0659).
fn standard_macro_name(call: &ast::MacroCall) -> Option<String> {
    let path = call.path()?.syntax().text().to_string();
    let path: String = path.split_whitespace().collect();
    if !path.contains("::") {
        return Some(path);
    }
    if let Some(name) = drop_in_macro_path(&path) {
        return (!file_declares_drop_in_name(call.syntax())).then(|| name.to_string());
    }
    if !super::std_macro_explicit_root_unrebound(&path, call.syntax()) {
        return None;
    }
    path.rsplit("::").next().map(str::to_string)
}

/// The crate whose `assert_eq!` and `assert_ne!` fail exactly when the
/// standard ones do (#20115).
const DROP_IN_CRATE: &str = "pretty_assertions";

/// The macro a whitespace-free path names when it is exactly
/// `pretty_assertions::assert_eq` or `pretty_assertions::assert_ne`, with or
/// without a leading `::`.
fn drop_in_macro_path(path: &str) -> Option<&str> {
    let name = path
        .strip_prefix("::")
        .unwrap_or(path)
        .strip_prefix(DROP_IN_CRATE)?
        .strip_prefix("::")?;
    matches!(name, "assert_eq" | "assert_ne").then_some(name)
}

/// The whole path a use tree names, read through every enclosing tree.
/// Comments and whitespace inside the path are not part of it.
fn whole_use_path(item: &ast::UseTree) -> String {
    let mut paths: Vec<String> = item
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path())
        .map(|path| {
            path.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().to_string())
                .collect()
        })
        .collect();
    paths.reverse();
    paths.join("::")
}

/// Whether `item` is a plain import that binds the drop-in crate's name to
/// something reached through a longer path (`use helpers::pretty_assertions;`,
/// `use helpers::pretty_assertions::{self}`): a module of that name declared
/// in another file then stands where the crate would.
fn imports_drop_in_name(item: &ast::UseTree) -> bool {
    if item.rename().is_some() || item.star_token().is_some() || item.use_tree_list().is_some() {
        return false;
    }
    let path = whole_use_path(item);
    let mut segments: Vec<&str> = path
        .trim_start_matches("::")
        .split("::")
        .map(|segment| segment.trim_start_matches("r#"))
        .collect();
    if segments.len() > 1 && segments.last() == Some(&"self") {
        segments.pop();
    }
    segments.len() > 1 && segments.last() == Some(&DROP_IN_CRATE)
}

/// Whether `item` imports one of the drop-in macros under its own name: the
/// whole path, read through every enclosing use tree, is exactly the drop-in
/// path and no `as` renames it.
fn imports_drop_in_macro(item: &ast::UseTree) -> bool {
    if item.star_token().is_some() || item.use_tree_list().is_some() {
        return false;
    }
    let path = whole_use_path(item);
    let Some(name) = drop_in_macro_path(&path).map(str::to_string) else {
        return false;
    };
    // `as assert_eq` on `assert_eq` binds the same name; any other alias is
    // left to the reading of bound names below.
    item.rename().is_none_or(|rename| {
        rename
            .name()
            .is_some_and(|alias| alias.text() == name.as_str())
    })
}

/// Whether the file holding `node` declares a module or alias named like the
/// drop-in crate: a `mod`, an `as` alias or an `extern crate` rename could
/// put another `assert_eq!` behind that path.
fn file_declares_drop_in_name(node: &ra_ap_syntax::SyntaxNode) -> bool {
    with_file_facts(node, |facts, root| {
        *facts
            .declares_drop_in_name
            .get_or_insert_with(|| declares_drop_in_name(root))
    })
}

fn declares_drop_in_name(root: &ra_ap_syntax::SyntaxNode) -> bool {
    // Only a module, an alias or an import of the name can stand at the root
    // of a path; a function or constant of that name lives in another
    // namespace.
    root.descendants()
        .filter_map(ast::UseTree::cast)
        .any(|item| imports_drop_in_name(&item))
        || root
            .descendants()
            .filter_map(ast::Name::cast)
            .filter(|name| {
                name.syntax().parent().is_some_and(|parent| {
                    ast::Module::can_cast(parent.kind()) || ast::Rename::can_cast(parent.kind())
                })
            })
            .any(|name| name.text().trim_start_matches("r#") == DROP_IN_CRATE)
}

/// The macro names this reading matches as text.
const READ_MACRO_NAMES: &[&str] = &[
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "assert",
    "assert_eq",
    "assert_ne",
    "vec",
];

/// Standard macros that never leave the enclosing function except by
/// panicking. Any other macro may expand to a `return`.
const NON_EXITING_MACROS: &[&str] = &[
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "vec",
    "format",
    "println",
    "eprintln",
    "print",
    "eprint",
    "dbg",
    "matches",
    "write",
    "writeln",
    // Literal expansions: none evaluates its operands as code.
    "cfg",
    "column",
    "concat",
    "env",
    "file",
    "include_bytes",
    "include_str",
    "line",
    "module_path",
    "option_env",
    "stringify",
];

/// Whether the file holding `node` could bind one of [`READ_MACRO_NAMES`] to
/// something other than the standard macro. Deliberately wide: any macro
/// definition, any `macro_use`/`no_implicit_prelude` token, an import binding
/// a read name, or a `use` without a tree. A binding that arrives from
/// another file is the shared binding authority's question at admission,
/// which runs before this reading.
fn file_may_rebind_read_macro(node: &ra_ap_syntax::SyntaxNode) -> bool {
    with_file_facts(node, |facts, root| {
        *facts
            .may_rebind_read_macro
            .get_or_insert_with(|| read_file_may_rebind_read_macro(root))
    })
}

fn read_file_may_rebind_read_macro(root: &ra_ap_syntax::SyntaxNode) -> bool {
    // Read here rather than through the file facts, which this read is
    // already filling.
    let declares_drop_in_name = declares_drop_in_name(root);
    root.descendants_with_tokens().any(|element| match element {
        ra_ap_syntax::NodeOrToken::Token(token) => {
            token.kind() == SyntaxKind::MACRO_KW
                || matches!(
                    token.text().trim_start_matches("r#"),
                    // `exit`/`abort` anywhere in the file: an alias
                    // (`use std::process::exit as quit;`) or a helper that
                    // ends the process can hide a passing early exit.
                    "macro_rules" | "macro_use" | "no_implicit_prelude" | "exit" | "abort"
                ) && !token.kind().is_trivia()
                    && !matches!(token.kind(), SyntaxKind::STRING | SyntaxKind::BYTE_STRING)
        }
        ra_ap_syntax::NodeOrToken::Node(node) => {
            if ast::MacroRules::can_cast(node.kind()) || ast::MacroDef::can_cast(node.kind()) {
                return true;
            }
            let Some(import) = ast::Use::cast(node) else {
                return false;
            };
            let Some(tree) = import.use_tree() else {
                return true;
            };
            tree.syntax()
                .descendants()
                .filter_map(ast::UseTree::cast)
                .filter(|item| declares_drop_in_name || !imports_drop_in_macro(item))
                .any(|item| {
                    let bound = match item.rename() {
                        Some(rename) => rename.name().map(|name| name.text().to_string()),
                        None if item.use_tree_list().is_none() => item
                            .path()
                            .and_then(|path| path.segment())
                            .and_then(|segment| segment.name_ref())
                            .map(|name| name.text().to_string()),
                        None => None,
                    };
                    bound.is_some_and(|name| {
                        READ_MACRO_NAMES.contains(&name.trim_start_matches("r#"))
                    })
                })
        }
    })
}

/// Facts read from a whole file, kept for the last file this thread read
/// (#19695). Every test body of a file asks the same questions of the same
/// root, so a module of 2,000 tests otherwise walked the file 2,000 times.
#[derive(Default)]
struct FileFacts {
    never_returning: Option<BTreeSet<String>>,
    shadows_none: Option<bool>,
    may_rebind_read_macro: Option<bool>,
    declares_drop_in_name: Option<bool>,
}

std::thread_local! {
    /// The root these facts were read from. Holding it keeps that one tree
    /// alive until the thread reads another file; two equal roots share a
    /// green node and so have the same text.
    static FILE_FACTS: std::cell::RefCell<Option<(ra_ap_syntax::SyntaxNode, FileFacts)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
std::thread_local! {
    static FILE_FACT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread started reading a new file's facts since the
/// last call.
#[cfg(test)]
fn take_file_fact_reads() -> usize {
    FILE_FACT_READS.with(|reads| reads.replace(0))
}

#[cfg(test)]
mod file_facts_tests;

#[cfg(test)]
mod drop_in_tests;

/// Answers `read` from the facts of `node`'s file, reading them once per
/// file.
fn with_file_facts<T>(
    node: &ra_ap_syntax::SyntaxNode,
    read: impl FnOnce(&mut FileFacts, &ra_ap_syntax::SyntaxNode) -> T,
) -> T {
    let root = node.ancestors().last().unwrap_or_else(|| node.clone());
    FILE_FACTS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_none_or(|(cached, _)| *cached != root) {
            #[cfg(test)]
            FILE_FACT_READS.with(|reads| reads.set(reads.get() + 1));
            *slot = Some((root.clone(), FileFacts::default()));
        }
        match slot.as_mut() {
            Some((_, facts)) => read(facts, &root),
            None => read(&mut FileFacts::default(), &root),
        }
    })
}

/// The same-file functions declared `-> !`.
fn never_returning_functions(node: &ra_ap_syntax::SyntaxNode) -> BTreeSet<String> {
    with_file_facts(node, |facts, root| {
        facts
            .never_returning
            .get_or_insert_with(|| read_never_returning_functions(root))
            .clone()
    })
}

fn read_never_returning_functions(root: &ra_ap_syntax::SyntaxNode) -> BTreeSet<String> {
    root.descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .ret_type()
                .and_then(|ret| ret.ty())
                .is_some_and(|ty| matches!(ty, ast::Type::NeverType(_)))
        })
        .filter_map(|function| function.name())
        .map(|name| name.text().to_string())
        .collect()
}

fn scan_statements(body: &ast::BlockExpr, also_non_exiting: &[&str]) -> Option<String> {
    // Both file walks are skipped for a body that cannot need them.
    let body_text = body.syntax().text().to_string();
    let diverging = if body_text.contains('(') {
        never_returning_functions(body.syntax())
    } else {
        BTreeSet::new()
    };
    let list = body.stmt_list()?;
    let mut empties: BTreeSet<String> = BTreeSet::new();
    let none_is_option = body_text.contains("None") && !file_shadows_none(body.syntax());
    for statement in list.statements() {
        let cfg_gated = has_cfg_attribute(statement.syntax());
        let expression = match &statement {
            ast::Stmt::ExprStmt(stmt) => stmt.expr(),
            ast::Stmt::LetStmt(stmt) => {
                for name in stmt
                    .pat()
                    .into_iter()
                    .flat_map(|pat| pat.syntax().descendants().filter_map(ast::IdentPat::cast))
                    .filter_map(|ident| ident.name())
                {
                    empties.remove(name.text());
                }
                if stmt.let_else().is_some() {
                    return None;
                }
                // A gated `let` may be dropped by the build, so it clears
                // the name above but never records an empty collection.
                if let (Some(ast::Pat::IdentPat(ident)), Some(init)) =
                    (stmt.pat(), stmt.initializer())
                    && !cfg_gated
                    && ident.mut_token().is_none()
                    && ident.ref_token().is_none()
                    && ident.at_token().is_none()
                    && is_empty_collection(&init)
                    && let Some(name) = ident.name()
                {
                    empties.insert(name.text().to_string());
                }
                stmt.initializer()
            }
            ast::Stmt::Item(_) => None,
        };
        // A `let` initializer macro (`let expected: i32 = todo!(..)`) is the
        // unfinished-stub shape RIPR-SPEC-0197's stub reading already names
        // with its own note, so only a statement-position macro counts.
        let initializer_macro = matches!(statement, ast::Stmt::LetStmt(_))
            && matches!(expression, Some(ast::Expr::MacroExpr(_)));
        // Anything after a possible early exit may never run, and a
        // statement that can itself exit (an argument evaluated before the
        // failing call, `None.expect(if c { return; } else { ".." })`) is not
        // a certain failure either.
        if can_exit_early(statement.syntax(), &diverging, also_non_exiting) {
            return None;
        }
        if let Some(expression) = expression
            && !initializer_macro
            && !cfg_gated
            && always_fails(&expression, &empties, none_is_option)
        {
            return Some(statement_text(statement.syntax()));
        }
    }
    let tail = list.tail_expr()?;
    (!has_cfg_attribute(tail.syntax())
        && !can_exit_early(tail.syntax(), &diverging, also_non_exiting)
        && always_fails(&tail, &empties, none_is_option))
    .then(|| statement_text(tail.syntax()))
}

/// Whether `node` holds a `return`, `?`, `break`, `continue`, a `let ... else`,
/// a macro token tree with a `return` or `?` token, a macro outside
/// [`NON_EXITING_MACROS`], a call or method call named `exit` or `abort`, or a
/// call of a same-file `-> !` function. Deliberately wide.
fn can_exit_early(
    node: &ra_ap_syntax::SyntaxNode,
    diverging: &BTreeSet<String>,
    also_non_exiting: &[&str],
) -> bool {
    node.descendants_with_tokens().any(|element| {
        if let Some(node) = element.as_node() {
            if let Some(call) = ast::MacroCall::cast(node.clone())
                && !standard_macro_name(&call).is_some_and(|name| {
                    NON_EXITING_MACROS.contains(&name.as_str())
                        || also_non_exiting.contains(&name.as_str())
                })
            {
                return true;
            }
            if let Some(call) = ast::CallExpr::cast(node.clone()) {
                let callee = match call.expr() {
                    Some(ast::Expr::PathExpr(path)) => path
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|name| name.text().to_string()),
                    // A callee that is not a plain path is not resolved.
                    _ => return true,
                };
                if callee.is_none_or(|name| {
                    matches!(name.as_str(), "exit" | "abort") || diverging.contains(&name)
                }) {
                    return true;
                }
            }
            if ast::MethodCallExpr::cast(node.clone())
                .and_then(|call| call.name_ref())
                .is_some_and(|name| name.text() == "exit" || name.text() == "abort")
            {
                return true;
            }
        }
        matches!(
            element.kind(),
            SyntaxKind::RETURN_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::BREAK_EXPR
                | SyntaxKind::CONTINUE_EXPR
                | SyntaxKind::LET_ELSE
        ) || element
            .as_token()
            .is_some_and(|token| matches!(token.text(), "return" | "?" | "break" | "continue"))
    })
}

/// Whether `node` carries a `#[cfg(..)]` or `#[cfg_attr(..)]` attribute.
fn has_cfg_attribute(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.descendants().filter_map(ast::Attr::cast).any(|attr| {
        let text = attr.syntax().text().to_string();
        let text = text.trim_start_matches(['#', '!', '[', ' ']);
        let name: String = text
            .chars()
            .take_while(|c| crate::analysis::is_name_letter(c) || *c == '_')
            .collect();
        matches!(name.as_str(), "cfg" | "cfg_attr")
    })
}

/// Whether the file declares or imports its own `None`, so an unqualified
/// `None` may not be `Option::None`.
fn file_shadows_none(node: &ra_ap_syntax::SyntaxNode) -> bool {
    with_file_facts(node, |facts, root| {
        *facts
            .shadows_none
            .get_or_insert_with(|| read_file_shadows_none(root))
    })
}

fn read_file_shadows_none(root: &ra_ap_syntax::SyntaxNode) -> bool {
    root.descendants().any(|node| {
        if let Some(variant) = ast::Variant::cast(node.clone()) {
            return variant.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Const::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        // A unit or tuple struct's name is a value too (`struct None;`).
        if let Some(item) = ast::Struct::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Static::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(item) = ast::Fn::cast(node.clone()) {
            return item.name().is_some_and(|name| name.text() == "None");
        }
        if let Some(tree) = ast::UseTree::cast(node) {
            let last = tree
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref());
            let renamed = tree
                .rename()
                .and_then(|rename| rename.name())
                .map(|name| name.text().to_string());
            return renamed.map_or_else(
                || last.is_some_and(|name| name.text() == "None"),
                |name| name == "None",
            );
        }
        false
    })
}

fn statement_text(node: &ra_ap_syntax::SyntaxNode) -> String {
    let text = node.text().to_string();
    let text = text.trim().trim_end_matches(';');
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn always_fails(expression: &ast::Expr, empties: &BTreeSet<String>, none_is_option: bool) -> bool {
    match expression {
        ast::Expr::MacroExpr(call) => call
            .macro_call()
            .is_some_and(|call| macro_always_fails(&call)),
        ast::Expr::MethodCallExpr(call) => {
            let Some(name) = call.name_ref() else {
                return false;
            };
            match name.text() {
                "unwrap" => {
                    call.arg_list()
                        .is_some_and(|args| args.args().next().is_none())
                        && none_is_option
                        && receiver_is_none(call.receiver())
                }
                "expect" => none_is_option && receiver_is_none(call.receiver()),
                _ => false,
            }
        }
        ast::Expr::IndexExpr(index) => {
            let literal_index = index.index().is_some_and(|inner| plain_integer(&inner));
            let empty_base = match index.base() {
                Some(ast::Expr::PathExpr(path)) => {
                    let text = path.syntax().text().to_string();
                    empties.contains(text.trim())
                }
                Some(base) => is_empty_collection(&base),
                None => false,
            };
            literal_index && empty_base
        }
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| always_fails(&inner, empties, none_is_option)),
        _ => false,
    }
}

fn receiver_is_none(receiver: Option<ast::Expr>) -> bool {
    let Some(ast::Expr::PathExpr(path)) = receiver else {
        return false;
    };
    let Some(segment) = path.path().and_then(|path| {
        let single = path.qualifier().is_none();
        single.then(|| path.segment()).flatten()
    }) else {
        return false;
    };
    segment.name_ref().is_some_and(|name| name.text() == "None")
}

/// `vec![]` or an empty array literal `[]`.
fn is_empty_collection(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::ArrayExpr(array) => {
            array.exprs().next().is_none() && array.semicolon_token().is_none()
        }
        ast::Expr::MacroExpr(call) => call.macro_call().is_some_and(|call| {
            call.path()
                .is_some_and(|path| path.syntax().text() == "vec")
                && call.token_tree().is_some_and(|tree| {
                    let tokens = operand_tokens(&tree);
                    tokens.len() == 2
                })
        }),
        _ => false,
    }
}

fn plain_integer(expression: &ast::Expr) -> bool {
    matches!(expression, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::IntNumber(_)))
}

fn macro_always_fails(call: &ast::MacroCall) -> bool {
    let Some(path) = standard_macro_name(call) else {
        return false;
    };
    let Some(tree) = call.token_tree() else {
        return false;
    };
    match path.as_str() {
        "panic" | "todo" | "unimplemented" | "unreachable" => true,
        "assert" => {
            let arguments = split_arguments(&tree);
            arguments.first().is_some_and(|first| {
                let text: Vec<&str> = first.iter().map(|token| token.text()).collect();
                text == ["false"] || text == ["!", "true"]
            })
        }
        "assert_eq" | "assert_ne" => {
            let arguments = split_arguments(&tree);
            let (Some(left), Some(right)) = (arguments.first(), arguments.get(1)) else {
                return false;
            };
            let (Some(left), Some(right)) = (literal(left), literal(right)) else {
                return false;
            };
            match (left, right) {
                (Literal::Int(a), Literal::Int(b)) => (a != b) == (path == "assert_eq"),
                (Literal::Text(a), Literal::Text(b)) => (a != b) == (path == "assert_eq"),
                (Literal::Bool(a), Literal::Bool(b)) => (a != b) == (path == "assert_eq"),
                _ => false,
            }
        }
        _ => false,
    }
}

enum Literal {
    Int(i128),
    Text(String),
    Bool(bool),
}

/// A plain decimal integer (optionally negated, optionally suffixed), a
/// string without escapes or raw/byte prefixes, or `true`/`false`. Anything
/// else (hex, floats, escapes, expressions) is not read.
fn literal(tokens: &[ra_ap_syntax::SyntaxToken]) -> Option<Literal> {
    let texts: Vec<&str> = tokens.iter().map(|token| token.text()).collect();
    match texts.as_slice() {
        ["true"] => Some(Literal::Bool(true)),
        ["false"] => Some(Literal::Bool(false)),
        [text] if tokens[0].kind() == SyntaxKind::STRING => {
            let inner = text.strip_prefix('"')?.strip_suffix('"')?;
            (!inner.contains(['\\', '"', '\r', '\n'])).then(|| Literal::Text(inner.to_string()))
        }
        [text] if tokens[0].kind() == SyntaxKind::INT_NUMBER => Some(Literal::Int(integer(text)?)),
        ["-", text] if tokens[1].kind() == SyntaxKind::INT_NUMBER => {
            Some(Literal::Int(-integer(text)?))
        }
        _ => None,
    }
}

fn integer(text: &str) -> Option<i128> {
    let digits = text.find(['i', 'u']).map_or(text, |at| &text[..at]);
    let digits = digits.trim_end_matches('_');
    if digits.is_empty()
        || !digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    digits.replace('_', "").parse().ok()
}

/// The top-level comma-separated arguments of a macro token tree.
fn split_arguments(tree: &ast::TokenTree) -> Vec<Vec<ra_ap_syntax::SyntaxToken>> {
    let tokens = operand_tokens(tree);
    let inner = tokens
        .get(1..tokens.len().saturating_sub(1))
        .unwrap_or_default();
    let mut arguments = vec![Vec::new()];
    let mut depth = 0usize;
    for token in inner {
        match token.text() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                arguments.push(Vec::new());
                continue;
            }
            _ => {}
        }
        if let Some(last) = arguments.last_mut() {
            last.push(token.clone());
        }
    }
    arguments
}
