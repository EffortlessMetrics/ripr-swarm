//! #10707: a boundary value that reaches the owner call through a test-local
//! name still places the input. `s = 50; assert tier(s) == "basic"` calls
//! `tier(50)` exactly as `assert tier(50) == "basic"` does, when the name is
//! bound once, to a literal, by a statement that runs unconditionally before
//! the call, and nothing else in the test can write or shadow it.

use super::boundary::literal_value;
use super::module_constants::mentions_identifier;
use super::source_facts::parse_module_result;
use super::{PythonTest, static_limits::is_simple_python_identifier};
use rustpython_parser::ast::{self, Expr, ExprContext, Fold, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;

/// The canonical literal `name` holds at the call whose argument list starts at
/// `call_start` (a byte offset into `test.body_text`), or None unless every
/// condition above holds. Fails closed: any parse failure, second binding,
/// shadowing parameter, nested binding form, deletion or `global`/`nonlocal`
/// declaration of the name keeps the input unresolved.
pub(super) fn test_local_literal(
    test: &PythonTest,
    name: &str,
    call_start: usize,
) -> Option<String> {
    test_local_value(test, name, call_start, literal_value)
}

/// Whether `name` is a test local that holds an empty list, tuple, dict or set
/// at the call: `rows = []; assert total(rows) == 0` passes what `total([])`
/// passes. The binding and the call must be the only mentions of the name, so
/// nothing can fill the container in between.
pub(super) fn test_local_is_empty_display(
    test: &PythonTest,
    name: &str,
    call_start: usize,
) -> bool {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let empty = |text: &str| {
        let compact: String = text.split_whitespace().collect();
        matches!(compact.as_str(), "[]" | "()" | "{}" | "set()").then_some(compact)
    };
    test_local_value(test, name, call_start, empty).is_some()
        && lex(&test.body_text, Mode::Module)
            .filter(|token| matches!(token, Ok((Tok::Name { name: read }, _)) if read == name))
            .count()
            == 2
}

/// [`test_local_literal`] with the caller's reader for the bound value's
/// text, for a rule that reads one literal form more than [`literal_value`]
/// does (the match-alternative rule reads `1+2j`). Every other condition is
/// the same.
pub(super) fn test_local_value(
    test: &PythonTest,
    name: &str,
    call_start: usize,
    read: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if !is_simple_python_identifier(name) {
        return None;
    }
    let module = parse_module_result(&test.file, &test.body_text).ok()?;
    let ast::Mod::Module(module) = &module else {
        return None;
    };
    // The body text is the candidate test alone; refuse anything else so a
    // sibling function's assignment can never supply the value.
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let function = match statement {
        Stmt::FunctionDef(function) => (&function.args, &function.body),
        Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
        _ => return None,
    };
    let (arguments, body) = function;
    if arguments_name(arguments, name) {
        return None;
    }
    let (binding_range, value) = body.iter().find_map(|statement| {
        let Stmt::Assign(assign) = statement else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        if target.id.as_str() != name || target.ctx != ExprContext::Store {
            return None;
        }
        let value = test.body_text.get(
            usize::from(assign.value.range().start())..usize::from(assign.value.range().end()),
        )?;
        Some((target.range, read(value.trim())?))
    })?;
    if usize::from(binding_range.end()) >= call_start {
        return None;
    }
    let mut uses = LocalUses {
        name,
        binding_start: usize::from(binding_range.start()),
        binding_seen: false,
    };
    module_fold(&mut uses, &module.body).ok()?;
    uses.binding_seen.then_some(value)
}

pub(super) fn arguments_name(arguments: &ast::Arguments, name: &str) -> bool {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .any(|arg| arg.def.arg.as_str() == name)
        || arguments
            .vararg
            .as_ref()
            .is_some_and(|arg| arg.arg.as_str() == name)
        || arguments
            .kwarg
            .as_ref()
            .is_some_and(|arg| arg.arg.as_str() == name)
}

fn module_fold(uses: &mut LocalUses<'_>, body: &[Stmt]) -> Result<(), ()> {
    for statement in body {
        uses.fold_stmt(statement.clone())?;
    }
    Ok(())
}

/// Rejects every way the name can be written or shadowed other than the one
/// binding statement: another store or deletion (including walrus, loop,
/// `with` and comprehension targets), a parameter of a nested function or
/// lambda, a nested definition or import of that name, an exception or match
/// capture, and `global`/`nonlocal` declarations.
struct LocalUses<'a> {
    name: &'a str,
    binding_start: usize,
    binding_seen: bool,
}

