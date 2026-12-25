//! Class field default edits whose only assertions cannot read the default
//! (#20389).
//!
//! A changed class-body default (`tag: str = "none"` -> `"nil"`, `retries:
//! int = 3` -> `4`) is the value an instance holds when construction leaves
//! the field out. Two assertion shapes reach the class and compare an exact
//! value without ever reading that default:
//!
//! - a read of ANOTHER declared field (`assert Item(name="none").name ==
//!   "none"`), which the string gate in `class_attr_pin.rs` credits because
//!   the literal fits the old text and the operand names the class;
//! - a read of the changed field on an object the test built with that field
//!   passed by keyword (`assert Item(name="ab", tag="none").tag == "none"`).
//!
//! This gate only withholds. It returns a gap when EVERY related test with an
//! oracle is made of nothing but such assertions, and keeps the existing
//! verdict (returns `None`) for anything it cannot read in full:
//!
//! - the class has a decorator or a keyword, or a base other than `object` or
//!   a Pydantic `BaseModel` / `BaseSettings` imported once from its package;
//! - the class body holds anything but a docstring, `pass`, fields with a
//!   literal value or none, and plain methods (no construction or attribute
//!   hook, no `model_*` / `settings_*` hook, no decorator but `property`,
//!   `staticmethod`, `classmethod`, `cached_property`), or sets
//!   `model_config` (`validate_default` there makes construction reject a
//!   default of another type);
//! - the class is a `BaseSettings`, which validates its own defaults, and the
//!   new literal may not fit the annotation (`tag: str = None` fails every
//!   construction that leaves the field out);
//! - the edit is not the same field with the same annotation and a different
//!   literal;
//! - a related test with an oracle has any statement other than a docstring,
//!   `pass`, a once-bound local built from the class with literal arguments,
//!   or an `assert` comparing a literal with a field read on such an object;
//! - the class name in the test is not the owner's class by import, the test
//!   rebinds it, the owner's file binds it twice, or the test requests a
//!   fixture the workspace defines;
//! - for the other-field shape, the read field or the changed field is named
//!   anywhere else in the owner's file (a validator, a property, an alias);
//! - for the supplied-keyword shape, the field is private, its annotation is
//!   not a plain scalar (a `ClassVar` or `Final` is not an init field), the
//!   class names it a second time, or the call does not pass it by keyword;
//! - any other test names the changed field.
//!
//! Known limits: a value an environment variable supplies to a settings
//! class (`monkeypatch.setenv`) is not modelled, and `unittest`
//! `assertEqual` forms keep the existing verdict.

use super::admission::mentions_word;
use super::bool_oracle::count_bindings;
use super::class_attr_pin::ClassAttrPinGap;
use super::class_attr_reader::{enclosing_class, line_of};
use super::related_tests::{PythonRelatedCandidate, owner_class_locals};
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Methods that run on construction or on attribute access, so a keyword or
/// another field is no longer all the instance holds (the list of
/// `dataclass_default.rs`).
const CONSTRUCTION_HOOKS: [&str; 8] = [
    "__init__",
    "__post_init__",
    "__new__",
    "__setattr__",
    "__getattr__",
    "__getattribute__",
    "__set_name__",
    "__init_subclass__",
];

/// Method decorators that do not run on construction.
const PLAIN_METHOD_DECORATORS: [&str; 5] = [
    "property",
    "staticmethod",
    "classmethod",
    "cached_property",
    "functools.cached_property",
];

/// Base classes whose construction is known: each field is filled from its
/// keyword or its own default, with no flow between fields.
const KNOWN_BASES: [(&str, &str); 4] = [
    ("pydantic", "BaseModel"),
    ("pydantic.main", "BaseModel"),
    ("pydantic_settings", "BaseSettings"),
    ("pydantic_settings.main", "BaseSettings"),
];

/// Annotations of a field every supported class fills from its keyword.
const SCALAR_ANNOTATIONS: [&str; 5] = ["str", "int", "float", "bool", "bytes"];

