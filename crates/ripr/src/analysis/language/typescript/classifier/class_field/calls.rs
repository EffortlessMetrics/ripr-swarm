//! Bind a direct Vitest assertion to a freshly constructed receiver.

use super::*;
use std::collections::BTreeSet;

const MAX_CHECKS: usize = 16;

/// Restrict the proof to the root package and ordinary Vitest discovery.
/// Another package's script can select a custom setup or skip this test.
/// Require absence in the same snapshot as the inputs, including for a
/// nested package with no declaration in the root manifest.
fn plain_package(root: &Path, owner: &Path, test: &Path) -> Option<()> {
    for file in [owner, test] {
        let path = file.strip_prefix(root).unwrap_or(file);
        if path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return None;
        }
        for dir in path.parent()?.ancestors() {
            // Discovery walks the disk. A locally deleted runner config
            // may still install a setup file in the committed version.
            if crate::analysis::committed_source::snapshot_inputs_differ_in(root, dir) {
                return None;
            }
            if dir.as_os_str().is_empty() {
                break;
            }
            if related_tests::import_file_present(root, &dir.join("package.json"))? {
                return None;
            }
        }
    }
    let source = bounded_read::read_small_source(root, Path::new("package.json"))?;
    let value: serde_json::Value = serde_json::from_str(&source).ok()?;
    let package = value.as_object()?;
    if package.contains_key("workspaces") {
        return None;
    }
    if let Some(scripts) = package.get("scripts") {
        let scripts = scripts.as_object()?;
        if !scripts.is_empty()
            && (scripts.len() != 1
                || !matches!(scripts.get("test")?.as_str()?, "vitest" | "vitest run"))
        {
            return None;
        }
    }
    Some(())
}

/// Bind the extracted assertions to the parsed calls by byte offset. Require
/// every registration in this file to be a direct, side-effect-free check.
pub(super) fn checked_calls(
    owner: &TypeScriptOwner,
    sources: &HashMap<PathBuf, String>,
    workspace: direct_comparison::Workspace<'_>,
    rows: &[TypeScriptRelatedCandidate<'_>],
) -> Option<Vec<Check>> {
    let root = workspace.root?;
    let class = owner.class_name.as_deref()?;
    let test = rows.first()?.test;
    let source = sources.get(&test.file)?;
    if rows.len() > MAX_CHECKS
        || matches!(class, "it" | "test" | "expect" | "vi" | "beforeEach")
        || source.len() as u64 > bounded_read::MAX_WITNESS_SOURCE_BYTES
        || !test.mocks_in_file.is_empty()
        || !test.file.to_str()?.ends_with(".test.ts")
        || rows.iter().any(|row| {
            row.test.file != test.file
                || row.relation != TypeScriptRelationKind::ReceiverOwnerCall
                || row.owner_path() != TypeScriptOwnerPathDisposition::TrustedOwnerPath
                || row.test.assertion_admission != TypeScriptAssertionAdmission::Recognized
        })
    {
        return None;
    }
    let import = test.imports_in_file.iter().find(|i| i.local == class)?;
    if !direct_comparison::exact_owner_file(root, &test.file, &import.source, &owner.file)
        || !related_tests::method_call_receivers(test, owner, workspace.alias_map, Some(root))?
            .constructors
            .iter()
            .any(|name| name == class)
    {
        return None;
    }
    let class = class.to_owned();
    let method = owner.name.clone();
    let path = import.source.clone();
    let mut checks = parse_on_worker(&test.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [
            Statement::ImportDeclaration(a),
            Statement::ImportDeclaration(b),
            registrations @ ..,
        ] = parsed.program.body.as_slice()
        else {
            return None;
        };
        let mut names = BTreeSet::new();
        for import in [a, b] {
            if import.import_kind != ImportOrExportKind::Value || import.with_clause.is_some() {
                return None;
            }
            for spec in import.specifiers.as_ref()? {
                let ImportDeclarationSpecifier::ImportSpecifier(spec) = spec else {
                    return None;
                };
                let name = spec.local.name.as_str();
                if spec.import_kind != ImportOrExportKind::Value
                    || spec.imported.name() != spec.local.name
                    || !names.insert(name)
                    || !(import.source.value == path.as_str() && name == class
                        || import.source.value == "vitest"
                            && matches!(name, "it" | "test" | "expect" | "beforeEach" | "vi"))
                {
                    return None;
                }
            }
        }
        if !names.contains(class.as_str())
            || !names.contains("expect")
            || registrations.len() > MAX_CHECKS
        {
            return None;
        }
        registrations
            .iter()
            .map(|statement| check(statement, &names, &class, &method))
            .collect::<Option<Vec<_>>>()
    })
    .ok()??;
    // The workspace checks can be expensive. Only a closed registration
    // with one admitted assertion per row needs them.
    if checks.len() != rows.len()
        || sources
            .keys()
            .any(|file| setup_file_mocks::is_runner_config_source(file))
        || gap_reach::import_may_be_remapped(root, workspace.alias_map, &test.file)
    {
        return None;
    }
    plain_package(root, &owner.file, &test.file)?;
    rows.iter()
        .map(|row| {
            let [assertion] = row.test.assertions.as_slice() else {
                return None;
            };
            if assertion.oracle_kind != OracleKind::ExactValue
                || assertion.oracle_strength != OracleStrength::Strong
                || assertion.matcher != "toBe"
            {
                return None;
            }
            let offset = assertion.observed_start?;
            let index = checks.iter().position(|call| call.offset == offset)?;
            Some(checks.swap_remove(index))
        })
        .collect()
}

