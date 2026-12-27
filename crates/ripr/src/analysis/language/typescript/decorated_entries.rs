//! Methods wrapped by a pass-through method decorator (RIPR-SPEC-0243 rule 21).
//!
//! A changed line inside `D(target, key, descriptor)` is reached by no test
//! that calls `D`: tests call the class the decorator is applied to. For one
//! narrow shape the decorated method's call result *is* the wrapper's return
//! value, so a test of the method can observe an edit to that return:
//!
//! ```ts
//! export function audited(_t: object, key: string, descriptor: PropertyDescriptor) {
//!   const original = descriptor.value;
//!   descriptor.value = function (this: unknown, ...args: number[]) {
//!     calls.push(key);
//!     return original.apply(this, args) + 1;
//!   };
//! }
//! export class Ledger { @audited add(a, b) { return a + b; } }
//! ```
//!
//! The analysis is syntax-only, same-file and fail-closed. A decorator
//! qualifies only when:
//!
//! - it is one function declaration with exactly three plain parameters
//!   and no other declaration of its name;
//! - its only use of the descriptor parameter is reading `descriptor.value`
//!   into a `const` and assigning `descriptor.value = function (...) {...}`
//!   once; any other descriptor member (`get`, `set`, `writable`) refuses;
//! - the wrapper is a plain function (not async, not a generator) whose
//!   statements before the last are expression statements and whose last
//!   statement is a `return` that calls the captured original with `this`;
//! - the returned expression has no conditional or logical operator and
//!   reads no identifier besides the captured original, `this`, and the
//!   wrapper's own parameters, so it cannot return a cached or stored
//!   value in place of the original's result.
//!
//! One cached shape also qualifies (rule 21, condition 2a): the memo idiom
//! `if (!cache.has(k)) { cache.set(k, <flow>); } return cache.get(k);` over a
//! decorator-local `const cache = new Map()` named nowhere else. Its `get`
//! can only return what `set` computed for that key, so the `cache.set` line
//! is the observed line ([`memoized_flow`]).
//!
//! An application qualifies when it is the only decorator of a non-static,
//! non-computed ordinary instance method written as a bare `@D` in a class
//! of the same file that carries no class decorator. Anything else keeps the
//! old `decorator_indirection` reading.

use super::*;
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, BindingPattern, Declaration,
    ExportDefaultDeclarationKind, Expression, Function, Statement,
};
use std::collections::BTreeMap;

/// Maximum decorated methods recorded per decorator owner. Dropping entries
/// only withholds reach, so the bound is fail-closed.
const DECORATED_ENTRY_MAX_PER_OWNER: usize = 64;

/// Record, on each qualifying decorator owner, the methods it wraps.
pub(crate) fn assign_decorated_entries(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
    owners: &mut [TypeScriptOwner],
) {
    let applications = decorator_applications(program, source);
    if applications.is_empty() {
        return;
    }
    let mut functions: BTreeMap<&str, Vec<&Function<'_>>> = BTreeMap::new();
    for statement in &program.body {
        let function = match statement {
            Statement::FunctionDeclaration(function) => Some(&**function),
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
                Some(Declaration::FunctionDeclaration(function)) => Some(&**function),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(function) => Some(&**function),
                _ => None,
            },
            _ => None,
        };
        if let Some(function) = function
            && let Some(id) = function.id.as_ref()
        {
            functions
                .entry(id.name.as_str())
                .or_default()
                .push(function);
        }
    }
    for owner in owners.iter_mut() {
        if owner.owner_kind != OwnerKind::Function || owner.class_name.is_some() {
            continue;
        }
        let Some(methods) = applications.get(owner.name.as_str()) else {
            continue;
        };
        let [function] = functions
            .get(owner.name.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[])
        else {
            continue;
        };
        let Some((return_start_line, return_end_line)) = pass_through_return(function, source)
        else {
            continue;
        };
        let mut entries: Vec<TypeScriptModuleEntry> = methods
            .iter()
            .map(
                |(class_name, default_export, method)| TypeScriptModuleEntry {
                    name: method.clone(),
                    exported_as_default: false,
                    class_member: None,
                    instance_factory: false,
                    instance_kind: TypeScriptInstanceKind::default(),
                    hops: 0,
                    cross_module: None,
                    closure: false,
                    callback_factory: None,
                    commonjs_whole: false,
                    object_property: None,
                    exported_class: None,
                    decorated: Some(TypeScriptDecoratedMethod {
                        class_name: class_name.clone(),
                        default_export: *default_export,
                        return_start_line,
                        return_end_line,
                    }),
                },
            )
            .collect();
        entries.sort();
        entries.dedup();
        entries.truncate(DECORATED_ENTRY_MAX_PER_OWNER);
        owner.module_entries.extend(entries);
    }
}

