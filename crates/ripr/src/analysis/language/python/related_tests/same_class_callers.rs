//! Same-class method callers of a changed method (RIPR-SPEC-0201 slice 2).
//!
//! A private method that tests reach only through another method of its class
//! (`Parser.parse` calls `self._parse`, which calls `self._expression`) has
//! no direct relation. The tests that call such a caller relate to the owner
//! through the weak, reach-only `helper_owner_call` relation, exactly as a
//! module helper relates through the functions that call it (#4568). The
//! relation never carries an oracle, so it never reads `exposed`.
//!
//! Fail-closed:
//! - an edge is a `self.` / `cls.` call or bound-method alias the extractor
//!   records in `same_class_callees` (no `getattr`, `super()`, nested function
//!   or lambda edges);
//! - the owner's name is defined once in its class body, and no other class in
//!   the owner's file defines a method of that name: a subclass override would
//!   take the `self.` call when the test's receiver is a subclass instance;
//! - the test must relate to the caller through an oracle-eligible relation
//!   of its own (a call on a receiver bound to the class, or construction for
//!   `__init__`), so a test that only mentions the class relates nothing;
//! - the test body must name the owner's class through an import of its
//!   module, must not name another workspace class that defines a method of
//!   the owner's name, and must not replace that name (a patch helper,
//!   `setattr`/`delattr`, `obj.name = ...`, or its own `def name(` in the
//!   body), and must carry no patch decorator.
//!
//! The reference is read from the test body only, so a test that builds the
//! instance in a pytest fixture or a unittest `setUp` relates nothing through
//! this route (a false gap, not a false credit); a subclass defined at module
//! level of the test file is not seen either. The same filter applies to a
//! protocol-dunder caller of a method owner, so a test that patches the owner
//! no longer relates through the dunder.
//!
//! An edge is read from the extractor's call list, which over-approximates: a
//! `self.` call under a dead branch or after a `return` still counts. That
//! only widens the weak reach reading; it never grants an oracle.

use super::super::{PythonOwner, PythonTest};
use super::test_references_owner_class;
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Stmt};

/// Most `self.` hops followed backwards from the owner, the bound RIPR-SPEC-0201
/// and the dunder-entry search use.
const MAX_SAME_CLASS_CALL_DEPTH: usize = 5;

/// Dunders that never run as part of an instance call a test makes.
const NON_CALLER_DUNDERS: [&str; 2] = ["__init_subclass__", "__del__"];

/// Same-class methods whose `self.` / `cls.` call path reaches `owner` within
/// [`MAX_SAME_CLASS_CALL_DEPTH`] hops, nearest first, then by name. Empty for
/// a non-method owner, a dunder owner, or an owner whose name another method
/// of its file may also bind.
pub(super) fn same_class_method_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Vec<&'o PythonOwner> {
    if !is_method(owner) || owner.class_path.is_empty() || is_dunder(&owner.name) {
        return Vec::new();
    }
    let mut defined_once = 0usize;
    for other in owners {
        if other.file != owner.file || !is_method(other) || other.name != owner.name {
            continue;
        }
        if other.class_path != owner.class_path {
            // Another class of the file may subclass the owner's class and
            // override the method the `self.` call dispatches to.
            return Vec::new();
        }
        defined_once += 1;
    }
    if defined_once != 1 {
        return Vec::new();
    }
    let class_methods: Vec<&'o PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file && other.class_path == owner.class_path && is_method(other)
        })
        .collect();
    // A name the class body defines twice binds only its last definition, and
    // which one that is cannot be read from the edge list, so neither is an
    // edge (#18340 review).
    let methods: Vec<&'o PythonOwner> = class_methods
        .iter()
        .copied()
        .filter(|other| {
            other.name != owner.name
                && !NON_CALLER_DUNDERS.contains(&other.name.as_str())
                && class_methods
                    .iter()
                    .filter(|same| same.name == other.name)
                    .count()
                    == 1
        })
        .collect();
    let mut callers: Vec<&'o PythonOwner> = Vec::new();
    let mut frontier: Vec<&str> = vec![owner.name.as_str()];
    for _ in 0..MAX_SAME_CLASS_CALL_DEPTH {
        let mut hop: Vec<&'o PythonOwner> = methods
            .iter()
            .copied()
            .filter(|method| {
                !callers.iter().any(|seen| std::ptr::eq(*seen, *method))
                    && method
                        .same_class_callees
                        .iter()
                        .any(|callee| frontier.contains(&callee.as_str()))
            })
            .collect();
        if hop.is_empty() {
            break;
        }
        hop.sort_by(|left, right| left.name.cmp(&right.name));
        frontier = hop.iter().map(|method| method.name.as_str()).collect();
        callers.extend(hop);
    }
    callers
}

