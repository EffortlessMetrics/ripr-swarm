//! Constructor stores read back through the built instance (#17857).
//!
//! `self.yields = not fast` in `__init__` leaves its value on the instance,
//! and a test reads it there: `lock = Lock()`, `assert lock.yields is True`.
//! The assertion names neither `__init__` nor a token of the changed line, so
//! no other branch credits it, whether the edit is to the store itself or to
//! the default of the parameter the store reads.
//!
//! This pass credits only a store whose value it can compute on both sides
//! of the edit, and only an assertion whose outcome that value flips:
//!
//! - the owner is `__init__` of a plain class without bases, in a module
//!   that cannot intercept or replace an attribute store;
//! - the store is a one-line top-level statement of `__init__`, the only
//!   write of that attribute in `__init__`, with no `return` above it;
//! - the stored expression is a literal, a parameter or `not <parameter>`,
//!   and the test's construction binds that parameter to a literal or leaves
//!   it to a literal default, so the stored value is known before the edit
//!   and after it;
//! - the changed line is that store, or the one-line `def __init__` header
//!   with only default values changed;
//! - a straight-line pytest test binds a local once to `Cls(...)` (or
//!   constructs inline), calls nothing else and touches the instance only
//!   through plain attribute reads up to the assertion, and a strong assertion compares the read
//!   with a literal by `==`, `!=`, `is` or `is not`;
//! - the comparison holds for exactly one of the two stored values.
//!
//! A value the edit does not change (`n=1` -> `n=True`), an assertion both
//! values satisfy (`!= 5`), a parameter the call passes, a later store, a
//! guarded store and an instance the test writes or calls first all keep the
//! prior reading.

use super::assertion_selection::PythonAssertionFocus;
use super::bool_oracle::count_bindings;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::owner_result_field::{
    class_level_binds, dedent, names_identifier, plain_identifier, text_of,
};
use super::related_tests::{PythonRelatedCandidate, owner_class_locals, owner_module_paths};
use super::source_facts::parse_module_result;
use super::{PythonAssertion, PythonFramework, PythonOwner, PythonTest};
use crate::domain::{OracleStrength, OwnerKind};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::path::Path;

const INIT: &str = "__init__";

/// Owner-module text that can intercept, replace or bypass an instance
/// attribute store without naming the attribute.
const MODULE_REFUSAL_MARKERS: [&str; 12] = [
    "__getattr",
    "__setattr",
    "__delattr",
    "__dict__",
    "__class__",
    "__new__",
    "__init_subclass__",
    "__set_name__",
    "__slots__",
    "metaclass",
    "import *",
    "sys.modules",
];

/// Names whose call can write an attribute or a namespace by name.
const DYNAMIC_WRITERS: [&str; 10] = [
    "setattr", "delattr", "vars", "exec", "eval", "compile", "globals", "locals", "type",
    "builtins",
];

/// Test-text markers that can replace the class or write the attribute by
/// name.
const TEST_REFUSAL_MARKERS: [&str; 14] = [
    "patch",
    "mock",
    "Mock",
    "monkeypatch",
    "getattr",
    "setattr",
    "delattr",
    "__",
    "vars",
    "globals",
    "locals",
    "exec",
    "eval",
    "builtins",
];

/// The strong assertion whose outcome the changed constructor store flips.
#[derive(Clone, Copy, Debug)]
pub(super) struct ConstructorStoreCredit<'a> {
    pub(super) test: &'a PythonTest,
    pub(super) assertion: &'a PythonAssertion,
}

/// A value this pass can compare: the scalar literals whose equality and
/// identity Python defines without running code.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    None,
    Bool(bool),
    Int(i64),
    Str(String),
}

impl Value {
    fn of(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Constant(constant) => match &constant.value {
                ast::Constant::None => Some(Self::None),
                ast::Constant::Bool(value) => Some(Self::Bool(*value)),
                ast::Constant::Int(value) => value.to_string().parse().ok().map(Self::Int),
                ast::Constant::Str(value) => Some(Self::Str(value.clone())),
                _ => None,
            },
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::USub => {
                match Self::of(&unary.operand)? {
                    Self::Int(value) => value.checked_neg().map(Self::Int),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Str(value) => !value.is_empty(),
        }
    }

    /// `bool` is an `int`: `True == 1`.
    fn number(&self) -> Option<i64> {
        match self {
            Self::Bool(value) => Some(i64::from(*value)),
            Self::Int(value) => Some(*value),
            Self::None | Self::Str(_) => None,
        }
    }

    /// Python `==` between two of these values.
    fn equals(&self, other: &Self) -> bool {
        match (self.number(), other.number()) {
            (Some(left), Some(right)) => left == right,
            (None, None) => self == other,
            _ => false,
        }
    }
}

/// The expression a store writes, in the forms whose value is computable.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stored {
    Literal(Value),
    Parameter(String),
    NotParameter(String),
}

