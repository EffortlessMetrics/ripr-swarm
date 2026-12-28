//! Same-file value helpers a test calls to reach its owner (#15350).
//!
//! A test module often wraps the owner call in a small helper and asserts on
//! what it returns:
//!
//! ```python
//! def parse(input):
//!     from iniconfig._parse import parse_lines
//!     return parse_lines("sample", input.splitlines(True))
//!
//! def test_tokenize(input, expected):
//!     assert parse(input) == expected
//! ```
//!
//! The test's own body never spells `parse_lines(`, so every relation missed
//! it and the change read `no_static_path`. This pass records, for each test,
//! the provable value helpers its body calls, so `related_tests.rs` can relate
//! the test through the helper's body as a reach-only `helper_owner_call`.
//! The relation never carries an oracle: the assertion compares what the
//! helper returns, which is the owner's result only when the helper passes it
//! through unchanged, and nothing here establishes that. So this pass can turn a
//! false `no_static_path` into a weak reading, never into `exposed`.
//!
//! A helper method of the test's own class, called as `self.<name>(...)`, is
//! read the same way (#18924; `collect_method_value_helpers`).
//!
//! A helper qualifies only when it is a module-level, undecorated, synchronous
//! `def` not named `test*`, the only binding of its name anywhere in the file,
//! whose body (after an optional docstring) is straight-line: imports,
//! assignments and expression statements, ending in `return <value>`. Nested
//! scopes, branches, loops, `with`, `try` and `global` refuse, and so does any
//! `yield`, `lambda` or `:=` spelled anywhere in the body text (a deferred or
//! generator call never runs on the helper's return). Code that does not run
//! on a call of the helper is blanked out of its recorded text (an unconsumed
//! generator, a method called on a literal: `eager_body_text`, #19530), and a
//! test's call of the helper inside a lambda nothing invokes is not a call
//! (`calls_helper_eagerly`). A test that binds the
//! helper's name itself (a fixture or a local) does not reach it. The helper's
//! parameters and assignment targets are kept as `local_names`, so a relation
//! never reads `owner(` in the helper as the owner when the helper binds that
//! name itself (`def run(total): return total(1)`).

use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::owners_tests::test_imports;
use super::related_tests::{contains_call_name, is_bare_call_site, text_binds_name};
use super::source_utils::text_for_range;
use super::{PythonImport, PythonTest};
use rustpython_parser::ast::{
    Arguments, Comprehension, Expr, ExprCall, Ranged, Stmt, StmtFunctionDef,
};
use rustpython_parser::text_size::{TextLen, TextRange, TextSize};
use std::path::Path;
use std::sync::Arc;

/// One provable value helper: its name, its body as written and the names
/// its body resolves through imports: the module's imports, each replaced by
/// a helper-local import of the same alias (`from M import owner` inside the
/// helper). A test's own imports never reach the helper, which resolves its
/// globals in its defining module.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonValueHelper {
    pub(super) name: String,
    pub(super) body_text: String,
    pub(super) imports: Vec<PythonImport>,
    /// Every name the helper binds itself: parameters and assignment targets.
    pub(super) local_names: Vec<String>,
    /// The whole `def`, for a function of the module; empty for a method.
    pub(super) definition: String,
}

