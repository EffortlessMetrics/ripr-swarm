//! Fields of a built object that a changed constructor argument does not set.
//!
//! ```python
//! ctx = Context("server")   # was: Context("client")
//! ctx.check_name = False
//! return ctx
//! ```
//!
//! `make().check_name is False` reads the object the changed line builds, but
//! a later line sets that field, so the assertion holds with either argument.
//! The same is true of a field the class fills from another argument or from a
//! constant (`self.size = size`), when the class is in the same file. A
//! `NamedTuple`, a `namedtuple` and a `SimpleNamespace` fill each field from the
//! argument of that name.
//!
//! The argument may be computed (`Total(net=n + 1, tax=2)`) when both versions
//! raise on the same inputs. Where that takes numbers, each test has to pass
//! them ([`FieldsApart::holds_for`]).
//!
//! An assertion earns no credit when it reads only such fields of the result.
//! It has to be a plain comparison of fields and literals, and the test may
//! only bind the result and read its fields. The function may only build the
//! object, set its fields and return it: a call that takes the object may
//! carry the argument on to any field. Anything else keeps the credit.

use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::admission::nested_blocks;
use crate::analysis::language::python::expr_full_name;
use crate::analysis::language::python::rustpython_substrate::{Mode, StringKind, Tok, lexer::lex};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_end, line_for_range_start, text_for_range,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::BTreeSet;
use std::path::Path;

// What a computed argument needs (#23283).
use super::super::bool_oracle::count_bindings;
use super::super::module_constants::body_bound_names;
use super::super::result_unread_store::{expressions_raise_alike, passes_numbers};
use crate::analysis::language::python::PythonTest;

/// The fields of the owner's result that the changed argument leaves alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct FieldsApart {
    owner: String,
    fields: BTreeSet<String>,
    /// Parameters of the owner that must hold a number, or one version raises
    /// alone.
    numeric: Vec<String>,
}

impl FieldsApart {
    /// `None` when the change is not one of a constructor's arguments, or when
    /// no field is known to stay as it was.
    pub(in crate::analysis::language::python) fn of(
        source: &str,
        owner: &PythonOwner,
        line: usize,
        old_line: Option<&str>,
    ) -> Option<Self> {
        let new = parse(source)?;
        let text = SourceText::new(source);
        let function = function_of(&new, &text, owner)?;
        let built = Built::on_line(&function.body, &text, line)?;

        let old_source = with_old_line(source, line, old_line)?;
        let old = parse(&old_source)?;
        let old_text = SourceText::new(&old_source);
        let old_function = function_of(&old, &old_text, owner)?;
        let old_built = Built::on_line(&old_function.body, &old_text, built.line)?;
        let class = built.class()?;
        if old_built.class()? != class || old_built.name != built.name {
            return None;
        }
        let mut numeric = Vec::new();
        let changed = changed_arguments(
            (built.call, source),
            (old_built.call, old_source.as_str()),
            &mut numeric,
        )?;
        if !numeric.is_empty() {
            let bound = body_bound_names(&function.body)?;
            let is_as_passed = |name: &String| {
                owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == *name)
                    && !bound.contains(name)
            };
            if !numeric.iter().all(is_as_passed) {
                return None;
            }
        }