struct FieldLine {
    name: String,
    annotation: Option<String>,
    /// Whether the annotation is a plain scalar or an optional one.
    scalar: bool,
    /// Whether the value is a literal the scalar annotation accepts as is.
    fits: bool,
    value: String,
}

/// What a blind assertion read instead of the changed default.
#[derive(Default)]
struct BlindReads {
    other_fields: BTreeSet<String>,
    supplied: bool,
}

pub(super) fn python_class_field_default_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> Option<ClassAttrPinGap> {
    let new = field_line(line_text)?;
    let old = field_line(old_line_text?)?;
    if new.name != old.name
        || new.annotation != old.annotation
        || new.value == old.value
        || new.name.starts_with("__")
        || new.name.starts_with("model_")
    {
        return None;
    }
    let name = new.name.as_str();
    let source = owner_source?;
    // Cheap check before the module parse: the owner must be a class.
    let header = source.lines().nth(owner.start_line.checked_sub(1)?)?;
    if !header.trim_start().starts_with("class ") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-field-default>"), source)
    else {
        return None;
    };
    let class = enclosing_class(&module.body, source, line)?;
    if owner.start_line != line_of(source, usize::from(class.range.start()))
        || class.name.as_str() != owner.name
    {
        return None;
    }
    // A second binding of the class name in the file (a wrapper, a later
    // class) is what a test imports, not this class.
    if count_bindings(&module.body, &owner.name) != 1 {
        return None;
    }
    let fields = plain_fields(class, &module.body)?;
    // A settings class validates the defaults construction falls back to.
    let new_default_may_be_rejected = !new.fits
        && class
            .bases
            .iter()
            .any(|base| known_base(base, &module.body) == Some("BaseSettings"));
    let class_text =
        source.get(usize::from(class.range.start())..usize::from(class.range.end()))?;
    // `Item.tag = ...` after the class replaces the field on the class.
    let stored_on_class = mentions_word(
        &source.replacen(class_text, "", 1),
        &format!("{}.{name}", owner.name),
    );
    // The other-field shape: nothing else in the file names the changed
    // field, so no code of this file carries its default into another field.
    let name_alone_in_file = word_count(source, name) == 1;
    // The supplied-keyword shape: the keyword fills this field and nothing
    // else in the class stands in for it.
    let keyword_fills_field = new.scalar
        && !name.starts_with('_')
        && word_count(class_text, name) == 1
        && !stored_on_class;
    let other_field_is_alone =
        |field: &str| fields.contains(field) && word_count(source, field) == 1;

    let mut reads = BlindReads::default();
    let mut blind_tests: Vec<&PythonTest> = Vec::new();
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let blind = test_is_blind(candidate.test, owner, &mut |field, keyword_supplied| {
            if field == name {
                if !(keyword_supplied && keyword_fills_field) {
                    return false;
                }
                reads.supplied = true;
            } else {
                if new_default_may_be_rejected
                    || !(name_alone_in_file && other_field_is_alone(field))
                {
                    return false;
                }
                reads.other_fields.insert(field.to_string());
            }
            true
        });
        if !blind {
            return None;
        }
        blind_tests.push(candidate.test);
    }
    if blind_tests.is_empty() {
        return None;
    }
    // A test that reads the field without being a related candidate
    // (`assert Item.tag == "none"`) may still observe the default.
    if all_tests.iter().any(|test| {
        !blind_tests.iter().any(|blind| std::ptr::eq(*blind, test))
            && mentions_word(&test.body_text, name)
    }) {
        return None;
    }
    let listed = reads
        .other_fields
        .iter()
        .map(|field| format!("`{field}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let what = match (reads.other_fields.is_empty(), reads.supplied) {
        (false, false) => format!("reads another field ({listed})"),
        (true, _) => format!("reads `{name}` on an object the test built with `{name}=` passed"),
        (false, true) => format!(
            "reads another field ({listed}) or reads `{name}` on an object the test built with `{name}=` passed"
        ),
    };
    Some(ClassAttrPinGap {
        discriminator: format!("class field `{name}` default `{}`", new.value),
        reason: format!(
            "every related assertion {what}, so the tests reach `{}` without observing the changed default `{}` -> `{}`",
            owner.name, old.value, new.value
        ),
        next_step: format!(
            "Build `{}` without passing `{name}` and assert on the `{name}` of that object.",
            owner.name
        ),
    })
}

