//! #21728: a synchronous method on a fresh argument can pass the result
//! back to a local. Pair the two calls and the capture before lending any
//! boundary credit. Never treat the local as the function's return value.

use super::*;
use oxc_ast::ast::CallExpression;

pub(super) type Sources = std::collections::HashMap<PathBuf, String>;

fn javascript<'a>(sources: &'a Sources, file: &Path) -> Option<&'a str> {
    let text = sources.get(file)?;
    if !matches!(file.extension()?.to_str()?, "js" | "cjs")
        || text.len() as u64 > bounded_read::MAX_WITNESS_SOURCE_BYTES
        // Parsing can succeed for a numeric string escape that prevents
        // the whole strict-mode script from loading (even in a test title).
        || text.as_bytes().windows(2).any(|pair| matches!(pair, [b'\\', b'0'..=b'9']))
    {
        return None;
    }
    Some(text)
}

/// Node reads both fields during loading. Require strings when present
/// and reject ambiguous duplicates instead of taking the last JSON value.
#[derive(serde::Deserialize)]
struct NodePackage {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, rename = "name")]
    _name: String,
}

/// A `.js` file in a module package has no CommonJS require/exports.
/// Respect the nearest manifest in the same snapshot as the analyzed code.
fn commonjs(root: &Path, file: &Path) -> Option<bool> {
    for dir in file.parent()?.ancestors() {
        let manifest = dir.join("package.json");
        // Ascend only past proven absence. A closer symlink, unsupported
        // object or failed metadata read cannot establish the package type.
        if related_tests::import_file_present(root, &manifest)? {
            let text = bounded_read::read_small_source(root, &manifest)?;
            // A .cjs entry point still needs a readable package object.
            if !text.trim_start().starts_with('{') {
                return None;
            }
            let package: NodePackage = serde_json::from_str(&text).ok()?;
            return Some(
                file.extension()? == "cjs" || matches!(package.kind.as_str(), "" | "commonjs"),
            );
        }
    }
    Some(true)
}

// The syntax parser alone accepts strict-mode reserved bindings.
fn valid_binding(name: &str) -> bool {
    !matches!(name, "arguments" | "eval") && !oxc_syntax::keyword::is_reserved_keyword(name)
}

/// The literal input at which the old guard forwarded the input itself,
/// and the method that now receives a different literal on that same input.
pub(super) struct Capture {
    method: String,
    input: i64,
}

pub(super) fn changed_capture(
    owner: &TypeScriptOwner,
    line: usize,
    previous: &str,
    sources: &Sources,
) -> Option<Capture> {
    // Avoid CommonJS wrapper parameters and bindings the test also imports.
    if !valid_binding(&owner.name)
        || matches!(
            owner.name.as_str(),
            "module" | "exports" | "require" | "__filename" | "__dirname" | "assert" | "test"
        )
    {
        return None;
    }
    let source = javascript(sources, &owner.file)?;
    let name = owner.name.clone();
    let previous = previous.trim().to_owned();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let [Statement::FunctionDeclaration(function), export] = parsed.program.body.as_slice()
        else {
            return None;
        };
        // The whole module declares and exports this function. No other
        // statement can replace the export or the callback's receiver.
        let (
            AssignmentTarget::StaticMemberExpression(target),
            Expression::ObjectExpression(exports),
        ) = assignment(export)?
        else {
            return None;
        };
        let [Property::ObjectProperty(slot)] = exports.properties.as_slice() else {
            return None;
        };
        if !parsed.errors.is_empty()
            || function.id.as_ref()?.name != name.as_str()
            || identifier(&target.object)? != "module"
            || target.property.name != "exports"
            || !slot.shorthand
            || identifier(&slot.value)? != name
        {
            return None;
        }
        let (receiver, scalar) = parameters(function)?;
        let [Statement::IfStatement(branch)] = function.body.as_ref()?.statements.as_slice() else {
            return None;
        };
        let Expression::LogicalExpression(range) = &branch.test else {
            return None;
        };
        let (Expression::BinaryExpression(lower), Expression::BinaryExpression(upper)) =
            (&range.left, &range.right)
        else {
            return None;
        };
        let input = integer(&upper.right)?;
        if receiver == scalar
            || !valid_binding(receiver)
            || !valid_binding(scalar)
            || range.operator != LogicalOperator::And
            || lower.operator != BinaryOperator::GreaterEqualThan
            || upper.operator != BinaryOperator::LessThan
            || identifier(&lower.left)? != scalar
            || identifier(&upper.left)? != scalar
            || integer(&lower.right)? > input
        {
            return None;
        }
        // Reconstruct the old line at the actual upper comparison token.
        // A <= changed inside a comment is not this edit.
        let end = upper.left.span().end as usize;
        let between = source.get(end..upper.right.span().start as usize)?;
        let at = end + between.find('<')?;
        let prefix = source.get(..at)?;
        if between.trim() != "<" || prefix.lines().count() != line {
            return None;
        }
        let before = prefix.rsplit('\n').next()?.trim_start();
        let after = source.get(at + 1..)?.lines().next()?.trim_end();
        if previous.strip_prefix(before)?.strip_prefix("<=")? != after {
            return None;
        }
        let (method, forwarded) = sent_value(&branch.consequent, receiver)?;
        let (other, fallback) = sent_value(branch.alternate.as_ref()?, receiver)?;
        (method == other && identifier(forwarded)? == scalar && integer(fallback)? != input).then(
            || Capture {
                method: method.to_owned(),
                input,
            },
        )
    })
    .ok()?
}

fn invocation<'a>(statement: &'a Statement<'a>) -> Option<&'a CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    (!call.optional).then_some(call)
}

