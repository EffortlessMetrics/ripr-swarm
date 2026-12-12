//! The two assignments of a catch local are not field writes on the error.
//! A test can observe the fallback through Error.message (#18992).

use super::*;
use oxc_ast::ast::{
    AssignmentOperator, AssignmentTarget, MethodDefinitionKind, VariableDeclarationKind,
};

struct Fallback {
    prefix: String,
    suffix: String,
    replacement: String,
}

pub(super) fn witnessed(
    owner: &TypeScriptOwner,
    edit: (usize, &str, &str),
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &std::collections::HashMap<PathBuf, String>,
    aliases: Option<&TsAliasMap>,
    root: Option<&Path>,
) -> bool {
    let Some(source) = sources.get(&owner.file) else {
        return false;
    };
    let (line, old, new) = edit;
    let new = new.trim().to_owned();
    let Some(fallback) = parse_on_worker(
        &owner.file,
        &format!("{source}\n{old}"),
        move |file, text, arena| {
            let parsed = Parser::new(arena, text, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            read_constructor(parsed.program.body.as_slice(), text, line, &new)
        },
    )
    .ok()
    .flatten() else {
        return false;
    };

    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle() {
            return false;
        }
        let [pin] = test.assertions.as_slice() else {
            return false;
        };
        if pin.oracle_kind != OracleKind::ExactValue
            || pin.oracle_strength != OracleStrength::Strong
        {
            return false;
        }
        let Some(source) = sources.get(&test.file) else {
            return false;
        };
        let Some(import) = test.imports_in_file.iter().find(|import| {
            !import.namespace
                && import.imported == owner.class_name
                && import_source_matches_owner(import, &test.file, owner, aliases, root)
        }) else {
            return false;
        };
        let class = import.local.clone();
        let module = import.source.clone();
        let Some(offset) = pin.observed_start else {
            return false;
        };
        parse_on_worker(&test.file, source, move |file, text, arena| {
            let parsed = Parser::new(arena, text, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            read_test(parsed.program.body.as_slice(), &class, &module, offset)
        })
        .ok()
        .flatten()
        .is_some_and(|(converted, expected)| {
            let message = |part: &str| format!("{}{}{}", fallback.prefix, part, fallback.suffix);
            converted != fallback.replacement
                && (message(&converted) == expected || message(&fallback.replacement) == expected)
        })
    })
}

fn assignment<'s, 'a>(stmt: &'s Statement<'a>, local: &str) -> Option<&'s Expression<'a>> {
    let Statement::ExpressionStatement(stmt) = stmt else {
        return None;
    };
    let Expression::AssignmentExpression(assign) = &stmt.expression else {
        return None;
    };
    let AssignmentTarget::AssignmentTargetIdentifier(id) = &assign.left else {
        return None;
    };
    (assign.operator == AssignmentOperator::Assign && id.name == local).then_some(&assign.right)
}

fn one_argument(call: &oxc_ast::ast::CallExpression<'_>, name: &str) -> bool {
    matches!(call.arguments.as_slice(), [Argument::Identifier(arg)] if arg.name == name)
}

