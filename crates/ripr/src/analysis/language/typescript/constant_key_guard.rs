//! A test that reads another key of a constant object (#22719).
//!
//! `export const codes = { A: 500, B: 1 }`: `expect(codes.B).toBe(1)` passes
//! whatever `A` is, so it is no evidence for a change of `A`. A read of the
//! changed key, of an object around it or of the whole constant keeps its
//! credit, and so does every read this module cannot follow.

use super::classifier::{
    balanced_close_offset, ts_mask_literals_and_comments, ts_mentions_identifier,
};
use super::related_tests::is_javascript_identifier_char;
use super::{OwnerKind, TypeScriptOwner, TypeScriptTest, source_type_for};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, CallExpression, Class, Declaration, Expression,
    Function, IdentifierReference, NewExpression, ObjectExpression, ObjectPropertyKind,
    PropertyKey, SimpleAssignmentTarget, Statement, StaticMemberExpression,
    TaggedTemplateExpression, ThisExpression, UpdateExpression, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::path::Path;

/// Larger files are not read again for this question.
const MAX_BYTES: usize = 1 << 20;

/// `Object.prototype` members whose answer does not depend on a property's
/// value.
const PLAIN_MEMBERS: &[&str] = &[
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
];

/// One object literal on the way from the constant to the changed line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Level {
    /// The key whose value holds the changed line.
    changed: String,
    /// The other keys, when their value cannot depend on the changed one.
    others: Vec<String>,
    /// What the changed value can write once a test runs it.
    writes: Writes,
}

/// The state that code in the changed value writes: `code() { this.count = 2 }`.
#[derive(Debug, Default, PartialEq, Eq)]
enum Writes {
    #[default]
    Nothing,
    /// Only these keys of the object or of the constant.
    Keys(Vec<String>),
    /// Something this module cannot name.
    Unknown,
}

impl Writes {
    fn may_reach(&self, key: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::Keys(keys) => keys.iter().any(|written| written == key),
            Self::Unknown => true,
        }
    }
}

/// The keys that lead from a constant to its changed line, outermost first.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ConstantKeyPath {
    levels: Vec<Level>,
}

impl ConstantKeyPath {
    /// `None` when the owner is no top-level `const` with an object literal,
    /// or when no single key holds the changed line.
    pub(crate) fn read(
        owner: &TypeScriptOwner,
        file: &Path,
        source: &str,
        line: usize,
    ) -> Option<Self> {
        if owner.owner_kind != OwnerKind::ModuleFunction
            || owner.class_name.is_some()
            || source.len() > MAX_BYTES
        {
            return None;
        }
        let name = owner.name.clone();
        super::parse::parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            let object = constant_object(&parsed.program.body, &name)?;
            let mut start = 0usize;
            let bounds = source.split_inclusive('\n').nth(line.checked_sub(1)?)?;
            for text in source.split_inclusive('\n').take(line - 1) {
                start += text.len();
            }
            let mut levels = Vec::new();
            read_levels(object, start..start + bounds.len(), &name, &mut levels);
            (!levels.is_empty()).then_some(Self { levels })
        })
        .ok()
        .flatten()
    }

    /// Whether the asserted expression is nothing but a read of a key that the
    /// change leaves alone (`codes.B`, `m.codes.B.length`). `names` are the
    /// test's names for the constant. A longer expression can hold the changed
    /// key under another name. `may_run` answers whether the test can run the
    /// value of a key, which may then write another one.
    pub(crate) fn only_other_keys(
        &self,
        observed: &str,
        names: &[&str],
        may_run: &dyn Fn(&str) -> bool,
    ) -> bool {
        let observed = observed.trim();
        names.iter().any(|name| {
            observed.match_indices(name).any(|(at, _)| {
                let (before, rest) = (&observed[..at], &observed[at + name.len()..]);
                let receiver = before.is_empty()
                    || before
                        .strip_suffix('.')
                        .is_some_and(|object| object.chars().all(is_javascript_identifier_char));
                receiver
                    && !rest.starts_with(is_javascript_identifier_char)
                    && self.leaves(rest, may_run)
                    && is_member_chain(rest)
            })
        })
    }

    /// Whether the member reads at the start of `rest` leave the path to the
    /// changed line at a key that does not depend on it.
    fn leaves(&self, mut rest: &str, may_run: &dyn Fn(&str) -> bool) -> bool {
        for level in &self.levels {
            let Some((key, after)) = member(rest) else {
                return false;
            };
            if key != level.changed {
                return level.others.iter().any(|other| other == key)
                    && !(level.writes.may_reach(key) && may_run(&level.changed))
                    || PLAIN_MEMBERS.contains(&key) && after.trim_start().starts_with('(');
            }
            rest = after;
        }
        false
    }
}