impl Fold<TextRange> for LocalUses<'_> {
    type TargetU = TextRange;
    type Error = ();
    type UserContext = ();

    fn will_map_user(&mut self, _: &TextRange) {}

    fn map_user(&mut self, range: TextRange, _: ()) -> Result<TextRange, ()> {
        Ok(range)
    }

    fn fold_stmt(&mut self, node: Stmt) -> Result<Stmt, ()> {
        let writes_name = match &node {
            Stmt::Global(statement) => statement.names.iter().any(|id| id.as_str() == self.name),
            Stmt::Nonlocal(statement) => statement.names.iter().any(|id| id.as_str() == self.name),
            Stmt::FunctionDef(statement) => statement.name.as_str() == self.name,
            Stmt::AsyncFunctionDef(statement) => statement.name.as_str() == self.name,
            Stmt::ClassDef(statement) => statement.name.as_str() == self.name,
            Stmt::Import(statement) => statement.names.iter().any(|alias| self.binds(alias)),
            Stmt::ImportFrom(statement) => statement.names.iter().any(|alias| self.binds(alias)),
            // Capture patterns bind names without an `ExprName` store.
            Stmt::Match(_) => true,
            _ => false,
        };
        if writes_name {
            return Err(());
        }
        ast::fold::fold_stmt(self, node)
    }

    fn fold_excepthandler(&mut self, node: ast::ExceptHandler) -> Result<ast::ExceptHandler, ()> {
        let ast::ExceptHandler::ExceptHandler(handler) = &node;
        if handler
            .name
            .as_ref()
            .is_some_and(|id| id.as_str() == self.name)
        {
            return Err(());
        }
        ast::fold::fold_excepthandler(self, node)
    }

    fn fold_arguments(&mut self, node: ast::Arguments) -> Result<ast::Arguments, ()> {
        if arguments_name(&node, self.name) {
            return Err(());
        }
        ast::fold::fold_arguments(self, node)
    }

    fn fold_expr_name(&mut self, node: ast::ExprName) -> Result<ast::ExprName, ()> {
        if node.id.as_str() == self.name && node.ctx != ExprContext::Load {
            if node.ctx == ExprContext::Store
                && usize::from(node.range.start()) == self.binding_start
                && !self.binding_seen
            {
                self.binding_seen = true;
            } else {
                return Err(());
            }
        }
        Ok(node)
    }
}

impl LocalUses<'_> {
    fn binds(&self, alias: &ast::Alias) -> bool {
        alias.asname.as_ref().map_or_else(
            || alias.name.split('.').next() == Some(self.name),
            |asname| asname.as_str() == self.name,
        )
    }
}

