//! Bounded AST-backed discrimination for direct two-boolean match inputs.
//!
//! This is a producer of discrimination evidence, not a class override. The
//! ordinary stage combiner still decides the finding. Unsupported source,
//! ownership, control flow, or oracle shapes leave existing evidence unchanged.

use crate::analysis::classify::ProbeContext;
use crate::analysis::rust_index::find_file_facts;
use crate::analysis::syntax::{parse_clean_source_file, unraw_identifier};
use crate::domain::{Confidence, Probe, ProbeFamily, RelationReason, StageEvidence, StageState};
use ra_ap_syntax::ast::{HasArgList, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};
use std::path::{Component, Path, PathBuf};

struct ArmWitness {
    input: [bool; 2],
    result: String,
}

/// Refine only the missing discriminator; never repair reach or propagation.
pub(super) fn discrimination(
    context: &ProbeContext<'_>,
    observe: &StageEvidence,
    current: &StageEvidence,
) -> Option<StageEvidence> {
    if context.probe.family != ProbeFamily::MatchArm
        || observe.state != StageState::Yes
        || current.state != StageState::Weak
        || !current.summary.contains("observation_unverified")
        || !context.workspace_complete
    {
        return None;
    }
    let owner = context.owner_fn?;
    if context.probe.owner.as_ref() != Some(&owner.id)
        || context
            .index
            .functions()
            .iter()
            .filter(|f| unraw_identifier(&f.name) == unraw_identifier(&owner.name))
            .count()
            != 1
    {
        return None;
    }
    let facts = find_file_facts(context.index, &owner.file)?;
    let same_source = find_file_facts(context.index, &context.probe.location.file)
        .is_some_and(|probe_facts| std::ptr::eq(facts.data(), probe_facts.data()))
        || same_current_file(
            context,
            &owner.file,
            &context.probe.location.file,
            &facts.source,
        );
    if !same_source || facts.used_lexical_fallback {
        return None;
    }
    let root = parsed(&facts.source)?;
    let function = named_function(&root, &owner.name)?;
    let witness = current_arm(&facts.source, &function, context.probe)?;

    for (test, reason) in &context.related_tests {
        if *reason != RelationReason::DirectOwnerCall {
            continue;
        }
        let Some(test_facts) = find_file_facts(context.index, &test.file) else {
            continue;
        };
        if !assertion_namespace_verified(context.index, &owner.file, &test.file)
            || context.test_file_imports_foreign_callee_name(
                &test.file,
                &test_facts.source,
                &owner.name,
            )
        {
            continue;
        }
        let Some(test_root) = parsed(&test_facts.source) else {
            continue;
        };
        if !test_namespace_is_plain(&test_root) {
            continue;
        }
        let Some(test_function) = named_function(&test_root, &test.name) else {
            continue;
        };
        if observed_equality(&test_function, &owner.name, &witness) {
            return Some(StageEvidence::new(
                StageState::Yes,
                Confidence::High,
                "Exact boolean tuple input selects this current arm; equality observes its current literal result",
            ));
        }
    }
    None
}

/// Whether `test_file`'s bare assertion macros (`assert_eq!`) are read from
/// a namespace its own parse can see, for an owner in `owner_file`. A
/// physical child file can inherit a parent-defined `assert_eq!`.
/// Composition provenance names known parent contexts. When provenance is
/// empty, only the owner file itself or a direct Cargo integration test root
/// has a standalone namespace; deeper source/test modules remain
/// conservatively unverified. Shared by this witness and the arm selector's
/// tuple scrutinee (#17419), so neither credits a tuple arm the other refuses.
pub(in crate::analysis) fn assertion_namespace_verified(
    index: &crate::analysis::rust_index::RustIndex,
    owner_file: &Path,
    test_file: &Path,
) -> bool {
    find_file_facts(index, test_file).is_some_and(|facts| {
        !facts.used_lexical_fallback
            && facts.role_provenance.edges.is_empty()
            && facts.role_provenance.earliest_unresolved_reason.is_none()
            && assertion_namespace_is_standalone(owner_file, test_file)
    })
}