/// Whether `rest` holds static member reads only, with at most the call of an
/// `Object.prototype` member at the end.
fn is_member_chain(mut rest: &str) -> bool {
    let mut last = "";
    while let Some((key, after)) = member(rest) {
        (last, rest) = (key, after);
    }
    let rest = rest.trim();
    rest.is_empty() || rest == "()" && PLAIN_MEMBERS.contains(&last)
}

/// The static key read at the start of `rest`: `.key`, `?.key`, `!.key`,
/// `['key']` or `["key"]`.
fn member(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('!').unwrap_or(rest).trim_start();
    let optional = rest.strip_prefix("?.");
    let dotted = optional.or_else(|| rest.strip_prefix('.'));
    let bracket = optional.unwrap_or(rest).trim_start();
    if let Some(inside) = bracket.strip_prefix('[') {
        let inside = inside.trim_start();
        let quote = inside
            .chars()
            .next()
            .filter(|ch| matches!(ch, '\'' | '"'))?;
        let (key, after) = inside[1..].split_once(quote)?;
        let after = after.trim_start().strip_prefix(']')?;
        return (!key.contains('\\')).then_some((key, after));
    }
    let name = dotted?.trim_start();
    let end = name
        .find(|ch| !is_javascript_identifier_char(ch))
        .unwrap_or(name.len());
    (end > 0).then(|| name.split_at(end))
}

/// The object literal of the file's one top-level `const name`.
fn constant_object<'b, 'a>(
    body: &'b [Statement<'a>],
    name: &str,
) -> Option<&'b ObjectExpression<'a>> {
    let mut found = body.iter().filter_map(|statement| match statement {
        Statement::VariableDeclaration(declaration) => initializer(declaration, name),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::VariableDeclaration(declaration)) => initializer(declaration, name),
            _ => None,
        },
        _ => None,
    });
    let value = found.next()?;
    if found.next().is_some() {
        return None;
    }
    object(value)
}

fn initializer<'b, 'a>(
    declaration: &'b VariableDeclaration<'a>,
    name: &str,
) -> Option<&'b Expression<'a>> {
    if declaration.kind != VariableDeclarationKind::Const {
        return None;
    }
    declaration
        .declarations
        .iter()
        .find(|declarator| {
            declarator
                .id
                .get_binding_identifier()
                .is_some_and(|identifier| identifier.name == name)
        })?
        .init
        .as_ref()
}

/// The literal itself, also inside parentheses, a type assertion or
/// `Object.freeze(...)`. Another call can build a value whose keys depend on
/// each other.
fn object<'b, 'a>(value: &'b Expression<'a>) -> Option<&'b ObjectExpression<'a>> {
    match value.get_inner_expression() {
        Expression::ObjectExpression(object) => Some(object),
        Expression::CallExpression(call) if call.arguments.len() == 1 => {
            let callee = call.callee.as_member_expression()?;
            let freeze = callee.static_property_name() == Some("freeze")
                && matches!(callee.object(), Expression::Identifier(object) if object.name == "Object");
            freeze
                .then(|| call.arguments.first()?.as_expression().and_then(object))
                .flatten()
        }
        _ => None,
    }
}

