//! A query-string assertion can reach a getter without testing the non-string
//! arm of its serializer (#13726). Compare the complete asserted output with
//! a literal observation of the same receiver's backing field.

use super::*;
use oxc_ast::ast::{CallExpression, ForStatementLeft};
use oxc_span::ContentEq;

pub(super) fn unwitnessed_string_branch(
    owner: &TypeScriptOwner,
    owners: &[TypeScriptOwner],
    (old, new): (&str, &str),
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &std::collections::HashMap<PathBuf, String>,
    aliases: Option<&TsAliasMap>,
    root: Option<&Path>,
) -> Option<String> {
    if !old.contains("typeof") || !new.contains("true") || candidates.is_empty() {
        return None;
    }
    let getter = owner.source_text.as_deref()?;
    let field = query_field(&owner.file, getter, old, new)?;
    let module = sources.get(&owner.file)?;
    let (before, after) = module.split_once(getter)?;
    // These globals supply the producer and its projection. A local binding
    // or a changed prototype elsewhere in either file could change their meaning.
    if !plain_globals(before) || !plain_globals(after) {
        return None;
    }
    for candidate in candidates {
        let test = candidate.test;
        // Another read (including a computed-name read) may observe a
        // genuinely different value. An opaque test also keeps its verdict.
        if !candidate.relation.uses_oracle() {
            return None;
        }
        let (receiver, comparisons) =
            observed_string_entries(&test.file, &test.body_text, &owner.name, &field)?;
        for (method, property) in comparisons {
            if super::method_replacement_guard::method_replaced_in_test(test, &method, Vec::new)
                || !returns_compared_property(owner, owners, &method, &property)
            {
                return None;
            }
        }
        if !test.assertions.iter().any(|assertion| {
            assertion.oracle_strength == OracleStrength::Strong
                && assertion
                    .observed_expression
                    .as_deref()
                    .is_some_and(|actual| actual.contains(&owner.name))
        }) {
            return None;
        }
        if !plain_globals(sources.get(&test.file)?) {
            return None;
        }
        let names = related_tests::constructor_names_for_method_owner(test, owner, aliases, root);
        if !related_tests::exact_local_constructor_receiver(test, &receiver, &names) {
            return None;
        }
    }
    Some(field)
}

fn plain_globals(source: &str) -> bool {
    let masked = classifier::ts_mask_literals_and_comments(source);
    !masked
        .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .any(|word| {
            matches!(
                word,
                "URLSearchParams"
                    | "Array"
                    | "JSON"
                    | "globalThis"
                    | "global"
                    | "window"
                    | "self"
                    | "eval"
                    | "with"
                    | "Function"
                    | "Proxy"
                    | "Reflect"
                    | "defineProperty"
                    | "defineProperties"
                    | "setPrototypeOf"
            )
        })
}

