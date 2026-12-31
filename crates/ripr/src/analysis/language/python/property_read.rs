//! Plain builtin `@property` reads (#15490).
//!
//! A test that asserts a property's value never calls the getter by name:
//! `assert Box([1, 2, 3]).total == 6` reads the attribute, and the builtin
//! `property` runs the getter. This module recognizes only that shape and
//! refuses everything it cannot read statically:
//!
//! - [`property_read_relation`] relates a pytest test that reads
//!   `Cls(...).<name>` or `v.<name>` (with `v` bound once to `Cls(...)`) for
//!   an owner decorated exactly `@property`, where `Cls` reaches the test
//!   through one import of the owner's class from the owner's module. A call,
//!   write or `del` of the attribute, any other use of the class or the bound
//!   local, any other call, and any patch or mock marker refuse the relation.
//! - [`property_read_credit`] credits the relation only when the owner module
//!   declares a plain builtin property (no rebinding of `property`, no
//!   same-name setter, deleter or class attribute, no attribute hooks, no
//!   class-name mention or property store inside the class), the getter is
//!   straight-line with one `return` and the changed line is that return,
//!   and the row-selected strong
//!   assertion is a top-level `assert <read> == <literal>`. Only that credit
//!   lifts the owner's `decorator_indirection` limit (`static_limits.rs`); a
//!   bare `assert v.<name>` or any other shape keeps it.

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::bool_oracle::count_bindings;
use super::fixtures::literal_owner_instance_fixture;
use super::module_constants::visit_exprs_in_statements;
use super::owner_result_field::{
    class_level_binds, dedent, is_literal, names_identifier, plain_identifier, text_of,
};
use super::owners_tests::decorator_names;
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, import_source_module_matches_owner,
    owner_class_locals, submodule_receivers,
};
use super::source_facts::parse_module_result;
use super::{PythonAssertion, PythonFixtureDef, PythonFramework, PythonOwner, PythonTest};
use crate::domain::{OracleStrength, OwnerKind, ProbeFamily};
use rustpython_parser::Mode;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::path::Path;

/// The one decorator spelling this module reads: the builtin name.
const PROPERTY: &str = "property";

/// Test-text markers that can replace the property, the getter or the class,
/// or read the attribute by name.
const TEST_REFUSAL_MARKERS: [&str; 15] = [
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
    "fget",
];

/// Owner-module markers that can replace or intercept an attribute read
/// without naming the class or the property. Code that runs at class
/// definition (a method default such as `marker=exec("total = 6")`) can rebind
/// a class-body name without an attribute store, so namespace-evaluating
/// builtins and frame access refuse too (#15638 review).
const MODULE_REFUSAL_MARKERS: [&str; 21] = [
    "__getattr",
    "__setattr",
    "__delattr",
    "__dict__",
    "__class__",
    "__new__",
    "__init_subclass__",
    "__set_name__",
    "setattr",
    "delattr",
    "vars",
    "metaclass",
    "builtins",
    "import *",
    "exec",
    "eval",
    "compile",
    "globals",
    "locals",
    "_getframe",
    "sys.modules",
];

/// The strong property-read assertion credited for a changed getter line.
#[derive(Clone, Copy, Debug)]
pub(super) struct PropertyReadCredit<'a> {
    pub(super) test: &'a PythonTest,
    pub(super) assertion: &'a PythonAssertion,
}

/// What a test does with the owner's property, when the shape is readable.
#[derive(Debug, Default)]
struct PropertyReads {
    /// Trimmed text of each top-level `assert <read> == <literal>`.
    exact_assertions: Vec<String>,
    /// The construction each property read runs on (#15490).
    constructions: Vec<ConstructionInput>,
}

/// The arguments of one `Cls(...)` a test reads the property of. A text is
/// present only for a literal argument; any other expression is unread.
#[derive(Clone, Debug, Default)]
pub(super) struct ConstructionInput {
    positional: Vec<Option<String>>,
    keywords: Vec<(String, Option<String>)>,
    /// A `**kwargs` expansion hides further arguments.
    opaque: bool,
}

/// The `__init__` parameter that the instance attribute `attr` holds.
#[derive(Clone, Debug)]
pub(super) struct ConstructorParameter {
    /// Position among the arguments after `self`.
    index: usize,
    name: String,
    /// Source text of a literal default.
    default: Option<String>,
}