/// Attach to each test the value helpers its body calls by bare name.
pub(super) fn attach_value_helpers(
    file: &Path,
    source: &str,
    module: &[Stmt],
    module_imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    if tests.is_empty() {
        return;
    }
    let helpers = collect_value_helpers(file, source, module, module_imports);
    let method_helpers = collect_method_value_helpers(file, source, module, module_imports);
    if helpers.is_empty() && method_helpers.is_empty() {
        return;
    }
    let bodies = test_bodies(module);
    for test in tests {
        // Without a parsed body (a nested or twice-defined test) the text
        // reading stands alone.
        let body = bodies
            .iter()
            .find(|(name, _)| *name == test.qualified_name)
            .map(|(_, body)| *body);
        let eagerly = |is_helper_call: &dyn Fn(&ExprCall) -> bool| {
            body.is_none_or(|body| calls_helper_eagerly(body, is_helper_call))
        };
        test.value_helpers = helpers
            .iter()
            .filter(|helper| {
                contains_call_name(&test.body_text, &helper.name)
                    && eagerly(&|call| {
                        matches!(
                            call.func.as_ref(),
                            Expr::Name(name) if name.id.as_str() == helper.name
                        )
                    })
                    && !test.fixtures.contains(&helper.name)
                    && !text_binds_name(&test.body_text, &helper.name)
            })
            .cloned()
            .collect();
        for class in &method_helpers {
            if !class.tests.contains(&test.qualified_name) {
                continue;
            }
            test.value_helpers.extend(
                class
                    .helpers
                    .iter()
                    .filter(|helper| {
                        calls_self_method(&test.body_text, &helper.name)
                            && eagerly(&|call| {
                                matches!(
                                    call.func.as_ref(),
                                    Expr::Attribute(attribute)
                                        if attribute.attr.as_str() == helper.name
                                            && matches!(
                                                attribute.value.as_ref(),
                                                Expr::Name(name) if name.id.as_str() == "self"
                                            )
                                )
                            })
                            && !text_binds_name(&test.body_text, "self")
                            && !test_may_rebind_self(&test.body_text)
                    })
                    .cloned(),
            );
        }
    }
}

/// The value helpers one test class defines as its own methods, and the tests
/// of that class that may call them as `self.<name>(...)`.
struct ClassValueHelpers {
    /// Qualified names (`Class.test_x`) of the class's own test methods whose
    /// receiver parameter is `self`.
    tests: Vec<String>,
    helpers: Vec<Arc<PythonValueHelper>>,
}

/// Method value helpers (#18924): a unittest-style class often wraps the
/// owner call in a helper method and asserts on what it returns:
///
/// ```python
/// class TestCli(unittest.TestCase):
///     def get_params(self, *argv):
///         args = parse_args([None] + list(argv))
///         return slugify_params(args)
///
///     def test_defaults(self):
///         self.assertEqual(self.get_params(), self.default_params)
/// ```
///
/// A method qualifies under the rules of a module-level helper, read on the
/// class body: undecorated, synchronous, not named `test*`, the only binding
/// of its name in the class body, a straight-line body ending in
/// `return <value>`, with `self` as its first parameter and never rebound.
/// A helper that calls a method on `self` is not read (the direct-call rules
/// would take `self.compute(` for a method owner named `compute`).
/// The class is a module-level, undecorated class with no keyword (no
/// `metaclass=`) whose name the module binds once. Because an instance or
/// class attribute of the same name would shadow the method, the helper is
/// refused when the file writes `.<name> =` anywhere, spells `<name>` at the
/// end of a string (`setattr(self, "get_params", ...)`,
/// `patch.object(TestCli, "get_params")`) or passes it as a keyword
/// (`patch.multiple(TestCli, get_params=...)`). A name assembled at run time,
/// a write from another file and a `__getattribute__` hook are not seen. A
/// class another class in the file lists as a base is refused. Only tests defined in that same
/// class body relate: a test run under a subclass that overrides the helper
/// is the subclass's test, not this one. Like every value helper the relation
/// is reach-only.
fn collect_method_value_helpers(
    file: &Path,
    source: &str,
    module: &[Stmt],
    module_imports: &[PythonImport],
) -> Vec<ClassValueHelpers> {
    module
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::ClassDef(class) => Some(class),
            _ => None,
        })
        .filter(|class| {
            class.decorator_list.is_empty()
                && class.keywords.is_empty()
                && super::bool_oracle::count_bindings(module, class.name.as_str()) == 1
                // A subclass may override the helper, and a test of a base
                // that is only collected through its subclasses then runs
                // the override.
                && !super::owners_tests::class_is_listed_as_base(module, class.name.as_str())
        })
        .filter_map(|class| {
            let methods = || {
                class.body.iter().filter_map(|stmt| match stmt {
                    Stmt::FunctionDef(function) if first_parameter_is_self(function) => {
                        Some(function)
                    }
                    _ => None,
                })
            };
            let helpers: Vec<Arc<PythonValueHelper>> = methods()
                .filter(|function| {
                    let name = function.name.as_str();
                    !name.starts_with("test")
                        && function.decorator_list.is_empty()
                        && super::bool_oracle::count_bindings(&class.body, name) == 1
                        && straight_line_return(&function.body)
                        && !attribute_may_be_replaced(source, name)
                })
                .filter_map(|function| {
                    let first = function.body.first()?;
                    let last = function.body.last()?;
                    let body_text = eager_body_text(
                        source,
                        &function.body,
                        TextRange::new(first.range().start(), last.range().end()),
                    );
                    let local_names = local_names(function);
                    let binds_self_once = local_names
                        .iter()
                        .filter(|local| local.as_str() == "self")
                        .count()
                        == 1;
                    (binds_self_once
                        && !calls_a_method_on_self(&body_text)
                        && !body_text.contains("yield")
                        && !body_text.contains("lambda")
                        && !body_text.contains(":="))
                    .then(|| {
                        Arc::new(PythonValueHelper {
                            name: function.name.to_string(),
                            body_text,
                            imports: test_imports(file, module_imports, &function.body),
                            local_names,
                            definition: String::new(),
                        })
                    })
                })
                .collect();
            (!helpers.is_empty()).then(|| ClassValueHelpers {
                // A test may be `async def` (`IsolatedAsyncioTestCase`); the
                // helper it calls is still a synchronous method (#19530).
                tests: class
                    .body
                    .iter()
                    .filter_map(|stmt| match stmt {
                        Stmt::FunctionDef(function) => Some((&function.name, &function.args)),
                        Stmt::AsyncFunctionDef(function) => Some((&function.name, &function.args)),
                        _ => None,
                    })
                    .filter(|(name, args)| {
                        name.as_str().starts_with("test") && first_argument_is_self(args)
                    })
                    .map(|(name, _)| format!("{}.{}", class.name, name))
                    .collect(),
                helpers,
            })
        })
        .collect()
}

