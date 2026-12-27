//! A returned closure can guard a callback with a private boolean (#18990).
//! The externally observable effect is how often the callback runs when the
//! test invokes the *same* closure twice. The assigned boolean stays private to the closure.

use super::*;
use oxc_ast::ast::{CallExpression, VariableDeclarationKind};

type Sources = std::collections::HashMap<PathBuf, String>;
const MAX_BYTES: usize = 65_536;

fn compact(text: &str) -> String {
    text.trim()
        .trim_end_matches(';')
        .split_whitespace()
        .collect()
}

fn spelling(source: &str, node: &impl GetSpan) -> String {
    let span = node.span();
    compact(
        source
            .get(span.start as usize..span.end as usize)
            .unwrap_or(""),
    )
}

fn local<'a>(
    stmt: &'a Statement<'a>,
    kind: VariableDeclarationKind,
) -> Option<(&'a str, Option<&'a Expression<'a>>)> {
    let Statement::VariableDeclaration(decl) = stmt else {
        return None;
    };
    let [binding] = decl.declarations.as_slice() else {
        return None;
    };
    if decl.declare || decl.kind != kind {
        return None;
    }
    Some((
        super::owners::binding_identifier_name(&binding.id)?,
        binding.init.as_ref(),
    ))
}

fn sync_arrow(arrow: &ArrowFunctionExpression<'_>) -> bool {
    !arrow.r#async
        && arrow.params.items.is_empty()
        && arrow.params.rest.is_none()
        && arrow.body.directives.is_empty()
}

/// The baseline calls the callback once if the first invocation sets the
/// flag, twice if it leaves the flag clear. Read the changed write itself,
/// excluding the initializer and any same-spelled writes outside the branch.
pub(super) fn before_count(
    owner: &TypeScriptOwner,
    line: usize,
    old: Option<&str>,
    new: &str,
) -> Option<u8> {
    if owner.owner_kind != OwnerKind::Function
        || owner.params.len() != 1
        || owner.decorated
        || new.len() > 4096
        || !new.contains('=')
    {
        return None;
    }
    let (target, rhs) = new.trim().trim_end_matches(';').split_once('=')?;
    let flag = target.trim().to_string();
    let (prior, expected) = match rhs.trim() {
        "false" => ("true", 1),
        "true" => ("false", 2),
        _ => return None,
    };
    let source = owner.source_text.as_deref()?;
    let offset = line.checked_sub(owner.source_start_line())?;
    if source.len() > MAX_BYTES
        || compact(old?) != format!("{flag}={prior}")
        || source.lines().nth(offset)?.trim() != new.trim()
    {
        return None;
    }
    let assignment = compact(new);
    let callback = owner.params[0].clone();
    super::parse::parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let [Statement::FunctionDeclaration(function)] = parsed.program.body.as_slice() else {
            return None;
        };
        if !parsed.errors.is_empty()
            || function.r#async
            || function.generator
            || function.params.items.first()?.initializer.is_some()
        {
            return None;
        }
        let [init, result, Statement::ReturnStatement(returned)] =
            function.body.as_ref()?.statements.as_slice()
        else {
            return None;
        };
        let (name, Some(Expression::BooleanLiteral(initial))) =
            local(init, VariableDeclarationKind::Let)?
        else {
            return None;
        };
        let (value, None) = local(result, VariableDeclarationKind::Let)? else {
            return None;
        };
        let Expression::ArrowFunctionExpression(arrow) =
            returned.argument.as_ref()?.without_parentheses()
        else {
            return None;
        };
        if name != flag
            || initial.value
            || value == flag
            || value == callback
            || flag == callback
            || !sync_arrow(arrow)
        {
            return None;
        }
        let [
            Statement::IfStatement(guard),
            Statement::ReturnStatement(outer),
        ] = arrow.body.statements.as_slice()
        else {
            return None;
        };
        let Statement::BlockStatement(branch) = &guard.consequent else {
            return None;
        };
        let [call, write] = branch.body.as_slice() else {
            return None;
        };
        let write_line = source
            .get(..write.span().start as usize)?
            .bytes()
            .filter(|b| *b == b'\n')
            .count();
        (guard.alternate.is_none()
            && spelling(source, &guard.test) == format!("!{flag}")
            && spelling(source, call) == format!("{value}={callback}()")
            && write_line == offset
            // A following line can continue the assignment with e.g.
            // `|| true` and leave the flag set on both versions.
            && spelling(source, write) == assignment
            && spelling(source, outer.argument.as_ref()?) == value)
            .then_some(expected)
    })
    .ok()
    .flatten()
}