impl ConstructorParameter {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// The argument `call` passes for this parameter, when it spells one.
    pub(super) fn argument<'a>(&self, call: &'a ast::ExprCall) -> Option<&'a Expr> {
        call.args.get(self.index).or_else(|| {
            call.keywords
                .iter()
                .find(|keyword| keyword.arg.as_deref() == Some(self.name.as_str()))
                .map(|keyword| &keyword.value)
        })
    }
}

impl ConstructionInput {
    /// The literal text this construction passes for `parameter`, or `None`
    /// when it is not a literal static evidence reads.
    pub(super) fn literal_for<'a>(
        &'a self,
        parameter: &'a ConstructorParameter,
    ) -> Option<&'a str> {
        if let Some((_, value)) = self
            .keywords
            .iter()
            .find(|(name, _)| *name == parameter.name)
        {
            return value.as_deref();
        }
        if self.opaque {
            return None;
        }
        match self.positional.get(parameter.index) {
            Some(value) => value.as_deref(),
            None => parameter.default.as_deref(),
        }
    }
}

/// The constructions behind each property read of every `property_read`
/// related test, or `None` when no test relates that way.
pub(super) fn property_read_constructions(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Vec<ConstructionInput>> {
    let mut inputs = Vec::new();
    let mut related = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation == PythonRelationKind::PropertyRead)
    {
        related = true;
        inputs.extend(property_reads(candidate.test, owner)?.constructions);
    }
    related.then_some(inputs)
}

/// Whether the construction evidence behind a property-membership gap is
/// complete (#15490 review). Every test of a related test file that names the
/// property must be a `property_read` test whose receiver construction was
/// read (a fixture, helper or factory receiver is not), and the class and its
/// module hold no other construction of the class (`cls(...)`,
/// `Class(...)`, `type(self)(...)`). Otherwise some instance the tests read
/// may carry an altered member and the getter's limit stays.
pub(super) fn property_constructions_complete(
    owner: &PythonOwner,
    owner_source: &str,
    all_tests: &[PythonTest],
    candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    let read: Vec<&PythonTest> = candidates
        .iter()
        .filter(|candidate| candidate.relation == PythonRelationKind::PropertyRead)
        .map(|candidate| candidate.test)
        .collect();
    let same = |left: &PythonTest, right: &PythonTest| {
        left.file == right.file
            && left.line == right.line
            && left.qualified_name == right.qualified_name
    };
    !read.is_empty()
        && all_tests
            .iter()
            .filter(|test| read.iter().any(|related| related.file == test.file))
            .filter(|test| names_identifier(&test.body_text, &owner.name))
            .all(|test| read.iter().any(|related| same(related, test)))
        && !class_constructed_outside_tests(owner, owner_source)
}

/// Whether the owner's module builds the class anywhere: `Class(...)`,
/// `cls(...)`, `type(self)(...)` or `self.__class__(...)`. An unparsable
/// source counts as constructing.
fn class_constructed_outside_tests(owner: &PythonOwner, source: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return true;
    };
    let class = owner.class_path.as_str();
    let mut constructed = false;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        constructed |= match call.func.as_ref() {
            Expr::Name(name) => matches!(name.id.as_str(), "cls") || name.id.as_str() == class,
            Expr::Call(inner) => matches!(inner.func.as_ref(),
                Expr::Name(name) if name.id.as_str() == "type"),
            Expr::Attribute(attribute) => attribute.attr.as_str() == "__class__",
            _ => false,
        };
    });
    constructed
}

/// The `__init__` parameter a plain class stores, once and nowhere else
/// rewritten, in `self.<attr>`: `def __init__(self, status): self.attr = status`.
/// Another store of the attribute in the class, a default that is not a
/// literal, or a parameter that is not positional-or-keyword refuses it.
pub(super) fn constructor_parameter(
    owner: &PythonOwner,
    source: &str,
    attr: &str,
) -> Option<ConstructorParameter> {
    class_constructor_parameter(owner, source, &owner.class_path, attr)
}