        let mut fields = match built.name {
            Some(name) => fields_set_later(function, source, &built, name)?,
            None => BTreeSet::new(),
        };
        match class_definition(&new, &class) {
            Definition::Elsewhere if is_imported(&new, "types", "SimpleNamespace", &class) => {
                fields.extend(built.call.keywords.iter().filter_map(|keyword| {
                    let name = keyword.arg.as_ref()?.to_string();
                    (!changed.contains(&Argument::Keyword(name.clone()))).then_some(name)
                }));
            }
            Definition::Elsewhere => {}
            Definition::Tuple(names) => {
                fields.extend(ClassFields::record(names).apart_from(&changed)?)
            }
            Definition::Here(definition) => {
                let class = ClassFields::of(definition, &new, source)?;
                let apart = class.apart_from(&changed);
                if fields.iter().any(|field| class.computes(field)) {
                    return None;
                }
                fields.extend(apart?);
            }
            Definition::Unclear => return None,
        }
        (!fields.is_empty()).then(|| Self {
            owner: owner.name.clone(),
            fields,
            numeric,
        })
    }

    /// Whether both versions build the object for every call `test` makes.
    pub(super) fn holds_for(&self, test: &PythonTest, owner: &PythonOwner) -> bool {
        self.numeric.is_empty() || passes_numbers(test, owner, &self.numeric)
    }

    /// Whether `assertion` reads nothing of the result but fields the change
    /// leaves alone.
    pub(super) fn is_all_read_by(&self, assertion: &str, test_body: &str) -> bool {
        let Some(module) = parse(&dedent(assertion)) else {
            return false;
        };
        let [stmt] = module.as_slice() else {
            return false;
        };
        let mut reads = Reads::default();
        let plain = match stmt {
            Stmt::Assert(assert) => reads.take(&assert.test, self),
            // `self.assertEqual(ctx.size, 1)`
            Stmt::Expr(expr) => match expr.value.as_ref() {
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Attribute(method)
                        if method.attr.starts_with("assert")
                            && matches!(method.value.as_ref(), Expr::Name(_)))
                        && call.keywords.is_empty()
                        && call.args.iter().all(|arg| reads.take(arg, self))
                }
                _ => false,
            },
            _ => false,
        };
        plain
            && (reads.direct || !reads.names.is_empty())
            && reads
                .names
                .iter()
                .all(|name| self.only_reads_fields(name, test_body))
    }

    /// Whether the test binds `name` once, to a call of the owner, and then
    /// only reads or sets its fields.
    fn only_reads_fields(&self, name: &str, test_body: &str) -> bool {
        let body = dedent(test_body);
        let Some(module) = parse(&body) else {
            return false;
        };
        let mut bound = 0usize;
        let mut pending = vec![module.as_slice()];
        while let Some(block) = pending.pop() {
            for stmt in block {
                if let Stmt::Assign(assign) = stmt
                    && let [Expr::Name(target)] = assign.targets.as_slice()
                    && target.id.as_str() == name
                    && self.calls_owner(&assign.value)
                {
                    bound += 1;
                }
                match stmt {
                    Stmt::FunctionDef(function) => pending.push(&function.body),
                    Stmt::AsyncFunctionDef(function) => pending.push(&function.body),
                    _ => pending.extend(nested_blocks(stmt)),
                }
            }
        }
        let Some(tokens) = tokens_in(&body, None) else {
            return false;
        };
        let mentions = tokens
            .iter()
            .enumerate()
            .filter(|(at, token)| is_name(token, name) && !after_dot(&tokens, *at));
        let mut others = 0usize;
        for (at, _) in mentions {
            let field = matches!(tokens.get(at + 1), Some(Tok::Dot))
                && !matches!(tokens.get(at + 3), Some(Tok::Lpar));
            others += usize::from(!field);
        }
        bound == 1 && others == 1
    }

    fn calls_owner(&self, value: &Expr) -> bool {
        let value = match value {
            Expr::Await(awaited) => awaited.value.as_ref(),
            value => value,
        };
        match value {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Name(name) => name.id.as_str() == self.owner,
                Expr::Attribute(attribute) => attribute.attr.as_str() == self.owner,
                _ => false,
            },
            _ => false,
        }
    }
}

/// What an assertion reads of the owner's result.
#[derive(Default)]
struct Reads {
    names: BTreeSet<String>,
    direct: bool,
}