fn first_parameter_is_self(function: &StmtFunctionDef) -> bool {
    first_argument_is_self(&function.args)
}

fn first_argument_is_self(args: &Arguments) -> bool {
    args.posonlyargs
        .iter()
        .chain(args.args.iter())
        .next()
        .is_some_and(|arg| arg.def.arg.as_str() == "self")
}

/// Whether the file may rebind attribute `name` on an instance or a class:
/// an attribute write `.name =` (not `==`), or `name` closing a string
/// literal, as the attribute argument of `setattr` or a patch target does.
/// Text only, so it can only refuse.
fn attribute_may_be_replaced(source: &str, name: &str) -> bool {
    let write = format!(".{name}");
    let written = source.match_indices(&write).any(|(idx, _)| {
        let rest = source[idx + write.len()..].trim_start_matches([' ', '\t']);
        (rest.starts_with('=') && !rest.starts_with("=="))
            || [":=", "+=", ":", ","].iter().any(|op| rest.starts_with(op))
    });
    written
        || source.match_indices(name).any(|(idx, _)| {
            let rest = &source[idx + name.len()..];
            let keyword = rest.trim_start_matches([' ', '\t']);
            rest.starts_with(['"', '\''])
                // A keyword that names it: `patch.multiple(Cls, name=...)`,
                // `self.__dict__.update(name=...)`.
                || (keyword.starts_with('=')
                    && !keyword.starts_with("==")
                    && super::static_limits::python_callee_start_has_boundary(source, idx))
        })
}

/// Whether a helper body calls anything on `self` (`self.compute(...)`). The
/// direct-call rules read a method owner by its attribute name on any
/// receiver, and here the receiver is provably the test class, not the
/// owner's class, so such a helper is not read at all.
fn calls_a_method_on_self(body: &str) -> bool {
    body.match_indices("self.").any(|(idx, needle)| {
        let rest = &body[idx + needle.len()..];
        let end = rest
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(rest.len());
        end > 0 && rest[end..].trim_start_matches([' ', '\t']).starts_with('(')
    })
}