/// [`constructor_parameter`] for `class_name`, a top-level class of the
/// owner's module.
pub(super) fn class_constructor_parameter(
    owner: &PythonOwner,
    source: &str,
    class_name: &str,
    attr: &str,
) -> Option<ConstructorParameter> {
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return None;
    };
    let class = module.body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    })?;
    let mut stores = 0usize;
    visit_exprs_in_statements(&class.body, &mut |expr| {
        if let Expr::Attribute(attribute) = expr
            && attribute.attr.as_str() == attr
            && attribute.ctx != ExprContext::Load
        {
            stores += 1;
        }
    });
    if stores != 1 {
        return None;
    }
    let init = class.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => Some(function),
        _ => None,
    })?;
    let args = &init.args;
    if args.vararg.is_some() || args.kwarg.is_some() || !args.posonlyargs.is_empty() {
        return None;
    }
    let mut stored = None;
    for stmt in &init.body {
        let Stmt::Assign(assign) = stmt else {
            continue;
        };
        let ([Expr::Attribute(target)], Expr::Name(value)) =
            (assign.targets.as_slice(), assign.value.as_ref())
        else {
            continue;
        };
        if target.attr.as_str() == attr
            && matches!(target.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
        {
            stored = Some(value.id.to_string());
        }
    }
    let stored = stored?;
    // The init parameter must not be rebound before the store.
    // `self.<attr> = <param>` itself counts as a binding of a same-named
    // parameter, so a rebinding is any further one.
    if count_bindings(&init.body, &stored) != usize::from(stored == attr) {
        return None;
    }
    let mut positional = args.args.iter();
    match positional.next() {
        Some(first) if first.def.arg.as_str() == "self" => {}
        _ => return None,
    }
    for (index, arg) in positional.enumerate() {
        if arg.def.arg.as_str() != stored {
            continue;
        }
        let default = match arg.default.as_deref() {
            Some(value) if is_literal(value) => Some(
                text_of(source, ast::Ranged::range(value))?
                    .trim()
                    .to_string(),
            ),
            Some(_) => return None,
            None => None,
        };
        return Some(ConstructorParameter {
            index,
            name: stored,
            default,
        });
    }
    None
}

fn construction_input(call: &ast::ExprCall, source: &str) -> ConstructionInput {
    let literal = |expr: &Expr| {
        is_literal(expr)
            .then(|| text_of(source, ast::Ranged::range(expr)).map(|text| text.trim().to_string()))
            .flatten()
    };
    let mut input = ConstructionInput::default();
    for argument in &call.args {
        input.positional.push(literal(argument));
    }
    for keyword in &call.keywords {
        match &keyword.arg {
            Some(name) => input
                .keywords
                .push((name.to_string(), literal(&keyword.value))),
            None => input.opaque = true,
        }
    }
    input
}

/// The owner-side gate that needs no source: a method of a top-level plain
/// class without bases, decorated with exactly the bare `property` name, in a
/// module that neither rebinds nor imports that name.
pub(super) fn is_property_owner(owner: &PythonOwner) -> bool {
    owner.owner_kind == Some(OwnerKind::Method)
        && owner.decorators.len() == 1
        && owner
            .decorators
            .first()
            .is_some_and(|name| name == PROPERTY)
        && !owner.unplain_decorators.iter().any(|name| name == PROPERTY)
        && !owner
            .imports
            .iter()
            .any(|import| import.alias == PROPERTY || import.imported == "*")
        && !owner.name.starts_with("__")
        && plain_identifier(&owner.class_path)
        && owner.qualified_name == format!("{}.{}", owner.class_path, owner.name)
        && owner.class_facts.plain
        && owner.class_facts.no_bases
}

/// RIPR-SPEC-0238 R5a: the `property_read` relation.
pub(super) fn property_read_relation(test: &PythonTest, owner: &PythonOwner) -> bool {
    is_property_owner(owner) && property_reads(test, owner).is_some()
}

/// A pytest parameter name the test reads `.<property>` on when ripr cannot tie
/// the parameter to the owner's class (#21864).
pub(super) fn unresolved_property_receiver_label(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    if !is_property_owner(owner) {
        return None;
    }
    for candidate in candidates.iter() {
        let test = candidate.test;
        if property_reads(test, owner).is_some() {
            continue;
        }
        let Some(receiver) = opaque_property_receiver(test, owner) else {
            continue;
        };
        if !receiver.is_empty() {
            return Some(receiver);
        }
    }
    None
}

