//! A changed argument of a call that changes nothing the owner's result can
//! carry (#21521).
//!
//! `c = Calc(a=n, logs=[n] * 3)` under a `Calc.__init__` that only stores its
//! parameters builds an object nothing reads, so `assert total(2) == 4`
//! passes before and after an edit of `logs`, on one line or over several.
//!
//! The changed line must lie in one statement of the owner, at any depth
//! outside nested definitions, that is a call by plain or `module.` name,
//! alone or assigned to a local that nothing else in the owner mentions. Both
//! versions make the same call but for the value of some arguments, none of
//! which runs code or raises on one version only ([`values_raise_alike`]).
//!
//! The callee must be read from source, bound once and rewritten nowhere, and
//! be one of:
//!
//! - an undecorated function whose body only binds locals and returns;
//! - a plain class whose `__init__` only stores on `self`;
//! - a plain dataclass without `__post_init__`.
//!
//! Its expressions may hold names, constants, displays, `is` tests, one
//! truth test and `+ - *` with a constant, each only where the two values
//! cannot raise differently or run code of their own. A call, a raise, a
//! mutation, a global or any other statement keeps the existing credit, as
//! does a test that names the callee (it may replace it with a mock).

use super::dataclass_default::plain_dataclass_decorator;
use super::exception_variant::identifier_count;
use super::module_constants::{
    ModuleBindingFacts, body_bound_names, mentions_identifier, visit_exprs_in_statements,
    visit_statements, walk_expr,
};
use super::module_value::ForeignWrites;
use super::related_tests::{PythonRelatedCandidate, owner_module_paths};
use super::result_unread_store::{
    dotted, every_call_passes_numbers, names_in, owner_body, shape, values_raise_alike,
};
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, CmpOp, Expr, Mod, Operator, Ranged, Stmt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A call whose changed argument no result of the owner can carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UnreadArgument {
    /// The callee as written (`x.Calc`).
    callee: String,
    /// Parameters of the owner that must hold a number in every call, or one
    /// version raises.
    numeric: Vec<String>,
}

impl UnreadArgument {
    /// The unread argument on the changed `line` (1-based) of `owner`, or
    /// `None` when the call may do something the owner's result shows.
    /// `imported_inert` is [`imported_callee_is_inert`] for the same line.
    pub(super) fn of(
        source: &str,
        owner: &PythonOwner,
        owners: &[PythonOwner],
        line: usize,
        old_line_text: Option<&str>,
        imported_inert: bool,
    ) -> Option<Self> {
        let call = ChangedCall::of(source, owner, line, old_line_text?)?;
        if !imported_inert {
            let foreign = owners
                .iter()
                .find(|other| other.is_module_owner() && other.file == owner.file)
                .map(|module| &module.foreign_writes);
            if !is_inert(source, &call.callee, &call, &owner.file, foreign) {
                return None;
            }
        }
        Some(Self {
            callee: call.callee,
            numeric: call.numeric,
        })
    }