impl Stored {
    fn of(expr: &Expr) -> Option<Self> {
        if let Some(value) = Value::of(expr) {
            return Some(Self::Literal(value));
        }
        match expr {
            Expr::Name(name) => Some(Self::Parameter(name.id.to_string())),
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => match unary.operand.as_ref() {
                Expr::Name(name) => Some(Self::NotParameter(name.id.to_string())),
                _ => None,
            },
            _ => None,
        }
    }

    fn parameter(&self) -> Option<&str> {
        match self {
            Self::Literal(_) => None,
            Self::Parameter(name) | Self::NotParameter(name) => Some(name),
        }
    }

    fn value(&self, signature: &Signature, call: &ast::ExprCall) -> Option<Value> {
        match self {
            Self::Literal(value) => Some(value.clone()),
            Self::Parameter(name) => signature.bound(name, call),
            Self::NotParameter(name) => signature
                .bound(name, call)
                .map(|value| Value::Bool(!value.truthy())),
        }
    }
}

/// The parameters of `__init__` after the receiver, with literal defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Signature {
    /// Parameters a positional argument can bind, in order.
    positional: Vec<String>,
    /// Every named parameter with its default: `None` when it has none,
    /// `Some(None)` when the default is not a literal this pass compares.
    defaults: Vec<(String, Option<Option<Value>>)>,
}

impl Signature {
    /// `None` when the first parameter is not a plain receiver.
    fn of(args: &ast::Arguments) -> Option<Self> {
        let mut positional: Vec<&ast::ArgWithDefault> =
            args.posonlyargs.iter().chain(&args.args).collect();
        if positional.is_empty() {
            return None;
        }
        let receiver = positional.remove(0);
        if receiver.default.is_some() {
            return None;
        }
        let default = |arg: &ast::ArgWithDefault| {
            (
                arg.def.arg.to_string(),
                arg.default.as_deref().map(Value::of),
            )
        };
        Some(Self {
            positional: positional
                .iter()
                .map(|arg| arg.def.arg.to_string())
                .collect(),
            defaults: positional
                .iter()
                .copied()
                .chain(&args.kwonlyargs)
                .map(default)
                .collect(),
        })
    }