/// The credit for a changed getter line, or `None` whenever any part of the
/// shape is not statically established.
pub(super) fn property_read_credit<'a>(
    owner: &PythonOwner,
    owner_source: &str,
    line_text: &str,
    focus: &PythonAssertionFocus,
    candidates: &[PythonRelatedCandidate<'a>],
) -> Option<PropertyReadCredit<'a>> {
    if *focus.family() != ProbeFamily::ReturnValue
        || !line_text.trim_start().starts_with("return ")
        || !is_property_owner(owner)
        || !candidates
            .iter()
            .any(|candidate| candidate.relation == PythonRelationKind::PropertyRead)
        || !owner_declares_plain_property(owner, owner_source, line_text)
    {
        return None;
    }
    candidates
        .iter()
        .filter(|candidate| candidate.relation == PythonRelationKind::PropertyRead)
        .find_map(|candidate| {
            let test = candidate.test;
            let reads = property_reads(test, owner)?;
            // Only the assertion the finding's row shows can carry the
            // credit: another strong assertion of the test cannot donate it.
            let selected = select_relevant_assertion(&test.assertions, Some(focus)).assertion()?;
            (selected.oracle_strength == OracleStrength::Strong
                && !selected.helper_origin.is_helper()
                && reads
                    .exact_assertions
                    .iter()
                    .any(|text| text == selected.text.trim()))
            .then_some(PropertyReadCredit {
                test,
                assertion: selected,
            })
        })
}

/// Whether the owner module declares the owner as a plain builtin property:
/// the class is bound once, has no bases, keywords or decorators, is not
/// named anywhere else in the module, binds the owner name once (no
/// `@<name>.setter` / `.deleter` / `.getter` sibling or class attribute of
/// that name), and the module never spells `property` except as the bare
/// decorator line. The getter runs straight through to its one `return`,
/// and `line_text` is that return: a change under a branch, or to a line
/// before the return, may not reach the read the test compares.
pub(super) fn owner_declares_plain_property(
    owner: &PythonOwner,
    source: &str,
    line_text: &str,
) -> bool {
    // Python folds identifiers by NFKC: every letter must have one spelling.
    if !source.chars().all(crate::analysis::folds_to_itself)
        || MODULE_REFUSAL_MARKERS
            .iter()
            .any(|marker| source.contains(marker))
        || names_identifier(source, "type")
        || source
            .lines()
            .any(|line| names_identifier(line, PROPERTY) && line.trim() != "@property")
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let class_name = owner.class_path.as_str();
    let mut classes = module.body.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    });
    let (Some(class), None) = (classes.next(), classes.next()) else {
        return false;
    };
    if count_bindings(&module.body, class_name) != 1
        || count_bindings(&module.body, PROPERTY) != 0
        || !class.bases.is_empty()
        || !class.keywords.is_empty()
        || !class.decorator_list.is_empty()
    {
        return false;
    }
    let (Some(before), Some(after)) = (
        source.get(..usize::from(class.range.start())),
        source.get(usize::from(class.range.end())..),
    ) else {
        return false;
    };
    if names_identifier(before, class_name) || names_identifier(after, class_name) {
        return false;
    }
    let plain_statement = |stmt: &Stmt| match stmt {
        Stmt::FunctionDef(_) => true,
        Stmt::Assign(assign) => matches!(assign.value.as_ref(), Expr::Constant(_)),
        Stmt::AnnAssign(assign) => assign
            .value
            .as_deref()
            .is_none_or(|value| matches!(value, Expr::Constant(_))),
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
        Stmt::Pass(_) => true,
        _ => false,
    };
    if !class.body.iter().all(plain_statement)
        || class
            .body
            .iter()
            .filter(|stmt| class_level_binds(stmt, &owner.name))
            .count()
            != 1
    {
        return false;
    }
    // No decorator in the class may name the owner (`@total.setter def
    // set_total`), and the owner's one decorator is the bare builtin name.
    let mut getter = None;
    for stmt in &class.body {
        let Stmt::FunctionDef(function) = stmt else {
            continue;
        };
        if function.name.as_str() == "__getattribute__" || function.name.as_str() == "__getattr__" {
            return false;
        }
        for decorator in &function.decorator_list {
            let Some(text) = text_of(source, ast::Ranged::range(decorator)) else {
                return false;
            };
            if names_identifier(text, &owner.name) {
                return false;
            }
        }
        if function.name.as_str() == owner.name {
            getter = Some(function);
        }
    }
    let Some(getter) = getter else {
        return false;
    };
    if !matches!(getter.decorator_list.as_slice(),
        [Expr::Name(name)] if name.id.as_str() == PROPERTY)
    {
        return false;
    }
    // Nothing in the class names the class (`Box.total = 6` in `__init__`)
    // or stores or deletes the property (`self.total = 0`, `del self.total`):
    // either can replace what the read runs.
    let class_mentions = class.body.iter().any(|stmt| {
        text_of(source, ast::Ranged::range(stmt))
            .is_none_or(|text| names_identifier(text, class_name))
    });
    let mut property_stores = 0usize;
    visit_exprs_in_statements(&class.body, &mut |expr| {
        if let Expr::Attribute(attribute) = expr
            && attribute.attr.as_str() == owner.name
            && attribute.ctx != ExprContext::Load
        {
            property_stores += 1;
        }
    });
    if class_mentions || property_stores != 0 {
        return false;
    }
    straight_line_getter_returns(getter, source, line_text)
}