// Restrict the module to one named Error subclass. Extra members, decorators,
// imports, or statements could replace the constructor, builtins or message.
fn read_constructor(
    body: &[Statement<'_>],
    text: &str,
    line: usize,
    new: &str,
) -> Option<Fallback> {
    let [Statement::ExportNamedDeclaration(export), old] = body else {
        return None;
    };
    let Declaration::ClassDeclaration(class) = export.declaration.as_ref()? else {
        return None;
    };
    let [ClassElement::MethodDefinition(method)] = class.body.body.as_slice() else {
        return None;
    };
    let [param] = method.value.params.items.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(input) = &param.pattern else {
        return None;
    };
    if !class.super_class.as_ref()?.is_specific_id("Error")
        || !class.decorators.is_empty()
        || method.kind != MethodDefinitionKind::Constructor
        || !method.decorators.is_empty()
        || method.value.params.rest.is_some()
        || param.initializer.is_some()
        || !param.decorators.is_empty()
        || matches!(input.name.as_str(), "message" | "__proto__")
    {
        return None;
    }

    let [
        Statement::VariableDeclaration(local),
        Statement::TryStatement(guard),
        Statement::ExpressionStatement(last),
    ] = method.value.body.as_ref()?.statements.as_slice()
    else {
        return None;
    };
    let [var] = local.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(id) = &var.id else {
        return None;
    };
    let (input, name) = (input.name.as_str(), id.name.as_str());
    if input == name
        || local.kind != VariableDeclarationKind::Let
        || var.init.is_some()
        || guard.finalizer.is_some()
        || [class.id.as_ref()?.name.as_str(), input, name]
            .iter()
            .any(|s| matches!(*s, "String" | "JSON" | "Error"))
    {
        return None;
    }
    let [attempt] = guard.block.body.as_slice() else {
        return None;
    };
    let Expression::CallExpression(json) = assignment(attempt, name)? else {
        return None;
    };
    if !json.callee.is_specific_member_access("JSON", "stringify") || !one_argument(json, input) {
        return None;
    }
    let catch = guard.handler.as_ref()?;
    if let Some(param) = &catch.param {
        let BindingPattern::BindingIdentifier(binding) = &param.pattern else {
            return None;
        };
        if [name, input, "String"].contains(&binding.name.as_str()) {
            return None;
        }
    }
    let [changed] = catch.body.body.as_slice() else {
        return None;
    };
    let span = changed.span();
    if span.source_text(text) != new
        || text[..span.start as usize]
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            + 1
            != line
    {
        return None;
    }
    let Expression::CallExpression(convert) = assignment(old, name)? else {
        return None;
    };
    let Expression::StringLiteral(value) = assignment(changed, name)? else {
        return None;
    };
    if !convert.callee.is_specific_id("String") || !one_argument(convert, input) {
        return None;
    }

    let Expression::CallExpression(call) = &last.expression else {
        return None;
    };
    let [Argument::TemplateLiteral(template)] = call.arguments.as_slice() else {
        return None;
    };
    let [inserted] = template.expressions.as_slice() else {
        return None;
    };
    let [prefix, suffix] = template.quasis.as_slice() else {
        return None;
    };
    if !matches!(call.callee, Expression::Super(_)) || !inserted.is_specific_id(name) {
        return None;
    }
    Some(Fallback {
        prefix: prefix.value.cooked?.to_string(),
        suffix: suffix.value.cooked?.to_string(),
        replacement: value.value.to_string(),
    })
}

fn callback<'s, 'a>(
    stmt: &'s Statement<'a>,
    allowed: &[&str],
    imported: &[&str],
) -> Option<&'s [Statement<'a>]> {
    let Statement::ExpressionStatement(stmt) = stmt else {
        return None;
    };
    let Expression::CallExpression(call) = &stmt.expression else {
        return None;
    };
    let [
        Argument::StringLiteral(_),
        Argument::ArrowFunctionExpression(callback),
    ] = call.arguments.as_slice()
    else {
        return None;
    };
    (allowed
        .iter()
        .any(|name| imported.contains(name) && call.callee.is_specific_id(name))
        && callback.params.items.is_empty()
        && callback.params.rest.is_none()
        && !callback.r#async)
        .then_some(callback.body.statements.as_slice())
}

// Require the observed position to be the actual argument of this matcher.
// Reading the whole test file also excludes mocks and builtin replacements.
fn read_test(
    body: &[Statement<'_>],
    class: &str,
    module: &str,
    offset: u32,
) -> Option<(String, String)> {
    let [
        Statement::ImportDeclaration(first),
        Statement::ImportDeclaration(second),
        registration,
    ] = body
    else {
        return None;
    };
    let (framework, production) = if first.source.value == "vitest" {
        (first, second)
    } else {
        (second, first)
    };
    let [ImportDeclarationSpecifier::ImportSpecifier(binding)] =
        production.specifiers.as_ref()?.as_slice()
    else {
        return None;
    };
    if production.source.value != module
        || binding.local.name != class
        || production.import_kind.is_type()
        || binding.import_kind.is_type()
        || matches!(class, "expect" | "describe" | "test" | "it")
        || framework.source.value != "vitest"
        || framework.import_kind.is_type()
    {
        return None;
    }
    let mut imported = Vec::new();
    for spec in framework.specifiers.as_ref()? {
        let ImportDeclarationSpecifier::ImportSpecifier(s) = spec else {
            return None;
        };
        if s.import_kind.is_type() || s.imported.name() != s.local.name {
            return None;
        }
        imported.push(s.local.name.as_str());
    }
    if !imported.contains(&"expect") {
        return None;
    }
    let registration = match callback(registration, &["describe"], &imported) {
        None => registration,
        Some([test]) => test,
        _ => return None,
    };
    let (check, setup) = callback(registration, &["it", "test"], &imported)?.split_last()?;
    let Statement::ExpressionStatement(check) = check else {
        return None;
    };
    let Expression::CallExpression(pin) = &check.expression else {
        return None;
    };
    let [Argument::StringLiteral(expected)] = pin.arguments.as_slice() else {
        return None;
    };
    let Expression::StaticMemberExpression(matcher) = &pin.callee else {
        return None;
    };
    let Expression::CallExpression(expect) = &matcher.object else {
        return None;
    };
    let [Argument::StaticMemberExpression(read)] = expect.arguments.as_slice() else {
        return None;
    };
    let Expression::NewExpression(ctor) = &read.object else {
        return None;
    };
    if !matches!(
        matcher.property.name.as_str(),
        "toBe" | "toEqual" | "toStrictEqual"
    ) || !expect.callee.is_specific_id("expect")
        || read.span.start != offset
        || read.property.name != "message"
        || !ctor.callee.is_specific_id(class)
    {
        return None;
    }
    let converted = match (setup, ctor.arguments.as_slice()) {
        ([], [Argument::BigIntLiteral(n)]) => n.value.to_string(),
        (
            [
                Statement::VariableDeclaration(decl),
                Statement::ExpressionStatement(link),
            ],
            [Argument::Identifier(arg)],
        ) => {
            let [var] = decl.declarations.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(id) = &var.id else {
                return None;
            };
            let Expression::ObjectExpression(obj) = var.init.as_ref()? else {
                return None;
            };
            let Expression::AssignmentExpression(assign) = &link.expression else {
                return None;
            };
            let AssignmentTarget::StaticMemberExpression(member) = &assign.left else {
                return None;
            };
            let name = id.name.as_str();
            if decl.kind != VariableDeclarationKind::Const
                || !obj.properties.is_empty()
                || name == class
                || name == "expect"
                || arg.name != name
                || assign.operator != AssignmentOperator::Assign
                || !member.object.is_specific_id(name)
                || !assign.right.is_specific_id(name)
                || matches!(
                    member.property.name.as_str(),
                    "__proto__" | "toString" | "valueOf" | "toJSON"
                )
            {
                return None;
            }
            "[object Object]".to_owned()
        }
        _ => return None,
    };
    Some((converted, expected.value.to_string()))
}