    fn names(&self) -> Vec<&str> {
        self.defaults
            .iter()
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Whether `call` binds every parameter exactly once: no unpacking, no
    /// surplus positional argument, no unknown or repeated keyword, and no
    /// parameter without a default left unbound. Any other call raises
    /// `TypeError` on both sides of the edit.
    fn binds_cleanly(&self, call: &ast::ExprCall) -> bool {
        if call.args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
            || call.args.len() > self.positional.len()
        {
            return false;
        }
        let mut bound: Vec<&str> = self
            .positional
            .iter()
            .take(call.args.len())
            .map(String::as_str)
            .collect();
        for keyword in &call.keywords {
            let Some(name) = keyword.arg.as_ref().map(|name| name.as_str()) else {
                return false;
            };
            if bound.contains(&name) || !self.defaults.iter().any(|(known, _)| known == name) {
                return false;
            }
            bound.push(name);
        }
        self.defaults
            .iter()
            .all(|(name, default)| default.is_some() || bound.contains(&name.as_str()))
    }

    /// The literal `call` binds `parameter` to: a keyword, a positional
    /// argument or the default. `None` when the argument or default is not a
    /// literal, or the call's arguments cannot be counted.
    fn bound(&self, parameter: &str, call: &ast::ExprCall) -> Option<Value> {
        if !self.binds_cleanly(call) {
            return None;
        }
        if let Some(keyword) = call.keywords.iter().find(|keyword| {
            keyword
                .arg
                .as_ref()
                .is_some_and(|name| name.as_str() == parameter)
        }) {
            return Value::of(&keyword.value);
        }
        if let Some(argument) = self
            .positional
            .iter()
            .position(|name| name == parameter)
            .and_then(|index| call.args.get(index))
        {
            return Value::of(argument);
        }
        self.defaults
            .iter()
            .find(|(name, _)| name == parameter)
            .and_then(|(_, default)| default.clone())
            .flatten()
    }
}

/// One store of `__init__` with what it writes before and after the edit.
#[derive(Debug)]
struct StoreChange {
    attr: String,
    /// Names the class body binds (methods, properties, class attributes):
    /// reading one off an instance can run code.
    class_names: Vec<String>,
    old: Stored,
    new: Stored,
    old_signature: Signature,
    new_signature: Signature,
}

/// The credit for a changed constructor store or constructor default, or
/// `None` whenever any part of the shape is not statically established.
pub(super) fn constructor_store_credit<'a>(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    focus: &PythonAssertionFocus,
    candidates: &[PythonRelatedCandidate<'a>],
) -> Option<ConstructorStoreCredit<'a>> {
    if !is_constructor_owner(owner) {
        return None;
    }
    let changes = store_changes(owner, owner_source, line, line_text, old_line_text?)?;
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .find_map(|candidate| {
            let test = candidate.test;
            let flipped = flipped_assertions(test, owner, &changes)?;
            // RIPR-SPEC-0238 rule 4: the credit holds on one strong assertion
            // of the change's family, and names that assertion.
            test.assertions
                .iter()
                .filter(|assertion| focus.admits(assertion))
                .find(|assertion| {
                    assertion.oracle_strength == OracleStrength::Strong
                        && !assertion.helper_origin.is_helper()
                        && flipped.iter().any(|text| text == assertion.text.trim())
                })
                .map(|assertion| ConstructorStoreCredit { test, assertion })
        })
}

/// The owner-side gate that needs no source: an undecorated `__init__` of a
/// top-level plain class without bases.
fn is_constructor_owner(owner: &PythonOwner) -> bool {
    owner.owner_kind == Some(OwnerKind::Method)
        && owner.name == INIT
        && owner.decorators.is_empty()
        && owner.unplain_decorators.is_empty()
        && plain_identifier(&owner.class_path)
        && owner.qualified_name == format!("{}.{INIT}", owner.class_path)
        && owner.class_facts.plain
        && owner.class_facts.no_bases
}