/// Whether the getter body is an optional docstring, simple statements and
/// one final `return`, and `line_text` is that return's only line, written
/// once in the getter.
fn straight_line_getter_returns(
    getter: &ast::StmtFunctionDef,
    source: &str,
    line_text: &str,
) -> bool {
    let Some((Stmt::Return(ret), before)) = getter.body.split_last() else {
        return false;
    };
    let simple = |stmt: &Stmt| match stmt {
        Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::Pass(_) => true,
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
        _ => false,
    };
    if !before.iter().all(simple) {
        return false;
    }
    // One straight path through the getter: a conditional expression,
    // `and`/`or`, a comprehension, a lambda or a walrus can pick the changed
    // operand only on inputs the test's read never takes.
    let mut branching = 0usize;
    visit_exprs_in_statements(&getter.body, &mut |expr| {
        if matches!(
            expr,
            Expr::IfExp(_)
                | Expr::BoolOp(_)
                | Expr::ListComp(_)
                | Expr::SetComp(_)
                | Expr::DictComp(_)
                | Expr::GeneratorExp(_)
                | Expr::Lambda(_)
                | Expr::NamedExpr(_)
        ) {
            branching += 1;
        }
    });
    if branching != 0 {
        return false;
    }
    let (Some(return_text), Some(getter_text)) =
        (text_of(source, ret.range), text_of(source, getter.range))
    else {
        return false;
    };
    let changed = line_text.trim();
    !return_text.contains('\n')
        && return_text.trim() == changed
        && getter_text
            .lines()
            .filter(|line| line.trim() == changed)
            .count()
            == 1
}

/// Only `@pytest.mark.parametrize` may wrap a readable property-read test.
fn is_pytest_parametrize_decorator(decorator: &str) -> bool {
    decorator == "parametrize"
        || decorator.ends_with(".parametrize")
        || decorator.ends_with("mark.parametrize")
}

fn property_read_decorators_allowed(decorators: &[String]) -> bool {
    decorators
        .iter()
        .all(|decorator| is_pytest_parametrize_decorator(decorator))
}

/// Drop module-qualified spellings whose receiver alias is rebound or shared.
fn property_read_class_locals(test: &PythonTest, owner: &PythonOwner, class: &str) -> Vec<String> {
    owner_class_locals(test, owner, class)
        .into_iter()
        .filter(|local| {
            let alias = local
                .split_once('.')
                .map_or(local.as_str(), |(alias, _)| alias);
            import_alias_is_unique(test, alias)
        })
        .collect()
}

fn import_alias_is_unique(test: &PythonTest, alias: &str) -> bool {
    let mut same = test.imports.iter().filter(|import| import.alias == alias);
    let Some(first) = same.next() else {
        return false;
    };
    same.next().is_none()
        && !test.imports.iter().any(|other| {
            other.alias == first.alias
                && (other.imported != first.imported || other.source_module != first.source_module)
        })
}

/// Class spellings readable from a fixture definition's imports.
fn fixture_class_locals(def: &PythonFixtureDef, owner: &PythonOwner, class: &str) -> Vec<String> {
    let mut locals = Vec::new();
    let imports = def
        .imports
        .iter()
        .chain(def.scope_imports.iter().map(|(_, import)| import));
    for import in imports {
        if import.imported == class
            && !import.alias.is_empty()
            && !locals.contains(&import.alias)
            && import_source_module_matches_owner(import, owner, &def.file)
        {
            locals.push(import.alias.clone());
        }
        for receiver in submodule_receivers(import, owner, &def.file) {
            let qualified = format!("{receiver}.{class}");
            if !locals.contains(&qualified) {
                locals.push(qualified);
            }
        }
    }
    locals
}