/// Whether a test that relates to a same-class caller of `owner` keeps that
/// reach (#18332 review): it references the owner's class through an import
/// of the owner's module, names no other class that defines a method of the
/// owner's name (a subclass or namesake whose method the call may run
/// instead), and does not patch the owner's name.
pub(super) fn test_keeps_same_class_reach(
    test: &PythonTest,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    caller: &str,
) -> bool {
    if !test_references_owner_class(test, owner, &owner.class_path) {
        return false;
    }
    if !calls_caller_on_owner_class(test, owner, caller) {
        return false;
    }
    let body = test.body_text.as_str();
    // A `@mock.patch.object(Class, "name")` decorator is kept apart from the
    // body text, and only by name, so any patch decorator withholds the reach.
    if replaces_owner_name(test, &owner.name)
        || test
            .decorators
            .iter()
            .any(|decorator| decorator.contains("patch"))
    {
        return false;
    }
    !owners.iter().any(|other| {
        is_method(other)
            && other.name == owner.name
            && !(other.file == owner.file && other.class_path == owner.class_path)
            && other
                .class_path
                .rsplit('.')
                .next()
                .is_some_and(|class| !class.is_empty() && contains_word(body, class))
    })
}

/// Whether the test calls the same-class `caller` on a receiver bound to the
/// owner's class (RIPR-SPEC-0201 slice 2 rule 3, #18340 review): `Parser(...)`
/// for `__init__`; otherwise `Parser(...).caller(`, `Parser.caller(` or
/// `p.caller(` where every binding of `p` in the test body is a construction
/// of the class. A separate mention of the class beside `Other().caller()`
/// does not count. A protocol-dunder caller keeps its own relation (#13776).
fn calls_caller_on_owner_class(test: &PythonTest, owner: &PythonOwner, caller: &str) -> bool {
    let method = caller.rsplit('.').next().unwrap_or(caller);
    if method == "__init__" {
        return super::test_constructs_class(test, owner, &owner.class_path);
    }
    if is_dunder(method) {
        return true;
    }
    let spellings = class_spellings(test, owner);
    if spellings.is_empty() {
        return false;
    }
    let body = test.body_text.as_str();
    let Some((parameters, statements)) =
        super::super::sink_alignment::parse_test_function_scope(body)
    else {
        return false;
    };
    // A parameter (a fixture or a parametrized value) may hold another object.
    let mut bindings: Vec<(String, bool)> =
        parameters.into_iter().map(|name| (name, false)).collect();
    collect_name_bindings(&statements, &spellings, &mut bindings);
    let receivers: Vec<&str> = bindings
        .iter()
        .filter(|(name, _)| {
            bindings
                .iter()
                .filter(|(other, _)| other == name)
                .all(|(_, constructs)| *constructs)
                && !rebound_in_expression(body, name)
        })
        .map(|(name, _)| name.as_str())
        .collect();
    let call = format!(".{method}(");
    body.match_indices(&call).any(|(at, _)| {
        let before = body[..at].trim_end();
        // `Parser(...).parse(`: the receiver is a construction of the class.
        if let Some(open) = matching_open_paren(before) {
            let callee = trailing_dotted_name(&before[..open]);
            return spellings.iter().any(|spelling| spelling == callee);
        }
        let receiver = trailing_dotted_name(before);
        spellings.iter().any(|spelling| spelling == receiver) || receivers.contains(&receiver)
    })
}

/// The test-local spellings of the owner's class: the imported name or its
/// alias (`Parser`, `P`), or `<module alias>.<class>` for a module import.
fn class_spellings(test: &PythonTest, owner: &PythonOwner) -> Vec<String> {
    let class = owner.class_path.as_str();
    let (top, nested) = class
        .split_once('.')
        .map_or((class, ""), |(top, _)| (top, &class[top.len()..]));
    let mut spellings = Vec::new();
    for import in &test.imports {
        if super::imports_owner_class(import, owner, top) {
            let local = if import.imported == "*" {
                top
            } else {
                import.alias.as_str()
            };
            spellings.push(format!("{local}{nested}"));
        } else if super::imports_owner_module(import, owner) {
            spellings.push(format!("{}.{class}", import.alias));
        }
    }
    spellings.retain(|spelling| !spelling.is_empty());
    spellings
}