/// Resolve the producer's absolute changed-file coordinate only through the
/// index's workspace-root authority. Relative owner identity, current source
/// bytes, package identity, and canonical filesystem identity must all agree.
pub(in crate::analysis::classifier::evidence) fn same_current_file(
    context: &ProbeContext<'_>,
    owner_file: &Path,
    probe_file: &Path,
    source: &str,
) -> bool {
    let Some(authority) = context.index.workspace_authority.as_ref() else {
        return false;
    };
    if !authority.validates_target(owner_file, owner_file, source) {
        return false;
    }
    let Ok(owner_path) = authority.root.join(owner_file).canonicalize() else {
        return false;
    };
    let Ok(probe_path) = probe_file.canonicalize() else {
        return false;
    };
    owner_path == probe_path
}

/// Bare assertion syntax is trustworthy only when the parsed file is a
/// conventional Cargo compilation-unit root. Same physical-file identity is
/// insufficient: an out-of-line child can inherit a parent-defined macro that
/// its own AST cannot see. Cross-file tests qualify only as direct integration
/// test roots for the owner's package (`<package>/tests/<target>.rs`).
/// Nested files, custom source roots, cross-package paths, and non-normal
/// components remain conservatively unverified. This is a compilation-unit
/// shape check, not a second source-role classifier.
fn assertion_namespace_is_standalone(owner_file: &Path, test_file: &Path) -> bool {
    if test_file == owner_file {
        return conventional_source_crate_root(test_file);
    }
    let Some(package_root) = conventional_package_root(owner_file) else {
        return false;
    };
    let relative_test = if package_root.as_os_str().is_empty() {
        test_file
    } else {
        let Ok(relative) = test_file.strip_prefix(&package_root) else {
            return false;
        };
        relative
    };
    let mut components = relative_test.components();
    let (Some(Component::Normal(directory)), Some(Component::Normal(file)), None) =
        (components.next(), components.next(), components.next())
    else {
        return false;
    };
    directory == "tests"
        && Path::new(file)
            .extension()
            .is_some_and(|extension| extension == "rs")
}

fn conventional_source_crate_root(file: &Path) -> bool {
    let Some(package_root) = conventional_package_root(file) else {
        return false;
    };
    let relative = if package_root.as_os_str().is_empty() {
        file
    } else {
        let Ok(relative) = file.strip_prefix(&package_root) else {
            return false;
        };
        relative
    };
    let mut components = relative.components();
    match (
        components.next(),
        components.next(),
        components.next(),
        components.next(),
    ) {
        (Some(Component::Normal(source)), Some(Component::Normal(file)), None, None) => {
            source == "src" && matches!(file.to_str(), Some("lib.rs" | "main.rs"))
        }
        (
            Some(Component::Normal(source)),
            Some(Component::Normal(bin)),
            Some(Component::Normal(file)),
            None,
        ) => {
            source == "src"
                && bin == "bin"
                && Path::new(file)
                    .extension()
                    .is_some_and(|extension| extension == "rs")
        }
        _ => false,
    }
}

fn conventional_package_root(owner_file: &Path) -> Option<PathBuf> {
    let components = owner_file.components().collect::<Vec<_>>();
    let source_index = components
        .iter()
        .rposition(|component| matches!(component, Component::Normal(name) if *name == "src"))?;
    if source_index + 1 >= components.len() {
        return None;
    }
    let mut root = PathBuf::new();
    for component in &components[..source_index] {
        let Component::Normal(name) = component else {
            return None;
        };
        root.push(name);
    }
    Some(root)
}

pub(in crate::analysis::classifier::evidence) fn parsed(source: &str) -> Option<ast::SourceFile> {
    parse_clean_source_file(source).map(|parse| parse.tree())
}

/// Only an unambiguous top-level free function is in this initial slice.
fn named_function(root: &ast::SourceFile, name: &str) -> Option<ast::Fn> {
    let mut functions = root
        .syntax()
        .children()
        .filter_map(ast::Fn::cast)
        .filter(|f| f.name().is_some_and(|n| n.text() == name));
    let function = functions.next()?;
    functions.next().is_none().then_some(function)
}