    /// Whether no related test can see the changed argument: none names the
    /// callee, and each passes the numbers both versions need.
    pub(super) fn unseen_by(
        &self,
        related: &[PythonRelatedCandidate<'_>],
        owner: &PythonOwner,
    ) -> bool {
        let name = self.callee.rsplit('.').next().unwrap_or(&self.callee);
        let names_callee = |test: &PythonTest| {
            mentions_identifier(&test.body_text, name)
                || test
                    .replacing_helpers
                    .iter()
                    .any(|helper| mentions_identifier(helper, name))
        };
        !related.iter().any(|candidate| names_callee(candidate.test))
            && (self.numeric.is_empty() || every_call_passes_numbers(&self.numeric, related, owner))
    }

    /// The missing-check text for a test whose result assertion the changed
    /// argument leaves unchanged.
    pub(super) fn missing_summary(&self, owner: &str) -> String {
        format!(
            "A strong Python oracle reaches `{owner}`, but the changed argument only goes to `{}(...)`, whose result `{owner}` never reads and which changes nothing else, so no assertion on the output of `{owner}` can tell the two versions apart. Check whether that call still does anything, and remove it if not.",
            self.callee
        )
    }
}

/// Whether the call on the changed line runs a callee that its module imports
/// once from one workspace source, and that source shows it inert. `admitted`
/// grants a file the unshadowed-import fact with its foreign-write view.
pub(super) fn imported_callee_is_inert(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    old_line_text: Option<&str>,
    sources: &HashMap<PathBuf, String>,
    admitted: impl Fn(&Path) -> Option<ForeignWrites>,
) -> bool {
    let inert = || -> Option<bool> {
        let call = ChangedCall::of(source, owner, line, old_line_text?)?;
        let (base, attribute) = match call.callee.split_once('.') {
            Some((base, attribute)) if !attribute.contains('.') => (base, Some(attribute)),
            Some(_) => return None,
            None => (call.callee.as_str(), None),
        };
        let mut imports = owner.imports.iter().filter(|import| import.alias == base);
        let (Some(import), None) = (imports.next(), imports.next()) else {
            return None;
        };
        let (module, name) = match attribute {
            Some(name) if import.source_module.is_empty() => (import.imported.clone(), name),
            Some(name) => {
                // `pkg/__init__.py` may bind the submodule's name itself.
                let package_names_it = sources.iter().any(|(file, text)| {
                    owner_module_paths(file).contains(&import.source_module)
                        && mentions_identifier(text, &import.imported)
                });
                if package_names_it {
                    return None;
                }
                (
                    format!("{}.{}", import.source_module, import.imported),
                    name,
                )
            }
            None if import.source_module.is_empty() => return None,
            None => (import.source_module.clone(), import.imported.as_str()),
        };
        let mut defining = sources
            .iter()
            .filter(|(file, _)| owner_module_paths(file).contains(&module));
        let (Some((file, text)), None) = (defining.next(), defining.next()) else {
            return None;
        };
        let bound_once = in_module(source, |module| {
            ModuleBindingFacts::of(source, module).bound_once(base)
        })?;
        if file == &owner.file || !bound_once {
            return None;
        }
        let foreign = admitted(file)?;
        Some(is_inert(text, name, &call, file, Some(&foreign)))
    };
    inert().unwrap_or(false)
}

/// The changed call statement of the owner, read on both versions.
struct ChangedCall {
    callee: String,
    numeric: Vec<String>,
    /// Each changed value keeps its type, so an operator on it raises on both
    /// versions or on neither.
    same_type: bool,
    /// Asking either value for its truth runs no code.
    plain_truth: bool,
}

impl ChangedCall {
    fn of(source: &str, owner: &PythonOwner, line: usize, old_line: &str) -> Option<Self> {
        if owner.start_line == 0
            || line <= owner.start_line
            || line > owner.end_line
            || owner.term_facts.may_yield()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
            )
            || owner
                .decorators
                .iter()
                .any(|name| !matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"))
        {
            return None;
        }
        let lines: Vec<&str> = source
            .lines()
            .skip(owner.start_line - 1)
            .take(owner.end_line - owner.start_line + 1)
            .collect();
        let changed = line - owner.start_line;
        if opens_another_statement(lines.get(changed)?) {
            return None;
        }
        // `if 1:` keeps a method's indentation valid; either form adds one
        // line.
        let head = if lines.first()?.starts_with(char::is_whitespace) {
            "if 1:"
        } else {
            ""
        };
        let new_text = format!("{head}\n{}", lines.join("\n"));
        let new_body = owner_body(&new_text)?;
        let (local, new_call) = call_statement(statement_on(&new_body, &new_text, changed + 1)?)?;
        let mut old_lines = lines.clone();
        *old_lines.get_mut(changed)? = old_line;
        let old_text = format!("{head}\n{}", old_lines.join("\n"));
        let old_body = owner_body(&old_text)?;
        let (old_local, old_call) =
            call_statement(statement_on(&old_body, &old_text, changed + 1)?)?;
        // Nothing but the call's arguments may differ: the text up to its
        // opening bracket and after its closing one is the same.
        let (new_range, old_range) = (new_call.range(), old_call.range());
        if local != old_local
            || new_text.get(..new_call.func.range().end().into())
                != old_text.get(..old_call.func.range().end().into())
            || new_text.get(new_range.end().into()..) != old_text.get(old_range.end().into()..)
        {
            return None;
        }
        let callee = dotted(&new_call.func)?;
        let bound = body_bound_names(&new_body)?;
        let base = callee.split('.').next()?;
        if bound.iter().any(|name| name == base)
            || owner.parameters.iter().any(|p| p.name == base)
            || local.is_some_and(|local| !never_read(&new_body, &new_text, local, new_call))
        {
            return None;
        }
        let mut call = Self {
            callee,
            numeric: Vec::new(),
            same_type: true,
            plain_truth: true,
        };
        let mut changed_arguments = 0usize;
        for (old, new) in argument_pairs(old_call, new_call)? {
            if old_text.get(old.range().start().into()..old.range().end().into())
                == new_text.get(new.range().start().into()..new.range().end().into())
            {
                continue;
            }
            changed_arguments += 1;
            call.numeric.extend(values_raise_alike(old, new)?);
            let same_type = shape(old, false)? == shape(new, false)?
                && !may_choose_a_type(old)
                && !may_choose_a_type(new);
            call.same_type &= same_type;
            call.plain_truth &= same_type || (is_builtin_value(old) && is_builtin_value(new));
            // A name only one version reads must be bound whenever the call
            // runs.
            let (mut old_names, mut new_names) = (Vec::new(), Vec::new());
            names_in(old, &mut old_names);
            names_in(new, &mut new_names);
            let is_parameter = |name: &String| owner.parameters.iter().any(|p| &p.name == name);
            if old_names
                .iter()
                .any(|name| !new_names.contains(name) && !is_parameter(name))
                || new_names
                    .iter()
                    .any(|name| !old_names.contains(name) && !is_parameter(name))
            {
                return None;
            }
        }
        let mut deletes = false;
        visit_statements(&new_body, &mut |statement| {
            deletes |= matches!(statement, Stmt::Delete(_));
        });
        if changed_arguments == 0
            || deletes
            || call.numeric.iter().any(|name| {
                bound.contains(name) || !owner.parameters.iter().any(|p| &p.name == name)
            })
        {
            return None;
        }
        Some(call)
    }
}

/// Whether a line shows without a parse that it opens a statement other than
/// a call or an assignment, as most changed lines do.
fn opens_another_statement(line: &str) -> bool {
    let line = line.trim();
    let (word, _) = line.split_once([' ', '(']).unwrap_or((line, ""));
    matches!(
        word,
        "return" | "raise" | "assert" | "while" | "elif" | "with"
    ) || (word == "if" && line.ends_with(':'))
}

/// The arguments of the two calls side by side, when both bind alike.
fn argument_pairs<'a>(
    old: &'a ast::ExprCall,
    new: &'a ast::ExprCall,
) -> Option<Vec<(&'a Expr, &'a Expr)>> {
    let spreads = |call: &ast::ExprCall| {
        call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
            || call.keywords.iter().any(|keyword| keyword.arg.is_none())
    };
    let same_keywords = old.keywords.len() == new.keywords.len()
        && old
            .keywords
            .iter()
            .zip(&new.keywords)
            .all(|(old, new)| old.arg == new.arg);
    if spreads(old) || spreads(new) || old.args.len() != new.args.len() || !same_keywords {
        return None;
    }
    let keywords = old.keywords.iter().zip(&new.keywords);
    Some(
        old.args
            .iter()
            .zip(&new.args)
            .chain(keywords.map(|(old, new)| (&old.value, &new.value)))
            .collect(),
    )
}

