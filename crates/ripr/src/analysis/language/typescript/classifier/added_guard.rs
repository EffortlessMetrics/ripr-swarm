//! #21930. Deleting exactly one newly inserted early return recovers the
//! previous body. An input must select that return and separate its value
//! from the unchanged fall-through. The suggested input is only an example.
//! When the same exit gains or loses braces (#22501), evaluate both tests.

use super::*;

mod assertions;
mod bindings;
mod mixed;
mod reflow;
use super::super::added_guard_witness;
pub(in super::super) use assertions::setup_may_block;
use oxc_ast::ast::BinaryExpression;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, BTreeSet};

/// Facts shared by the added guard and its separately classified return.
#[derive(Default)]
pub(in super::super) struct Guard {
    sites: BTreeMap<usize, Site>,
    pub(in super::super) reflowed: bool,
    pub(super) return_only: bool,
    pub(super) example: Option<(String, i64)>,
    observations: BTreeMap<assertions::TestKey, usize>,
}

#[derive(Clone, Copy)]
enum Site {
    Predicate,
    Return,
}

/// Index edit coordinates once per changed file. An unrelated edit outside
/// this owner must neither restore the equality fallback nor count as the
/// old side of the added guard.
pub(in super::super) struct Changes<'a> {
    blocked_by_setup: &'a BTreeSet<PathBuf>,
    sites: BTreeMap<usize, Site>,
    added: BTreeSet<usize>,
    removed: BTreeSet<usize>,
    reflow: Option<reflow::Edit>,
    originals: BTreeMap<String, (Export, String)>,
    setup: assertions::Setup,
    alternate: Option<(bindings::Binding, bindings::Binding)>,
}

/// Only blank lines and whole-line comments can be removed without
/// displacing a prior statement. The complete old AST is still required.
pub(in super::super) fn trivia(text: &str) -> bool {
    let text = text.trim();
    text.is_empty()
        || text.starts_with("//")
        || text
            .strip_prefix("/*")
            .and_then(|rest| rest.split_once("*/"))
            .is_some_and(|(_, suffix)| suffix.trim().is_empty())
}

impl<'a> Changes<'a> {
    /// Reconsider only lines skipped by the ordinary probe filter. A
    /// visible header must survive even when a changed arm prevents folding.
    pub(in super::super) fn commented_header<'s>(
        &self,
        line: usize,
        text: &'s str,
    ) -> Option<&'s str> {
        if self.reflow?.start != line
            || !matches!(self.sites.get(&line), Some(Site::Predicate))
            || !should_ignore_typescript_changed_line(text)
        {
            return None;
        }
        let code = reflow::after_block_comments(text)?;
        code.starts_with("if").then_some(code)
    }

    pub(in super::super) fn new(
        changed: &ChangedFile,
        source: &str,
        blocked_by_setup: &'a BTreeSet<PathBuf>,
        paired: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let reflow = reflow::Edit::candidate(changed);
        let mut headers: BTreeSet<_> = changed
            .added_lines
            .iter()
            .filter(|row| row.text.contains("if") && !paired(row.line))
            .map(|row| row.line)
            .collect();
        if headers.is_empty() && reflow.is_none() {
            return None;
        }
        let added = changed
            .added_lines
            .iter()
            .map(|row| row.line)
            .collect::<BTreeSet<_>>();
        if added.len() == source.lines().count() {
            return None;
        }
        // A one-line guard can gain braces while its threshold moves.
        // Alignment can pair the old line with the new return, leaving the
        // header unpaired. Read the old if in this replacement block only.
        let previous = comment_whitespace_only::reconstruct_old_source(
            source,
            &changed.added_lines,
            &changed.removed_lines,
        )
        .and_then(|old| inspect_module(&changed.path, &old, BTreeSet::new()));
        if let Some(old) = &previous {
            for (run, replaced) in changed.uneven_replacement_blocks() {
                if replaced
                    .iter()
                    .any(|row| old.condition_lines.contains(&row.line))
                {
                    for line in run {
                        headers.remove(&line);
                    }
                }
            }
        }
        // A paired header is not an insertion. Only the separate, verified
        // two-guard reading can combine its split or joined lines.
        let reflow = reflow.filter(|edit| {
            previous
                .as_ref()
                .is_some_and(|old| old.condition_lines.contains(&edit.start))
        });
        if let Some(edit) = reflow {
            headers.insert(edit.start);
        }
        if headers.is_empty() {
            return None;
        }
        let current = inspect_module(&changed.path, source, headers)?;
        if current.sites.is_empty() {
            return None;
        }
        let (old_exports, old_binding) = previous
            .map(|old| (old.exports, old.binding))
            .unwrap_or_default();
        let alternate = current
            .binding
            .zip(old_binding)
            .filter(|(new, old)| new.same(old));
        let originals = current
            .exports
            .zip(old_exports)
            .map(|(new, old)| unchanged_bindings(new, old))
            .unwrap_or_default();
        let removed = changed
            .removed_lines
            .iter()
            .filter(|row| !trivia(&row.text))
            .map(|row| row.new_side_line)
            .collect();
        Some(Self {
            blocked_by_setup,
            sites: current.sites,
            added,
            removed,
            reflow,
            originals,
            setup: assertions::Setup::default(),
            alternate,
        })
    }
}