/// Every name the statements bind by `=`, `:` annotation with a value, or
/// `with ... as name`, with whether that binding is a construction of one of
/// `spellings`. Other binding forms (`for`, augmented assignment, tuple
/// targets, `except ... as`, imports, nested `def`/`class`) record a
/// non-construction.
fn collect_name_bindings(statements: &[Stmt], spellings: &[String], out: &mut Vec<(String, bool)>) {
    let constructs = |value: &Expr| match value {
        Expr::Call(call) => {
            dotted_expr(&call.func).is_some_and(|callee| spellings.contains(&callee))
        }
        _ => false,
    };
    for statement in statements {
        match statement {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    record_target(target, constructs(&assign.value), out);
                }
            }
            Stmt::AnnAssign(assign) => {
                let built = assign.value.as_deref().is_some_and(constructs);
                record_target(&assign.target, built, out);
            }
            Stmt::AugAssign(assign) => record_target(&assign.target, false, out),
            Stmt::For(stmt) => {
                record_target(&stmt.target, false, out);
                collect_name_bindings(&stmt.body, spellings, out);
                collect_name_bindings(&stmt.orelse, spellings, out);
            }
            Stmt::AsyncFor(stmt) => {
                record_target(&stmt.target, false, out);
                collect_name_bindings(&stmt.body, spellings, out);
                collect_name_bindings(&stmt.orelse, spellings, out);
            }
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    if let Some(var) = &item.optional_vars {
                        record_target(var, constructs(&item.context_expr), out);
                    }
                }
                collect_name_bindings(&stmt.body, spellings, out);
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    if let Some(var) = &item.optional_vars {
                        record_target(var, constructs(&item.context_expr), out);
                    }
                }
                collect_name_bindings(&stmt.body, spellings, out);
            }
            Stmt::If(stmt) => {
                collect_name_bindings(&stmt.body, spellings, out);
                collect_name_bindings(&stmt.orelse, spellings, out);
            }
            Stmt::While(stmt) => {
                collect_name_bindings(&stmt.body, spellings, out);
                collect_name_bindings(&stmt.orelse, spellings, out);
            }
            Stmt::Try(stmt) => {
                collect_name_bindings(&stmt.body, spellings, out);
                for handler in &stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push((name.to_string(), false));
                    }
                    collect_name_bindings(&handler.body, spellings, out);
                }
                collect_name_bindings(&stmt.orelse, spellings, out);
                collect_name_bindings(&stmt.finalbody, spellings, out);
            }
            Stmt::TryStar(stmt) => {
                collect_name_bindings(&stmt.body, spellings, out);
                for handler in &stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push((name.to_string(), false));
                    }
                    collect_name_bindings(&handler.body, spellings, out);
                }
                collect_name_bindings(&stmt.orelse, spellings, out);
                collect_name_bindings(&stmt.finalbody, spellings, out);
            }
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    collect_name_bindings(&case.body, spellings, out);
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    let top = bound.as_str().split('.').next().unwrap_or_default();
                    out.push((top.to_string(), false));
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    out.push((bound.to_string(), false));
                }
            }
            Stmt::FunctionDef(function) => out.push((function.name.to_string(), false)),
            Stmt::AsyncFunctionDef(function) => out.push((function.name.to_string(), false)),
            Stmt::ClassDef(class) => out.push((class.name.to_string(), false)),
            _ => {}
        }
    }
}

fn record_target(target: &Expr, constructs: bool, out: &mut Vec<(String, bool)>) {
    match target {
        Expr::Name(name) => out.push((name.id.to_string(), constructs)),
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                record_target(element, false, out);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                record_target(element, false, out);
            }
        }
        Expr::Starred(starred) => record_target(&starred.value, false, out),
        _ => {}
    }
}

/// `a.b.c` for a name or attribute chain, else `None`.
fn dotted_expr(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            dotted_expr(&attribute.value).map(|base| format!("{base}.{}", attribute.attr))
        }
        _ => None,
    }
}

/// The dotted name (`p`, `pkg.Parser`) that ends `text`, or empty.
fn trailing_dotted_name(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '.')
        .last()
        .map_or(text.len(), |(i, _)| i);
    let name = &text[start..];
    // `make().p.parse(` / `factory().Parser(`: the chain hangs off a call or
    // subscript result, not a bare name.
    if name.starts_with('.') {
        return "";
    }
    name
}