/// The literal a bare name reads when it is a scalar constant of the test's
/// own module (`TH = 50` above the tests), or None. The constant must be bound
/// once at module scope with no `global` rebind or attribute write (the
/// module's stable-name rule), the test must not bind the name itself, and
/// neither the test nor its module may run code that could replace it
/// (#10707): an autouse fixture, `pytestmark` or setup hook, or a
/// `monkeypatch`, `patch`, `setattr`, `globals`, `vars`, `exec` or `eval` in the
/// body. A workspace file that writes the test module's constant
/// (`conftest.py` doing `module.TH = 49`, `setattr`, or `monkeypatch.setattr`)
/// also refuses credit (#11424). The parsed body must also never bind the
/// name in any scope (store, comprehension or loop target, lambda or nested
/// parameter, import, match). A test file that is also changed in the diff
/// gets no credit, since its constant may carry the edit.
pub(super) fn test_module_constant(test: &PythonTest, name: &str) -> Option<String> {
    const REPLACERS: [&str; 7] = [
        "monkeypatch",
        "patch",
        "setattr",
        "globals",
        "vars",
        "exec",
        "eval",
    ];
    let rebinding = &test.constant_rebinding;
    if !is_simple_python_identifier(name)
        || rebinding.rebinds(name)
        || rebinding.module_opaque
        || rebinding.implicit_reach
        || rebinding.edited_in_diff
        || rebinding.assigns_attribute(name)
        || REPLACERS
            .iter()
            .any(|word| mentions_identifier(&test.body_text, word))
    {
        return None;
    }
    if !body_never_binds(test, name) {
        return None;
    }
    rebinding
        .module_constants
        .iter()
        .find(|constant| constant.name == name)
        .map(|constant| constant.value.clone())
}

/// Whether the parsed test body binds `name` nowhere, in any scope.
pub(super) fn body_never_binds(test: &PythonTest, name: &str) -> bool {
    let Ok(module) = parse_module_result(&test.file, &test.body_text) else {
        return false;
    };
    let ast::Mod::Module(module) = &module else {
        return false;
    };
    // No store is the binding, so any store of the name is refused.
    let mut uses = LocalUses {
        name,
        binding_start: usize::MAX,
        binding_seen: false,
    };
    module_fold(&mut uses, &module.body).is_ok()
}

/// Whether the statements of `test` leave its own parameter `name` alone.
/// `body_text` holds the `def`, whose signature binds every parameter.
pub(super) fn body_keeps_parameter(test: &PythonTest, name: &str) -> bool {
    let Ok(ast::Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return false;
    };
    let body = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => return false,
    };
    let mut uses = LocalUses {
        name,
        binding_start: usize::MAX,
        binding_seen: false,
    };
    module_fold(&mut uses, body).is_ok()
}

/// The most values a loop-driven input expands to; a longer sequence stays
/// unread rather than growing the call-row set.
const LOOP_VALUE_LIMIT: usize = 64;

/// The literal values `name` takes at the call whose argument list starts at
/// `call_start` when `name` is the target of one enclosing `for` loop over a
/// closed literal sequence: a list/tuple/set display of scalar literals, a
/// string literal, `range(<ints>)`, `enumerate(<such sequence>[, <int>])`
/// under a two-name target (#18201), or a display of same-length tuple or
/// list rows under a tuple target (#23254). The values are a superset of what the
/// call sees (the body may skip iterations), which is the safe direction for
/// a rule that proves every input misses a guard. Fails closed: any other
/// binding of `name` anywhere in the test, a call outside the loop body, an
/// `async for`, an unreadable sequence, a shadowed `range`/`enumerate`, or an
/// empty or oversized sequence keeps the input unread.
pub(super) fn test_loop_values(
    test: &PythonTest,
    name: &str,
    call_start: usize,
) -> Option<Vec<String>> {
    if !is_simple_python_identifier(name) {
        return None;
    }
    let module = parse_module_result(&test.file, &test.body_text).ok()?;
    let ast::Mod::Module(module) = &module else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    if arguments_name(&function.args, name) {
        return None;
    }
    let looped = find_for(&function.body, name)?;
    let (target_start, position, tuple_len) = loop_target(&looped.target, name)?;
    let body_start = usize::from(looped.body.first()?.range().start());
    let body_end = usize::from(looped.body.last()?.range().end());
    if !(body_start..body_end).contains(&call_start) {
        return None;
    }
    let mut uses = LocalUses {
        name,
        binding_start: target_start,
        binding_seen: false,
    };
    module_fold(&mut uses, &module.body).ok()?;
    if !uses.binding_seen
        || ["range", "enumerate"].iter().any(|builtin| {
            test.imports.iter().any(|import| import.alias == *builtin)
                || !body_never_binds(test, builtin)
        })
        || test.constant_rebinding.module_opaque
    {
        return None;
    }
    let values = loop_sequence(test, &looped.iter, position, tuple_len)?;
    (!values.is_empty() && values.len() <= LOOP_VALUE_LIMIT).then_some(values)
}