/// `decorator name -> [(class, class is the default export, method)]` for
/// every qualifying bare `@name` application in the program's top-level
/// classes, including `export default class Name`.
fn decorator_applications(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
) -> BTreeMap<String, Vec<(String, bool, String)>> {
    let mut out: BTreeMap<String, Vec<(String, bool, String)>> = BTreeMap::new();
    let mut visit = |class: &Class<'_>, default_export: bool| {
        let Some(class_name) = class.id.as_ref().map(|id| id.name.as_str().to_string()) else {
            return;
        };
        if !class.decorators.is_empty() {
            return;
        }
        // An instance field of the same name hides the prototype wrapper on
        // every instance (`add = () => 99`), and a computed field or accessor
        // could be any name, so either withholds the class's applications.
        let mut field_names: Vec<String> = Vec::new();
        for element in &class.body.body {
            let (key, computed, is_static) = match element {
                ClassElement::PropertyDefinition(field) => {
                    (&field.key, field.computed, field.r#static)
                }
                ClassElement::AccessorProperty(field) => {
                    (&field.key, field.computed, field.r#static)
                }
                _ => continue,
            };
            if is_static {
                continue;
            }
            match property_key_name(key) {
                Some(name) if !computed => field_names.push(name),
                _ => return,
            }
        }
        // `this.add = ...` / `this[...] = ...` anywhere in the class body can
        // replace the method on the instance, so the text is checked too.
        let compact: String = source[class.span.start as usize..class.span.end as usize]
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        if compact.contains("this[") {
            return;
        }
        for element in &class.body.body {
            let ClassElement::MethodDefinition(method) = element else {
                continue;
            };
            if method.computed
                || method.r#static
                || method.kind != oxc_ast::ast::MethodDefinitionKind::Method
                || method.decorators.len() != 1
            {
                continue;
            }
            let Some(method_name) = property_key_name(&method.key) else {
                continue;
            };
            if field_names.contains(&method_name)
                || compact.contains(&format!("this.{method_name}="))
                    && !compact.contains(&format!("this.{method_name}=="))
            {
                continue;
            }
            if let Expression::Identifier(decorator) = &method.decorators[0].expression {
                out.entry(decorator.name.as_str().to_string())
                    .or_default()
                    .push((class_name.clone(), default_export, method_name));
            }
        }
    };
    for statement in &program.body {
        match statement {
            Statement::ClassDeclaration(class) => visit(class, false),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::ClassDeclaration(class)) = export.declaration.as_ref() {
                    visit(class, false);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
                    visit(class, true);
                }
            }
            _ => {}
        }
    }
    out
}

