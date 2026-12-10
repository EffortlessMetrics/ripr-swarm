//! A query-string assertion can reach a getter without testing the non-string
//! arm of its serializer (#13726). Compare the complete asserted output with
//! a literal observation of the same receiver's backing field.

use super::*;
use oxc_ast::ast::{CallExpression, ForStatementLeft};
use oxc_span::ContentEq;

pub(super) fn unwitnessed_string_branch(
    owner: &TypeScriptOwner,
    old: &str,
    new: &str,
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
        if !candidate.relation.uses_oracle() || test.body_text.matches(&owner.name).count() != 1 {
            return None;
        }
        let receiver = observed_string_entries(&test.file, &test.body_text, &owner.name, &field)?;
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

/// The two direct assertions must be consecutive statements in the test
/// callback: writes or helpers between them would decouple their values.
fn observed_string_entries(file: &Path, test: &str, getter: &str, field: &str) -> Option<String> {
    let getter = getter.to_owned();
    let field = field.to_owned();
    parse_on_worker(file, test, move |file, text, arena| {
        let tree = Parser::new(arena, text, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let [Statement::ExpressionStatement(stmt)] = tree.program.body.as_slice() else {
            return None;
        };
        let Expression::CallExpression(registration) = &stmt.expression else {
            return None;
        };
        let [
            Argument::StringLiteral(_),
            Argument::ArrowFunctionExpression(callback),
        ] = registration.arguments.as_slice()
        else {
            return None;
        };
        callback.body.statements.windows(2).find_map(|pair| {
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
            (string_entries(fields)? == output.value.as_str()).then(|| receiver.to_owned())
        })
    })
    .ok()
    .flatten()
}

fn assertion<'s, 'a>(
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