/// The test's reads of the owner property, when every use of the attribute,
/// the class and the bound locals is one this module reads; `None` refuses
/// the test.
fn property_reads(test: &PythonTest, owner: &PythonOwner) -> Option<PropertyReads> {
    if test.framework != PythonFramework::Pytest
        || !property_read_decorators_allowed(&test.decorators)
        || test.qualified_name != test.name
        || !test.body_text.chars().all(crate::analysis::folds_to_itself)
        || !names_identifier(&test.body_text, &owner.name)
        || TEST_REFUSAL_MARKERS
            .iter()
            .any(|marker| test.body_text.contains(marker))
    {
        return None;
    }
    let class = owner.class_path.as_str();
    if !property_read_parameters_allowed(test, owner, class) {
        return None;
    }
    let rebinding = &test.constant_rebinding;
    if rebinding.rebinds(class)
        || rebinding.module_opaque
        || rebinding.assigns_attribute(class)
        || rebinding.assigns_attribute(&owner.name)
        || rebinding.assigns_dunder_attribute()
        || rebinding.implicit_reach
        || rebinding.header_reach
        || rebinding.fixture_substitution
        || super::test_activation::activation_control(test).is_some()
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
    if !property_read_decorators_allowed(&decorator_names(&function.decorator_list)) {
        return None;
    }
    let body = &function.body;
    let body_class_locals = property_read_class_locals(test, owner, class);
    if !body.iter().all(|stmt| {
        matches!(
            stmt,
            Stmt::Assign(_) | Stmt::Expr(_) | Stmt::Assert(_) | Stmt::Pass(_)
        )
    }) {
        return None;
    }
    let mut bindings: Vec<String> = Vec::new();
    let mut binding_inputs: Vec<(String, ConstructionInput)> = Vec::new();
    for fixture in &test.fixtures {
        if !literal_owner_instance_fixture(test, owner, fixture) {
            continue;
        }
        if bindings.contains(fixture) {
            return None;
        }
        let input = fixture_return_construction(test, owner, fixture, class)?;
        bindings.push(fixture.clone());
        binding_inputs.push((fixture.clone(), input));
    }
    for stmt in body {
        let Stmt::Assign(assign) = stmt else {
            continue;
        };
        if !is_class_construction(&assign.value, &body_class_locals) {
            continue;
        }
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        let name = target.id.to_string();
        if bindings.contains(&name) || count_bindings(body, &name) != 1 {
            return None;
        }
        if let Expr::Call(call) = assign.value.as_ref() {
            binding_inputs.push((name.clone(), construction_input(call, &source)));
        }
        bindings.push(name);
    }
    if bindings.is_empty() && body_class_locals.is_empty() {
        return None;
    }
    let mut uses = PropertyUses::default();
    visit_exprs_in_statements(body, &mut |expr| {
        uses.record(expr, class, &body_class_locals, &owner.name, &bindings);
    });
    if uses.refused || uses.reads == 0 || uses.binding_loads != uses.binding_reads {
        return None;
    }
    let exact_assertions = body
        .iter()
        .filter_map(|stmt| {
            exact_read_assertion(stmt, &body_class_locals, &owner.name, &bindings, test)
        })
        .filter_map(|stmt| text_of(&source, ast::Ranged::range(stmt)))
        .map(|text| text.trim().to_string())
        .collect();
    let mut constructions = Vec::new();
    visit_exprs_in_statements(body, &mut |expr| {
        let Expr::Attribute(attribute) = expr else {
            return;
        };
        if !is_property_read(expr, &body_class_locals, &owner.name, &bindings) {
            return;
        }
        match attribute.value.as_ref() {
            Expr::Call(call) => constructions.push(construction_input(call, &source)),
            Expr::Name(local) => constructions.extend(
                binding_inputs
                    .iter()
                    .filter(|(name, _)| name == local.id.as_str())
                    .map(|(_, input)| input.clone()),
            ),
            _ => {}
        }
    });
    Some(PropertyReads {
        exact_assertions,
        constructions,
    })
}