/// Recognize a native query builder by its statements and lexical bindings.
/// Check the whole body so extra appends, writes and conversions stay unknown.
fn query_field(file: &Path, getter: &str, old: &str, new: &str) -> Option<String> {
    let source = format!("class Query {{ {getter} }}");
    let old = old.trim().trim_end_matches(',').trim().to_owned();
    let new = new.trim().trim_end_matches(',').trim().to_owned();
    parse_on_worker(file, &source, move |file, source, arena| {
        let syntax = source_type_for(file);
        let tree = Parser::new(arena, source, syntax).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let [Statement::ClassDeclaration(class)] = tree.program.body.as_slice() else {
            return None;
        };
        let [ClassElement::MethodDefinition(method)] = class.body.body.as_slice() else {
            return None;
        };
        let body = method.value.body.as_ref()?;
        let [
            Statement::VariableDeclaration(out),
            Statement::ForInStatement(entries),
            Statement::ReturnStatement(_),
        ] = body.statements.as_slice()
        else {
            return None;
        };
        let out = binding(out)?;
        let key = loop_binding(&entries.left)?;
        let Expression::StaticMemberExpression(map) = &entries.right else {
            return None;
        };
        let field = map.property.name.as_str();
        let Statement::BlockStatement(block) = &entries.body else {
            return None;
        };
        let [
            Statement::VariableDeclaration(value),
            Statement::IfStatement(select),
        ] = block.body.as_slice()
        else {
            return None;
        };
        let value = binding(value)?;
        let Statement::BlockStatement(arrays) = &select.consequent else {
            return None;
        };
        let [Statement::ForOfStatement(items)] = arrays.body.as_slice() else {
            return None;
        };
        let item = loop_binding(&items.left)?;
        // Never inject an expression from the input into the reference AST.
        if [out, key, field, value, item]
            .iter()
            .any(|n| !spread_override_guard::is_identifier(n))
        {
            return None;
        }
        let mut names = std::collections::BTreeSet::new();
        if [out, key, value, item]
            .into_iter()
            .any(|name| matches!(name, "URLSearchParams" | "Array" | "JSON") || !names.insert(name))
        {
            return None;
        }
        let old_expected =
            format!(r#"typeof {value} === "string" ? {value} : JSON.stringify({value})"#);
        let new_expected = format!("true ? {value} : JSON.stringify({value})");
        let eq = |a: &str, b: &str| {
            let a = Parser::new(arena, a, syntax).parse_expression().ok()?;
            let b = Parser::new(arena, b, syntax).parse_expression().ok()?;
            Some(a.content_eq(&b))
        };
        if eq(&old, &old_expected) != Some(true) || eq(&new, &new_expected) != Some(true) {
            return None;
        }
        let reference = format!(
            "function build() {{
            const {out} = new URLSearchParams();
            for (const {key} in this.{field}) {{
                const {value} = this.{field}[{key}];
                if (Array.isArray({value})) {{
                    for (const {item} of {value}) {{ {out}.append({key}, {item}); }}
                }} else {{ {out}.append({key}, {new_expected}); }}
            }}
            return {out};
        }}"
        );
        let reference = Parser::new(arena, &reference, syntax).parse();
        let [Statement::FunctionDeclaration(function)] = reference.program.body.as_slice() else {
            return None;
        };
        (reference.errors.is_empty() && body.content_eq(function.body.as_ref()?))
            .then(|| field.to_owned())
    })
    .ok()
    .flatten()
}

fn binding<'a>(decl: &VariableDeclaration<'a>) -> Option<&'a str> {
    let [declarator] = decl.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
        return None;
    };
    Some(id.name.as_str())
}

fn loop_binding<'a>(left: &ForStatementLeft<'a>) -> Option<&'a str> {
    let ForStatementLeft::VariableDeclaration(decl) = left else {
        return None;
    };
    binding(decl)
}

/// An equality like expect(x.toString()).toEqual(x.href) only repeats a
/// property read if that exact class method does nothing but return this.href.
/// Use the extracted owners to exclude shadowed, decorated and replaced bodies.
fn returns_compared_property(
    owner: &TypeScriptOwner,
    owners: &[TypeScriptOwner],
    method: &str,
    property: &str,
) -> bool {
    let mut matches = owners.iter().filter(|candidate| {
        candidate.file == owner.file
            && owner.class_name.is_some()
            && candidate.class_name == owner.class_name
            && candidate.name == method
    });
    let Some(selected) = matches.next() else {
        return false;
    };
    if matches.next().is_some()
        || selected.owner_kind != OwnerKind::Method
        || selected.method_kind != TypeScriptMethodKind::Ordinary
        || selected.decorated
    {
        return false;
    }
    let Some(body) = &selected.source_text else {
        return false;
    };
    let source = format!("class Projection {{ {body} }}");
    let property = property.to_owned();
    parse_on_worker(&owner.file, &source, move |file, text, arena| {
        let parsed = Parser::new(arena, text, source_type_for(file)).parse();
        let [Statement::ClassDeclaration(class)] = parsed.program.body.as_slice() else {
            return false;
        };
        let [ClassElement::MethodDefinition(method)] = class.body.body.as_slice() else {
            return false;
        };
        let function = &method.value;
        let Some(body) = &function.body else {
            return false;
        };
        let [Statement::ReturnStatement(ret)] = body.statements.as_slice() else {
            return false;
        };
        let Some(Expression::StaticMemberExpression(member)) = &ret.argument else {
            return false;
        };
        parsed.errors.is_empty()
            && !function.r#async
            && !function.generator
            && function.params.items.is_empty()
            && function.params.rest.is_none()
            && !member.optional
            && matches!(member.object, Expression::ThisExpression(_))
            && member.property.name.as_str() == property
    })
    .unwrap_or(false)
}