/// The call must reach this same direct export on each side. A new
/// export list or a sibling assignment can redirect it even when the
/// function body itself changed only by the insertion. Parse each module
/// once per file and share the verified prior expressions between sites.
fn unchanged_bindings(new: Exports, mut old: Exports) -> BTreeMap<String, (Export, String)> {
    new.into_iter()
        .filter_map(|(name, current)| {
            let old = old.remove(&name)?;
            (current.default == old.default).then_some((name, (current, old.text)))
        })
        .collect()
}

type Exports = BTreeMap<String, Export>;

struct Export {
    default: bool,
    text: String,
    contextual: bool,
}

struct Module {
    condition_lines: BTreeSet<usize>,
    sites: BTreeMap<usize, Site>,
    exports: Option<Exports>,
    binding: Option<bindings::Binding>,
}

// Locate exits on the whole module AST. A class or object method need
// not be a standalone expression to disqualify boundary-only evidence.
fn inspect_module(file: &Path, module: &str, headers: BTreeSet<usize>) -> Option<Module> {
    parse_on_worker(file, module, move |file, module, arena| {
        let parsed = Parser::new(arena, module, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut sites = Sites {
            source: SourceText::new(module),
            headers,
            parameters: Vec::new(),
            condition_lines: BTreeSet::new(),
            inside_guard: false,
            returns: 0,
            sites: BTreeMap::new(),
        };
        sites.visit_program(&parsed.program);
        Some(Module {
            condition_lines: sites.condition_lines,
            sites: sites.sites,
            exports: direct_exports(file, module, &parsed.program),
            binding: bindings::single(&parsed.program, module),
        })
    })
    .ok()
    .flatten()
}

fn direct_exports(
    file: &Path,
    module: &str,
    program: &oxc_ast::ast::Program<'_>,
) -> Option<Exports> {
    let mut load = module_siblings::LoadOrder::new(program);
    let source = SourceText::new(module);
    let empty_imports = Shared::<TypeScriptImport>::default();
    let mut exports = BTreeMap::new();
    for statement in &program.body {
        let contextual = match statement {
            Statement::ExportDefaultDeclaration(export)
                if matches!(
                    export.declaration,
                    ExportDefaultDeclarationKind::FunctionDeclaration(_)
                ) =>
            {
                false
            }
            _ if !load.admit(statement, module, &[]) => return None,
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
                Declaration::FunctionDeclaration(_) => false,
                Declaration::VariableDeclaration(vars)
                    if vars.kind == oxc_ast::ast::VariableDeclarationKind::Const =>
                {
                    vars.declarations
                        .iter()
                        .any(|v| v.type_annotation.is_some())
                }
                _ => continue,
            },
            _ => continue,
        };
        for owner in owners::owners_from_statement(statement, file, &source, &empty_imports)
        {
            let Some(text) = owner.source_text else {
                continue;
            };
            let binding = Export {
                default: owner.exported_as_default,
                text,
                contextual,
            };
            if exports.insert(owner.name, binding).is_some() {
                return None;
            }
        }
    }
    Some(exports)
}