/// `f(...)` or `name = f(...)`: the local the statement binds, and the call.
fn call_statement(statement: &Stmt) -> Option<(Option<&str>, &ast::ExprCall)> {
    let (target, value) = match statement {
        Stmt::Expr(stmt) => (None, stmt.value.as_ref()),
        Stmt::Assign(stmt) => match &stmt.targets[..] {
            [target] => (Some(target), stmt.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(stmt) => (Some(stmt.target.as_ref()), stmt.value.as_deref()?),
        _ => return None,
    };
    let Expr::Call(call) = value else {
        return None;
    };
    match target {
        None => Some((None, call)),
        Some(Expr::Name(name)) => Some((Some(name.id.as_str()), call)),
        Some(_) => None,
    }
}

/// The innermost simple statement that spans the 0-based `row` of `text`,
/// entering blocks but no nested `def` or `class`.
fn statement_on<'a>(body: &'a [Stmt], text: &str, row: usize) -> Option<&'a Stmt> {
    let row_of = |offset: usize| {
        text.get(..offset)
            .map(|before| before.matches('\n').count())
    };
    let statement = body.iter().find(|statement| {
        let range = statement.range();
        row_of(range.start().into()).is_some_and(|start| start <= row)
            && row_of(range.end().into()).is_some_and(|end| row <= end)
    })?;
    let blocks: Vec<&[Stmt]> = match statement {
        Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::With(stmt) => vec![&stmt.body],
        Stmt::Try(stmt) => std::iter::once(stmt.body.as_slice())
            .chain(stmt.handlers.iter().map(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                handler.body.as_slice()
            }))
            .chain([stmt.orelse.as_slice(), stmt.finalbody.as_slice()])
            .collect(),
        _ => return Some(statement),
    };
    blocks
        .into_iter()
        .find_map(|block| statement_on(block, text, row))
}