/// `Box(...)` or `m.Box(...)` when `class_locals` names those spellings.
fn is_class_construction(expr: &Expr, class_locals: &[String]) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    match call.func.as_ref() {
        Expr::Name(name) => class_locals
            .iter()
            .any(|local| local.as_str() == name.id.as_str()),
        Expr::Attribute(attribute) => {
            let qualified = match attribute.value.as_ref() {
                Expr::Name(receiver) => format!("{}.{}", receiver.id, attribute.attr),
                _ => return false,
            };
            class_locals.iter().any(|local| local == &qualified)
        }
        _ => false,
    }
}

fn parametrized_literal_name(expr: &Expr, test: &PythonTest) -> bool {
    let Expr::Name(name) = expr else {
        return false;
    };
    if !test.takes_parametrize_value(name.id.as_str()) {
        return false;
    }
    let cases = match test.parametrize.as_ref() {
        Some(cases) => cases,
        None => return false,
    };
    !cases.cases.is_empty()
        && cases.cases.iter().all(|case| {
            case.get(name.id.as_str())
                .is_some_and(|text| literal_parametrize_value(text))
        })
}

fn literal_parametrize_value(text: &str) -> bool {
    let Ok(Mod::Expression(expression)) =
        rustpython_parser::parse(text.trim(), Mode::Expression, "<parametrize-value>")
    else {
        return false;
    };
    is_literal(&expression.body)
}

fn is_exact_comparator(expr: &Expr, test: &PythonTest) -> bool {
    is_literal(expr) || parametrized_literal_name(expr, test)
}

fn property_read_parameters_allowed(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    if test.parametrized && test.parametrize.is_none() {
        return false;
    }
    let source = dedent(&test.body_text);
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("<python-test-parameters>"), &source)
    else {
        return false;
    };
    let Some(Stmt::FunctionDef(function)) = module.body.first() else {
        return false;
    };
    let args = &function.args;
    let parameters = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string());
    for parameter in parameters {
        if test.takes_parametrize_value(&parameter)
            || literal_owner_instance_fixture(test, owner, &parameter)
        {
            continue;
        }
        return false;
    }
    if args.vararg.is_some() || args.kwarg.is_some() {
        return false;
    }
    for fixture in &test.fixtures {
        if test.takes_parametrize_value(fixture)
            || literal_owner_instance_fixture(test, owner, fixture)
        {
            continue;
        }
        if names_identifier(&test.body_text, fixture) {
            return false;
        }
    }
    let _ = class;
    true
}

fn fixture_return_construction(
    test: &PythonTest,
    owner: &PythonOwner,
    fixture: &str,
    class: &str,
) -> Option<ConstructionInput> {
    if !literal_owner_instance_fixture(test, owner, fixture) {
        return None;
    }
    let def = test.fixture_defs.iter().find(|def| def.name == fixture)?;
    let class_locals = fixture_class_locals(def, owner, class);
    if class_locals.is_empty() {
        return None;
    }
    let source = dedent(&def.body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-fixture-body>"), &source)
    else {
        return None;
    };
    let Stmt::FunctionDef(function) = module.body.first()? else {
        return None;
    };
    let body = match function.body.as_slice() {
        [Stmt::Expr(docstring), rest @ ..]
            if matches!(
                &*docstring.value,
                Expr::Constant(constant) if matches!(constant.value, rustpython_parser::ast::Constant::Str(_))
            ) =>
        {
            rest
        }
        body => body,
    };
    let return_expr = body.iter().find_map(|stmt| match stmt {
        Stmt::Return(returned) => returned.value.as_deref(),
        _ => None,
    })?;
    let Expr::Call(call) = return_expr else {
        return None;
    };
    if !is_class_construction(return_expr, &class_locals)
        && !matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == class)
    {
        return None;
    }
    Some(construction_input(call, &source))
}