/// Lengths, fields and indexed reads already have independent evidence.
/// Only a comparison on a plain formal belongs to this rule. A nonliteral
/// bound or a compound condition can refute credit but cannot prove it.
struct Comparison<'p> {
    parameters: &'p [String],
    found: bool,
}

impl<'a> Visit<'a> for Comparison<'_> {
    fn visit_binary_expression(&mut self, expr: &BinaryExpression<'a>) {
        let parameter = |operand: &Expression<'_>| {
            matches!(operand.get_inner_expression(), Expression::Identifier(id)
                if self.parameters.iter().any(|name| name == id.name.as_str()))
        };
        if expr.operator.is_compare() && (parameter(&expr.left) || parameter(&expr.right)) {
            self.found = true;
        } else {
            walk::walk_binary_expression(self, expr);
        }
    }
}

/// Identify inserted sites even when another statement, an earlier exit,
/// or an opaque condition prevents evaluating the old path.
struct Sites<'s> {
    source: SourceText<'s>,
    headers: BTreeSet<usize>,
    condition_lines: BTreeSet<usize>,
    parameters: Vec<String>,
    inside_guard: bool,
    returns: usize,
    sites: BTreeMap<usize, Site>,
}

impl Sites<'_> {
    fn line(&self, pos: u32) -> usize {
        self.source.line_for_offset(pos as usize)
    }

    fn nested(
        &mut self,
        params: &oxc_ast::ast::FormalParameters<'_>,
        walk: impl FnOnce(&mut Self),
    ) {
        let outer = (self.inside_guard, self.returns);
        let previous = std::mem::take(&mut self.parameters);
        if !self.headers.is_empty() {
            self.parameters = params
                .items
                .iter()
                .filter_map(|param| {
                    use oxc_ast::ast::TSType;
                    if param.type_annotation.as_ref().is_some_and(|annotation| {
                        matches!(
                            &annotation.type_annotation,
                            TSType::TSStringKeyword(_)
                                | TSType::TSArrayType(_)
                                | TSType::TSBooleanKeyword(_)
                                | TSType::TSBigIntKeyword(_)
                                | TSType::TSTypeLiteral(_)
                        )
                    }) {
                        return None;
                    }
                    let BindingPattern::BindingIdentifier(id) = &param.pattern else {
                        return None;
                    };
                    Some(id.name.to_string())
                })
                .collect();
        }
        self.inside_guard = false;
        walk(self);
        self.parameters = previous;
        (self.inside_guard, self.returns) = outer;
    }
}

impl<'a> Visit<'a> for Sites<'_> {
    fn visit_if_statement(&mut self, branch: &oxc_ast::ast::IfStatement<'a>) {
        let first = self.line(branch.span.start);
        self.condition_lines.insert(first);
        let mut comparison = Comparison {
            parameters: &self.parameters,
            found: false,
        };
        if self.headers.contains(&first) {
            comparison.visit_expression(&branch.test);
        }
        let outer = self.inside_guard;
        let prior_returns = self.returns;
        let found = comparison.found;
        self.inside_guard |= found;
        walk::walk_if_statement(self, branch);
        self.inside_guard = outer;
        if found && self.returns > prior_returns {
            for line in first..=self.line(branch.test.span().end) {
                self.sites.insert(line, Site::Predicate);
            }
        }
    }

    // A nested exit is enough to suppress generic predicate credit. Only
    // the much narrower two-statement shape below can prove a result.
    fn visit_return_statement(&mut self, ret: &oxc_ast::ast::ReturnStatement<'a>) {
        if self.inside_guard {
            self.returns += 1;
            for line in self.line(ret.span.start)..=self.line(ret.span.end) {
                self.sites.insert(line, Site::Return);
            }
        }
        walk::walk_return_statement(self, ret);
    }

    fn visit_function(&mut self, function: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        self.nested(&function.params, |v| {
            walk::walk_function(v, function, flags)
        });
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.nested(&arrow.params, |v| {
            walk::walk_arrow_function_expression(v, arrow)
        });
    }
}