/// Whether every mention of `local` in the owner, strings and comments
/// included, is a plain store or a keyword name of the changed call.
fn never_read(body: &[Stmt], text: &str, local: &str, call: &ast::ExprCall) -> bool {
    let mut opaque = false;
    let mut stores = 0usize;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Name(name) => {
            stores += usize::from(name.id.as_str() == local && name.ctx.is_store());
            opaque |= matches!(
                name.id.as_str(),
                "locals"
                    | "vars"
                    | "globals"
                    | "eval"
                    | "exec"
                    | "dir"
                    | "_getframe"
                    | "currentframe"
            );
        }
        Expr::Attribute(attribute) => {
            opaque |= matches!(attribute.attr.as_str(), "_getframe" | "currentframe");
        }
        _ => {}
    });
    visit_statements(body, &mut |statement| {
        opaque |= matches!(statement, Stmt::AugAssign(stmt)
            if matches!(stmt.target.as_ref(), Expr::Name(name) if name.id.as_str() == local));
    });
    let keywords = call
        .keywords
        .iter()
        .filter(|keyword| keyword.arg.as_deref() == Some(local))
        .count();
    !opaque && identifier_count(text, local) == stores + keywords
}

/// Whether the value's type may turn on its operands' values (`n > 2 and x`).
fn may_choose_a_type(expr: &Expr) -> bool {
    let mut chooses = false;
    walk_expr(expr, &mut |inner| {
        chooses |= matches!(inner, Expr::BoolOp(_) | Expr::IfExp(_));
    });
    chooses
}

/// An expression that always builds a builtin value.
fn is_builtin_value(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(_) | Expr::List(_) | Expr::Tuple(_) | Expr::Dict(_) | Expr::JoinedStr(_)
    )
}

/// Runs `read` over the parsed module, or `None` when it does not parse.
fn in_module<T>(source: &str, read: impl FnOnce(&[Stmt]) -> T) -> Option<T> {
    let module = super::module_parse::parse_module_shared(Path::new("<module>"), source).ok()?;
    match module.as_ref() {
        Mod::Module(module) => Some(read(&module.body)),
        _ => None,
    }
}

/// Whether the module defines `name` once as a function or class whose call
/// leaves nothing behind but its result, and raises alike for both values.
fn is_inert(
    source: &str,
    name: &str,
    call: &ChangedCall,
    file: &Path,
    foreign: Option<&ForeignWrites>,
) -> bool {
    if name.contains('.')
        || foreign.is_some_and(|foreign| foreign.may_rebind(name, file) || foreign.writes_dunder())
    {
        return false;
    }
    in_module(source, |module| defines_inert(source, module, name, call)).unwrap_or(false)
}

fn defines_inert(source: &str, module: &[Stmt], name: &str, call: &ChangedCall) -> bool {
    let Some(definition) = module.iter().find(|statement| match statement {
        Stmt::FunctionDef(function) => function.name.as_str() == name,
        Stmt::ClassDef(class) => class.name.as_str() == name,
        _ => false,
    }) else {
        return false;
    };
    let facts = ModuleBindingFacts::of(source, module);
    if !facts.bound_once(name) || facts.assigns_dunder() {
        return false;
    }
    match definition {
        Stmt::FunctionDef(function) => {
            function.decorator_list.is_empty() && body_is_inert(function, None, call)
        }
        Stmt::ClassDef(class) => class_is_inert(class, module, &facts, call),
        _ => false,
    }
}