/// Whether the test's text may bind `self` again after its receiver
/// parameter: a later `self` token followed by `,`, `:`, `=` (not `==`) or
/// ` in `, as a tuple target, a `lambda` parameter, a loop target or a walrus
/// spells it. A second `def` anywhere refuses too. Text only, so it can only
/// refuse.
fn test_may_rebind_self(body: &str) -> bool {
    if body.matches("def ").count() > 1 {
        return true;
    }
    body.match_indices("self")
        .filter(|(idx, needle)| {
            super::static_limits::python_callee_start_has_boundary(body, *idx)
                && !body[idx + needle.len()..]
                    .starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
        })
        .skip(1)
        .any(|(idx, needle)| {
            let rest = body[idx + needle.len()..].trim_start_matches([' ', '\t']);
            rest.starts_with([',', ':'])
                || (rest.starts_with('=') && !rest.starts_with("=="))
                || rest.starts_with("in ")
        })
}

/// Whether `body` calls `self.<name>(` at a call site that is code, with
/// `self` as the whole receiver (not `other.self.name(` or `myself.name(`).
fn calls_self_method(body: &str, name: &str) -> bool {
    let needle = format!("self.{name}(");
    body.match_indices(&needle)
        .any(|(idx, _)| is_bare_call_site(body, idx))
}

/// Source ranges inside `statements` whose code does not run when the
/// statements do (#19530): the body of a `lambda` nothing here invokes, and a
/// generator expression nothing here consumes.
///
/// A lambda is invoked when it is called on the spot (`(lambda: f())()`) or
/// handed to a callee that applies it: a `raises` or `warns` checker
/// (`assertRaises`, `pytest.raises`, `assertWarns`), `sorted`, `sort`, `max`,
/// `min` or `reduce`. A generator is consumed when it is an argument of a
/// call. `iter`, `map`, `filter`, `zip`, `enumerate` and `reversed` are lazy:
/// they consume a generator, and `map` and `filter` apply a lambda, only when
/// their own result is an argument of another call (`list(map(...))`). A
/// starred or unpacked generator, the iterable of a `for` statement and the
/// iterable of a list, set or dict comprehension are consumed too, directly
/// or through a lazy builtin (`for v in map(lambda n: f(n), xs)`). A generator bound to a name and consumed later is read as
/// unconsumed.
fn deferred_ranges(statements: &[Stmt]) -> Vec<TextRange> {
    fn name_of(func: &Expr) -> Option<&str> {
        match func {
            Expr::Name(name) => Some(name.id.as_str()),
            Expr::Attribute(attribute) => Some(attribute.attr.as_str()),
            _ => None,
        }
    }
    fn is_lazy(func: &Expr) -> bool {
        matches!(
            func,
            Expr::Name(name) if matches!(
                name.id.as_str(),
                "iter" | "map" | "filter" | "zip" | "enumerate" | "reversed"
            )
        )
    }
    fn applies_a_lambda(func: &Expr) -> bool {
        name_of(func).is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            matches!(name, "sorted" | "sort" | "max" | "min" | "reduce")
                || lower.contains("raises")
                || lower.contains("warns")
        })
    }
    /// Mark what a running call reaches among its arguments.
    fn mark(call: &ExprCall, applies: bool, reached: &mut Vec<TextRange>) {
        let arguments = call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value));
        for argument in arguments {
            match argument {
                Expr::GeneratorExp(_) => reached.push(argument.range()),
                Expr::Lambda(_) if applies => reached.push(argument.range()),
                Expr::Call(inner) if is_lazy(&inner.func) => {
                    let applies = matches!(name_of(&inner.func), Some("map" | "filter"));
                    mark(inner, applies, reached);
                }
                _ => {}
            }
        }
    }
    /// Mark an expression that is iterated where it stands: a generator, or
    /// a lazy builtin over one (`for v in map(lambda n: f(n), xs)`).
    fn consume(iterable: &Expr, reached: &mut Vec<TextRange>) {
        match iterable {
            Expr::GeneratorExp(_) => reached.push(iterable.range()),
            Expr::Call(call) if is_lazy(&call.func) => {
                let applies = matches!(name_of(&call.func), Some("map" | "filter"));
                mark(call, applies, reached);
            }
            _ => {}
        }
    }
    /// An eager comprehension iterates each of its iterables.
    fn consume_iterables(generators: &[Comprehension], reached: &mut Vec<TextRange>) {
        for generator in generators {
            consume(&generator.iter, reached);
        }
    }
    let mut reached = Vec::new();
    // A `for` statement iterates its generator, and so does unpacking it.
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::For(stmt) => consume(&stmt.iter, &mut reached),
        Stmt::AsyncFor(stmt) => consume(&stmt.iter, &mut reached),
        Stmt::Assign(assign)
            if assign
                .targets
                .iter()
                .any(|target| matches!(target, Expr::Tuple(_) | Expr::List(_))) =>
        {
            consume(&assign.value, &mut reached);
        }
        _ => {}
    });
    visit_exprs_in_statements(statements, &mut |expr| match expr {
        Expr::Call(call) => {
            if matches!(call.func.as_ref(), Expr::Lambda(_)) {
                reached.push(call.func.range());
            }
            if !is_lazy(&call.func) {
                mark(call, applies_a_lambda(&call.func), &mut reached);
            }
        }
        Expr::Starred(starred) => consume(&starred.value, &mut reached),
        Expr::ListComp(comp) => consume_iterables(&comp.generators, &mut reached),
        Expr::SetComp(comp) => consume_iterables(&comp.generators, &mut reached),
        Expr::DictComp(comp) => consume_iterables(&comp.generators, &mut reached),
        _ => {}
    });
    let mut deferred = Vec::new();
    visit_exprs_in_statements(statements, &mut |expr| match expr {
        Expr::Lambda(lambda) if !reached.contains(&expr.range()) => {
            deferred.push(lambda.body.range());
        }
        Expr::GeneratorExp(_) if !reached.contains(&expr.range()) => {
            deferred.push(expr.range());
        }
        _ => {}
    });
    deferred
}