impl Guard {
    pub(super) fn contains(&self, line: usize) -> bool {
        self.sites.contains_key(&line)
    }

    pub(super) fn predicate(&self, line: usize) -> bool {
        matches!(self.sites.get(&line), Some(Site::Predicate))
    }

    pub(super) fn label(&self) -> &str {
        self.example.as_ref().map_or("", |(label, _)| label)
    }

    pub(super) fn adjust_fact(
        &self,
        fact: TypeScriptBoundaryFact,
    ) -> Option<TypeScriptBoundaryFact> {
        let (_, value) = self.example.as_ref()?;
        let TypeScriptBoundaryFact::Input(mut input) = fact else {
            return None;
        };
        input.value = *value;
        input.operand = value.to_string();
        Some(TypeScriptBoundaryFact::Input(input))
    }
}

/// A checked assertion supplies its own argument. For a proposed call,
/// only try nearby integers or values the annotation explicitly admits.
fn examples(param: &oxc_ast::ast::FormalParameter<'_>, source: &str, n: i64) -> Vec<i64> {
    use oxc_ast::ast::TSType;
    match param
        .type_annotation
        .as_ref()
        .map(|t| t.type_annotation.without_parenthesized())
    {
        None | Some(TSType::TSNumberKeyword(_)) => [0, -1, 1, -2, 2]
            .into_iter()
            .filter_map(|offset| n.checked_add(offset))
            .collect(),
        Some(ty) => {
            let members = match ty {
                TSType::TSUnionType(union) => union.types.as_slice(),
                _ => std::slice::from_ref(ty),
            };
            members
                .iter()
                .take(64)
                .filter_map(|member| {
                    let literal = member.without_parenthesized();
                    boundary_input::integer_literal(literal.span().source_text(source))
                })
                .collect()
        }
    }
}

/// Keep this on the existing Number evaluator. Reject all call and member
/// syntax, including folds that would rely on unshadowed built-ins.
fn pure(expr: &Expression<'_>, depth: u8) -> bool {
    if depth > 32 {
        return false;
    }
    let child = |arg| pure(arg, depth + 1);
    match expr.get_inner_expression() {
        Expression::NumericLiteral(n) => safe(n.value),
        Expression::Identifier(_) => true,
        Expression::UnaryExpression(unary) => child(&unary.argument),
        Expression::BinaryExpression(binary) => child(&binary.left) && child(&binary.right),
        Expression::ConditionalExpression(branch) => {
            child(&branch.test) && child(&branch.consequent) && child(&branch.alternate)
        }
        _ => false,
    }
}

fn safe(value: f64) -> bool {
    value.is_finite() && value.abs() <= 9_007_199_254_740_991.0
}

/// Decimal scalar syntax only. Reject rounded integers, infinities, BigInt,
/// expressions, casts, and numeric strings. Preserve the sign of zero.
fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    if let Some((integer, fraction)) = text.split_once('.') {
        if fraction.is_empty() || !fraction.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        boundary_input::integer_literal(integer)?;
    } else {
        boundary_input::integer_literal(text)?;
    }
    text.replace('_', "")
        .parse::<f64>()
        .ok()
        .filter(|n| safe(*n))
}

/// Identify the comparison separately from proving a literal bound. For
/// example, an expression on the right can still belong to the same exit.
fn compared_with<'a, 'b>(test: &'b Expression<'a>, name: &str) -> Option<&'b Expression<'a>> {
    let Expression::BinaryExpression(test) = test.get_inner_expression() else {
        return None;
    };
    if !test.operator.is_compare() {
        return None;
    }
    match (
        test.left.get_inner_expression(),
        test.right.get_inner_expression(),
    ) {
        (Expression::Identifier(p), n) | (n, Expression::Identifier(p)) if p.name == name => {
            Some(n)
        }
        _ => None,
    }
}

/// Only a comparison of the single binding with a decimal literal
/// supplies a bound. Reversing the operands needs no operator rewrite.
fn bound<'a>(test: &Expression<'_>, name: &str, source: &'a str) -> Option<&'a str> {
    let raw = compared_with(test, name)?.span().source_text(source);
    number(raw)?;
    Some(raw)
}