/// Lines of the wrapper's final `return` when `decorator` is a pass-through
/// method decorator; `None` for every other shape.
fn pass_through_return(
    decorator: &Function<'_>,
    source: &SourceText<'_>,
) -> Option<(usize, usize)> {
    if decorator.r#async || decorator.generator || decorator.params.rest.is_some() {
        return None;
    }
    let [_, _, descriptor_param] = decorator.params.items.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(descriptor) = &descriptor_param.pattern else {
        return None;
    };
    let descriptor = descriptor.name.as_str();
    let body = decorator.body.as_ref()?;
    let text = &source[decorator.span.start as usize..decorator.span.end as usize];
    // The descriptor may only be read once and assigned once, both as `.value`.
    let member = format!("{descriptor}.value");
    if text.contains("defineProperty") || text.contains("Reflect.") {
        return None;
    }
    let stripped = text.replace(&member, "");
    if word_count(&stripped, descriptor) != 1 || text.matches(&member).count() != 2 {
        return None;
    }
    let mut original: Option<&str> = None;
    let mut wrapper: Option<&Function<'_>> = None;
    for statement in &body.statements {
        match statement {
            Statement::VariableDeclaration(declaration) if wrapper.is_none() => {
                let [declarator] = declaration.declarations.as_slice() else {
                    continue;
                };
                let (BindingPattern::BindingIdentifier(id), Some(init)) =
                    (&declarator.id, declarator.init.as_ref())
                else {
                    continue;
                };
                let init_text = &source[init.span().start as usize..init.span().end as usize];
                if init_text == member || init_text.starts_with(&format!("{member} as ")) {
                    // A `let`/`var` capture can be rebound before the wrapper
                    // is installed (`original = () => 99`); `const` cannot.
                    if original.is_some()
                        || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                    {
                        return None;
                    }
                    original = Some(id.name.as_str());
                }
            }
            Statement::ExpressionStatement(expression) => {
                if let Expression::AssignmentExpression(assignment) = &expression.expression
                    && assigns_descriptor_value(assignment, descriptor)
                {
                    if wrapper.is_some() {
                        return None;
                    }
                    let Expression::FunctionExpression(function) = &assignment.right else {
                        return None;
                    };
                    wrapper = Some(function);
                }
            }
            // Control flow or a `return` outside the wrapper can install a
            // different descriptor or skip the assignment.
            _ => return None,
        }
    }
    let (original, wrapper) = (original?, wrapper?);
    if wrapper.r#async || wrapper.generator {
        return None;
    }
    // A wrapper parameter named like the capture would shadow it.
    if wrapper.params.items.iter().any(|item| {
        matches!(&item.pattern, BindingPattern::BindingIdentifier(id) if id.name == original)
    }) || matches!(wrapper.params.rest.as_ref(), Some(rest_param)
        if matches!(&rest_param.rest.argument, BindingPattern::BindingIdentifier(id) if id.name == original))
    {
        return None;
    }
    let wrapper_body = wrapper.body.as_ref()?;
    if let Some(lines) = memoized_flow(decorator, wrapper, original, source) {
        return Some(lines);
    }
    let (last, rest) = wrapper_body.statements.split_last()?;
    if !rest
        .iter()
        .all(|statement| matches!(statement, Statement::ExpressionStatement(_)))
    {
        return None;
    }
    let Statement::ReturnStatement(ret) = last else {
        return None;
    };
    let argument = ret.argument.as_ref()?;
    let mut operands: Vec<&str> = Vec::new();
    for item in &wrapper.params.items {
        if let BindingPattern::BindingIdentifier(id) = &item.pattern {
            operands.push(id.name.as_str());
        }
    }
    if let Some(rest_param) = wrapper.params.rest.as_ref()
        && let BindingPattern::BindingIdentifier(id) = &rest_param.rest.argument
    {
        operands.push(id.name.as_str());
    }
    // The returned value must be the original's result and nothing that can
    // replace or discard it: exactly one call of the original, combined only
    // by `+`/`-` with literals or wrapper parameters. A sequence, array,
    // object, logical or conditional expression can return a value the
    // original did not produce (`return (original.apply(this, args) + 1, 99)`).
    if original_flow_count(argument, original, &operands) != Some(1) {
        return None;
    }
    Some((
        source.line_for_offset(ret.span.start as usize),
        source.line_for_offset(ret.span.end as usize),
    ))
}

/// Lines of the `cache.set(key, <original flow>)` statement when the
/// wrapper is the memoizing idiom (RIPR-SPEC-0243 rule 21, condition 2a):
///
/// ```ts
/// const cache = new Map<number, number>();
/// descriptor.value = function (this: unknown, n: number): number {
///   if (!cache.has(n)) {
///     cache.set(n, original.call(this, n));
///   }
///   return cache.get(n) as number;
/// };
/// ```
///
/// The cache only ever holds values the `set` argument computed for that key,
/// so every call returns the set argument's value for its key: an edit to it
/// reaches the decorated method's result. The cache must be a decorator-local
/// `const` built by an argument-free `new Map()`, named nowhere else in the
/// decorator, and the key one wrapper parameter used identically three times.
/// `Map` must be named nowhere else in the file, the file may hold no
/// backslash or any of [`MEMO_REFUSED_WORDS`], and the `set` statement sits
/// on one line.
/// Words that refuse the memo credit anywhere in the file: each can reach the
/// global `Map`, rebind the key, or build a name the counts cannot see.
const MEMO_REFUSED_WORDS: [&str; 16] = [
    "eval",
    "Function",
    "constructor",
    "globalThis",
    "window",
    "global",
    "self",
    "Reflect",
    "fromCharCode",
    "prototype",
    "__proto__",
    "getPrototypeOf",
    "setPrototypeOf",
    "getOwnPropertyDescriptor",
    "getOwnPropertyDescriptors",
    "arguments",
];