/// The field a line that is exactly `name = <literal>` or
/// `name: T = <literal>` declares.
fn field_line(line: &str) -> Option<FieldLine> {
    let trimmed = line.trim();
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<class-field-line>"), trimmed)
    else {
        return None;
    };
    let text = |expr: &Expr| {
        trimmed
            .get(usize::from(expr.start())..usize::from(expr.end()))
            .map(str::to_string)
    };
    let (target, annotation, value) = match module.body.as_slice() {
        [Stmt::Assign(assign)] => match assign.targets.as_slice() {
            [target] => (target, None, assign.value.as_ref()),
            _ => return None,
        },
        [Stmt::AnnAssign(assign)] => (
            assign.target.as_ref(),
            Some(assign.annotation.as_ref()),
            assign.value.as_deref()?,
        ),
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    if !is_scalar_literal(value) {
        return None;
    }
    Some(FieldLine {
        name: name.id.to_string(),
        scalar: annotation.is_some_and(is_scalar_annotation),
        fits: annotation.is_some_and(|annotation| literal_fits(annotation, value)),
        annotation: match annotation {
            Some(annotation) => Some(text(annotation)?),
            None => None,
        },
        value: text(value)?,
    })
}

/// A constant, or a signed numeric constant.
fn is_scalar_literal(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Constant(constant) if matches!(
                        constant.value,
                        ast::Constant::Int(_) | ast::Constant::Float(_)
                    )
                )
        }
        _ => false,
    }
}

/// A scalar literal or a display of literals: nothing whose evaluation reads
/// the class.
fn is_literal(value: &Expr) -> bool {
    match value {
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_literal),
        Expr::List(list) => list.elts.iter().all(is_literal),
        Expr::Set(set) => set.elts.iter().all(is_literal),
        Expr::Dict(dict) => {
            dict.keys
                .iter()
                .all(|key| key.as_ref().is_some_and(is_literal))
                && dict.values.iter().all(is_literal)
        }
        other => is_scalar_literal(other),
    }
}

/// `str`, `int`, `float`, `bool`, `bytes`, or one of them as `Optional[T]`
/// or `T | None`.
fn is_scalar_annotation(annotation: &Expr) -> bool {
    let scalar = |expr: &Expr| matches!(expr, Expr::Name(name) if SCALAR_ANNOTATIONS.contains(&name.id.as_str()));
    let none = |expr: &Expr| matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::None));
    match annotation {
        Expr::Subscript(subscript) => {
            matches!(subscript.value.as_ref(), Expr::Name(name) if name.id.as_str() == "Optional")
                && scalar(&subscript.slice)
        }
        Expr::BinOp(binary) if matches!(binary.op, ast::Operator::BitOr) => {
            (scalar(&binary.left) && none(&binary.right))
                || (none(&binary.left) && scalar(&binary.right))
        }
        other => scalar(other),
    }
}

/// Whether a scalar annotation accepts the literal without a conversion:
/// a string for `str`, a whole number for `int`, `None` for an optional one.
fn literal_fits(annotation: &Expr, value: &Expr) -> bool {
    if !is_scalar_annotation(annotation) {
        return false;
    }
    let value = match value {
        Expr::UnaryOp(unary) => unary.operand.as_ref(),
        other => other,
    };
    let Expr::Constant(constant) = value else {
        return false;
    };
    let expected = match constant.value {
        ast::Constant::None => return !matches!(annotation, Expr::Name(_)),
        ast::Constant::Str(_) => ["str"].as_slice(),
        ast::Constant::Bytes(_) => ["bytes"].as_slice(),
        ast::Constant::Bool(_) => ["bool"].as_slice(),
        ast::Constant::Int(_) => ["int", "float"].as_slice(),
        ast::Constant::Float(_) => ["float"].as_slice(),
        _ => return false,
    };
    let names =
        |expr: &Expr| matches!(expr, Expr::Name(name) if expected.contains(&name.id.as_str()));
    match annotation {
        Expr::Subscript(subscript) => names(&subscript.slice),
        Expr::BinOp(binary) => names(&binary.left) || names(&binary.right),
        other => names(other),
    }
}