/// Whether `body` holds a call `is_helper_call` accepts outside every
/// deferred range (#19530): `queue.submit(lambda: run(1))` builds a callback
/// the test may never invoke, so it is not a call of the helper. A call in a
/// lambda's parameter default runs where the lambda is built.
fn calls_helper_eagerly(body: &[Stmt], is_helper_call: &dyn Fn(&ExprCall) -> bool) -> bool {
    let deferred = deferred_ranges(body);
    let mut found = false;
    let mut check = |expr: &Expr| {
        if let Expr::Call(call) = expr
            && is_helper_call(call)
            && !deferred
                .iter()
                .any(|range| range.contains_range(expr.range()))
        {
            found = true;
        }
    };
    visit_exprs_in_statements(body, &mut |expr| {
        check(expr);
        if let Expr::Lambda(lambda) = expr {
            let args = &lambda.args;
            let defaults = args
                .posonlyargs
                .iter()
                .chain(args.args.iter())
                .chain(args.kwonlyargs.iter())
                .filter_map(|arg| arg.default.as_deref());
            for default in defaults {
                walk_expr(default, &mut check);
            }
        }
    });
    found
}

/// The bodies of the file's test functions by qualified name: module-level
/// `name` and one class level `Class.name`, synchronous or `async`. A name
/// defined twice is left out, so its tests keep the text reading alone.
fn test_bodies(module: &[Stmt]) -> Vec<(String, &[Stmt])> {
    fn functions<'a>(prefix: &str, body: &'a [Stmt], out: &mut Vec<(String, &'a [Stmt])>) {
        for stmt in body {
            let (name, suite) = match stmt {
                Stmt::FunctionDef(function) => (&function.name, &function.body),
                Stmt::AsyncFunctionDef(function) => (&function.name, &function.body),
                _ => continue,
            };
            out.push((format!("{prefix}{name}"), suite.as_slice()));
        }
    }
    let mut bodies = Vec::new();
    functions("", module, &mut bodies);
    for stmt in module {
        if let Stmt::ClassDef(class) = stmt {
            functions(&format!("{}.", class.name), &class.body, &mut bodies);
        }
    }
    let names: Vec<String> = bodies.iter().map(|(name, _)| name.clone()).collect();
    bodies.retain(|(name, _)| names.iter().filter(|other| *other == name).count() == 1);
    bodies
}