fn read_levels(
    literal: &ObjectExpression<'_>,
    changed: std::ops::Range<usize>,
    constant: &str,
    levels: &mut Vec<Level>,
) {
    let mut on_line = literal.properties.iter().filter(|property| {
        let span = property.span();
        (span.start as usize) < changed.end && (span.end as usize) > changed.start
    });
    let (Some(ObjectPropertyKind::ObjectProperty(property)), None) =
        (on_line.next(), on_line.next())
    else {
        return;
    };
    let Some(key) = static_key(&property.key).filter(|_| !property.computed) else {
        return;
    };
    let others = literal
        .properties
        .iter()
        .filter_map(|other| match other {
            ObjectPropertyKind::ObjectProperty(other)
                if !other.computed && !other.method && other.span != property.span =>
            {
                static_key(&other.key).filter(|name| {
                    *name != key && *name != "__proto__" && is_independent(&other.value, constant)
                })
            }
            _ => None,
        })
        .collect();
    levels.push(Level {
        changed: key,
        others,
        writes: written_state(&property.value, constant),
    });
    // A change that starts before the inner literal's first key, such as the
    // key itself, belongs to this level.
    if let Some(inner) = object(&property.value)
        && inner.properties.iter().any(|property| {
            let span = property.span();
            (span.start as usize) < changed.end && (span.end as usize) > changed.start
        })
        && (property.key.span().start as usize) < changed.start
    {
        read_levels(inner, changed, constant, levels);
    }
}

fn static_key(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
        PropertyKey::StringLiteral(text) => Some(text.value.to_string()),
        _ => None,
    }
}

/// Whether the value runs no function of its own, counts nothing up (`next++`)
/// and does not name the constant, so it cannot answer with the changed key's
/// value.
fn is_independent(value: &Expression<'_>, constant: &str) -> bool {
    struct Finder<'n> {
        constant: &'n str,
        found: bool,
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {
            self.found = true;
        }
        fn visit_arrow_function_expression(
            &mut self,
            _: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            self.found = true;
        }
        fn visit_class(&mut self, _: &Class<'a>) {
            self.found = true;
        }
        fn visit_this_expression(&mut self, _: &ThisExpression) {
            self.found = true;
        }
        fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
            self.found = true;
        }
        fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
            self.found = true;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            self.found |= identifier.name == self.constant;
        }
    }
    let mut finder = Finder {
        constant,
        found: false,
    };
    finder.visit_expression(value);
    !finder.found
}

/// What the changed value's code can write: a key of `this` or of the constant
/// by a plain assignment or count, or something unknown when it writes another
/// target or hands `this`, the constant or a part of them to a call. A mutating
/// call on a shared value (`shared.push(1)`) is not read.
fn written_state(value: &Expression<'_>, constant: &str) -> Writes {
    struct Finder<'n> {
        constant: &'n str,
        calls: usize,
        keys: Vec<String>,
        unknown: bool,
    }
    impl Finder<'_> {
        /// The first key of a static member chain on `this` or the constant.
        fn own_key(&self, member: &StaticMemberExpression<'_>) -> Option<String> {
            match member.object.get_inner_expression() {
                Expression::ThisExpression(_) => Some(member.property.name.to_string()),
                Expression::Identifier(object) if object.name == self.constant => {
                    Some(member.property.name.to_string())
                }
                Expression::StaticMemberExpression(inner) => self.own_key(inner),
                _ => None,
            }
        }

        fn write(&mut self, key: Option<String>) {
            match key {
                Some(key) => self.keys.push(key),
                None => self.unknown = true,
            }
        }
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_this_expression(&mut self, _: &ThisExpression) {
            self.unknown = true;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            self.unknown |= identifier.name == self.constant;
        }
        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            // `this.count` alone reads a key; in a call it may be changed.
            if self.calls > 0 || self.own_key(member).is_none() {
                walk::walk_static_member_expression(self, member);
            }
        }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.calls += 1;
            walk::walk_call_expression(self, call);
            self.calls -= 1;
        }
        fn visit_new_expression(&mut self, call: &NewExpression<'a>) {
            self.calls += 1;
            walk::walk_new_expression(self, call);
            self.calls -= 1;
        }
        fn visit_tagged_template_expression(&mut self, call: &TaggedTemplateExpression<'a>) {
            self.calls += 1;
            walk::walk_tagged_template_expression(self, call);
            self.calls -= 1;
        }
        fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
            let key = match &update.argument {
                SimpleAssignmentTarget::StaticMemberExpression(member) => self.own_key(member),
                _ => None,
            };
            self.write(key);
        }
        fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
            let key = match &assignment.left {
                AssignmentTarget::StaticMemberExpression(member) => self.own_key(member),
                _ => None,
            };
            self.write(key);
            self.visit_expression(&assignment.right);
        }
    }
    let mut finder = Finder {
        constant,
        calls: 0,
        keys: Vec::new(),
        unknown: false,
    };
    finder.visit_expression(value);
    if finder.unknown {
        Writes::Unknown
    } else if finder.keys.is_empty() {
        Writes::Nothing
    } else {
        Writes::Keys(finder.keys)
    }
}