/// The one `for` statement (not `async`) whose target binds `name`, searching
/// loop, `if`, `while` and `with` bodies.
fn find_for<'a>(body: &'a [Stmt], name: &str) -> Option<&'a ast::StmtFor> {
    body.iter().find_map(|statement| match statement {
        Stmt::For(looped) => loop_target(&looped.target, name)
            .map(|_| looped)
            .or_else(|| find_for(&looped.body, name)),
        Stmt::If(branch) => find_for(&branch.body, name),
        Stmt::While(looped) => find_for(&looped.body, name),
        Stmt::With(with) => find_for(&with.body, name),
        _ => None,
    })
}

/// Where in a loop target `name` is stored: the byte offset of its store, its
/// position (0 for a bare target, the tuple index otherwise) and the tuple's
/// length (`None` for a bare target).
fn loop_target(target: &Expr, name: &str) -> Option<(usize, usize, Option<usize>)> {
    match target {
        Expr::Name(bound) if bound.id.as_str() == name => {
            Some((usize::from(bound.range.start()), 0, None))
        }
        Expr::Tuple(tuple) => tuple.elts.iter().enumerate().find_map(|(index, element)| {
            let Expr::Name(bound) = element else {
                return None;
            };
            (bound.id.as_str() == name).then_some((
                usize::from(bound.range.start()),
                index,
                Some(tuple.elts.len()),
            ))
        }),
        _ => None,
    }
}

/// The values the target at `position` takes over `iter`.
fn loop_sequence(
    test: &PythonTest,
    iter: &Expr,
    position: usize,
    tuple_len: Option<usize>,
) -> Option<Vec<String>> {
    if let Expr::Call(call) = iter
        && matches!(call.func.as_ref(), Expr::Name(func) if func.id.as_str() == "enumerate")
    {
        // Only `for i, item in enumerate(..)` splits the pair; a bare target
        // takes the whole `(index, item)` tuple.
        if tuple_len != Some(2)
            || !call.keywords.is_empty()
            || !(1..=2).contains(&call.args.len())
            || position > 1
        {
            return None;
        }
        let start = match call.args.get(1) {
            Some(start) => source_integer(test, start)?,
            None => 0,
        };
        let items = plain_sequence(test, &call.args[0])?;
        return if position == 0 {
            (0..items.len())
                .map(|offset| Some(start.checked_add(i64::try_from(offset).ok()?)?.to_string()))
                .collect()
        } else {
            Some(items)
        };
    }
    // A bare target reads the element itself; a tuple target unpacks it.
    match tuple_len {
        Some(len) => unpacked_sequence(test, iter, position, len),
        None if position == 0 => plain_sequence(test, iter),
        None => None,
    }
}

/// The literals a tuple target's name at `position` takes over a display of
/// rows written in place: `for word, expected in (("cats", "cat"), ("dogs",
/// "dog"))` gives `word` the values `"cats"` and `"dogs"` (#23254). Every row
/// must be a tuple or list display of exactly `len` elements with none
/// starred, so the unpacking is the one Python performs; only the element at
/// `position` has to be a literal.
fn unpacked_sequence(
    test: &PythonTest,
    iter: &Expr,
    position: usize,
    len: usize,
) -> Option<Vec<String>> {
    let rows = match iter {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::Set(set) => &set.elts,
        _ => return None,
    };
    if rows.len() > LOOP_VALUE_LIMIT {
        return None;
    }
    rows.iter()
        .map(|row| {
            let elements = match row {
                Expr::Tuple(tuple) => &tuple.elts,
                Expr::List(list) => &list.elts,
                _ => return None,
            };
            if elements.len() != len
                || elements
                    .iter()
                    .any(|element| matches!(element, Expr::Starred(_)))
            {
                return None;
            }
            let element = elements.get(position)?;
            let text = test
                .body_text
                .get(usize::from(element.range().start())..usize::from(element.range().end()))?;
            literal_value(text)
        })
        .collect()
}

