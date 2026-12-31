//! Instance methods a constructor function receives through its prototype
//! (#17565): `function Negotiator(list) {...}` then
//! `Negotiator.prototype.first = function first() {...}`, the CommonJS / plain
//! JavaScript spelling of a class method.
//!
//! Such a method is owned as an ordinary [`OwnerKind::Method`] of the class
//! `Negotiator`, so the class-method relation machinery (constructor
//! bindings, receivers, inline `new C(...)`, replacement and mock gates)
//! reads it exactly as it reads `class Negotiator { first() {...} }`.
//!
//! Admission is fail-closed. A method is owned only when the file shows that
//! `new Ctor(...).name` reaches the assigned function and nothing else:
//!
//! - the statement is a top-level `Ctor.prototype.name = function ...` with a
//!   plain `=`, a static identifier key other than `constructor` /
//!   `__proto__`, and a function expression value (an arrow keeps its gap:
//!   its `this` is not the instance);
//! - `Ctor` is bound once in module scope, by one function declaration, and
//!   never reassigned;
//! - in the masked code every other use of `Ctor` is a call or construction,
//!   its declaration, an `instanceof` right side, the whole-export write, a
//!   static property other than `prototype`, or a `Ctor.prototype.KEY` read
//!   or write (any other use, such as `inherits(Ctor, Base)`, `Ctor.prototype
//!   = {...}` or `Object.assign(Ctor.prototype, ...)`, owns no method);
//! - `.name` is written exactly once in the file (the admitted statement), so
//!   no second prototype write, instance write (`this.name = ...`) or
//!   conditional write can replace it;
//! - every `return` in the constructor returns nothing or `new Ctor(...)`, so
//!   the construction yields an instance of `Ctor`;
//! - the file defines no member indirectly (`defineProperty`,
//!   `setPrototypeOf`, `__proto__`, `Reflect.`, `Object.assign(this, ...)`,
//!   `this[key] = ...`), which could shadow the method on an instance;
//! - the file reaches a prototype only as `Name.prototype.KEY` (#18227). A
//!   computed key on any prototype (`module.exports.prototype[k] = ...`), a
//!   prototype taken from the export object, `this`, a call result or an
//!   index (`exports.Negotiator.prototype`, `require('./n').prototype`), any
//!   `.constructor` read (`Negotiator.prototype.constructor.prototype =
//!   {...}`), `getPrototypeOf`, a `delete` of a prototype member or a
//!   `prototype` that is not a member name (`var { prototype } = ...`) can
//!   replace the method without spelling `Negotiator.prototype.name =`.
//!
//! Anything else keeps the `member-assigned function` disclosure.

use super::*;
use oxc_ast::ast::{AssignmentOperator, AssignmentTarget, StaticMemberExpression};

/// One admitted prototype method: the constructor name, the method name, the
/// assigned function, and the whole statement span.
pub(super) struct PrototypeMethod<'s, 'a> {
    pub(super) class_name: &'s str,
    pub(super) name: &'s str,
    pub(super) function: &'s Function<'a>,
    pub(super) statement_start: u32,
}

/// The admitted prototype methods of `program`, in source order.
pub(super) fn prototype_methods<'s, 'a>(
    program: &'s oxc_ast::ast::Program<'a>,
) -> Vec<PrototypeMethod<'s, 'a>> {
    let candidates: Vec<PrototypeMethod<'s, 'a>> = program
        .body
        .iter()
        .filter_map(prototype_method_candidate)
        .collect();
    if candidates.is_empty() {
        return candidates;
    }
    let Some(code) = super::tests_extract::byte_preserving_code_mask(program.source_text) else {
        return Vec::new();
    };
    let mut declared = Vec::new();
    super::tests_extract::collect_registration_scope_names(&program.body, &mut declared, false);
    let writes = super::owners::identifier_writes(&program.body);
    let mut admitted_classes: Vec<(&str, bool)> = Vec::new();
    candidates
        .into_iter()
        .filter(|method| {
            let admitted = match admitted_classes
                .iter()
                .find(|(name, _)| *name == method.class_name)
            {
                Some((_, admitted)) => *admitted,
                None => {
                    let admitted =
                        constructor_admitted(program, method.class_name, &code, &declared, &writes);
                    admitted_classes.push((method.class_name, admitted));
                    admitted
                }
            };
            admitted && member_written_once(&code, method.name)
        })
        .collect()
}

/// Owners for the admitted prototype methods of `program`.
pub(super) fn prototype_method_owners(
    program: &oxc_ast::ast::Program<'_>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &super::Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    prototype_methods(program)
        .into_iter()
        .map(|method| {
            let mut owner = super::owners::owner_from_function(
                file,
                source,
                method.name,
                method.function,
                OwnerKind::Method,
                false,
                imports,
            );
            owner.class_name = Some(method.class_name.to_string());
            owner.start_line = source.line_for_offset(method.statement_start as usize);
            owner
        })
        .collect()
}