fn memoized_flow(
    decorator: &Function<'_>,
    wrapper: &Function<'_>,
    original: &str,
    source: &SourceText<'_>,
) -> Option<(usize, usize)> {
    let body = decorator.body.as_ref()?;
    let wrapper_body = wrapper.body.as_ref()?;
    let [
        Statement::IfStatement(guard),
        Statement::ReturnStatement(ret),
    ] = wrapper_body.statements.as_slice()
    else {
        return None;
    };
    if guard.alternate.is_some() {
        return None;
    }
    // `!cache.has(key)`
    let Expression::UnaryExpression(not) = &guard.test else {
        return None;
    };
    if not.operator != oxc_ast::ast::UnaryOperator::LogicalNot {
        return None;
    }
    let (cache, key) = map_call(&not.argument, "has", 1)?;
    // `{ cache.set(key, <flow>); }` or the bare statement.
    let set_statement = match &guard.consequent {
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [statement] => statement,
            _ => return None,
        },
        statement => statement,
    };
    let Statement::ExpressionStatement(set_expression) = set_statement else {
        return None;
    };
    let Expression::CallExpression(set_call) = &set_expression.expression else {
        return None;
    };
    let (set_cache, set_key) = map_call(&set_expression.expression, "set", 2)?;
    let flow = set_call.arguments.get(1)?.as_expression()?;
    // `return cache.get(key)`, optionally `as T` or `!`.
    let mut returned = ret.argument.as_ref()?;
    loop {
        returned = match returned {
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            _ => break,
        };
    }
    let (get_cache, get_key) = map_call(returned, "get", 1)?;
    if [set_cache, get_cache] != [cache, cache] || [set_key, get_key] != [key, key] {
        return None;
    }
    // The key is a plain wrapper parameter, distinct from the cache and the
    // captured original.
    let is_parameter = wrapper.params.items.iter().any(
        |item| matches!(&item.pattern, BindingPattern::BindingIdentifier(id) if id.name == key),
    );
    // A default value can close over the key and rebind it while the
    // original runs, so no wrapper parameter may carry one.
    // Every parameter is a plain identifier and there is no rest parameter,
    // so no nested default can hide one either.
    let has_default = wrapper.params.rest.is_some()
        || wrapper.params.items.iter().any(|item| {
            item.initializer.is_some()
                || !matches!(&item.pattern, BindingPattern::BindingIdentifier(_))
        });
    if !is_parameter || has_default || key == cache || key == original || cache == original {
        return None;
    }
    // The flow is exactly one original call combined by `+`/`-`, and that
    // call's arguments are `this` or plain identifiers, so evaluating it
    // cannot rebind the key between `set` and `get`.
    let operands: Vec<&str> = wrapper
        .params
        .items
        .iter()
        .filter_map(|item| match &item.pattern {
            BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
            _ => None,
        })
        .collect();
    if original_flow_count(flow, original, &operands) != Some(1) || !plain_call_arguments(flow) {
        return None;
    }
    // `const cache = new Map()` (type arguments allowed, no constructor
    // arguments) at the decorator's top level, and no other use of the name.
    let declared = body.statements.iter().any(|statement| {
        let Statement::VariableDeclaration(declaration) = statement else {
            return false;
        };
        declaration.kind == oxc_ast::ast::VariableDeclarationKind::Const
            && declaration.declarations.iter().any(|declarator| {
                matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == cache)
                    && matches!(declarator.init.as_ref(), Some(Expression::NewExpression(new))
                        if new.arguments.is_empty()
                            && matches!(&new.callee, Expression::Identifier(callee) if callee.name == "Map"))
            })
    });
    let text = &source[decorator.span.start as usize..decorator.span.end as usize];
    if !declared || word_count(text, cache) != 4 {
        return None;
    }
    // `Map` must be the global constructor. This is a best-effort screen of
    // the file, not a proof: obfuscated replacement of a built-in is outside
    // the static model, as for the pass-through rule's `original.call`. The
    // name appears nowhere else in
    // the file (no import, local class or binding, no `Map.prototype` patch),
    // and the file holds nothing that could reach the global or spell a name
    // the counts do not see: no escape of any kind, no dynamic evaluation,
    // no global-object or `Reflect` access, no computed character codes, no
    // `.prototype` write, and no sloppy-mode `arguments` alias of the key.
    // The file must be an ES module (strict, so no sloppy `this` reaches the
    // global object).
    let file = source.text();
    if word_count(file, "Map") != 1
        || word_count(file, "export") == 0
        || file.contains('\\')
        || MEMO_REFUSED_WORDS
            .iter()
            .any(|word| word_count(file, word) != 0)
    {
        return None;
    }
    let (start, end) = (
        source.line_for_offset(set_expression.span.start as usize),
        source.line_for_offset(set_expression.span.end as usize),
    );
    // The set statement owns its line: an edit there that also rewrites the
    // guard (`if (true) cache.set(..)`) or the return could change caching
    // without changing any result.
    let guard_line = source.line_for_offset(guard.span.start as usize);
    let return_line = source.line_for_offset(ret.span.start as usize);
    (start == end && guard_line < start && start < return_line).then_some((start, end))
}