fn factory_argument(argument: &Argument<'_>, source: &str, helper: Option<&str>) -> bool {
    match argument {
        Argument::ArrowFunctionExpression(arrow) if sync_arrow(arrow) && arrow.expression => {
            let [Statement::ExpressionStatement(body)] = arrow.body.statements.as_slice() else {
                return false;
            };
            match body.expression.without_parentheses() {
                Expression::ObjectExpression(object) => object.properties.is_empty(),
                Expression::NumericLiteral(_)
                | Expression::StringLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_) => true,
                _ => false,
            }
        }
        Argument::CallExpression(call) => {
            helper.is_some_and(|name| spelling(source, call.as_ref()) == format!("{name}({{}})"))
        }
        _ => false,
    }
}

/// Ordinary reach compares module stems. For count credit, an explicit
/// import must name the file we read and an extensionless import must
/// have no competitor (Vitest can prefer `once.js` over `once.ts`).
fn loads_file(root: &Path, test: &Path, specifier: &str, file: &Path) -> bool {
    if !(specifier.starts_with("./") || specifier.starts_with("../"))
        || specifier.ends_with('/')
        || specifier.contains(['\\', '?', '#', '%'])
    {
        return false;
    }
    let Some(base) = relative_import_base(test, specifier) else {
        return false;
    };
    if base == file {
        return true;
    }
    if base.extension().is_some() || base != file.with_extension("") {
        return false;
    }
    let absent = |path: &Path| {
        use crate::analysis::committed_source::{CommittedSourceRead, lookup};
        match lookup(root, path) {
            CommittedSourceRead::AbsentAtHead => true,
            CommittedSourceRead::Committed(_) => false,
            CommittedSourceRead::Worktree => {
                let path = root.join(path);
                crate::analysis::input_boundary::observe_module_read(root, &path, false);
                std::fs::symlink_metadata(path)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            }
        }
    };
    absent(&base)
        && ["js", "mjs", "jsx", "cjs", "ts", "mts", "tsx", "cts", "json"]
            .iter()
            .all(|ext| {
                let sibling = base.with_extension(ext);
                sibling == file || absent(&sibling)
            })
}

/// Some tests pass `constant({})` to the mock factory. Only a local import
/// whose implementation returns its argument from a nullary closure qualifies.
fn constant_helper(test: &TypeScriptTest, sources: &Sources, root: &Path) -> Option<String> {
    test.imports_in_file.iter().find_map(|import| {
        let imported = import.imported.as_ref()?;
        let stem = import.source.strip_prefix("./")?;
        if stem.contains(['/', '.']) || !test.body_text.contains(&format!("{imported}(")) {
            return None;
        }
        let path = test.file.parent()?.join(stem).with_extension("ts");
        if !loads_file(root, &test.file, &import.source, &path) {
            return None;
        }
        let text = sources.get(&path).filter(|s| s.len() <= MAX_BYTES)?;
        let name = imported.clone();
        let valid = super::parse::parse_on_worker(&path, text, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let [Statement::ExportNamedDeclaration(export)] = parsed.program.body.as_slice() else {
                return None;
            };
            let Declaration::FunctionDeclaration(function) = export.declaration.as_ref()? else {
                return None;
            };
            let [param] = function.params.items.as_slice() else {
                return None;
            };
            let argument = super::owners::binding_identifier_name(&param.pattern)?;
            let [Statement::ReturnStatement(ret)] = function.body.as_ref()?.statements.as_slice()
            else {
                return None;
            };
            let Expression::ArrowFunctionExpression(arrow) = ret.argument.as_ref()? else {
                return None;
            };
            Some(
                parsed.errors.is_empty()
                    && function.id.as_ref()?.name.as_str() == name
                    && !function.r#async
                    && !function.generator
                    && param.initializer.is_none()
                    && function.params.rest.is_none()
                    && sync_arrow(arrow)
                    && spelling(source, arrow.as_ref()) == format!("()=>{argument}"),
            )
        })
        .ok()
        .flatten()?;
        valid.then_some(import.local.clone())
    })
}

fn factory<'a>(stmt: &'a Statement<'a>) -> Option<(&'a str, &'a CallExpression<'a>)> {
    let (name, Some(Expression::CallExpression(init))) =
        local(stmt, VariableDeclarationKind::Const)?
    else {
        return None;
    };
    (!init.optional).then_some((name, init))
}

fn invocation<'a>(stmt: &'a Statement<'a>, wrapper: &str, source: &str) -> Option<Option<&'a str>> {
    let (name, call) = if let Some((name, call)) = factory(stmt) {
        (Some(name), call)
    } else {
        let Statement::ExpressionStatement(expr) = stmt else {
            return None;
        };
        let Expression::CallExpression(call) = &expr.expression else {
            return None;
        };
        (None, call.as_ref())
    };
    (spelling(source, call) == format!("{wrapper}()")).then_some(name)
}