/// The receiver a test's property assertion names when the instance cannot be
/// read statically.
fn opaque_property_receiver(test: &PythonTest, owner: &PythonOwner) -> Option<String> {
    if !names_identifier(&test.body_text, &owner.name) {
        return None;
    }
    let source = dedent(&test.body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
    else {
        return None;
    };
    let Stmt::FunctionDef(function) = module.body.first()? else {
        return None;
    };
    for stmt in &function.body {
        let Stmt::Assert(assert) = stmt else {
            continue;
        };
        if assert.msg.is_some() {
            continue;
        }
        let Expr::Compare(compare) = assert.test.as_ref() else {
            continue;
        };
        let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
        else {
            continue;
        };
        for expr in [compare.left.as_ref(), right] {
            let Expr::Attribute(attribute) = expr else {
                continue;
            };
            if attribute.attr.as_str() != owner.name || attribute.ctx != ExprContext::Load {
                continue;
            }
            let Expr::Name(local) = attribute.value.as_ref() else {
                continue;
            };
            let receiver = local.id.to_string();
            if literal_owner_instance_fixture(test, owner, &receiver)
                || test.takes_parametrize_value(&receiver)
            {
                continue;
            }
            if test.fixtures.iter().any(|fixture| fixture == &receiver) {
                return Some(receiver);
            }
        }
    }
    None
}

/// `Cls(...).<name>` or `<binding>.<name>`, loaded.
fn is_property_read(expr: &Expr, class_locals: &[String], name: &str, bindings: &[String]) -> bool {
    let Expr::Attribute(attribute) = expr else {
        return false;
    };
    attribute.attr.as_str() == name
        && attribute.ctx == ExprContext::Load
        && (is_class_construction(&attribute.value, class_locals)
            || matches!(attribute.value.as_ref(),
                Expr::Name(local) if bindings.iter().any(|bound| bound == local.id.as_str())))
}

/// `stmt` when it is `assert <read> == <literal>` (either side), with no
/// message.
fn exact_read_assertion<'a>(
    stmt: &'a Stmt,
    class_locals: &[String],
    name: &str,
    bindings: &[String],
    test: &PythonTest,
) -> Option<&'a Stmt> {
    let Stmt::Assert(assert) = stmt else {
        return None;
    };
    if assert.msg.is_some() {
        return None;
    }
    let Expr::Compare(compare) = assert.test.as_ref() else {
        return None;
    };
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let left = compare.left.as_ref();
    let read = |expr: &Expr| is_property_read(expr, class_locals, name, bindings);
    ((read(left) && is_exact_comparator(right, test))
        || (is_exact_comparator(left, test) && read(right)))
    .then_some(stmt)
}

/// Counts of how the test body uses the property, the class and the bound
/// locals.
#[derive(Default)]
struct PropertyUses {
    refused: bool,
    reads: usize,
    constructions: usize,
    class_loads: usize,
    binding_loads: usize,
    binding_reads: usize,
}

impl PropertyUses {
    fn record(
        &mut self,
        expr: &Expr,
        class: &str,
        class_locals: &[String],
        name: &str,
        bindings: &[String],
    ) {
        match expr {
            // A deferred or rebinding expression can run or bind out of order.
            Expr::Lambda(_)
            | Expr::NamedExpr(_)
            | Expr::ListComp(_)
            | Expr::SetComp(_)
            | Expr::DictComp(_)
            | Expr::GeneratorExp(_)
            | Expr::Await(_)
            | Expr::Yield(_)
            | Expr::YieldFrom(_)
            | Expr::Starred(_) => self.refused = true,
            Expr::Call(call) => {
                // The construction is the only code the test may run: another
                // call could replace the property, and `v.<name>()` calls the
                // getter's result.
                if is_class_construction(expr, class_locals) {
                    self.constructions += 1;
                } else {
                    self.refused = true;
                }
                if let Expr::Attribute(attribute) = call.func.as_ref()
                    && attribute.attr.as_str() == name
                {
                    self.refused = true;
                }
            }
            Expr::Attribute(attribute) if attribute.attr.as_str() == name => {
                if is_property_read(expr, class_locals, name, bindings) {
                    self.reads += 1;
                    if matches!(attribute.value.as_ref(), Expr::Name(_)) {
                        self.binding_reads += 1;
                    }
                } else {
                    // A write, `del`, class access (`Cls.<name>`) or a read
                    // on a receiver this module does not tie to the class.
                    self.refused = true;
                }
            }
            Expr::Name(local) if local.id.as_str() == class => {
                if local.ctx == ExprContext::Load {
                    self.class_loads += 1;
                } else {
                    self.refused = true;
                }
            }
            Expr::Name(local)
                if local.ctx == ExprContext::Load
                    && bindings.iter().any(|bound| bound == local.id.as_str()) =>
            {
                self.binding_loads += 1;
            }
            _ => {}
        }
    }
}