/// `(object, first argument)` for `object.method(<identifier>, ...)` with
/// exactly `arity` plain arguments, both names plain identifiers.
fn map_call<'a>(
    expression: &'a Expression<'_>,
    method: &str,
    arity: usize,
) -> Option<(&'a str, &'a str)> {
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    let Expression::StaticMemberExpression(callee) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &callee.object else {
        return None;
    };
    if call.optional || callee.optional || callee.property.name != method {
        return None;
    }
    if call.arguments.len() != arity {
        return None;
    }
    let Some(Expression::Identifier(key)) = call.arguments.first()?.as_expression() else {
        return None;
    };
    Some((object.name.as_str(), key.name.as_str()))
}

/// Whether every original call in `flow` passes only `this` and plain
/// identifiers (no assignment, spread or nested call in the arguments).
fn plain_call_arguments(flow: &Expression<'_>) -> bool {
    match flow {
        Expression::ParenthesizedExpression(inner) => plain_call_arguments(&inner.expression),
        Expression::TSAsExpression(inner) => plain_call_arguments(&inner.expression),
        Expression::TSNonNullExpression(inner) => plain_call_arguments(&inner.expression),
        Expression::BinaryExpression(binary) => {
            plain_call_arguments(&binary.left) && plain_call_arguments(&binary.right)
        }
        Expression::CallExpression(call) => call.arguments.iter().all(|argument| {
            matches!(
                argument.as_expression(),
                Some(Expression::ThisExpression(_) | Expression::Identifier(_))
            )
        }),
        _ => true,
    }
}

fn assigns_descriptor_value(assignment: &AssignmentExpression<'_>, descriptor: &str) -> bool {
    if assignment.operator != oxc_ast::ast::AssignmentOperator::Assign {
        return false;
    }
    let AssignmentTarget::StaticMemberExpression(member) = &assignment.left else {
        return false;
    };
    member.property.name == "value"
        && matches!(&member.object, Expression::Identifier(object) if object.name == descriptor)
}

fn word_count(text: &str, word: &str) -> usize {
    text.match_indices(word)
        .filter(|(idx, _)| {
            let before = text[..*idx].chars().next_back();
            let after = text[idx + word.len()..].chars().next();
            before.is_none_or(|ch| !is_javascript_identifier_char(ch))
                && after.is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
        .count()
}

/// Number of calls of `original` in `expression` when the expression is only
/// that call, combined by `+`/`-` with literals or wrapper parameters;
/// `None` for any other shape.
fn original_flow_count(
    expression: &Expression<'_>,
    original: &str,
    operands: &[&str],
) -> Option<usize> {
    use oxc_ast::ast::BinaryOperator;
    match expression {
        Expression::ParenthesizedExpression(inner) => {
            original_flow_count(&inner.expression, original, operands)
        }
        Expression::TSAsExpression(inner) => {
            original_flow_count(&inner.expression, original, operands)
        }
        Expression::TSNonNullExpression(inner) => {
            original_flow_count(&inner.expression, original, operands)
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(callee) = &call.callee else {
                return None;
            };
            let Expression::Identifier(object) = &callee.object else {
                return None;
            };
            let first_is_this = matches!(call.arguments.first(), Some(argument)
                if matches!(argument.as_expression(), Some(Expression::ThisExpression(_))));
            (object.name == original
                && matches!(callee.property.name.as_str(), "apply" | "call")
                && first_is_this
                && !call.optional)
                .then_some(1)
        }
        Expression::BinaryExpression(binary)
            if matches!(
                binary.operator,
                BinaryOperator::Addition | BinaryOperator::Subtraction
            ) =>
        {
            Some(
                original_flow_count(&binary.left, original, operands)?
                    + original_flow_count(&binary.right, original, operands)?,
            )
        }
        Expression::NumericLiteral(_) | Expression::StringLiteral(_) => Some(0),
        Expression::Identifier(id) if operands.contains(&id.name.as_str()) => Some(0),
        _ => None,
    }
}

#[cfg(test)]
#[path = "decorated_entries_tests.rs"]
mod decorated_entries_tests;