fn check(
    statement: &Statement<'_>,
    names: &BTreeSet<&str>,
    class: &str,
    method: &str,
) -> Option<Check> {
    let Statement::ExpressionStatement(registration) = statement else {
        return None;
    };
    let Expression::CallExpression(register) = &registration.expression else {
        return None;
    };
    let Expression::Identifier(runner) = &register.callee else {
        return None;
    };
    let [
        Argument::StringLiteral(_),
        Argument::ArrowFunctionExpression(callback),
    ] = register.arguments.as_slice()
    else {
        return None;
    };
    if register.optional
        || !matches!(runner.name.as_str(), "it" | "test")
        || !names.contains(runner.name.as_str())
        || callback.r#async
        || callback.expression
        || !callback.params.items.is_empty()
        || callback.params.rest.is_some()
    {
        return None;
    }
    let [Statement::ExpressionStatement(statement)] = callback.body.statements.as_slice() else {
        return None;
    };
    let Expression::CallExpression(matcher) = &statement.expression else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &matcher.callee else {
        return None;
    };
    let [Argument::NumericLiteral(expected)] = matcher.arguments.as_slice() else {
        return None;
    };
    let Expression::CallExpression(expect) = &member.object else {
        return None;
    };
    let [Argument::CallExpression(call)] = expect.arguments.as_slice() else {
        return None;
    };
    let [Argument::NumericLiteral(input)] = call.arguments.as_slice() else {
        return None;
    };
    let Expression::StaticMemberExpression(callee) = &call.callee else {
        return None;
    };
    let Expression::NewExpression(receiver) = &callee.object else {
        return None;
    };
    if matcher.optional
        || member.optional
        || expect.optional
        || call.optional
        || callee.optional
        || member.property.name != "toBe"
        || !matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
        || callee.property.name != method
        || !receiver.arguments.is_empty()
        || !matches!(&receiver.callee, Expression::Identifier(id) if id.name == class)
    {
        return None;
    }
    Some(Check {
        offset: call.span.start,
        input: integer(input)?,
        expected: integer(expected)?,
    })
}

#[test]
fn a_locally_deleted_runner_config_can_still_override_the_method() -> std::io::Result<()> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}")?;
    let check = || plain_package(root, Path::new("src/m.ts"), Path::new("test/m.test.ts"));
    assert_eq!(check(), Some(()));
    let overlay =
        CommittedSourceOverlay::from_entries(root, []).with_snapshot_inputs(&["vitest.config.ts"]);
    assert_eq!(
        with_overlay(Some(std::sync::Arc::new(overlay)), check),
        None
    );
    Ok(())
}