impl Reads {
    /// Take in `expr`; `false` when it is more than fields and literals.
    fn take(&mut self, expr: &Expr, apart: &FieldsApart) -> bool {
        match expr {
            Expr::Constant(_) => true,
            Expr::Compare(compare) => {
                self.take(&compare.left, apart)
                    && compare
                        .comparators
                        .iter()
                        .all(|side| self.take(side, apart))
            }
            Expr::BoolOp(all) => all.values.iter().all(|value| self.take(value, apart)),
            Expr::UnaryOp(one) => self.take(&one.operand, apart),
            Expr::Tuple(items) => items.elts.iter().all(|item| self.take(item, apart)),
            Expr::List(items) => items.elts.iter().all(|item| self.take(item, apart)),
            Expr::Attribute(read) if apart.fields.contains(read.attr.as_str()) => {
                match read.value.as_ref() {
                    Expr::Name(name) => {
                        self.names.insert(name.id.to_string());
                        true
                    }
                    value if apart.calls_owner(value) => {
                        self.direct = true;
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }
}

/// `name = Class(...)` or `return Class(...)`, and the block around it.
struct Built<'a> {
    line: usize,
    name: Option<&'a str>,
    call: &'a ast::ExprCall,
    after: &'a [Stmt],
}

impl<'a> Built<'a> {
    fn on_line(body: &'a [Stmt], text: &SourceText<'_>, line: usize) -> Option<Self> {
        let mut pending = vec![body];
        while let Some(block) = pending.pop() {
            for (at, stmt) in block.iter().enumerate() {
                let first = line_for_range_start(text, stmt.range());
                if !(first..=line_for_range_end(text, stmt.range())).contains(&line) {
                    continue;
                }
                let (name, value) = match stmt {
                    Stmt::Assign(assign) => match assign.targets.as_slice() {
                        [Expr::Name(name)] => (Some(name.id.as_str()), assign.value.as_ref()),
                        _ => return None,
                    },
                    Stmt::Return(value) => (None, value.value.as_deref()?),
                    _ => {
                        pending.extend(nested_blocks(stmt));
                        continue;
                    }
                };
                let Expr::Call(call) = value else {
                    return None;
                };
                return Some(Self {
                    line: first,
                    name,
                    call,
                    after: &block[at + 1..],
                });
            }
        }
        None
    }

    /// The class the call names. A lowercase name is a function, whose result
    /// may be anything.
    fn class(&self) -> Option<String> {
        let name = expr_full_name(&self.call.func)?;
        name.rsplit('.')
            .next()?
            .trim_start_matches('_')
            .starts_with(|ch: char| ch.is_uppercase())
            .then_some(name)
    }
}

/// An argument by its place or by its keyword.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Argument {
    Place(usize),
    Keyword(String),
}

/// The arguments whose text differs. `None` for a `*` or `**` argument, and
/// for a changed argument on which one version may raise alone. The names that
/// must hold a number for that go to `numeric`.
fn changed_arguments(
    new: (&ast::ExprCall, &str),
    old: (&ast::ExprCall, &str),
    numeric: &mut Vec<String>,
) -> Option<BTreeSet<Argument>> {
    let read = |(call, source): (&ast::ExprCall, &str)| {
        let mut all = Vec::new();
        for (at, arg) in call.args.iter().enumerate() {
            if matches!(arg, Expr::Starred(_)) {
                return None;
            }
            all.push((
                Argument::Place(at),
                arg.clone(),
                slice(source, arg.range())?,
            ));
        }
        for keyword in &call.keywords {
            let name = Argument::Keyword(keyword.arg.as_ref()?.to_string());
            let value = keyword.value.clone();
            let said = slice(source, value.range())?;
            all.push((name, value, said));
        }
        Some(all)
    };
    let (new, old) = (read(new)?, read(old)?);
    let mut changed = BTreeSet::new();
    for (one, other) in [(&new, &old), (&old, &new)] {
        for (argument, value, said) in one {
            let before = other.iter().find(|(name, ..)| name == argument);
            if before.is_some_and(|(_, _, text)| text == said) {
                continue;
            }
            match before {
                _ if names_a_value(value) => {}
                Some((_, before, _)) => numeric.extend(expressions_raise_alike(before, value)?),
                None => return None,
            }
            changed.insert(match argument {
                Argument::Place(at) => Argument::Place(*at),
                Argument::Keyword(name) => Argument::Keyword(name.clone()),
            });
        }
    }
    (!changed.is_empty()).then_some(changed)
}

/// A value that is only named or written out.
fn names_a_value(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::Attribute(read) => names_a_value(&read.value),
        Expr::UnaryOp(one) => matches!(one.operand.as_ref(), Expr::Constant(_)),
        Expr::Tuple(items) => items.elts.iter().all(names_a_value),
        Expr::List(items) => items.elts.iter().all(names_a_value),
        _ => false,
    }
}

/// A text with values written into it, which no value makes raise.
fn fills_a_text(value: &Expr) -> bool {
    match value {
        Expr::JoinedStr(text) => text.values.iter().all(|part| match part {
            Expr::Constant(_) => true,
            Expr::FormattedValue(value) => {
                value.format_spec.is_none() && names_a_value(&value.value)
            }
            _ => false,
        }),
        _ => false,
    }
}

/// The fields that statements after the changed one set, when the function
/// does nothing else with the object than set its fields and return it.
fn fields_set_later(
    function: &ast::StmtFunctionDef,
    source: &str,
    built: &Built<'_>,
    name: &str,
) -> Option<BTreeSet<String>> {
    let is_object = |expr: &Expr| matches!(expr, Expr::Name(read) if read.id.as_str() == name);
    let field_set = |stmt: &Stmt| match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [Expr::Attribute(target)] if is_object(&target.value) => Some(target.attr.to_string()),
            _ => None,
        },
        _ => None,
    };
    let mut known = 0usize;
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::Assign(assign) => {
                    let binds = matches!(assign.targets.as_slice(), [target] if is_object(target));
                    known += usize::from(binds || field_set(stmt).is_some());
                }
                Stmt::Return(value) => {
                    known += usize::from(value.value.as_deref().is_some_and(is_object));
                }
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    let tokens = tokens_in(source, Some(function.range()))?;
    let mentions = tokens
        .iter()
        .enumerate()
        .filter(|(at, token)| is_name(token, name) && !after_dot(&tokens, *at))
        .count();
    (mentions == known).then(|| built.after.iter().filter_map(field_set).collect())
}