/// A helper's body text with the code that does not run on a call of the
/// helper blanked out (#19530), so no relation reads a call there: every
/// deferred range (`deferred_ranges`), and the method name of a call whose
/// receiver is a literal (`{"key": 1}.get("key")`, `", ".join(parts)`), which
/// is never a workspace class's method. A name, a call result or a subscript
/// as the receiver is kept.
fn eager_body_text(source: &str, body: &[Stmt], range: TextRange) -> String {
    let mut hidden = deferred_ranges(body);
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Expr::Attribute(attribute) = call.func.as_ref()
            && matches!(
                attribute.value.as_ref(),
                Expr::Dict(_)
                    | Expr::Set(_)
                    | Expr::List(_)
                    | Expr::Tuple(_)
                    | Expr::DictComp(_)
                    | Expr::SetComp(_)
                    | Expr::ListComp(_)
                    | Expr::JoinedStr(_)
                    | Expr::Constant(_)
            )
        {
            let end = attribute.range().end();
            hidden.push(TextRange::new(
                end.checked_sub(attribute.attr.text_len()).unwrap_or(end),
                end,
            ));
        }
    });
    let text = text_for_range(source, range);
    if hidden.is_empty() {
        return text;
    }
    let base = range.start();
    text.char_indices()
        .map(|(offset, ch)| {
            let hide = ch != '\n'
                && TextSize::try_from(offset)
                    .is_ok_and(|offset| hidden.iter().any(|range| range.contains(base + offset)));
            if hide { ' ' } else { ch }
        })
        .collect()
}

fn collect_value_helpers(
    file: &Path,
    source: &str,
    module: &[Stmt],
    module_imports: &[PythonImport],
) -> Vec<Arc<PythonValueHelper>> {
    module
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::FunctionDef(function) => Some(function),
            _ => None,
        })
        .filter(|function| {
            !function.name.as_str().starts_with("test")
                && function.decorator_list.is_empty()
                && super::bool_oracle::count_bindings(module, function.name.as_str()) == 1
                && straight_line_return(&function.body)
        })
        .map(|function| {
            let body_text = function
                .body
                .first()
                .zip(function.body.last())
                .map(|(first, last)| {
                    eager_body_text(
                        source,
                        &function.body,
                        TextRange::new(first.range().start(), last.range().end()),
                    )
                })
                .unwrap_or_default();
            (function, body_text)
        })
        .filter(|(_, body_text)| {
            !body_text.contains("yield")
                && !body_text.contains("lambda")
                && !body_text.contains(":=")
        })
        .map(|(function, body_text)| {
            Arc::new(PythonValueHelper {
                name: function.name.to_string(),
                body_text,
                imports: test_imports(file, module_imports, &function.body),
                local_names: local_names(function),
                definition: source
                    .get(usize::from(function.range().start())..usize::from(function.range().end()))
                    .unwrap_or_default()
                    .to_string(),
            })
        })
        .collect()
}

/// The body is straight-line and ends in `return <value>`.
fn straight_line_return(body: &[Stmt]) -> bool {
    let Some((Stmt::Return(ret), rest)) = body.split_last() else {
        return false;
    };
    ret.value.is_some()
        && rest.iter().all(|stmt| {
            matches!(
                stmt,
                Stmt::Import(_)
                    | Stmt::ImportFrom(_)
                    | Stmt::Assign(_)
                    | Stmt::AnnAssign(_)
                    | Stmt::Expr(_)
            )
        })
}

/// The helper's parameters and the names its assignments bind.
fn local_names(function: &StmtFunctionDef) -> Vec<String> {
    let args = &function.args;
    let mut names: Vec<String> = args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
        .map(|arg| arg.def.arg.to_string())
        .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.to_string()))
        .collect();
    for stmt in &function.body {
        match stmt {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    target_names(target, &mut names);
                }
            }
            Stmt::AnnAssign(assign) => target_names(&assign.target, &mut names),
            _ => {}
        }
    }
    names
}

fn target_names(target: &Expr, names: &mut Vec<String>) {
    match target {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| target_names(elt, names)),
        Expr::List(list) => list.elts.iter().for_each(|elt| target_names(elt, names)),
        Expr::Starred(starred) => target_names(&starred.value, names),
        _ => {}
    }
}