/// Whether building the class only stores its arguments on the new object.
fn class_is_inert(
    class: &ast::StmtClassDef,
    module: &[Stmt],
    facts: &ModuleBindingFacts,
    call: &ChangedCall,
) -> bool {
    let plain_bases = class.bases.iter().all(|base| {
        matches!(base, Expr::Name(base) if base.id.as_str() == "object" && facts.unbound("object"))
    });
    if !plain_bases || !class.keywords.is_empty() {
        return false;
    }
    let dataclass = match &class.decorator_list[..] {
        [] => false,
        [Expr::Call(decorator)] => {
            let constant = decorator.args.is_empty()
                && decorator.keywords.iter().all(|keyword| {
                    keyword.arg.is_some() && matches!(keyword.value, Expr::Constant(_))
                });
            constant && plain_dataclass_decorator(module, std::slice::from_ref(&decorator.func))
        }
        decorators if plain_dataclass_decorator(module, decorators) => true,
        _ => return false,
    };
    let mut init = None;
    let mut fields = Vec::new();
    for member in &class.body {
        match member {
            Stmt::Pass(_) => {}
            Stmt::Expr(stmt) if matches!(*stmt.value, Expr::Constant(_)) => {}
            Stmt::Assign(_) => {}
            Stmt::AnnAssign(stmt) => {
                // `field(...)` is replaced by `@dataclass`; any other call may
                // build a descriptor.
                if let (Expr::Name(name), true) = (
                    stmt.target.as_ref(),
                    stmt.value
                        .as_deref()
                        .is_none_or(|value| !is_dataclass_field(value, module)),
                ) {
                    fields.push(name.id.to_string());
                }
            }
            Stmt::FunctionDef(function) => match function.name.as_str() {
                "__setattr__" | "__new__" | "__del__" | "__post_init__" => return false,
                "__init__" => init = Some(function),
                _ => {}
            },
            Stmt::AsyncFunctionDef(_) => {}
            _ => return false,
        }
    }
    let intercepted = super::local_receivers::intercepted_attributes(&class.body);
    match (init, dataclass) {
        (None, true) => !fields.iter().any(|field| intercepted.contains(field)),
        (Some(init), false) => {
            init.decorator_list.is_empty() && body_is_inert(init, Some(&intercepted), call)
        }
        _ => false,
    }
}

/// `field(...)` or `dataclasses.field(...)` of the standard library.
fn is_dataclass_field(value: &Expr, module: &[Stmt]) -> bool {
    let Expr::Call(call) = value else {
        return false;
    };
    let imports = |from: Option<&str>, name: &str| {
        super::bool_oracle::count_bindings(module, name) == 1
            && module.iter().any(|statement| match (statement, from) {
                (Stmt::ImportFrom(import), Some(from)) => {
                    import.module.as_deref() == Some(from)
                        && import
                            .names
                            .iter()
                            .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
                }
                (Stmt::Import(import), None) => import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == name && alias.asname.is_none()),
                _ => false,
            })
    };
    match dotted(&call.func).as_deref() {
        Some("field") => imports(Some("dataclasses"), "field"),
        Some("dataclasses.field") => imports(None, "dataclasses"),
        _ => false,
    }
}

/// Whether the body only binds locals, returns and, given the attributes a
/// class `intercepts`, stores on its first parameter.
fn body_is_inert(
    function: &ast::StmtFunctionDef,
    intercepts: Option<&[String]>,
    call: &ChangedCall,
) -> bool {
    let args = &function.args;
    let mut parameters: Vec<String> = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .collect();
    let receiver = parameters.first().cloned();
    parameters.extend(
        [&args.vararg, &args.kwarg]
            .into_iter()
            .flatten()
            .map(|arg| arg.arg.to_string()),
    );
    let Some(rebound) = body_bound_names(&function.body) else {
        return false;
    };
    let receiver = match (intercepts, receiver) {
        (Some(intercepted), Some(receiver)) if !rebound.contains(&receiver) => {
            Some((receiver, intercepted))
        }
        (Some(_), _) => return false,
        (None, _) => None,
    };
    let reader = CalleeReader {
        operands: parameters
            .iter()
            .filter(|name| !rebound.contains(name))
            .cloned()
            .collect(),
        receiver,
        call,
    };
    reader.block(&function.body, &mut parameters, false)
}

struct CalleeReader<'a> {
    /// Parameters the body never rebinds.
    operands: Vec<String>,
    /// `self` of an `__init__`, with the attributes whose store runs code.
    receiver: Option<(String, &'a [String])>,
    call: &'a ChangedCall,
}