fn plain_sequence(test: &PythonTest, iter: &Expr) -> Option<Vec<String>> {
    match iter {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => {
                if text.chars().count() > LOOP_VALUE_LIMIT {
                    return None;
                }
                text.chars()
                    .map(|ch| {
                        (crate::analysis::is_name_letter(ch) || ch == ' ' || ch == '_')
                            .then(|| format!("'{ch}'"))
                    })
                    .collect()
            }
            _ => None,
        },
        Expr::List(list) => display_values(test, &list.elts),
        Expr::Tuple(tuple) => display_values(test, &tuple.elts),
        Expr::Set(set) => display_values(test, &set.elts),
        Expr::Call(call) => {
            if !matches!(call.func.as_ref(), Expr::Name(func) if func.id.as_str() == "range")
                || !call.keywords.is_empty()
                || !(1..=3).contains(&call.args.len())
            {
                return None;
            }
            let numbers: Vec<i64> = call
                .args
                .iter()
                .map(|argument| source_integer(test, argument))
                .collect::<Option<_>>()?;
            let (start, stop, step) = match numbers.as_slice() {
                [stop] => (0, *stop, 1),
                [start, stop] => (*start, *stop, 1),
                [start, stop, step] => (*start, *stop, *step),
                _ => return None,
            };
            if step == 0 {
                return None;
            }
            let mut values = Vec::new();
            let mut current = start;
            while (step > 0 && current < stop) || (step < 0 && current > stop) {
                if values.len() >= LOOP_VALUE_LIMIT {
                    return None;
                }
                values.push(current.to_string());
                current = current.checked_add(step)?;
            }
            Some(values)
        }
        _ => None,
    }
}

fn display_values(test: &PythonTest, elements: &[Expr]) -> Option<Vec<String>> {
    if elements.len() > LOOP_VALUE_LIMIT {
        return None;
    }
    elements
        .iter()
        .map(|element| {
            let text = test
                .body_text
                .get(usize::from(element.range().start())..usize::from(element.range().end()))?;
            literal_value(text)
        })
        .collect()
}

/// An integer literal spelled as plain decimal digits with an optional `-`.
fn source_integer(test: &PythonTest, expr: &Expr) -> Option<i64> {
    let text = test
        .body_text
        .get(usize::from(expr.range().start())..usize::from(expr.range().end()))?;
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// #18853: the one top-level `name = <value>` statement of a function body
/// (its target range and value) when no parameter, nested scope or other
/// statement of the function writes or shadows `name` ([`LocalUses`]).
pub(super) fn sole_body_binding<'a>(
    arguments: &ast::Arguments,
    body: &'a [Stmt],
    name: &str,
) -> Option<(TextRange, &'a Expr)> {
    if !is_simple_python_identifier(name) || arguments_name(arguments, name) {
        return None;
    }
    let (binding_range, value) = body.iter().find_map(|statement| {
        let Stmt::Assign(assign) = statement else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        (target.id.as_str() == name && target.ctx == ExprContext::Store)
            .then_some((target.range, assign.value.as_ref()))
    })?;
    let mut uses = LocalUses {
        name,
        binding_start: usize::from(binding_range.start()),
        binding_seen: false,
    };
    module_fold(&mut uses, body).ok()?;
    uses.binding_seen.then_some((binding_range, value))
}