fn current_arm(source: &str, function: &ast::Fn, probe: &Probe) -> Option<ArmWitness> {
    let match_expression = identity_match(function)?;
    // `after` is the producer's candidate-side authority. Added/repo probes
    // may have no old-side context; requiring `before` makes their otherwise
    // exact observation unreachable. Never synthesize an old value or infer
    // one from a sibling probe with coincident coordinates.
    let after = probe.after.as_deref()?;
    let arms = match_expression
        .match_arm_list()?
        .arms()
        .collect::<Vec<_>>();
    // Four distinct, unguarded literal patterns exclude earlier wildcard or
    // overlapping-arm selection without inventing general reachability facts.
    if arms.len() != 4 {
        return None;
    }
    let mut seen = Vec::new();
    let mut selected = None;
    for arm in arms {
        if arm.guard().is_some() || arm.attrs().next().is_some() {
            return None;
        }
        let input = bool_pattern(&arm.pat()?)?;
        if seen.contains(&input) {
            return None;
        }
        seen.push(input);
        let result = plain_string(&arm.expr()?)?;
        let start = u32::from(arm.syntax().text_range().start()) as usize;
        let line = source.get(..start)?.bytes().filter(|b| *b == b'\n').count() + 1;
        if line == probe.location.line
            && arm_source_matches(&arm, after)?
            && arm_source_matches(&arm, &probe.expression)?
        {
            if selected.is_some() {
                return None;
            }
            selected = Some(ArmWitness { input, result });
        }
    }
    let witness = selected?;
    // When old-side context exists, retain the stricter replacement checks.
    // Its absence is not evidence of an unchanged result; this witness
    // is about the selected current arm, not a runtime before/after comparison.
    if let Some(before) = probe.before.as_deref() {
        let old = single_arm(before)?;
        if old.guard().is_some()
            || old.attrs().next().is_some()
            || bool_pattern(&old.pat()?)? != witness.input
            || plain_string(&old.expr()?)? == witness.result
        {
            return None;
        }
    }
    Some(witness)
}

fn arm_text(text: &str) -> &str {
    text.trim().trim_end_matches(',').trim_end()
}

/// Evidence can carry the exact pattern-through-arrow projection rather than
/// the complete arm. Admit only that parser-owned boundary or the entire
/// current arm, never an arbitrary prefix or a stale full-result spelling.
fn arm_source_matches(arm: &ast::MatchArm, claimed: &str) -> Option<bool> {
    let full = arm.syntax().text().to_string();
    let start = u32::from(arm.syntax().text_range().start());
    let end = u32::from(arm.fat_arrow_token()?.text_range().end());
    let boundary = end.checked_sub(start)? as usize;
    let pattern = full.get(..boundary)?;
    Some(arm_text(&full) == arm_text(claimed) || pattern.trim() == claimed.trim())
}

/// No statements may intervene: shadowing, assignment, early returns, nested
/// closures and computed scrutinees do not establish this direct binding.
fn identity_match(function: &ast::Fn) -> Option<ast::MatchExpr> {
    if function.attrs().next().is_some() || function.async_token().is_some() {
        return None;
    }
    let list = function.param_list()?;
    if list.self_param().is_some() {
        return None;
    }
    let parameters = list.params().collect::<Vec<_>>();
    let [first, second] = parameters.as_slice() else {
        return None;
    };
    let names = [immutable_bool_name(first)?, immutable_bool_name(second)?];
    if names[0] == names[1] {
        return None;
    }
    let statements = function.body()?.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    let expression = ast::MatchExpr::cast(statements.tail_expr()?.syntax().clone())?;
    let tuple = ast::TupleExpr::cast(expression.expr()?.syntax().clone())?;
    let fields = tuple
        .syntax()
        .children()
        .filter_map(ast::Expr::cast)
        .collect::<Vec<_>>();
    let [left, right] = fields.as_slice() else {
        return None;
    };
    if direct_name(left)? != names[0] || direct_name(right)? != names[1] {
        return None;
    }
    Some(expression)
}

fn immutable_bool_name(parameter: &ast::Param) -> Option<String> {
    if parameter.ty()?.syntax().text().to_string().trim() != "bool" {
        return None;
    }
    let pattern = ast::IdentPat::cast(parameter.pat()?.syntax().clone())?;
    let name = pattern.name()?.text().to_string();
    // Exact identifier syntax excludes mut/ref/@ bindings, not just spelling.
    (pattern.syntax().text().to_string().trim() == name).then_some(name)
}

fn direct_name(expression: &ast::Expr) -> Option<String> {
    let path = ast::PathExpr::cast(expression.syntax().clone())?.path()?;
    let text = path.syntax().text().to_string();
    let mut chars = text.chars();
    let first = chars.next()?;
    if !(first.is_alphabetic() || first == '_')
        || !chars.all(|c| crate::analysis::is_name_letter(c) || c == '_')
    {
        return None;
    }
    Some(text)
}

fn bool_pattern(pattern: &ast::Pat) -> Option<[bool; 2]> {
    let tuple = ast::TuplePat::cast(pattern.syntax().clone())?;
    let fields = tuple
        .syntax()
        .children()
        .filter_map(ast::Pat::cast)
        .collect::<Vec<_>>();
    let [first, second] = fields.as_slice() else {
        return None;
    };
    Some([boolean(first.syntax())?, boolean(second.syntax())?])
}