/// The field names of a class this gate reads in full, or `None` when the
/// class has a shape whose construction the file does not show.
fn plain_fields(class: &ast::StmtClassDef, module_body: &[Stmt]) -> Option<BTreeSet<String>> {
    if !class.decorator_list.is_empty()
        || !class.keywords.is_empty()
        || !class
            .bases
            .iter()
            .all(|base| known_base(base, module_body).is_some())
    {
        return None;
    }
    let mut fields = BTreeSet::new();
    for (index, member) in class.body.iter().enumerate() {
        match member {
            Stmt::Pass(_) => {}
            Stmt::Expr(statement) if index == 0 && is_string(&statement.value) => {}
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return None;
                };
                if !is_literal(&assign.value) || target.id.as_str() == "model_config" {
                    return None;
                }
                fields.insert(target.id.to_string());
            }
            Stmt::AnnAssign(assign) => {
                let Expr::Name(target) = assign.target.as_ref() else {
                    return None;
                };
                if !assign.value.as_deref().is_none_or(is_literal)
                    || target.id.as_str() == "model_config"
                {
                    return None;
                }
                fields.insert(target.id.to_string());
            }
            Stmt::FunctionDef(function) => {
                plain_method(function.name.as_str(), &function.decorator_list)?
            }
            Stmt::AsyncFunctionDef(function) => {
                plain_method(function.name.as_str(), &function.decorator_list)?
            }
            _ => return None,
        }
    }
    Some(fields)
}

/// `Some` for a method no supported base calls on construction.
fn plain_method(name: &str, decorators: &[Expr]) -> Option<()> {
    let plain_decorator = |decorator: &Expr| {
        dotted_name(decorator)
            .is_some_and(|spelled| PLAIN_METHOD_DECORATORS.contains(&spelled.as_str()))
    };
    (!CONSTRUCTION_HOOKS.contains(&name)
        && !name.starts_with("__")
        && !name.starts_with("model_")
        && !name.starts_with("settings_")
        && decorators.iter().all(plain_decorator))
    .then_some(())
}

/// The known base class `base` names: `object`, or a name the module binds
/// exactly once, by a top-level absolute import of a [`KNOWN_BASES`] class.
fn known_base(base: &Expr, module_body: &[Stmt]) -> Option<&'static str> {
    let Expr::Name(base) = base else {
        return None;
    };
    let base = base.id.as_str();
    match count_bindings(module_body, base) {
        0 => return (base == "object").then_some("object"),
        1 => {}
        _ => return None,
    }
    module_body.iter().find_map(|statement| {
        let Stmt::ImportFrom(import) = statement else {
            return None;
        };
        if import.level.is_some_and(|level| level.to_u32() != 0) {
            return None;
        }
        let module = import.module.as_ref()?;
        import.names.iter().find_map(|alias| {
            if alias.asname.as_ref().unwrap_or(&alias.name).as_str() != base {
                return None;
            }
            KNOWN_BASES
                .iter()
                .find(|(from, class)| *from == module.as_str() && *class == alias.name.as_str())
                .map(|(_, class)| *class)
        })
    })
}