enum Definition<'a> {
    Here(&'a ast::StmtClassDef),
    /// `Point = namedtuple("Point", "x y")`, by its fields.
    Tuple(Vec<String>),
    Elsewhere,
    Unclear,
}

/// The class a module defines once at its top level.
fn class_definition<'a>(module: &'a [Stmt], name: &str) -> Definition<'a> {
    let mut found = module.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    });
    match (found.next(), found.next()) {
        (Some(class), None) => Definition::Here(class),
        (None, _) => {
            let binds_here = module.iter().any(|stmt| match stmt {
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .any(|target| matches!(target, Expr::Name(bound) if bound.id.as_str() == name)),
                Stmt::FunctionDef(function) => function.name.as_str() == name,
                _ => false,
            });
            if let Some(names) = named_tuple_fields(module, name) {
                Definition::Tuple(names)
            } else if binds_here {
                Definition::Unclear
            } else {
                Definition::Elsewhere
            }
        }
        (Some(_), Some(_)) => Definition::Unclear,
    }
}

/// The fields of `name = namedtuple("Name", "x y")`, when that is the one
/// binding of the name.
fn named_tuple_fields(module: &[Stmt], name: &str) -> Option<Vec<String>> {
    if count_bindings(module, name) != 1 {
        return None;
    }
    let call = module.iter().find_map(|stmt| match stmt {
        Stmt::Assign(assign) => match (assign.targets.as_slice(), assign.value.as_ref()) {
            ([Expr::Name(target)], Expr::Call(call)) if target.id.as_str() == name => Some(call),
            _ => None,
        },
        _ => None,
    })?;
    let callee = expr_full_name(&call.func)?;
    if !is_imported(module, "collections", "namedtuple", &callee) || !call.keywords.is_empty() {
        return None;
    }
    let text = |expr: &Expr| match expr {
        Expr::Constant(constant) => constant.value.as_str().cloned(),
        _ => None,
    };
    match call.args.as_slice() {
        [_, Expr::List(names)] => names.elts.iter().map(text).collect(),
        [_, Expr::Tuple(names)] => names.elts.iter().map(text).collect(),
        [_, names] => Some(
            text(names)?
                .split([',', ' '])
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect(),
        ),
        _ => None,
    }
}

/// Whether the module spells `member` of the standard module `from` as
/// `written`, by `from types import SimpleNamespace` or `import types`.
fn is_imported(module: &[Stmt], from: &str, member: &str, written: &str) -> bool {
    let bound = |name: &str| count_bindings(module, name) == 1;
    module.iter().any(|stmt| match stmt {
        Stmt::ImportFrom(import) => {
            written == member
                && import.level.is_none_or(|level| level.to_u32() == 0)
                && import
                    .module
                    .as_ref()
                    .is_some_and(|name| name.as_str() == from)
                && import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == member && alias.asname.is_none())
                && bound(member)
        }
        Stmt::Import(import) => {
            written
                .strip_suffix(member)
                .and_then(|rest| rest.strip_suffix('.'))
                == Some(from)
                && import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == from && alias.asname.is_none())
                && bound(from)
        }
        _ => false,
    })
}