/// The stores the edit changes, when the module, the class and `__init__`
/// are all readable and the changed line is a store or the header.
fn store_changes(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    line_text: &str,
    old_line_text: &str,
) -> Option<Vec<StoreChange>> {
    // Python folds identifiers by NFKC: every letter must have one spelling.
    if !source.chars().all(crate::analysis::folds_to_itself)
        || MODULE_REFUSAL_MARKERS
            .iter()
            .any(|marker| source.contains(marker))
    {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return None;
    };
    let class_name = owner.class_path.as_str();
    let mut classes = module.body.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    });
    let (Some(class), None) = (classes.next(), classes.next()) else {
        return None;
    };
    if count_bindings(&module.body, class_name) != 1
        || !class.bases.is_empty()
        || !class.keywords.is_empty()
        || !class.decorator_list.is_empty()
        || module_may_rewrite_class(&module.body, class_name)
        || import_time_mentions_class(&module.body, class, source)
    {
        return None;
    }
    let plain_statement = |stmt: &Stmt| match stmt {
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::Pass(_) => true,
        Stmt::Assign(assign) => matches!(assign.value.as_ref(), Expr::Constant(_)),
        Stmt::AnnAssign(assign) => assign
            .value
            .as_deref()
            .is_none_or(|value| matches!(value, Expr::Constant(_))),
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
        _ => false,
    };
    if !class.body.iter().all(plain_statement) {
        return None;
    }
    let mut inits = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == INIT => Some(function),
        _ => None,
    });
    let (Some(init), None) = (inits.next(), inits.next()) else {
        return None;
    };
    if !init.decorator_list.is_empty()
        || init.args.vararg.is_some()
        || init.args.kwarg.is_some()
        || count_bindings(&class.body, INIT) != 1
    {
        return None;
    }
    let receiver = init
        .args
        .posonlyargs
        .iter()
        .chain(&init.args.args)
        .next()?
        .def
        .arg
        .as_str();
    let new_signature = Signature::of(&init.args)?;
    let stores: Vec<InitStore<'_>> = init
        .body
        .iter()
        .filter_map(|stmt| InitStore::of(stmt, receiver, source))
        .collect();
    let class_names: Vec<String> = class
        .body
        .iter()
        .flat_map(|stmt| match stmt {
            Stmt::FunctionDef(function) => vec![function.name.to_string()],
            Stmt::AsyncFunctionDef(function) => vec![function.name.to_string()],
            Stmt::Assign(assign) => assign.targets.iter().filter_map(target_name).collect(),
            Stmt::AnnAssign(assign) => target_name(&assign.target).into_iter().collect(),
            _ => Vec::new(),
        })
        .collect();
    let changed = line_text.trim();
    let header_line = line_of(source, usize::from(init.range.start()))?;
    if line == header_line {
        // The header: only default values may differ, so every store keeps
        // its expression and reads the old defaults before the edit.
        let old_signature = header_signature(old_line_text)?;
        if header_signature(changed)? != new_signature
            || old_signature.names() != new_signature.names()
            || old_signature.positional != new_signature.positional
            || old_signature == new_signature
        {
            return None;
        }
        let changes: Vec<StoreChange> = stores
            .iter()
            .filter(|store| store_always_runs(store, init, class, receiver, source))
            .filter_map(|store| {
                let stored = Stored::of(store.value)?;
                Some(StoreChange {
                    attr: store.attr.to_string(),
                    class_names: class_names.clone(),
                    old: stored.clone(),
                    new: stored,
                    old_signature: old_signature.clone(),
                    new_signature: new_signature.clone(),
                })
            })
            .collect();
        return (!changes.is_empty()).then_some(changes);
    }
    // The store itself: the same attribute on both sides of the edit.
    let store = stores
        .iter()
        .find(|store| store.line == line && store.text.trim() == changed)?;
    if !store_always_runs(store, init, class, receiver, source) {
        return None;
    }
    let old_source = old_line_text.trim();
    let Ok(Mod::Module(old_module)) = parse_module_result(&owner.file, old_source) else {
        return None;
    };
    let [old_stmt] = old_module.body.as_slice() else {
        return None;
    };
    let old_store = InitStore::of(old_stmt, receiver, old_source)?;
    if old_store.attr != store.attr {
        return None;
    }
    // The old store read its parameter in the same `__init__`: a rebinding
    // there makes the old value something other than what the call bound.
    let old = Stored::of(old_store.value)?;
    if old
        .parameter()
        .is_some_and(|parameter| !parameter_keeps_its_binding(parameter, init, receiver))
    {
        return None;
    }
    let mut changes = vec![StoreChange {
        attr: store.attr.to_string(),
        class_names: class_names.clone(),
        old,
        new: Stored::of(store.value)?,
        old_signature: new_signature.clone(),
        new_signature: new_signature.clone(),
    }];
    // The stores the edit leaves alone keep one value on both sides. They
    // flip nothing; they let an earlier assertion of the test be read.
    changes.extend(
        stores
            .iter()
            .filter(|other| other.attr != store.attr)
            .filter(|other| store_always_runs(other, init, class, receiver, source))
            .filter_map(|other| {
                let stored = Stored::of(other.value)?;
                Some(StoreChange {
                    attr: other.attr.to_string(),
                    class_names: class_names.clone(),
                    old: stored.clone(),
                    new: stored,
                    old_signature: new_signature.clone(),
                    new_signature: new_signature.clone(),
                })
            }),
    );
    Some(changes)
}

fn target_name(target: &Expr) -> Option<String> {
    match target {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// A one-line top-level `self.<attr> = <value>` of `__init__`.
struct InitStore<'a> {
    attr: &'a str,
    value: &'a Expr,
    text: &'a str,
    line: usize,
    start: usize,
}

impl<'a> InitStore<'a> {
    fn of(stmt: &'a Stmt, receiver: &str, source: &'a str) -> Option<Self> {
        let (target, value, range) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.value.as_ref(), assign.range),
                _ => return None,
            },
            Stmt::AnnAssign(assign) => (
                assign.target.as_ref(),
                assign.value.as_deref()?,
                assign.range,
            ),
            _ => return None,
        };
        let Expr::Attribute(attribute) = target else {
            return None;
        };
        if !matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver) {
            return None;
        }
        let text = text_of(source, range)?;
        let start = usize::from(range.start());
        (!text.contains('\n')).then_some(Self {
            attr: attribute.attr.as_str(),
            value,
            text,
            line: line_of(source, start)?,
            start,
        })
    }
}