/// Admit exactly two straight-line invocations and a count on the original
/// spy. A count after the first invocation alone passes on both versions.
fn witness(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    expected: u8,
    sources: &Sources,
    root: &Path,
) -> Option<(String, usize)> {
    if test.imports_in_file.len() > 8 || !test.mocks_in_file.is_empty() {
        return None;
    }
    let source = sources.get(&test.file).filter(|s| s.len() <= MAX_BYTES)?;
    let imported = |name: &str, from: &str| {
        test.imports_in_file.iter().any(|i| {
            i.source == from
                && i.local == name
                && i.imported.as_deref() == Some(name)
                && !i.namespace
        })
    };
    let registration = ["test", "it"]
        .into_iter()
        .find(|name| imported(name, "vitest"))?;
    if !imported("expect", "vitest")
        || !imported("vi", "vitest")
        || !test.imports_in_file.iter().any(|i| {
            i.local == owner.name
                && i.imported.as_deref() == Some(owner.name.as_str())
                && !i.namespace
                && loads_file(root, &test.file, &i.source, &owner.file)
        })
        || test.conditional_registration.is_some()
        || test.factory_call_line.is_some()
    {
        return None;
    }
    let helper = constant_helper(test, sources, root);
    let owner = owner.name.clone();
    let text = test.body_text.clone();
    super::parse::parse_on_worker(&test.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let mut runtime = parsed
            .program
            .body
            .iter()
            .filter(|stmt| !matches!(stmt, Statement::ImportDeclaration(_)));
        let Statement::ExpressionStatement(expression) = runtime.next()? else {
            return None;
        };
        let Expression::CallExpression(call) = &expression.expression else {
            return None;
        };
        if !parsed.errors.is_empty()
            || runtime.next().is_some()
            || call.optional
            || spelling(source, &call.callee) != registration
            || source.get(call.span.start as usize..call.span.end as usize)? != text
        {
            return None;
        }
        let [
            Argument::StringLiteral(_),
            Argument::ArrowFunctionExpression(arrow),
        ] = call.arguments.as_slice()
        else {
            return None;
        };
        if !sync_arrow(arrow) || arrow.expression {
            return None;
        }
        let [make, wrap, first, rest @ ..] = arrow.body.statements.as_slice() else {
            return None;
        };
        let (mock, factory_call) = factory(make)?;
        let (wrapper, wrapped_call) = factory(wrap)?;
        // A later const shadows imports even at the earlier factory call.
        let shadows_import = |name| {
            ["expect", "vi", owner.as_str()].contains(&name) || helper.as_deref() == Some(name)
        };
        if shadows_import(mock)
            || shadows_import(wrapper)
            || spelling(source, &factory_call.callee) != "vi.fn"
            || spelling(source, wrapped_call) != format!("{owner}({mock})")
        {
            return None;
        }
        match factory_call.arguments.as_slice() {
            [] => {}
            [argument] if factory_argument(argument, source, helper.as_deref()) => {}
            _ => return None,
        }
        let result1 = invocation(first, wrapper, source)?;
        let count = |n| format!("expect({mock}).toHaveBeenCalledTimes({n})");
        let rest = match rest {
            [early, rest @ ..] if spelling(source, early) == count(1) => rest,
            other => other,
        };
        let [second, assertion, tail @ ..] = rest else {
            return None;
        };
        let result2 = invocation(second, wrapper, source)?;
        if spelling(source, assertion) != count(expected)
            || [result1, result2]
                .into_iter()
                .flatten()
                .any(|n| shadows_import(n) || [mock, wrapper].contains(&n))
        {
            return None;
        }
        match tail {
            [] => {}
            [identity]
                if spelling(source, identity)
                    == format!("expect({}).toBe({})", result1?, result2?) => {}
            _ => return None,
        }
        let assertion_line = source
            .get(..assertion.span().start as usize)?
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1;
        Some((mock.to_string(), assertion_line))
    })
    .ok()
    .flatten()
}

/// Only this change sees the projected count. In particular a sibling
/// identity assertion is neither evidence about the number of invocations
/// nor an unresolved request to compare a return value with a literal.
pub(super) fn observer_tests(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner: &TypeScriptOwner,
    expected: u8,
    sources: Option<&Sources>,
    workspace_root: Option<&Path>,
) -> Vec<TypeScriptTest> {
    candidates
        .iter()
        .map(|candidate| {
            let mut test = candidate.test.clone();
            test.assertions.retain(|assertion| {
                assertion
                    .mock_payload
                    .as_ref()
                    .is_some_and(|payload| payload.kind == TypeScriptMockPayloadKind::CalledTimes)
            });
            if !test.assertions.is_empty()
                && candidate.relation == TypeScriptRelationKind::DirectOwnerCall
                && let (Some(sources), Some(root)) = (sources, workspace_root)
                && let Some((name, line)) = witness(&test, owner, expected, sources, root)
                && let Some(assertion) = test.assertions.iter_mut().rev().find(|assertion| {
                    assertion.line == line
                        && assertion.mock_payload.as_ref().is_some_and(|payload| {
                            payload.target == name && payload.expected == expected.to_string()
                        })
                })
            {
                assertion.oracle_strength = OracleStrength::Strong;
            }
            test
        })
        .collect()
}