/// Whether `test` is made of nothing but assertions that compare a literal
/// with a field read on an object built from the owner's class with literal
/// arguments. `admit(field, keyword_supplied)` decides each read: the field
/// read and whether the construction passed that field by keyword.
fn test_is_blind(
    test: &PythonTest,
    owner: &PythonOwner,
    admit: &mut dyn FnMut(&str, bool) -> bool,
) -> bool {
    let class_names = owner_class_locals(test, owner, &owner.name);
    // A fixture the test requests can assert on the object it builds.
    if class_names.is_empty()
        || !test.fixture_defs.is_empty()
        || test
            .decorators
            .iter()
            .any(|decorator| mentions_word(decorator, &owner.name))
    {
        return false;
    }
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("<class-field-test>"), &test.body_text)
    else {
        return false;
    };
    let (body, decorators) = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => (&function.body, &function.decorator_list),
        [Stmt::AsyncFunctionDef(function)] => (&function.body, &function.decorator_list),
        _ => return false,
    };
    // A decorator that names the class (a patch of one of its attributes)
    // changes what a read returns.
    let names_class = |decorator: &Expr| {
        test.body_text
            .get(usize::from(decorator.start())..usize::from(decorator.end()))
            .is_none_or(|text| mentions_word(text, &owner.name))
    };
    if decorators.iter().any(names_class) {
        return false;
    }
    // The class name, or the first segment of its dotted form, must be the
    // import: a parameter or a local of that name builds something else.
    if class_names.iter().any(|class_name| {
        let root = class_name.split('.').next().unwrap_or(class_name);
        count_bindings(&module.body, root) != 0
    }) {
        return false;
    }
    let mut asserts = 0usize;
    for (index, statement) in body.iter().enumerate() {
        match statement {
            Stmt::Pass(_) => {}
            Stmt::Expr(statement) if index == 0 && is_string(&statement.value) => {}
            // A local the assertions read is checked where it is read.
            Stmt::Assign(assign) => {
                let [Expr::Name(_)] = assign.targets.as_slice() else {
                    return false;
                };
                if owner_construction(&assign.value, &class_names).is_none() {
                    return false;
                }
            }
            Stmt::Assert(assert) => {
                if !assert.msg.as_deref().is_none_or(is_literal) {
                    return false;
                }
                let Expr::Compare(compare) = assert.test.as_ref() else {
                    return false;
                };
                let ([_], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
                else {
                    return false;
                };
                let left = compare.left.as_ref();
                let read = match (is_scalar_literal(left), is_scalar_literal(right)) {
                    (true, false) => right,
                    (false, true) => left,
                    _ => return false,
                };
                let Expr::Attribute(attribute) = read else {
                    return false;
                };
                let call = match attribute.value.as_ref() {
                    Expr::Name(local) => {
                        // Bound exactly once in the whole test, by one of the
                        // plain constructions above.
                        if count_bindings(&module.body, local.id.as_str()) != 1 {
                            return false;
                        }
                        body.iter().find_map(|statement| match statement {
                            Stmt::Assign(assign) => match assign.targets.as_slice() {
                                [Expr::Name(target)] if target.id == local.id => {
                                    owner_construction(&assign.value, &class_names)
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                    }
                    inline => owner_construction(inline, &class_names),
                };
                let Some(call) = call else {
                    return false;
                };
                let field = attribute.attr.as_str();
                let keyword_supplied = call.keywords.iter().any(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_some_and(|arg| arg.as_str() == field)
                });
                if !admit(field, keyword_supplied) {
                    return false;
                }
                asserts += 1;
            }
            _ => return false,
        }
    }
    // The analyzer's own assertion list must be these statements and nothing
    // more (a helper or fixture assertion is not read here).
    asserts > 0 && test.assertions.len() == asserts
}

/// `expr` as a call of the owner's class under one of `class_names`, with
/// only literal arguments and no `*` or `**` unpacking.
fn owner_construction<'a>(expr: &'a Expr, class_names: &[String]) -> Option<&'a ast::ExprCall> {
    let Expr::Call(call) = expr else {
        return None;
    };
    let callee = dotted_name(&call.func)?;
    (class_names.contains(&callee)
        && call.args.iter().all(is_literal)
        && call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && is_literal(&keyword.value)))
    .then_some(call)
}

/// `a` or `a.b.c` as text.
fn dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            dotted_name(&attribute.value)?,
            attribute.attr
        )),
        _ => None,
    }
}

fn is_string(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_)))
}

/// How many times `word` occurs in `text` as a whole identifier, comments
/// and strings included.
fn word_count(text: &str, word: &str) -> usize {
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    text.match_indices(word)
        .filter(|(start, _)| {
            !text[..*start].chars().next_back().is_some_and(is_word)
                && !text[start + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
        .count()
}