/// Whether every construction runs `store` and leaves its value on the
/// instance: no `return` above it, no other write of the attribute in
/// `__init__`, no rebinding of the parameter it reads, no class-level name
/// or decorator that could make the attribute a descriptor, and no use of
/// the receiver in `__init__` beyond plain instance attributes.
fn store_always_runs(
    store: &InitStore<'_>,
    init: &ast::StmtFunctionDef,
    class: &ast::StmtClassDef,
    receiver: &str,
    source: &str,
) -> bool {
    let attr = store.attr;
    let Some(above) = source.get(usize::from(init.range.start())..store.start) else {
        return false;
    };
    if names_identifier(above, "return") || names_identifier(above, "yield") {
        return false;
    }
    if class.body.iter().any(|stmt| class_level_binds(stmt, attr)) {
        return false;
    }
    for stmt in &class.body {
        let decorators = match stmt {
            Stmt::FunctionDef(function) => &function.decorator_list,
            Stmt::AsyncFunctionDef(function) => &function.decorator_list,
            _ => continue,
        };
        for decorator in decorators {
            if text_of(source, ast::Ranged::range(decorator))
                .is_none_or(|text| names_identifier(text, attr))
            {
                return false;
            }
        }
    }
    let writes_of = |statements: &[Stmt]| {
        let mut writes = 0usize;
        visit_exprs_in_statements(statements, &mut |expr| {
            if let Expr::Attribute(attribute) = expr
                && attribute.attr.as_str() == attr
                && attribute.ctx != ExprContext::Load
            {
                writes += 1;
            }
        });
        writes
    };
    if writes_of(&init.body) != 1 {
        return false;
    }
    if let Some(parameter) = Stored::of(store.value).as_ref().and_then(Stored::parameter)
        && !parameter_keeps_its_binding(parameter, init, receiver)
    {
        return false;
    }
    // `__init__` hands its instance to nothing that could write the
    // attribute after the store: it uses the receiver only to read or write
    // plain instance attributes. A method call, a property read or a bare
    // use of the receiver can reach a write this pass does not see.
    let mut receiver_names = 0usize;
    let mut receiver_attributes = 0usize;
    let mut refused = false;
    visit_exprs_in_statements(&init.body, &mut |expr| match expr {
        Expr::Name(name) if name.id.as_str() == receiver => receiver_names += 1,
        Expr::Attribute(attribute)
            if matches!(attribute.value.as_ref(),
                Expr::Name(name) if name.id.as_str() == receiver) =>
        {
            receiver_attributes += 1;
            refused |= class
                .body
                .iter()
                .any(|stmt| class_level_binds(stmt, attribute.attr.as_str()));
        }
        Expr::Call(call)
            if matches!(call.func.as_ref(), Expr::Attribute(attribute)
                if matches!(attribute.value.as_ref(),
                    Expr::Name(name) if name.id.as_str() == receiver)) =>
        {
            refused = true;
        }
        _ => {}
    });
    !refused && receiver_names == receiver_attributes
}

/// Whether `parameter` still holds the value the call bound when a store of
/// `__init__` reads it: `__init__` never rebinds it and has no statement that
/// can bind a name without a store target (a nested scope, an import, a
/// handler, `global`, `del`, `match`). The receiver is not a parameter the
/// call binds.
fn parameter_keeps_its_binding(
    parameter: &str,
    init: &ast::StmtFunctionDef,
    receiver: &str,
) -> bool {
    let mut opaque = parameter == receiver;
    visit_statements(&init.body, &mut |stmt| {
        opaque |= !matches!(
            stmt,
            Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Expr(_)
                | Stmt::Pass(_)
                | Stmt::If(_)
                | Stmt::For(_)
                | Stmt::While(_)
                | Stmt::With(_)
                | Stmt::Raise(_)
                | Stmt::Assert(_)
        );
    });
    visit_exprs_in_statements(&init.body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.id.as_str() == parameter
            && name.ctx != ExprContext::Load
        {
            opaque = true;
        }
    });
    !opaque
}

