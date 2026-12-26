//! A changed literal fallback in os.environ.get is observable only when the
//! test establishes that the key is absent. A write of that key masks it.

use super::admission::dotted_name;
use super::approx_band::parse_expression;
use super::fixtures::fixture_injects_parameter;
use super::module_constants::ModuleBindingFacts;
use super::module_value::{ForeignWrites, keep_unshadowed};
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, owner_module_callees, owner_module_paths,
};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start, test_body};
use super::{PythonFramework, PythonOwner};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};

pub(super) struct EnvironmentReading {
    pub(super) key: String,
    pub(super) distinguishes: bool,
}

/// Only a single lookup, optionally surrounded by literal f-string text.
struct ReturnedLookup {
    key: String,
    default: String,
    prefix: String,
    suffix: String,
}

fn string(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(literal) => match &literal.value {
            Constant::Str(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}

fn returned_lookup(line: &str) -> Option<ReturnedLookup> {
    let expr = parse_expression(line.trim().strip_prefix("return ")?)?;
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut lookup = None;
    if let Expr::JoinedStr(joined) = &expr {
        for part in &joined.values {
            if let Expr::FormattedValue(formatted) = part {
                if lookup.is_some()
                    || formatted.conversion != ast::ConversionFlag::None
                    || formatted.format_spec.is_some()
                {
                    return None;
                }
                lookup = Some(formatted.value.as_ref());
            } else if lookup.is_some() {
                suffix.push_str(string(part)?);
            } else {
                prefix.push_str(string(part)?);
            }
        }
    } else {
        lookup = Some(&expr);
    }
    let Expr::Call(call) = lookup? else {
        return None;
    };
    let [key, default] = call.args.as_slice() else {
        return None;
    };
    if !call.keywords.is_empty() || dotted_name(&call.func)?.as_str() != "os.environ.get" {
        return None;
    }
    Some(ReturnedLookup {
        key: string(key)?.to_owned(),
        default: string(default)?.to_owned(),
        prefix,
        suffix,
    })
}

/// Only ordinary imports, declarations and known pytest.fixture registrations
/// can establish the builtin here. An arbitrary decorator or a dynamic
/// registration can publish `monkeypatch` under another Python name.
pub(super) fn plain_fixture_scope(file: &std::path::Path, source: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    let authentic_pytest = module.body.iter().any(|stmt| matches!(stmt, Stmt::Import(import)
        if import.names.iter().any(|alias| alias.name.as_str() == "pytest" && alias.asname.is_none())))
        && ModuleBindingFacts::of(source, &module.body).bound_once("pytest");
    module.body.iter().all(|stmt| match stmt {
        Stmt::Import(_) | Stmt::ImportFrom(_) => true,
        Stmt::Expr(expr) => string(&expr.value).is_some(),
        Stmt::FunctionDef(def) => def.decorator_list.iter().all(|decorator| {
            let callee = match decorator {
                Expr::Call(call)
                    if call.args.is_empty()
                        && call.keywords.iter().all(|kw| {
                            kw.arg.as_ref().is_some_and(|name| {
                                matches!(name.as_str(), "autouse" | "params" | "scope" | "ids")
                            })
                        }) =>
                {
                    call.func.as_ref()
                }
                expr => expr,
            };
            authentic_pytest && dotted_name(callee).as_deref() == Some("pytest.fixture")
        }),
        _ => false,
    })
}

/// Whether a file's only dynamic-writer spelling is `monkeypatch`, used only
/// as a bare `def` parameter or as the receiver of `setenv(` or `delenv(`.
/// Those calls change `os.environ`, never a module attribute, so the
/// file's words need not count as possible attribute writes (#13723). Any
/// other use (`monkeypatch.setattr`, an annotation, a helper argument, an
/// alias) or any other writer spelling keeps the whole file dynamic.
pub(super) fn environment_only_monkeypatch(source: &str) -> bool {
    use super::module_constants::mentions_identifier;
    use super::module_value::DYNAMIC_WRITERS;
    use rustpython_parser::{Mode, Tok, lexer::lex};
    if !mentions_identifier(source, "monkeypatch")
        || source.contains("sys.modules")
        || DYNAMIC_WRITERS
            .iter()
            .any(|writer| *writer != "monkeypatch" && mentions_identifier(source, writer))
    {
        return false;
    }
    let Ok(tokens) = lex(source, Mode::Module)
        .map(|token| token.map(|(tok, _)| tok))
        .collect::<Result<Vec<_>, _>>()
    else {
        return false;
    };
    // Depth of the parentheses of the `def` header being read, if any.
    let mut header: Option<usize> = None;
    for (at, tok) in tokens.iter().enumerate() {
        let previous = at.checked_sub(1).and_then(|before| tokens.get(before));
        let next = tokens.get(at + 1);
        match tok {
            Tok::Lpar if header.is_some() => header = header.map(|depth| depth + 1),
            Tok::Lpar
                if matches!(previous, Some(Tok::Name { .. }))
                    && matches!(
                        at.checked_sub(2).and_then(|i| tokens.get(i)),
                        Some(Tok::Def)
                    ) =>
            {
                header = Some(1);
            }
            Tok::Rpar if header.is_some() => {
                header = header.and_then(|depth| depth.checked_sub(1).filter(|d| *d > 0));
            }
            Tok::Name { name } if name.as_str() == "monkeypatch" => {
                let parameter = header == Some(1)
                    && matches!(previous, Some(Tok::Lpar | Tok::Comma))
                    && matches!(next, Some(Tok::Rpar | Tok::Comma));
                let environment_call = matches!(next, Some(Tok::Dot))
                    && matches!(tokens.get(at + 2), Some(Tok::Name { name })
                        if matches!(name.as_str(), "setenv" | "delenv"))
                    && matches!(tokens.get(at + 3), Some(Tok::Lpar))
                    && !matches!(previous, Some(Tok::Dot));
                if !(parameter || environment_call) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

pub(super) fn environment_default_reading(
    owner: &PythonOwner,
    foreign: &ForeignWrites,
    source: &str,
    line: usize,
    before: &str,
    after: &str,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<EnvironmentReading> {
    // The related test's own `monkeypatch.setenv`/`delenv` would otherwise
    // mark every word of its file as a possible attribute write.
    let foreign = foreign.environment_view().unwrap_or(foreign);
    if !after.contains("environ")
        || owner.owner_kind != Some(OwnerKind::Function)
        || !owner.parameters.is_empty()
        || !owner.decorators.is_empty()
        || !owner.class_path.is_empty()
        || foreign.shares_module_name()
        || foreign.reflection_elsewhere()
        || [&owner.name[..], "os", "environ", "get", "setenv", "delenv"]
            .iter()
            .any(|name| foreign.may_rebind(name, &owner.file))
    {
        return None;
    }
    let old = returned_lookup(before)?;
    let new = returned_lookup(after)?;
    if old.key.is_empty()
        || old.key.contains(['\0', '='])
        || old.key != new.key
        || old.default == new.default
        || old.prefix != new.prefix
        || old.suffix != new.suffix
    {
        return None;
    }
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    let bindings = ModuleBindingFacts::of(source, &module.body);
    if !bindings.bound_once("os") || !bindings.bound_once(&owner.name)
        || bindings.assigns_dunder()
        || ["environ", "get", "setenv", "delenv"].iter().any(|name| bindings.may_assign_attribute(name))
        || !module.body.iter().any(|stmt| matches!(stmt, Stmt::Import(import)
            if import.names.iter().any(|alias| alias.name.as_str() == "os" && alias.asname.is_none()))) {
        return None;
    }
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    })?;
    // Ignore a docstring; no call, reassignment, early return or guard may
    // intervene between entry and this return.
    let body = match function.body.as_slice() {
        [Stmt::Expr(doc), rest @ ..] if string(&doc.value).is_some() => rest,
        rest => rest,
    };
    let [Stmt::Return(ret)] = body else {
        return None;
    };
    if line_for_range_start(&SourceText::new(source), ret.range()) != line
        || source.lines().nth(line.checked_sub(1)?)?.trim() != after.trim()
    {
        return None;
    }
    // The one eligible row owns both the setup and the exact assertion.
    // Combining a masked row with an unresolved or a different observer
    // would attribute the verdict to a setup it did not run.
    let [candidate] = candidates else {
        return None;
    };
    let distinguishes = row_distinguishes(owner, candidate, &old, &new)?;
    Some(EnvironmentReading {
        key: old.key,
        distinguishes,
    })
}

fn row_distinguishes(
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    old: &ReturnedLookup,
    new: &ReturnedLookup,
) -> Option<bool> {
    let test = candidate.test;
    if !matches!(
        candidate.relation,
        PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
    ) || test.framework != PythonFramework::Pytest
        || !test.decorators.is_empty()
        || test.fixtures.as_slice() != ["monkeypatch"]
        || !fixture_injects_parameter(&test.body_text, "monkeypatch")
        || !test.constant_rebinding.builtin_monkeypatch
        || test.constant_rebinding.fixture_substitution
        || !test.constant_rebinding.patched_inputs.is_empty()
        || !test.activation_controls.is_empty()
        || test.constant_rebinding.edited_in_diff
        || test.qualified_name != test.name
    {
        return None;
    }
    let body = test_body(test)?;
    let [Stmt::Expr(setup), Stmt::Assert(pin)] = body.as_slice() else {
        return None;
    };
    let Expr::Call(setup) = setup.value.as_ref() else {
        return None;
    };
    let (key, value) = match (
        dotted_name(&setup.func)?.as_str(),
        setup.args.as_slice(),
        setup.keywords.as_slice(),
    ) {
        ("monkeypatch.setenv", [key, value], []) => (string(key)?, Some(string(value)?)),
        ("monkeypatch.delenv", [key], [kw])
            if kw.arg.as_ref().is_some_and(|id| id.as_str() == "raising")
                && matches!(&kw.value, Expr::Constant(c) if c.value==Constant::Bool(false)) =>
        {
            (string(key)?, None)
        }
        _ => return None,
    };
    if key != old.key || value.is_some_and(|v| v.contains('\0')) || pin.msg.is_some() {
        return None;
    }
    let Expr::Compare(compare) = pin.test.as_ref() else {
        return None;
    };
    if compare.ops.as_slice() != [ast::CmpOp::Eq] {
        return None;
    }
    let [right] = compare.comparators.as_slice() else {
        return None;
    };
    let (call, expected) = match (compare.left.as_ref(), right) {
        (Expr::Call(call), literal) | (literal, Expr::Call(call)) => (call, string(literal)?),
        _ => return None,
    };
    let Expr::Name(name) = call.func.as_ref() else {
        return None;
    };
    let callee = name.id.to_string();
    let modules = owner_module_paths(&owner.file);
    let direct_import = test.imports.iter().any(|import| {
        import.alias == callee
            && import.imported == owner.name
            && modules.contains(&import.source_module)
    });
    if !direct_import
        || !call.args.is_empty()
        || !call.keywords.is_empty()
        || !keep_unshadowed(test, owner_module_callees(test, owner)).contains(&callee)
    {
        return None;
    }
    let result = |look: &ReturnedLookup| {
        format!(
            "{}{}{}",
            look.prefix,
            value.unwrap_or(&look.default),
            look.suffix
        )
    };
    let before = result(old) == expected;
    let after = result(new) == expected;
    if before != after {
        return Some(true);
    }
    // Masked means a passing output pin on the supplied value; do not
    // diagnose a fallback gap from an assertion that already fails.
    (value.is_some() && before).then_some(false)
}

#[cfg(test)]
#[path = "environment_default_tests.rs"]
mod tests;