/// What a plain class keeps of its constructor's arguments.
struct ClassFields {
    parameters: Vec<String>,
    /// Each field, the names its value reads, and whether the value is only a
    /// name, a literal or a text around one.
    fields: Vec<(String, BTreeSet<String>, bool)>,
    /// Names the class body defines itself, as a property would.
    defines: BTreeSet<String>,
}

impl ClassFields {
    /// A record that keeps each argument in the field of its name.
    fn record(names: Vec<String>) -> Self {
        let fields = names
            .iter()
            .map(|name| (name.clone(), BTreeSet::from([name.clone()]), true))
            .collect();
        Self {
            parameters: names,
            fields,
            defines: BTreeSet::new(),
        }
    }

    fn of(class: &ast::StmtClassDef, module: &[Stmt], source: &str) -> Option<Self> {
        let named_tuple = matches!(class.bases.as_slice(), [base]
            if expr_full_name(base)
                .is_some_and(|base| is_imported(module, "typing", "NamedTuple", &base)));
        let plain_bases = class
            .bases
            .iter()
            .all(|base| matches!(base, Expr::Name(name) if name.id.as_str() == "object"));
        if !(plain_bases || named_tuple) || !class.keywords.is_empty() {
            return None;
        }
        let record = match class.decorator_list.as_slice() {
            [] => named_tuple,
            [decorator] if !named_tuple => {
                let named = match decorator {
                    Expr::Call(call) => expr_full_name(&call.func),
                    named => expr_full_name(named),
                };
                if !matches!(
                    named.as_deref(),
                    Some("dataclass" | "dataclasses.dataclass")
                ) {
                    return None;
                }
                true
            }
            _ => return None,
        };
        let mut defines = BTreeSet::new();
        let mut init = None;
        let mut entries = Vec::new();
        for stmt in &class.body {
            match stmt {
                Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => {
                    init = Some(function);
                }
                Stmt::FunctionDef(function) => {
                    defines.insert(function.name.to_string());
                }
                Stmt::AsyncFunctionDef(function) => {
                    defines.insert(function.name.to_string());
                }
                Stmt::AnnAssign(entry) => {
                    let Expr::Name(name) = entry.target.as_ref() else {
                        return None;
                    };
                    if !entry.value.as_deref().is_none_or(names_a_value) && record {
                        return None;
                    }
                    // A `ClassVar` takes no place among the arguments.
                    let annotation = text_for_range(source, entry.annotation.range());
                    if record
                        && (annotation.contains("ClassVar") || source.contains("ClassVar as "))
                    {
                        return None;
                    }
                    entries.push(name.id.to_string());
                }
                Stmt::Pass(_) | Stmt::Expr(_) => {}
                Stmt::Assign(assign) if !record => {
                    for target in &assign.targets {
                        let Expr::Name(name) = target else {
                            return None;
                        };
                        defines.insert(name.id.to_string());
                    }
                }
                _ => return None,
            }
        }
        let hooks = [
            "__new__",
            "__setattr__",
            "__getattribute__",
            "__post_init__",
        ];
        if hooks.iter().any(|hook| defines.contains(*hook)) {
            return None;
        }
        if record {
            if init.is_some() {
                return None;
            }
            return Some(Self {
                defines,
                ..Self::record(entries)
            });
        }
        let init = init?;
        if !init.decorator_list.is_empty()
            || init.args.vararg.is_some()
            || init.args.kwarg.is_some()
        {
            return None;
        }
        let mut parameters = init
            .args
            .posonlyargs
            .iter()
            .chain(&init.args.args)
            .map(|parameter| parameter.def.arg.to_string());
        let receiver = parameters.next()?;
        let mut parameters: Vec<String> = parameters.collect();
        parameters.extend(
            init.args
                .kwonlyargs
                .iter()
                .map(|parameter| parameter.def.arg.to_string()),
        );
        let mut fields: Vec<(String, BTreeSet<String>, bool)> = Vec::new();
        for stmt in &init.body {
            let (target, value) = match stmt {
                Stmt::Pass(_) => continue,
                Stmt::Expr(text) if matches!(text.value.as_ref(), Expr::Constant(_)) => continue,
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, assign.value.as_ref()),
                    _ => return None,
                },
                Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
                _ => return None,
            };
            let Expr::Attribute(target) = target else {
                return None;
            };
            let on_receiver = matches!(target.value.as_ref(), Expr::Name(name)
                if name.id.as_str() == receiver);
            let reads: BTreeSet<String> = tokens_in(source, Some(value.range()))?
                .into_iter()
                .filter_map(|token| match token {
                    Tok::Name { name } => Some(name),
                    _ => None,
                })
                .collect();
            let field = target.attr.to_string();
            if !on_receiver
                || reads.contains(&receiver)
                || fields.iter().any(|(name, ..)| *name == field)
            {
                return None;
            }
            fields.push((field, reads, names_a_value(value) || fills_a_text(value)));
        }
        Some(Self {
            parameters,
            fields,
            defines,
        })
    }

    /// The fields whose value reads none of the `changed` arguments. `None`
    /// when an argument is not a parameter, or when a changed one is computed
    /// with, which may raise.
    fn apart_from(&self, changed: &BTreeSet<Argument>) -> Option<Vec<String>> {
        let mut names = BTreeSet::new();
        for argument in changed {
            names.insert(match argument {
                Argument::Place(at) => self.parameters.get(*at)?,
                Argument::Keyword(name) => self.parameters.iter().find(|known| *known == name)?,
            });
        }
        let mut apart = Vec::new();
        for (field, reads, plain) in &self.fields {
            if names.iter().any(|name| reads.contains(*name)) {
                if !plain {
                    return None;
                }
            } else if !self.computes(field) {
                apart.push(field.clone());
            }
        }
        Some(apart)
    }

    /// Whether the class body defines `field` itself, as a property does.
    fn computes(&self, field: &str) -> bool {
        self.defines.contains(field)
    }
}