/// Whether module code may rebind the class, write an attribute on it, hand
/// it to a call, load it for anything but a construction, or name a dynamic
/// writer.
fn module_may_rewrite_class(module: &[Stmt], class_name: &str) -> bool {
    let is_class = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == class_name);
    let mut refused = false;
    // Every load of the class name is the callee of a construction: any
    // other load (`k = Lock`, `[Lock]`, `Lock.attr`) can hand the class to
    // code that writes it under another name.
    let mut loads = 0usize;
    let mut constructions = 0usize;
    visit_exprs_in_statements(module, &mut |expr| match expr {
        Expr::Name(name) => {
            loads += usize::from(name.id.as_str() == class_name);
            if DYNAMIC_WRITERS.contains(&name.id.as_str())
                || (name.id.as_str() == class_name && name.ctx != ExprContext::Load)
            {
                refused = true;
            }
        }
        Expr::Attribute(attribute) => {
            if is_class(&attribute.value) && attribute.ctx != ExprContext::Load {
                refused = true;
            }
        }
        Expr::Call(call) => {
            constructions += usize::from(is_class(&call.func));
            refused |= call.args.iter().any(is_class)
                || call.keywords.iter().any(|keyword| is_class(&keyword.value));
        }
        _ => {}
    });
    refused || loads != constructions
}

/// Whether code that runs when the module is imported names the class
/// outside its own definition: a module-level statement, or the decorators
/// of a module-level function or class. A function body runs only when
/// something calls it, and the credited test calls nothing but the
/// constructor before its assertion.
fn import_time_mentions_class(module: &[Stmt], class: &ast::StmtClassDef, source: &str) -> bool {
    let class_name = class.name.as_str();
    let names =
        |range| text_of(source, range).is_none_or(|text| names_identifier(text, class_name));
    module.iter().any(|stmt| match stmt {
        Stmt::ClassDef(other) if std::ptr::eq(other, class) => false,
        Stmt::FunctionDef(function) => function
            .decorator_list
            .iter()
            .any(|decorator| names(ast::Ranged::range(decorator))),
        Stmt::AsyncFunctionDef(function) => function
            .decorator_list
            .iter()
            .any(|decorator| names(ast::Ranged::range(decorator))),
        Stmt::ClassDef(other) => other
            .decorator_list
            .iter()
            .any(|decorator| names(ast::Ranged::range(decorator))),
        Stmt::Import(_) | Stmt::ImportFrom(_) => false,
        other => names(ast::Ranged::range(other)),
    })
}

/// The signature of a one-line `def __init__(...):` header.
fn header_signature(header: &str) -> Option<Signature> {
    let source = format!("{}\n    pass\n", header.trim());
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-header>"), &source) else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    if function.name.as_str() != INIT
        || function.args.vararg.is_some()
        || function.args.kwarg.is_some()
        || !matches!(function.body.as_slice(), [Stmt::Pass(_)])
    {
        return None;
    }
    Signature::of(&function.args)
}

/// The 1-based line of byte `offset` in `source`.
fn line_of(source: &str, offset: usize) -> Option<usize> {
    Some(source.get(..offset)?.matches('\n').count() + 1)
}