/// Read the syntax of a Number literal, including grouping, erased
/// TypeScript annotations and unary signs. Identical syntax can establish
/// an unchanged arm even outside the evaluator's supported range.
fn literal_number(expr: &Expression<'_>) -> Option<f64> {
    use oxc_ast::ast::UnaryOperator;
    let (sign, value) = match expr.get_inner_expression() {
        Expression::UnaryExpression(unary) => {
            let sign = match unary.operator {
                UnaryOperator::UnaryNegation => -1.0,
                UnaryOperator::UnaryPlus => 1.0,
                _ => return None,
            };
            (sign, unary.argument.get_inner_expression())
        }
        expr => (1.0, expr),
    };
    let Expression::NumericLiteral(value) = value else {
        return None;
    };
    Some(sign * value.value)
}

fn scalar(expr: &Expression<'_>) -> Option<f64> {
    literal_number(expr).filter(|value| safe(*value))
}

impl Guard {
    pub(super) fn observer<'a>(
        &self,
        candidate: TypeScriptRelatedCandidate<'a>,
    ) -> Option<&'a TypeScriptAssertion> {
        // Per-finding candidate filters can change the row order and trust.
        if self.observations.is_empty() || !assertions::trusted(candidate) {
            return None;
        }
        let index = self.observations.get(&assertions::key(candidate.test))?;
        candidate.test.assertions.get(*index)
    }

    /// A missing aligned old line can also mean an ambiguous replacement.
    /// Require one contiguous insertion in an existing, parsed owner and
    /// verify every added line against the module post-image.
    pub(in super::super) fn read(
        owner: &TypeScriptOwner,
        changes: &mut Changes<'_>,
        module: Option<&added_guard_witness::ChangedModule>,
        sources: &std::collections::HashMap<String, &String>,
        candidates: &[TypeScriptRelatedCandidate<'_>],
        alias_map: Option<&TsAliasMap>,
        workspace_root: &Path,
    ) -> Option<Self> {
        if owner.start_line >= owner.end_line {
            return None;
        }
        let range = owner.start_line..=owner.end_line;
        let sites = changes
            .sites
            .range(range.clone())
            .map(|(&line, &site)| (line, site))
            .collect::<BTreeMap<_, _>>();
        if sites.is_empty() {
            return None;
        }
        let added = changes.added.range(range.clone());
        let &start = added.clone().next()?;
        let &end = added.clone().next_back()?;
        if start == owner.start_line
            && end == owner.end_line
            && added.clone().count() == end - start + 1
        {
            // A newly added owner has no prior body to compare.
            return None;
        }
        let reflow = changes.reflow;
        let isolated = start > owner.start_line
            && end < owner.end_line
            && (reflow.is_some() || changes.removed.range(range).next().is_none())
            && added.count() == end - start + 1;
        let direct = changes.originals.get(&owner.name).filter(|(current, _)| {
            isolated && owner.source_text.as_deref() == Some(current.text.as_str())
        });
        if reflow.is_some() && direct.is_none() {
            return None;
        }
        let (source, previous, base, target) = if let Some((current, previous)) = direct {
            (
                &current.text,
                previous.clone(),
                owner.source_start_line(),
                None,
            )
        } else if let Some((current, previous)) = changes
            .alternate
            .as_ref()
            .filter(|(now, _)| isolated && now.matches(owner))
        {
            (
                &current.text,
                previous.text.clone(),
                current.line,
                Some(&current.target),
            )
        } else {
            return Some(Self {
                sites,
                ..Self::default()
            });
        };
        let primary = target.is_none();
        // The variable's declared call signature may be narrower than
        // the initializer's parameter type. A real call is still evidence.
        let suggest = direct.is_some_and(|(current, _)| !current.contextual);
        let tests = candidates
            .iter()
            .map(|candidate| {
                if changes.blocked_by_setup.contains(&candidate.test.file) {
                    return None;
                }
                changes.setup.read(
                    *candidate,
                    sources,
                    owner,
                    target,
                    alias_map,
                    workspace_root,
                )
            })
            .collect::<Vec<_>>();
        let inputs = tests
            .iter()
            .flatten()
            .flat_map(assertions::Checks::inputs)
            .collect::<BTreeSet<_>>();
        let other = primary && tests.iter().any(Option::is_none);
        let proof = parse_on_worker(&owner.file, source, move |file, source, allocator| {
            let expr = Parser::new(allocator, source, source_type_for(file))
                .parse_expression()
                .ok()?;
            let suggest = suggest
                && !matches!(&expr, Expression::FunctionExpression(f) if f.this_param.is_some());
            let (params, body, sync) = match &expr {
                Expression::FunctionExpression(f) if !f.generator => {
                    (&f.params, f.body.as_ref()?, !f.r#async)
                }
                Expression::ArrowFunctionExpression(f) => (&f.params, &f.body, !f.r#async),
                _ => return None,
            };
            let text = SourceText::new(source);
            let line = |pos: u32| base + text.line_for_offset(pos as usize) - 1;
            let [
                prefix @ ..,
                Statement::IfStatement(branch),
                Statement::ReturnStatement(tail),
            ] = body.statements.as_slice()
            else {
                return None;
            };
            // A fall-through on an added line was not the old result.
            if line(branch.span.end) > end
                || line(tail.span.start) <= end
                || branch.alternate.is_some()
                || line(branch.span.start) < start
                || params.rest.is_some()
            {
                return None;
            }
            let names = params
                .items
                .iter()
                .map(|param| {
                    let BindingPattern::BindingIdentifier(id) = &param.pattern else {
                        return None;
                    };
                    param.initializer.is_none().then_some(id.name.as_str())
                })
                .collect::<Option<Vec<_>>>()?;
            if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
                return None;
            }
            let ret = reflow::sole_return(branch)?;
            // Check the actual prior declaration, including its parameter
            // list. For a reflow, compare the two removed spans separately.
            let unchanged = source.lines().enumerate().filter_map(|(offset, text)| {
                (!(start..=end).contains(&(base + offset))).then_some(text)
            });
            let prior_lines = previous.lines().enumerate().filter_map(|(offset, text)| {
                (!reflow.is_some_and(|edit| edit.old_lines().contains(&(base + offset))))
                    .then_some(text)
            });
            if !unchanged
                .filter(|text| !trivia(text))
                .eq(prior_lines.filter(|text| !trivia(text)))
            {
                return None;
            }
            let Ok(old) =
                Parser::new(allocator, &previous, source_type_for(file)).parse_expression()
            else {
                return None;
            };
            let old_body = match &old {
                Expression::FunctionExpression(f) => f.body.as_deref(),
                Expression::ArrowFunctionExpression(f) => Some(&*f.body),
                _ => None,
            };
            let Some([prior @ .., Statement::ReturnStatement(original)]) =
                old_body.map(|body| body.statements.as_slice())
            else {
                return None;
            };
            if !original
                .span
                .source_text(&previous)
                .lines()
                .eq(tail.span.source_text(source).lines())
            {
                return None;
            }
            let old_test = if let Some(edit) = reflow {
                let [earlier @ .., Statement::IfStatement(old)] = prior else {
                    return None;
                };
                let [name] = names.as_slice() else {
                    return None;
                };
                if !primary
                    || !sync
                    || !edit.same_exit(old, &previous, branch, source, base, name)
                    || !earlier
                        .iter()
                        .map(|s| s.span().source_text(&previous))
                        .eq(prefix.iter().map(|s| s.span().source_text(source)))
                {
                    return None;
                }
                Some(&old.test)
            } else {
                None
            };
            // After identifying the same exit, a failure to evaluate a
            // condition or tail cannot turn that exit back into an edit.
            let unresolved = || old_test.map(|_| (None, BTreeMap::new(), true, sync));
            if let Some(old) = old_test
                && (!prefix.is_empty()
                    || !reflow::constant_limit(old, names[0])
                    || !reflow::constant_limit(&branch.test, names[0]))
            {
                return unresolved();
            }
            let primary = primary && sync && names.len() == 1 && prefix.is_empty();
            let Some(before) = original.argument.as_ref() else {
                return unresolved();
            };
            let before = match (prior, prefix) {
                ([], []) => before,
                ([_], []) if old_test.is_some() => before.get_inner_expression(),
                ([Statement::VariableDeclaration(old)], [Statement::VariableDeclaration(new)])
                    if old.kind == oxc_ast::ast::VariableDeclarationKind::Const
                        && old.span.source_text(&previous) == new.span.source_text(source) =>
                {
                    let [binding] = old.declarations.as_slice() else {
                        return None;
                    };
                    let BindingPattern::BindingIdentifier(id) = &binding.id else {
                        return None;
                    };
                    if !before.is_specific_id(id.name.as_str()) || names.contains(&id.name.as_str())
                    {
                        return None;
                    }
                    binding.init.as_ref()?
                }
                _ => return None,
            };
            let after = ret.argument.as_ref()?;
            // The unchanged literal may have an erased TypeScript annotation.
            let after = if old_test.is_some() {
                after.get_inner_expression()
            } else {
                after
            };
            if !pure(before, 0) || !pure(after, 0) {
                return unresolved();
            }
            let literal = names
                .iter()
                .find_map(|name| Some((name, bound(&branch.test, name, source)?)));
            if old_test.is_none() && literal.is_none() {
                return None;
            }
            let mut example = None;
            let results = |inputs: &[u64]| {
                let (fallthrough, new) =
                    literal_eval::guarded_results(&branch.test, before, after, &names, inputs)?;
                let old = match old_test {
                    Some(test) => {
                        literal_eval::guarded_results(test, before, after, &names, inputs)?.1
                    }
                    None => fallthrough,
                };
                (safe(old) && safe(new)).then_some((old, new))
            };
            if primary
                && suggest
                && let Some((name, raw)) = literal
                && old_test.is_none_or(|old| {
                    bound(old, name, &previous).is_some() && reflow::can_suggest(old, branch)
                })
                && let Some(n) = boundary_input::integer_literal(raw)
            {
                example = examples(&params.items[0], source, n)
                    .into_iter()
                    .filter(|n| boundary_input::is_safe_number_integer(*n))
                    .find(|n| {
                        results(&[(*n as f64).to_bits()]).is_some_and(|(old, new)| {
                            old.partial_cmp(&new).is_some_and(|cmp| !cmp.is_eq())
                        })
                    })
                    .map(|n| (format!("{name} == {n}"), n));
            }
            let pairs = inputs
                .into_iter()
                .filter_map(|bits| {
                    let pair = results(&bits)?;
                    Some((bits, pair))
                })
                .collect::<BTreeMap<_, _>>();
            Some((example, pairs, primary, sync))
        })
        .ok()
        .flatten();
        // A real arm edit, an unsupported binding or an ambiguous replacement
        // must keep its ordinary per-line findings.
        if reflow.is_some() && proof.is_none() {
            return None;
        }
        let mut guard = Self {
            sites,
            reflowed: reflow.is_some(),
            ..Self::default()
        };
        if let Some((example, pairs, primary, sync)) = proof {
            guard.example = example;
            guard.return_only = !primary;
            for (candidate, row) in candidates.iter().zip(tests) {
                // A visible indirect check or an unresolved argument may
                // already cover this call. A packet must be able to edit
                // the actual input, not just repeat expect(result).
                if let Some((_, example)) = guard.example
                    && !row
                        .as_ref()
                        .is_some_and(|r| r.misses(example, &changes.setup, candidate.test, &pairs))
                {
                    guard.example = None;
                }
                if let Some(index) = row.and_then(|r| r.observer(&pairs, sync)) {
                    guard
                        .observations
                        .insert(assertions::key(candidate.test), index);
                }
            }
        }
        // #12459 can prove a different literal type even though the
        // Number evaluator cannot compare the results of this call.
        if other
            && !guard.reflowed
            && guard.observations.is_empty()
            && let Some(module) = module
            && let Some(key) = mixed::observer(
                &guard,
                module,
                owner,
                candidates,
                &changes.setup,
                alias_map,
                workspace_root,
            )
        {
            guard.return_only = false;
            guard.example = None;
            guard.observations.insert(key, 0);
        }
        Some(guard)
    }
}