/// The source before the edit, as far as one line tells.
pub(in crate::analysis::language::python) fn with_old_line(
    source: &str,
    line: usize,
    old_line: Option<&str>,
) -> Option<String> {
    let at = line.checked_sub(1)?;
    let mut lines: Vec<&str> = source.lines().collect();
    match old_line {
        Some(old) => *lines.get_mut(at)? = old,
        None => {
            lines.get(at)?;
            lines.remove(at);
        }
    }
    let mut old = lines.join("\n");
    old.push('\n');
    Some(old)
}

fn parse(source: &str) -> Option<Vec<Stmt>> {
    match parse_module_result(Path::new("<fields>"), source) {
        Ok(Mod::Module(module)) => Some(module.body),
        _ => None,
    }
}

fn function_of<'a>(
    module: &'a [Stmt],
    text: &SourceText<'_>,
    owner: &PythonOwner,
) -> Option<&'a ast::StmtFunctionDef> {
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(text, function.range) == owner.start_line
    };
    module.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })
}

fn tokens_in(source: &str, range: Option<TextRange>) -> Option<Vec<Tok>> {
    let mut tokens = Vec::new();
    for token in lex(source, Mode::Module) {
        let (token, at) = token.ok()?;
        if range.is_some_and(|range| !range.contains_range(at)) {
            continue;
        }
        // The lexer keeps an f-string whole: every word in it may be a name.
        if let Tok::String { value, kind, .. } = &token
            && matches!(kind, StringKind::FString | StringKind::RawFString)
        {
            for word in value.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
                tokens.push(Tok::Comma);
                tokens.push(Tok::Name {
                    name: word.to_string(),
                });
            }
        }
        tokens.push(token);
    }
    Some(tokens)
}

fn is_name(token: &Tok, name: &str) -> bool {
    matches!(token, Tok::Name { name: said } if said == name)
}

fn after_dot(tokens: &[Tok], at: usize) -> bool {
    at.checked_sub(1)
        .and_then(|before| tokens.get(before))
        .is_some_and(|token| matches!(token, Tok::Dot))
}

fn slice(source: &str, range: TextRange) -> Option<String> {
    source
        .get(usize::from(range.start())..usize::from(range.end()))
        .map(str::to_string)
}

fn dedent(text: &str) -> String {
    crate::analysis::language::python::owner_result_field::dedent(text)
}

#[cfg(test)]
mod tests;