/// Trimmed text of each top-level assertion of `test` whose outcome one of
/// `changes` flips; `None` refuses the test.
fn flipped_assertions(
    test: &PythonTest,
    owner: &PythonOwner,
    changes: &[StoreChange],
) -> Option<Vec<String>> {
    if test.framework != PythonFramework::Pytest
        || !test.decorators.is_empty()
        || !test.fixtures.is_empty()
        || test.parametrized
        || test.qualified_name != test.name
        || !test.body_text.chars().all(crate::analysis::folds_to_itself)
        || TEST_REFUSAL_MARKERS
            .iter()
            .any(|marker| test.body_text.contains(marker))
    {
        return None;
    }
    let class = owner.class_path.as_str();
    // Nothing outside the test body reaches the class or the attribute
    // first: a rebinding, a module-level or sibling-test attribute write, a
    // namespace writer, an autouse fixture, a setup hook or a substitution.
    let rebinding = &test.constant_rebinding;
    if rebinding.rebinds(class)
        || rebinding.module_opaque
        || rebinding.assigns_attribute(class)
        || rebinding.assigns_dunder_attribute()
        || rebinding.implicit_reach
        || rebinding.header_reach
        || rebinding.fixture_substitution
        || super::test_activation::activation_control(test).is_some()
    {
        return None;
    }
    // The class reaches the test through exactly one `from <owner module>
    // import <Class>` under its own name.
    let owner_modules = owner_module_paths(&owner.file);
    let mut class_imports = test
        .imports
        .iter()
        .filter(|import| import.imported == class || import.alias == class);
    let (Some(class_import), None) = (class_imports.next(), class_imports.next()) else {
        return None;
    };
    // Importing any other module can run code that patches the class before
    // the test does: the test file imports the class and, at most, pytest.
    let imports_pytest = |import: &super::PythonImport| {
        import.source_module.is_empty() && import.imported == "pytest" && import.alias == "pytest"
    };
    if test
        .imports
        .iter()
        .any(|import| !std::ptr::eq(import, class_import) && !imports_pytest(import))
    {
        return None;
    }
    if class_import.alias != class
        || class_import.imported != class
        || !owner_modules.contains(&class_import.source_module)
        || !owner_class_locals(test, owner, class)
            .iter()
            .any(|local| local == class)
    {
        return None;
    }
    let source = dedent(&test.body_text);
    if !source.trim_start().starts_with("def ") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
    else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let args = &function.args;
    if !args.posonlyargs.is_empty()
        || !args.args.is_empty()
        || !args.kwonlyargs.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || !function.decorator_list.is_empty()
    {
        return None;
    }
    let body = &function.body;
    let mut flipped = Vec::new();
    for (index, stmt) in body.iter().enumerate() {
        let Some(read) = literal_comparison(stmt, class) else {
            continue;
        };
        let Some(prefix) = body.get(..=index) else {
            continue;
        };
        let class_names = changes
            .first()
            .map_or(&[][..], |change| change.class_names.as_slice());
        let Some(call) = construction_before(prefix, body, &read, class, class_names) else {
            continue;
        };
        // An earlier assertion that already fails before the edit ends the
        // test on both sides: each one must be a literal comparison of a
        // changed attribute on the same instance that holds for the old value.
        let earlier_pass = body.iter().take(index).all(|earlier| {
            if !matches!(earlier, Stmt::Assert(_)) {
                return true;
            }
            literal_comparison(earlier, class).is_some_and(|before| {
                same_instance(before.instance, read.instance)
                    && changes.iter().any(|change| {
                        change.attr == before.attr
                            && change
                                .old
                                .value(&change.old_signature, call)
                                .and_then(|old| before.holds(&old))
                                == Some(true)
                    })
            })
        });
        let flips = earlier_pass
            && changes
                .iter()
                .filter(|change| change.attr == read.attr)
                .filter(|change| !rebinding.assigns_attribute(&change.attr))
                .any(|change| {
                    let old = change.old.value(&change.old_signature, call);
                    let new = change.new.value(&change.new_signature, call);
                    match (old, new) {
                        (Some(old), Some(new)) => read
                            .holds(&old)
                            .zip(read.holds(&new))
                            .is_some_and(|(before, after)| before != after),
                        _ => false,
                    }
                });
        if flips && let Some(text) = text_of(&source, ast::Ranged::range(stmt)) {
            flipped.push(text.trim().to_string());
        }
    }
    Some(flipped)
}

/// Both reads go through the same bound local. An inline `Cls(...)` read
/// builds its own instance, so it shares one with no other read.
fn same_instance(left: &Expr, right: &Expr) -> bool {
    matches!((left, right), (Expr::Name(left), Expr::Name(right)) if left.id == right.id)
}

/// `assert <instance>.<attr> <op> <literal>` (either side).
struct LiteralComparison<'a> {
    instance: &'a Expr,
    attr: &'a str,
    op: ast::CmpOp,
    literal: Value,
}

impl LiteralComparison<'_> {
    /// Whether the assertion passes when the attribute holds `value`.
    /// Identity is read only against `None`, `True` and `False`.
    fn holds(&self, value: &Value) -> Option<bool> {
        let singleton = matches!(self.literal, Value::None | Value::Bool(_));
        match self.op {
            ast::CmpOp::Eq => Some(value.equals(&self.literal)),
            ast::CmpOp::NotEq => Some(!value.equals(&self.literal)),
            ast::CmpOp::Is => singleton.then(|| *value == self.literal),
            ast::CmpOp::IsNot => singleton.then(|| *value != self.literal),
            _ => None,
        }
    }
}