/// Whether the test can run the value of `key`: its body, or a hook or helper
/// of its file, spells the key or hands the constant on, or its body uses
/// another import of the project, which can do either.
pub(crate) fn test_may_run_key(test: &TypeScriptTest, names: &[&str], key: &str) -> bool {
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let masked = ts_mask_literals_and_comments(body);
    let other_import = test.imports_in_file.iter().any(|import| {
        import.source.starts_with('.')
            && !names.contains(&import.local.as_str())
            && ts_mentions_identifier(&masked, &import.local)
    });
    let around = test
        .masked_file_text
        .first()
        .map(|file| without_tests(file))
        .unwrap_or_default();
    // A quoted key (`codes['code']`) counts in the body.
    other_import
        || ts_mentions_identifier(body, key)
        || ts_mentions_identifier(&around, key)
        || hands_on(&masked, names)
        || hands_on(&around, names)
}

/// The masked test file without its `it(..)` and `test(..)` calls.
fn without_tests(file: &str) -> String {
    let mut kept = String::new();
    let mut rest = file;
    while let Some((at, call)) = ["it(", "test("]
        .iter()
        .filter_map(|call| {
            rest.match_indices(call)
                .find(|(at, _)| {
                    !rest[..*at].ends_with(|ch| is_javascript_identifier_char(ch) || ch == '.')
                })
                .map(|(at, _)| (at, *call))
        })
        .min()
    {
        kept.push_str(&rest[..at]);
        let inside = &rest[at + call.len()..];
        rest = balanced_close_offset(inside).map_or("", |end| &inside[end..]);
    }
    kept.push_str(rest);
    kept
}

/// Whether masked `code` uses one of the names other than by a static member
/// read: `run(codes)`, `{ ...codes }`, `codes[key]`. An import or a `require`
/// binds the name only.
fn hands_on(code: &str, names: &[&str]) -> bool {
    names.iter().any(|name| {
        code.match_indices(name).any(|(at, _)| {
            let rest = &code[at + name.len()..];
            if code[..at].ends_with(|ch| is_javascript_identifier_char(ch) || ch == '.')
                || rest.starts_with(is_javascript_identifier_char)
            {
                return false;
            }
            let rest = rest.trim_start();
            let read = rest.starts_with(['.', '!'])
                || rest.starts_with("?.")
                || rest
                    .strip_prefix('[')
                    .is_some_and(|key| key.trim_start().starts_with(['\'', '"']));
            let bound = rest.split_once('}').is_some_and(|(list, after)| {
                let after = after.trim_start();
                !list.contains(['(', ';', '{'])
                    && (after.starts_with("from")
                        || after.starts_with('=') && !after.starts_with("=="))
            });
            !read && !bound
        })
    })
}

#[cfg(test)]
#[path = "constant_key_guard/tests.rs"]
mod tests;