type MethodComparisons = Vec<(String, String)>;

/// The two direct assertions must be consecutive statements in the test
/// callback: writes or helpers between them would decouple their values.
fn observed_string_entries(
    file: &Path,
    test: &str,
    getter: &str,
    field: &str,
) -> Option<(String, MethodComparisons)> {
    let getter = getter.to_owned();
    let field = field.to_owned();
    parse_on_worker(file, test, move |file, text, arena| {
        let tree = Parser::new(arena, text, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let [registration] = tree.program.body.as_slice() else {
            return None;
        };
        let statements = helper_inline::test_callback_body(registration)?;
        statements.windows(2).find_map(|pair| {
            let [value, map] = pair else { return None };
            let (actual, expected) = assertion(value, &["toEqual", "toBe", "toStrictEqual"])?;
            let Expression::CallExpression(stringify) = actual else {
                return None;
            };
            let Expression::StaticMemberExpression(method) = &stringify.callee else {
                return None;
            };
            let Expression::StaticMemberExpression(read) = &method.object else {
                return None;
            };
            let receiver = read.object.get_identifier_reference()?.name.as_str();
            if read.optional
                || method.optional
                || stringify.optional
                || !stringify.arguments.is_empty()
                || read.property.name.as_str() != getter
                || method.property.name != "toString"
            {
                return None;
            }
            let Expression::StringLiteral(output) = expected else {
                return None;
            };
            let (actual, fields) = assertion(map, &["toMatchObject", "toEqual", "toStrictEqual"])?;
            let Expression::StaticMemberExpression(input) = actual else {
                return None;
            };
            if input.optional
                || !input.object.is_specific_id(receiver)
                || input.property.name.as_str() != field
            {
                return None;
            }
            let mut comparisons = Vec::new();
            if string_entries(fields)? != output.value.as_str()
                || !only_constructor_and_observations(
                    statements,
                    receiver,
                    value,
                    map,
                    &getter,
                    &mut comparisons,
                )
            {
                return None;
            }
            Some((receiver.to_owned(), comparisons))
        })
    })
    .ok()
    .flatten()
}

/// Inspect the entire callback, not just occurrences of the getter's name.
/// A computed getter read, field write, accessor, helper or additional setup
/// could exercise a different value than the one characterized by the pair.
/// Ordinary property reads can still execute user code. This check warrants
/// unknown infection; it does not prove that the backing field is immutable.
fn only_constructor_and_observations(
    statements: &[Statement<'_>],
    receiver: &str,
    observed: &Statement<'_>,
    backing: &Statement<'_>,
    getter: &str,
    comparisons: &mut MethodComparisons,
) -> bool {
    let mut strings = Vec::new();
    let mut constructed = false;
    for stmt in statements {
        if let Statement::VariableDeclaration(decl) = stmt {
            let [d] = decl.declarations.as_slice() else {
                return false;
            };
            let (BindingPattern::BindingIdentifier(name), Some(init)) = (&d.id, &d.init) else {
                return false;
            };
            if constructed || decl.kind != oxc_ast::ast::VariableDeclarationKind::Const {
                return false;
            }
            if name.name == receiver {
                let Expression::NewExpression(new) = init else {
                    return false;
                };
                if !matches!(new.callee, Expression::Identifier(_))
                    || !new.arguments.iter().all(|arg| matches!(arg, Argument::StringLiteral(_)) ||
                        matches!(arg, Argument::Identifier(id) if strings.contains(&id.name.as_str()))) {
                    return false;
                }
                constructed = true;
            } else if matches!(init, Expression::StringLiteral(_)) {
                strings.push(name.name.as_str());
            } else {
                return false;
            }
            continue;
        }
        if !constructed {
            return false;
        }
        if std::ptr::eq(stmt, observed) || std::ptr::eq(stmt, backing) {
            continue;
        }
        let Some((actual, expected)) =
            assertion(stmt, &["toEqual", "toBe", "toStrictEqual", "toMatchObject"])
        else {
            return false;
        };
        if let Expression::CallExpression(call) = actual
            && assertion(stmt, &["toEqual", "toBe", "toStrictEqual"]).is_some()
            && !call.optional
            && call.arguments.is_empty()
            && let Expression::StaticMemberExpression(method) = &call.callee
            && !method.optional
            && method.object.is_specific_id(receiver)
            && let Expression::StaticMemberExpression(property) = expected
            && !property.optional
            && property.object.is_specific_id(receiver)
            && property.property.name != getter
        {
            comparisons.push((
                method.property.name.to_string(),
                property.property.name.to_string(),
            ));
            continue;
        }
        // A matcher on the receiver may itself read a getter by key.
        if actual.is_specific_id(receiver) {
            let Expression::ObjectExpression(object) = expected else {
                return false;
            };
            if object.properties.iter().any(|p| matches!(p, ObjectPropertyKind::ObjectProperty(prop) if prop.key.static_name().as_deref() == Some(getter))) { return false; }
        }
        if !passive_value(actual, receiver, getter, &strings)
            || !passive_value(expected, receiver, getter, &strings)
        {
            return false;
        }
    }
    constructed
}

fn passive_value(expr: &Expression<'_>, receiver: &str, getter: &str, strings: &[&str]) -> bool {
    if oracle::safe_mock_expected_object_value(expr)
        || oracle::is_literal_container_expression(expr)
    {
        return true;
    }
    match expr {
        Expression::Identifier(id) => id.name == receiver || strings.contains(&id.name.as_str()),
        Expression::StaticMemberExpression(member)
            if !member.optional && member.property.name != getter =>
        {
            member.object.is_specific_id(receiver)
                || matches!(&member.object, Expression::StaticMemberExpression(base)
                    if !base.optional && base.property.name != getter && base.object.is_specific_id(receiver))
        }
        // A receiver method call is opaque: even `toString()` or `toJSON()`
        // can be user code that rewrites the backing field (#18612 review).
        _ => false,
    }
}

pub(super) fn assertion<'s, 'a>(
    stmt: &'s Statement<'a>,
    matchers: &[&str],
) -> Option<(&'s Expression<'a>, &'s Expression<'a>)> {
    let Statement::ExpressionStatement(stmt) = stmt else {
        return None;
    };
    let Expression::CallExpression(check) = &stmt.expression else {
        return None;
    };
    let Expression::StaticMemberExpression(matcher) = &check.callee else {
        return None;
    };
    let Expression::CallExpression(expect) = &matcher.object else {
        return None;
    };
    if check.optional
        || matcher.optional
        || expect.optional
        || !expect.callee.is_specific_id("expect")
        || !matchers.contains(&matcher.property.name.as_str())
    {
        return None;
    }
    Some((only_argument(expect)?, only_argument(check)?))
}

fn only_argument<'s, 'a>(call: &'s CallExpression<'a>) -> Option<&'s Expression<'a>> {
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    argument.as_expression()
}

/// Each explicit string accounts for one complete output entry. A partial
/// matcher alone cannot establish the unlisted keys of the underlying map.
/// Leave percent encoding, unusual keys, duplicate keys and other values open.
fn string_entries(map: &Expression<'_>) -> Option<String> {
    let Expression::ObjectExpression(map) = map else {
        return None;
    };
    let mut keys = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for prop in &map.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = prop else {
            return None;
        };
        let key = prop.key.static_name()?;
        if prop.computed
            || prop.method
            || prop.shorthand
            || !plain(&key)
            || key == "__proto__"
            || !keys.insert(key.clone())
        {
            return None;
        }
        let mut append = |v: &Expression<'_>| {
            let Expression::StringLiteral(s) = v else {
                return None;
            };
            if !plain(&s.value) {
                return None;
            }
            entries.push(format!("{key}={}", s.value));
            Some(())
        };
        match &prop.value {
            Expression::ArrayExpression(array) => {
                for item in &array.elements {
                    append(item.as_expression()?)?;
                }
            }
            value => append(value)?,
        }
    }
    (!entries.is_empty()).then(|| entries.join("&"))
}

fn plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'*'))
}