fn literal_comparison<'a>(stmt: &'a Stmt, class: &str) -> Option<LiteralComparison<'a>> {
    let Stmt::Assert(assert) = stmt else {
        return None;
    };
    let Expr::Compare(compare) = assert.test.as_ref() else {
        return None;
    };
    let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let left = compare.left.as_ref();
    let ((instance, attr), literal) =
        match (instance_read(left, class), instance_read(right, class)) {
            (Some(read), None) => (read, Value::of(right)?),
            (None, Some(read)) => (read, Value::of(left)?),
            _ => return None,
        };
    Some(LiteralComparison {
        instance,
        attr,
        op: *op,
        literal,
    })
}

/// `<local>.<attr>` or `Cls(...).<attr>`, loaded: the instance expression
/// and the attribute.
fn instance_read<'a>(expr: &'a Expr, class: &str) -> Option<(&'a Expr, &'a str)> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    let instance = attribute.value.as_ref();
    (attribute.ctx == ExprContext::Load
        && (matches!(instance, Expr::Name(_)) || construction(instance, class).is_some()))
    .then_some((instance, attribute.attr.as_str()))
}

/// `Cls(...)` for the class local.
fn construction<'a>(expr: &'a Expr, class: &str) -> Option<&'a ast::ExprCall> {
    match expr {
        Expr::Call(call) if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == class) => {
            Some(call)
        }
        _ => None,
    }
}

/// The construction whose instance `read` reads, when the statements up to
/// and including the assertion (`prefix`) are straight-line, call nothing but
/// the constructor, name the class only to construct it, and touch the
/// instance only through plain reads of instance attributes: a call, a
/// write, an alias or an argument use could change the attribute before the
/// assertion reads it.
fn construction_before<'a>(
    prefix: &'a [Stmt],
    body: &[Stmt],
    read: &LiteralComparison<'a>,
    class: &str,
    class_names: &[String],
) -> Option<&'a ast::ExprCall> {
    if !prefix.iter().all(|stmt| {
        matches!(
            stmt,
            Stmt::Assign(_) | Stmt::Expr(_) | Stmt::Assert(_) | Stmt::Pass(_)
        )
    }) {
        return None;
    }
    let (call, local) = match read.instance {
        Expr::Name(name) => {
            let local = name.id.as_str();
            let mut bindings = prefix.iter().filter_map(|stmt| match stmt {
                Stmt::Assign(assign)
                    if matches!(assign.targets.as_slice(),
                        [Expr::Name(target)] if target.id.as_str() == local) =>
                {
                    Some(construction(&assign.value, class))
                }
                _ => None,
            });
            let (Some(Some(call)), None) = (bindings.next(), bindings.next()) else {
                return None;
            };
            if local == class || count_bindings(body, local) != 1 {
                return None;
            }
            (call, Some(local))
        }
        instance => (construction(instance, class)?, None),
    };
    let mut class_loads = 0usize;
    let mut constructions = 0usize;
    let mut local_names = 0usize;
    let mut local_reads = 0usize;
    let mut refused = false;
    visit_exprs_in_statements(prefix, &mut |expr| match expr {
        Expr::Name(name) => {
            if name.id.as_str() == class {
                class_loads += 1;
                refused |= name.ctx != ExprContext::Load;
            }
            if Some(name.id.as_str()) == local {
                local_names += 1;
            }
        }
        Expr::Call(call) => {
            // Any other call can run code that reaches the class or the
            // instance (a method, a helper, a patch, `pytest.skip`).
            if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == class) {
                constructions += 1;
            } else {
                refused = true;
            }
        }
        Expr::Attribute(attribute) => {
            let on_local = matches!(attribute.value.as_ref(),
                Expr::Name(name) if Some(name.id.as_str()) == local);
            let on_construction = construction(&attribute.value, class).is_some();
            if on_local || on_construction {
                // A class-level name is a method or a property: reading it
                // can run code.
                let plain = attribute.ctx == ExprContext::Load
                    && !class_names
                        .iter()
                        .any(|name| name == attribute.attr.as_str());
                refused |= !plain;
                local_reads += usize::from(on_local);
            }
        }
        _ => {}
    });
    // The binding itself is the one store of the local; every other use is
    // a plain read.
    let stores = usize::from(local.is_some());
    (!refused && class_loads == constructions && local_names == local_reads + stores)
        .then_some(call)
}