/// Whether an expression-level form binds `name` too: a walrus
/// (`name :=`), a comprehension or `for` target (`for name in`) or a lambda
/// parameter. Read from the text, so any spelling of one withholds.
fn rebound_in_expression(body: &str, name: &str) -> bool {
    [
        format!("{name} :="),
        format!("{name}:="),
        format!("for {name} in"),
        format!("for {name},"),
        format!("lambda {name}"),
    ]
    .iter()
    .any(|form| contains_word(body, form))
}

/// When `text` ends with `)`, the byte offset of its matching `(`.
fn matching_open_paren(text: &str) -> Option<usize> {
    if !text.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    for (i, c) in text.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the test may replace the owner's method: a patch helper or
/// `setattr`/`delattr` with the name in the body, an assignment whose target
/// (plain, annotated, augmented or inside a tuple/list/starred target) is an
/// attribute named `name`, or its own `def <name>` (a subclass defined in the
/// test that overrides the method). A body that does not parse is read as
/// replacing it.
fn replaces_owner_name(test: &PythonTest, name: &str) -> bool {
    let body = test.body_text.as_str();
    if !contains_word(body, name) {
        return false;
    }
    if ["patch", "setattr", "delattr", "monkeypatch"]
        .iter()
        .any(|writer| body.contains(writer))
    {
        return true;
    }
    if body.contains(&format!("def {name}(")) {
        return true;
    }
    let Some((_, statements)) = super::super::sink_alignment::parse_test_function_scope(body)
    else {
        return true;
    };
    assigns_attribute(&statements, name)
}

fn assigns_attribute(statements: &[Stmt], name: &str) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Assign(assign) => assign
            .targets
            .iter()
            .any(|target| target_is_attribute(target, name)),
        Stmt::AnnAssign(assign) => target_is_attribute(&assign.target, name),
        Stmt::AugAssign(assign) => target_is_attribute(&assign.target, name),
        Stmt::For(stmt) => {
            target_is_attribute(&stmt.target, name)
                || assigns_attribute(&stmt.body, name)
                || assigns_attribute(&stmt.orelse, name)
        }
        Stmt::AsyncFor(stmt) => {
            target_is_attribute(&stmt.target, name)
                || assigns_attribute(&stmt.body, name)
                || assigns_attribute(&stmt.orelse, name)
        }
        Stmt::With(stmt) => {
            stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_deref()
                    .is_some_and(|var| target_is_attribute(var, name))
            }) || assigns_attribute(&stmt.body, name)
        }
        Stmt::AsyncWith(stmt) => {
            stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_deref()
                    .is_some_and(|var| target_is_attribute(var, name))
            }) || assigns_attribute(&stmt.body, name)
        }
        Stmt::If(stmt) => {
            assigns_attribute(&stmt.body, name) || assigns_attribute(&stmt.orelse, name)
        }
        Stmt::While(stmt) => {
            assigns_attribute(&stmt.body, name) || assigns_attribute(&stmt.orelse, name)
        }
        Stmt::Try(stmt) => {
            assigns_attribute(&stmt.body, name)
                || stmt.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    assigns_attribute(&handler.body, name)
                })
                || assigns_attribute(&stmt.orelse, name)
                || assigns_attribute(&stmt.finalbody, name)
        }
        Stmt::TryStar(stmt) => {
            assigns_attribute(&stmt.body, name)
                || stmt.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    assigns_attribute(&handler.body, name)
                })
                || assigns_attribute(&stmt.orelse, name)
                || assigns_attribute(&stmt.finalbody, name)
        }
        Stmt::Match(stmt) => stmt
            .cases
            .iter()
            .any(|case| assigns_attribute(&case.body, name)),
        Stmt::FunctionDef(function) => assigns_attribute(&function.body, name),
        Stmt::AsyncFunctionDef(function) => assigns_attribute(&function.body, name),
        Stmt::ClassDef(class) => assigns_attribute(&class.body, name),
        _ => false,
    })
}

fn target_is_attribute(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Attribute(attribute) => attribute.attr.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|e| target_is_attribute(e, name)),
        Expr::List(list) => list.elts.iter().any(|e| target_is_attribute(e, name)),
        Expr::Starred(starred) => target_is_attribute(&starred.value, name),
        _ => false,
    }
}

fn contains_word(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(idx, _)| {
        !text[..idx].chars().next_back().is_some_and(ident)
            && !text[idx + word.len()..].chars().next().is_some_and(ident)
    })
}

fn is_method(owner: &PythonOwner) -> bool {
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

#[cfg(test)]
mod tests;