/// `Ctor.prototype.name = function ...` as a top-level statement.
fn prototype_method_candidate<'s, 'a>(
    statement: &'s Statement<'a>,
) -> Option<PrototypeMethod<'s, 'a>> {
    let Statement::ExpressionStatement(expression) = statement else {
        return None;
    };
    let Expression::AssignmentExpression(assign) = &expression.expression else {
        return None;
    };
    if assign.operator != AssignmentOperator::Assign {
        return None;
    }
    let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
        return None;
    };
    let name = target.property.name.as_str();
    if matches!(name, "constructor" | "__proto__") {
        return None;
    }
    let class_name = prototype_object(target)?;
    let Expression::FunctionExpression(function) = assign.right.without_parentheses() else {
        return None;
    };
    Some(PrototypeMethod {
        class_name,
        name,
        function,
        statement_start: expression.span.start,
    })
}

/// `Ctor` of a `Ctor.prototype.KEY` target.
fn prototype_object<'s>(target: &'s StaticMemberExpression<'_>) -> Option<&'s str> {
    let Expression::StaticMemberExpression(prototype) = &target.object else {
        return None;
    };
    if prototype.property.name != "prototype" {
        return None;
    }
    match &prototype.object {
        Expression::Identifier(class) => Some(class.name.as_str()),
        _ => None,
    }
}

/// `true` when `class_name` is one never-reassigned top-level function
/// declaration whose every use in `code` leaves its prototype methods as
/// written, and whose body returns nothing but `new class_name(...)`.
fn constructor_admitted(
    program: &oxc_ast::ast::Program<'_>,
    class_name: &str,
    code: &str,
    declared: &[String],
    writes: &std::collections::HashSet<String>,
) -> bool {
    let functions: Vec<&Function<'_>> = program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::FunctionDeclaration(function)
                if function.id.as_ref().is_some_and(|id| id.name == class_name) =>
            {
                Some(&**function)
            }
            _ => None,
        })
        .collect();
    let [constructor] = functions.as_slice() else {
        return false;
    };
    if constructor.declare
        || constructor.generator
        || constructor.r#async
        || declared
            .iter()
            .filter(|name| name.as_str() == class_name)
            .count()
            != 1
        || writes.contains(class_name)
    {
        return false;
    }
    let Some(body) = code.get(constructor.span.start as usize..constructor.span.end as usize)
    else {
        return false;
    };
    returns_only_own_instance(body, class_name)
        && !may_define_members_indirectly(code)
        && !reaches_a_prototype_indirectly(code)
        && super::tests_extract::identifier_occurrences(code, class_name)
            .all(|at| constructor_use_keeps_prototype(code, at, class_name))
}

/// `true` when the masked file may give an object a member without spelling
/// `.name =`: a property definition or prototype change (`defineProperty`,
/// `setPrototypeOf`, `__proto__`, `Reflect.set`), a copy onto the instance
/// (`Object.assign(this, ...)`) or a computed write on it (`this[key] = ...`).
/// Any of them could shadow a prototype method on the instance a test calls,
/// so the file's prototype methods stay unowned.
fn may_define_members_indirectly(code: &str) -> bool {
    let compact: String = code.chars().filter(|ch| !ch.is_whitespace()).collect();
    [
        "defineProperty",
        "defineProperties",
        "setPrototypeOf",
        "__proto__",
        "Reflect.",
        "assign(this",
        "this[",
    ]
    .iter()
    .any(|needle| compact.contains(needle))
}

/// `true` when the masked file may reach the constructor's prototype
/// without spelling `Ctor.prototype.KEY` (#18227), so a method can be
/// replaced by a write `member_written_once` and
/// `constructor_use_keeps_prototype` never see:
///
/// - `getPrototypeOf` or any `.constructor` read
///   (`Ctor.prototype.constructor.prototype = {...}`,
///   `this.constructor.prototype[k] = ...`);
/// - a `delete` of a prototype member;
/// - a `prototype` that is not a member name (`var { prototype } = Ctor`),
///   that takes a computed key (`X.prototype[k] = ...`), or whose object is
///   a call result, an index, `this` or the export object
///   (`module.exports.prototype`, `exports.Ctor.prototype`,
///   `require('./self').prototype`): the constructor leaves the module only
///   through its export writes, so those are the chains that can name it.
///
/// `Name.prototype.KEY` and `ns.Name.prototype.KEY` on other objects
/// (`Array.prototype.slice`, `http.IncomingMessage.prototype`) stay plain.
fn reaches_a_prototype_indirectly(code: &str) -> bool {
    let is_identifier = |ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch);
    if code.contains("getPrototypeOf") {
        return true;
    }
    // Whole-word occurrences, member positions included.
    let words = |word: &'static str| {
        code.match_indices(word).filter_map(move |(at, _)| {
            let inside_a_word = code[..at].ends_with(is_identifier)
                || code[at + word.len()..].starts_with(is_identifier);
            (!inside_a_word).then_some(at)
        })
    };
    if words("constructor").any(|at| code[..at].trim_end().ends_with('.')) {
        return true;
    }
    words("prototype").any(|at| {
        let after = code[at + "prototype".len()..].trim_start();
        if after.starts_with('[') || after.starts_with("?.[") {
            return true;
        }
        let Some(object) = code[..at].trim_end().strip_suffix('.') else {
            return true;
        };
        let object = object.trim_end();
        let chain_len = object
            .chars()
            .rev()
            .take_while(|ch| is_identifier(*ch) || *ch == '.')
            .map(char::len_utf8)
            .sum::<usize>();
        let chain = &object[object.len() - chain_len..];
        if chain
            .split('.')
            .any(|segment| matches!(segment, "" | "exports" | "this"))
        {
            // A call result, an index, an optional chain, `this` or the
            // export object.
            return true;
        }
        let before = object[..object.len() - chain_len].trim_end();
        before
            .strip_suffix("delete")
            .is_some_and(|rest| !rest.ends_with(is_identifier))
    })
}