fn sent_value<'a>(arm: &'a Statement<'a>, receiver: &str) -> Option<(&'a str, &'a Expression<'a>)> {
    let arm = if let Statement::BlockStatement(block) = arm {
        let [statement] = block.body.as_slice() else {
            return None;
        };
        statement
    } else {
        arm
    };
    let call = invocation(arm)?;
    let [value] = call.arguments.as_slice() else {
        return None;
    };
    Some((member(&call.callee, receiver)?, value.as_expression()?))
}

impl Capture {
    pub(super) fn observed_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner: &TypeScriptOwner,
        sources: &Sources,
        root: &Path,
    ) -> Option<bool> {
        let source = javascript(sources, &test.file)?;
        let import = test.imports_in_file.iter().find(|i| {
            i.local == owner.name && i.imported.as_deref() == Some(owner.name.as_str())
        })?;
        // A final dot segment requests a directory, even if normalizing
        // the specifier would produce the owner's file name.
        if test.require_rebound_in_file
            || matches!(import.source.rsplit('/').next()?, "." | "..")
            || !direct_comparison::exact_owner_file(root, &test.file, &import.source, &owner.file)
        {
            return None;
        }
        let base = relative_import_base(&test.file, &import.source)?;
        // Node tries the exact name before adding .js (never .cjs). A
        // deleted or renamed bare file can still win at the analyzed HEAD.
        if base != owner.file
            && (owner.file.extension()? != "js"
                || crate::analysis::committed_source::removed_module_name(root, &base)
                || related_tests::import_file_present(root, &base)?)
        {
            return None;
        }
        let offset = assertion.observed_start?;
        let name = owner.name.clone();
        let specifier = import.source.clone();
        let body = test.body_text.clone();
        let method = self.method.clone();
        let input = self.input;
        let matches = parse_on_worker(&test.file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let [a, b, c, Statement::ExpressionStatement(register)] =
                parsed.program.body.as_slice()
            else {
                return None;
            };
            let imports = [required(a)?, required(b)?, required(c)?];
            let Expression::CallExpression(run) = &register.expression else {
                return None;
            };
            if !parsed.errors.is_empty()
                || identifier(&run.callee)? != "test"
                || !imports.contains(&("node:test", "test", true))
                || !imports.contains(&("node:assert", "assert", false))
                || !imports.contains(&(specifier.as_str(), name.as_str(), true))
                || source.get(run.span.start as usize..run.span.end as usize)? != body
            {
                return None;
            }
            let [
                Statement::VariableDeclaration(decl),
                Statement::ExpressionStatement(invoke),
                check,
            ] = registration_body(&register.expression)?
            else {
                return None;
            };
            let [local] = decl.declarations.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(binding) = &local.id else {
                return None;
            };
            let captured = binding.name.as_str();
            let [Argument::ObjectExpression(object), value] = call(&invoke.expression, &name)?
            else {
                return None;
            };
            let [Property::ObjectProperty(property)] = object.properties.as_slice() else {
                return None;
            };
            let check = invocation(check)?;
            let [actual, expected] = check.arguments.as_slice() else {
                return None;
            };
            Some(
                decl.kind == VariableDeclarationKind::Let
                    && local.init.is_none()
                    && valid_binding(captured)
                    && captured != "assert"
                    && captured != name
                    && integer(value.as_expression()?)? == input
                    && copies_argument(property, &method, captured)?
                    && member(&check.callee, "assert")? == "strictEqual"
                    && actual.span().start == offset
                    && identifier(actual.as_expression()?)? == captured
                    && integer(expected.as_expression()?)? == input,
            )
        })
        .ok()??;
        Some(matches && commonjs(root, &owner.file)? && commonjs(root, &test.file)?)
    }
}

/// Only a simple top-level require can precede the registration. In
/// particular, no setup statement can replace the assertion or owner.
fn required<'a>(statement: &'a Statement<'a>) -> Option<(&'a str, &'a str, bool)> {
    let Statement::VariableDeclaration(decl) = statement else {
        return None;
    };
    let [local] = decl.declarations.as_slice() else {
        return None;
    };
    let [Argument::StringLiteral(module)] = call(local.init.as_ref()?, "require")? else {
        return None;
    };
    let (id, destructured) = match &local.id {
        BindingPattern::BindingIdentifier(id) => (id, false),
        BindingPattern::ObjectPattern(pattern) if pattern.rest.is_none() => {
            let [prop] = pattern.properties.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(id) = &prop.value else {
                return None;
            };
            if !prop.shorthand || prop.computed {
                return None;
            }
            (id, true)
        }
        _ => return None,
    };
    (decl.kind == VariableDeclarationKind::Const).then_some((
        module.value.as_str(),
        id.name.as_str(),
        destructured,
    ))
}

fn copies_argument(
    property: &oxc_ast::ast::ObjectProperty<'_>,
    method: &str,
    local: &str,
) -> Option<bool> {
    let PropertyKey::StaticIdentifier(key) = &property.key else {
        return None;
    };
    let Expression::FunctionExpression(callback) = &property.value else {
        return None;
    };
    let [param] = callback.params.items.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(param_name) = &param.pattern else {
        return None;
    };
    let [write] = callback.body.as_ref()?.statements.as_slice() else {
        return None;
    };
    let (AssignmentTarget::AssignmentTargetIdentifier(target), value) = assignment(write)? else {
        return None;
    };
    Some(
        key.name == method
            && property.method
            && !property.computed
            && property.kind == PropertyKind::Init
            && !callback.r#async
            && !callback.generator
            && callback.params.rest.is_none()
            && param.initializer.is_none()
            && valid_binding(&param_name.name)
            && param_name.name != local
            && target.name == local
            && identifier(value)? == param_name.name.as_str(),
    )
}