fn boolean(node: &SyntaxNode) -> Option<bool> {
    match node.text().to_string().trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// This slice supports unescaped cooked results only. Other literal spellings
/// remain unverified; do not confuse source spelling with decoded Rust values.
fn plain_string(expression: &ast::Expr) -> Option<String> {
    let literal = ast::Literal::cast(expression.syntax().clone())?;
    let text = literal.syntax().text().to_string();
    let value = text.strip_prefix('"')?.strip_suffix('"')?;
    (!value.contains(['\\', '"', '\n', '\r'])).then(|| value.to_string())
}

fn single_arm(text: &str) -> Option<ast::MatchArm> {
    let source = format!("fn __arm() {{ match (false, false) {{ {text} }} }}");
    let root = parsed(&source)?;
    let function = named_function(&root, "__arm")?;
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some() {
        return None;
    }
    let expression = ast::MatchExpr::cast(body.tail_expr()?.syntax().clone())?;
    let list = expression.match_arm_list()?;
    let mut arms = list.arms();
    let arm = arms.next()?;
    arms.next().is_none().then_some(arm)
}

/// Keep macro and owner resolution conservative. No wildcard imports, macro
/// definitions, extern-crate macro imports, or nested test namespaces qualify.
fn test_namespace_is_plain(root: &ast::SourceFile) -> bool {
    root.syntax().children().all(|node| {
        if ast::Fn::can_cast(node.kind()) {
            return true;
        }
        if let Some(import) = ast::Use::cast(node) {
            let text = import.syntax().text().to_string();
            return !text.contains('*') && !text.contains("assert_eq") && !text.contains(" as ");
        }
        false
    })
}

fn observed_equality(function: &ast::Fn, owner: &str, witness: &ArmWitness) -> bool {
    observed_equality_inner(function, owner, witness).unwrap_or(false)
}

fn observed_equality_inner(function: &ast::Fn, owner: &str, witness: &ArmWitness) -> Option<bool> {
    let attributes = function.attrs().collect::<Vec<_>>();
    let [attribute] = attributes.as_slice() else {
        return None;
    };
    if attribute.syntax().text() != "#[test]"
        || function.async_token().is_some()
        || function.param_list()?.params().next().is_some()
    {
        return None;
    }
    let body = function.body()?.stmt_list()?;
    let statements = body.statements().collect::<Vec<_>>();
    let [ast::Stmt::ExprStmt(statement)] = statements.as_slice() else {
        return None;
    };
    if body.tail_expr().is_some() {
        return None;
    }
    let expression = ast::MacroExpr::cast(statement.expr()?.syntax().clone())?;
    let call = expression.macro_call()?;
    if call.path()?.syntax().text() != "assert_eq" {
        return None;
    }
    // Let the existing parser split actual expression operands. Diagnostic
    // arguments are parsed but never searched for owner calls or values.
    let tokens = call.token_tree()?.syntax().text().to_string();
    let inner = tokens.strip_prefix('(')?.strip_suffix(')')?;
    let source = format!("fn __operands() {{ ({inner}) }}");
    let root = parsed(&source)?;
    let function = named_function(&root, "__operands")?;
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some() {
        return None;
    }
    let tuple = ast::TupleExpr::cast(body.tail_expr()?.syntax().clone())?;
    let operands = tuple
        .syntax()
        .children()
        .filter_map(ast::Expr::cast)
        .collect::<Vec<_>>();
    let [left, right, ..] = operands.as_slice() else {
        return None;
    };
    Some(
        (direct_input(left, owner) == Some(witness.input)
            && plain_string(right).as_ref() == Some(&witness.result))
            || (direct_input(right, owner) == Some(witness.input)
                && plain_string(left).as_ref() == Some(&witness.result)),
    )
}

fn direct_input(expression: &ast::Expr, owner: &str) -> Option<[bool; 2]> {
    let call = ast::CallExpr::cast(expression.syntax().clone())?;
    if direct_name(&call.expr()?)? != owner {
        return None;
    }
    let arguments = call.arg_list()?.args().collect::<Vec<_>>();
    let [first, second] = arguments.as_slice() else {
        return None;
    };
    Some([boolean(first.syntax())?, boolean(second.syntax())?])
}

#[cfg(test)]
mod tests;