/// One use of the constructor binding that cannot replace or re-point its
/// prototype methods.
fn constructor_use_keeps_prototype(code: &str, at: usize, class_name: &str) -> bool {
    let before = code[..at].trim_end();
    let after = code[at + class_name.len()..].trim_start();
    let keyword_before = |keyword: &str| {
        before.strip_suffix(keyword).is_some_and(|rest| {
            !rest
                .ends_with(|ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
        })
    };
    if keyword_before("function") || keyword_before("instanceof") || after.starts_with('(') {
        return true;
    }
    if export_write_value(before) && !after.starts_with(['.', '[', '?', '`', '=']) {
        return true;
    }
    let Some(member) = after.strip_prefix('.') else {
        return false;
    };
    let member = member.trim_start();
    let key_len = member
        .find(|ch: char| !(ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch)))
        .unwrap_or(member.len());
    if key_len == 0 {
        return false;
    }
    if &member[..key_len] != "prototype" {
        // A static property (`Negotiator.version = 1`) leaves the prototype
        // as written.
        return true;
    }
    // `Ctor.prototype.KEY`: its one write per key is counted by
    // `member_written_once`. A bare `Ctor.prototype`, a computed key or an
    // optional chain may replace or redefine any method.
    member[key_len..]
        .trim_start()
        .strip_prefix('.')
        .map(str::trim_start)
        .is_some_and(|key| key.starts_with(|ch: char| ch == '_' || ch == '$' || ch.is_alphabetic()))
}

/// `true` when `before` (trimmed text ahead of an identifier) ends with a
/// plain `=` whose target is a CommonJS export: `module.exports = Ctor` or
/// `module.exports.Ctor = Ctor` / `exports.Ctor = Ctor`. Handing the
/// constructor out does not touch its prototype.
fn export_write_value(before: &str) -> bool {
    let Some(target) = before.strip_suffix('=') else {
        return false;
    };
    if target.ends_with([
        '=', '!', '<', '>', '+', '-', '*', '/', '%', '&', '|', '^', '?',
    ]) {
        return false;
    }
    let target = target.trim_end();
    if target.ends_with("module.exports") {
        return true;
    }
    let property_len = target
        .chars()
        .rev()
        .take_while(|ch| *ch == '_' || *ch == '$' || crate::analysis::is_name_letter(ch))
        .map(char::len_utf8)
        .sum::<usize>();
    let Some(object) = target[..target.len() - property_len].strip_suffix('.') else {
        return false;
    };
    property_len > 0
        && (object == "exports"
            || object.ends_with("module.exports")
            || object.strip_suffix("exports").is_some_and(|rest| {
                rest.ends_with(|ch: char| {
                    !(ch == '_' || ch == '$' || ch == '.' || crate::analysis::is_name_letter(ch))
                })
            }))
}

/// `true` when `code` writes the member `.name` exactly once: through any
/// receiver, so an instance write in the constructor or another method
/// (`this.first = ...`) or a second prototype write keeps the method
/// unowned.
fn member_written_once(code: &str, name: &str) -> bool {
    code.match_indices(name)
        .filter(|(at, _)| {
            let before = code[..*at].trim_end();
            let after = code[at + name.len()..].chars().next();
            before.ends_with('.')
                && !before.ends_with("...")
                && !after
                    .is_some_and(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
                && super::commonjs_default_class::member_chain_is_assigned(
                    &code[before.len() - 1..],
                )
        })
        .count()
        == 1
}

/// `true` when every `return` in the masked constructor text returns nothing
/// or a fresh `new class_name(...)`: anything else may hand the caller an
/// object without the prototype methods. A `return` inside a nested callback
/// is read the same way, which can only withhold the owner.
fn returns_only_own_instance(body: &str, class_name: &str) -> bool {
    super::tests_extract::identifier_occurrences(body, "return").all(|at| {
        let rest = body[at + "return".len()..].trim_start();
        rest.is_empty()
            || rest.starts_with([';', '}'])
            || rest
                .strip_prefix("new")
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix(class_name))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
    })
}