impl CalleeReader<'_> {
    /// Whether every statement is inert. `bound` holds the names certain to
    /// be bound; `conditional` says the changed value may decide whether the
    /// block runs, so nothing in it may raise or run code at all.
    fn block(&self, body: &[Stmt], bound: &mut Vec<String>, mut conditional: bool) -> bool {
        for statement in body {
            let inert = match statement {
                Stmt::Pass(_) => true,
                Stmt::Expr(stmt) => matches!(*stmt.value, Expr::Constant(_)),
                Stmt::Return(stmt) => stmt.value.as_deref().is_none_or(|value| {
                    // `__init__` must return `None`.
                    self.receiver.is_none() && self.value(value, bound, conditional)
                }),
                Stmt::Assign(stmt) => {
                    self.value(&stmt.value, bound, conditional)
                        && stmt.targets.iter().all(|target| self.store(target, bound))
                }
                Stmt::AnnAssign(stmt) => stmt.value.as_deref().is_some_and(|value| {
                    // Python evaluates the annotation of an attribute.
                    (matches!(*stmt.target, Expr::Name(_)) || !conditional)
                        && self.value(value, bound, conditional)
                        && self.store(&stmt.target, bound)
                }),
                Stmt::If(stmt) => {
                    let inert = self.test(&stmt.test, bound, conditional)
                        && self.block(&stmt.body, &mut bound.clone(), true)
                        && self.block(&stmt.orelse, &mut bound.clone(), true);
                    let mut returns = false;
                    visit_statements(std::slice::from_ref(statement), &mut |inner| {
                        returns |= matches!(inner, Stmt::Return(_));
                    });
                    conditional |= returns;
                    inert
                }
                _ => false,
            };
            if !inert {
                return false;
            }
        }
        true
    }

    fn store(&self, target: &Expr, bound: &mut Vec<String>) -> bool {
        match target {
            Expr::Name(name) => {
                bound.push(name.id.to_string());
                true
            }
            Expr::Attribute(attribute) => {
                self.receiver.as_ref().is_some_and(|(name, intercepted)| {
                    matches!(attribute.value.as_ref(), Expr::Name(base) if base.id.as_str() == name)
                        && !(attribute.attr.starts_with("__") && attribute.attr.ends_with("__"))
                        && !intercepted
                            .iter()
                            .any(|other| other == "*" || other == attribute.attr.as_str())
                })
            }
            _ => false,
        }
    }

    /// A condition that raises for neither value and runs no code.
    fn test(&self, expr: &Expr, bound: &[String], conditional: bool) -> bool {
        match expr {
            Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
                self.test(&unary.operand, bound, conditional)
            }
            Expr::Name(name) => {
                !conditional
                    && self.call.plain_truth
                    && self.operands.iter().any(|other| other == name.id.as_str())
            }
            Expr::Compare(_) => self.value(expr, bound, conditional),
            _ => false,
        }
    }

    fn value(&self, expr: &Expr, bound: &[String], conditional: bool) -> bool {
        let all = |parts: &[Expr]| {
            parts
                .iter()
                .all(|part| self.value(part, bound, conditional))
        };
        match expr {
            Expr::Constant(_) => true,
            Expr::Name(name) => bound.iter().any(|other| other == name.id.as_str()),
            Expr::Tuple(tuple) => all(&tuple.elts),
            Expr::List(list) => all(&list.elts),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .all(|key| matches!(key, Some(Expr::Constant(_))))
                    && all(&dict.values)
            }
            Expr::Compare(compare) => {
                compare
                    .ops
                    .iter()
                    .all(|op| matches!(op, CmpOp::Is | CmpOp::IsNot))
                    && self.value(&compare.left, bound, conditional)
                    && all(&compare.comparators)
            }
            // `logs or []`: only the parameter is asked for its truth.
            Expr::BoolOp(operation) => match &operation.values[..] {
                [first @ Expr::Name(_), second] => {
                    self.test(first, bound, conditional) && self.value(second, bound, true)
                }
                _ => false,
            },
            Expr::IfExp(choice) => {
                self.test(&choice.test, bound, conditional)
                    && self.value(&choice.body, bound, true)
                    && self.value(&choice.orelse, bound, true)
            }
            Expr::BinOp(_) => {
                !conditional && self.call.same_type && {
                    let mut names = Vec::new();
                    self.arithmetic(expr, &mut names) && names.len() <= 1
                }
            }
            _ => false,
        }
    }

    /// `+ - *` over one parameter and constants.
    fn arithmetic(&self, expr: &Expr, names: &mut Vec<String>) -> bool {
        match expr {
            Expr::Constant(_) => true,
            Expr::Name(name) => {
                names.push(name.id.to_string());
                self.operands.iter().any(|other| other == name.id.as_str())
            }
            Expr::BinOp(operation) => {
                matches!(operation.op, Operator::Add | Operator::Sub | Operator::Mult)
                    && self.arithmetic(&operation.left, names)
                    && self.arithmetic(&operation.right, names)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
