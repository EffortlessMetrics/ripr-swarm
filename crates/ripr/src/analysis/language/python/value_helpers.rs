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
//! generator call never runs on the helper's return), and so does a generator
//! expression nothing consumes (`holds_an_unconsumed_generator`, #19530). A
//! test's call of the helper that a `lambda` on its line defers is not a call
//! (`calls_outside_a_lambda`). A test that binds the
//! helper's name itself (a fixture or a local) does not reach it. The helper's
//! parameters and assignment targets are kept as `local_names`, so a relation
//! never reads `owner(` in the helper as the owner when the helper binds that
//! name itself (`def run(total): return total(1)`).

use super::owners_tests::test_imports;
use super::related_tests::{is_bare_call_site, text_binds_name};
use super::source_utils::text_for_range;
use super::{PythonImport, PythonTest};
use rustpython_parser::ast::{Arguments, Expr, Ranged, Stmt, StmtFunctionDef};
use rustpython_parser::text_size::TextRange;
use std::path::Path;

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
    for test in tests {
        test.value_helpers = helpers
            .iter()
            .filter(|helper| {
                calls_outside_a_lambda(&test.body_text, &format!("{}(", helper.name))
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
    helpers: Vec<PythonValueHelper>,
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
            let helpers: Vec<PythonValueHelper> = methods()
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
                    let body_text = text_for_range(
                        source,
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
                        && !body_text.contains(":=")
                        && !holds_an_unconsumed_generator(&body_text))
                    .then(|| PythonValueHelper {
                        name: function.name.to_string(),
                        body_text,
                        imports: test_imports(file, module_imports, &function.body),
                        local_names,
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
    calls_outside_a_lambda(body, &format!("self.{name}("))
}

/// Whether `body` has a bare call site of `needle` (`name(` or
/// `self.name(`) that no `lambda` on its line defers (#19530):
/// `queue.submit(lambda: run(1))` builds a callback the test may never
/// invoke, so it is not a call of the helper.
fn calls_outside_a_lambda(body: &str, needle: &str) -> bool {
    body.match_indices(needle).any(|(idx, _)| {
        is_bare_call_site(body, idx) && {
            let line_start = body[..idx].rfind('\n').map_or(0, |at| at + 1);
            !deferred_by_a_lambda(&body[line_start..idx])
        }
    })
}

/// Whether the call that follows `prefix` (its line up to the call) sits in
/// the body of a `lambda` nothing on the line is known to invoke. A lambda
/// whose group closed before the call (`(lambda n: n)(2); run(1)`,
/// `sorted(xs, key=lambda x: x) == run(1)`) or whose body ended at a comma
/// does not hold the call. A lambda handed to a `raises` or `warns` checker
/// (`self.assertRaises(ValueError, lambda: run(1))`, `pytest.raises`,
/// `assertWarns`) or to a builtin that applies its function argument
/// (`LAMBDA_INVOKERS`: `sorted(xs, key=lambda x: run(x))`) is invoked by it,
/// so the call counts.
fn deferred_by_a_lambda(prefix: &str) -> bool {
    /// Spellings before a lambda, lowercased, of a callee that invokes it.
    const LAMBDA_INVOKERS: [&str; 9] = [
        "raises", "warns", "sorted(", "map(", "filter(", "max(", "min(", "reduce(", "sort(",
    ];
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    prefix.match_indices("lambda").any(|(idx, word)| {
        let after = &prefix[idx + word.len()..];
        if prefix[..idx].chars().next_back().is_some_and(is_ident)
            || after.chars().next().is_some_and(is_ident)
        {
            return false;
        }
        let before = prefix[..idx].to_ascii_lowercase();
        if LAMBDA_INVOKERS.iter().any(|name| before.contains(name)) {
            return false;
        }
        let mut depth = 0usize;
        let mut in_body = false;
        for ch in after.chars() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => return false,
                ')' | ']' | '}' => depth -= 1,
                ':' if depth == 0 => in_body = true,
                ',' if depth == 0 && in_body => return false,
                _ => {}
            }
        }
        true
    })
}

/// Whether a straight-line helper body holds a generator expression that
/// nothing consumes (#19530): a comprehension whose innermost open bracket is
/// a `(` that is not a call's (`return (total(n) for n in values)`). Its
/// element expression runs only when something iterates it, so a call there
/// is not reached by calling the helper. A generator passed straight to a
/// call (`sum(total(n) for n in values)`) is read as consumed unless the
/// callee is a lazy builtin (`iter`, `map`, `filter`, `zip`, `enumerate`,
/// `reversed`), and list, set
/// and dict comprehensions run eagerly. A straight-line body has no `for`
/// statement, so every code `for` is a comprehension's.
fn holds_an_unconsumed_generator(body: &str) -> bool {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    body.match_indices("for").any(|(idx, _)| {
        if body[..idx].chars().next_back().is_some_and(is_ident)
            || body[idx + 3..].chars().next().is_some_and(is_ident)
            || super::related_tests::line_prefix_looks_like_comment_or_string(body, idx)
        {
            return false;
        }
        let mut depth = 0usize;
        for (at, ch) in body[..idx].char_indices().rev() {
            match ch {
                ')' | ']' | '}' => depth += 1,
                '(' | '[' | '{' if depth > 0 => depth -= 1,
                '(' => {
                    let before = body[..at].trim_end_matches([' ', '\t']);
                    let word_start = before
                        .char_indices()
                        .rev()
                        .take_while(|(_, prev)| is_ident(*prev))
                        .last()
                        .map_or(before.len(), |(start, _)| start);
                    let word = &before[word_start..];
                    // `return (`, `in (` and the like open a plain group.
                    // A second `(` is a group that is itself an argument
                    // (`list((total(n) for n in v))`). A lazy builtin
                    // (`iter(...)`, `map(...)`) consumes nothing itself.
                    let is_callee = if word.is_empty() {
                        before.ends_with([')', ']', '('])
                    } else {
                        !matches!(
                            word,
                            "return"
                                | "in"
                                | "and"
                                | "or"
                                | "not"
                                | "if"
                                | "else"
                                | "is"
                                | "await"
                                | "iter"
                                | "map"
                                | "filter"
                                | "zip"
                                | "enumerate"
                                | "reversed"
                        )
                    };
                    return !is_callee;
                }
                '[' | '{' => return false,
                _ => {}
            }
        }
        false
    })
}

fn collect_value_helpers(
    file: &Path,
    source: &str,
    module: &[Stmt],
    module_imports: &[PythonImport],
) -> Vec<PythonValueHelper> {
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
                    text_for_range(
                        source,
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
                && !holds_an_unconsumed_generator(body_text)
        })
        .map(|(function, body_text)| PythonValueHelper {
            name: function.name.to_string(),
            body_text,
            imports: test_imports(file, module_imports, &function.body),
            local_names: local_names(function),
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
