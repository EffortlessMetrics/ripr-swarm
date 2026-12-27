//! #21930. Deleting exactly one newly inserted early return recovers the
//! previous body. An input must select that return and separate its value
//! from the unchanged fall-through. The suggested input is only an example.

use super::*;
use oxc_ast::ast::BinaryExpression;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, BTreeSet};

/// Facts shared by the added guard and its separately classified return.
/// Key parsed checks by their actual and expected source expressions.
/// Row order can change under per-finding filters and mock scoping.
#[derive(Default)]
pub(in super::super) struct Guard {
    sites: BTreeMap<usize, Site>,
    pub(super) example: Option<(String, i64)>,
    checks: BTreeMap<(String, String), CheckedCall>,
}

#[derive(Clone, Copy)]
enum Site {
    Predicate,
    Return,
}

/// Index edit coordinates once per changed file. An unrelated edit outside
/// this owner must neither restore the equality fallback nor count as the
/// old side of the added guard.
pub(in super::super) struct Changes {
    sites: BTreeMap<usize, Site>,
    added: BTreeSet<usize>,
    removed: BTreeSet<usize>,
    originals: BTreeMap<String, (String, String)>,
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

impl Changes {
    pub(in super::super) fn new(
        changed: &ChangedFile,
        source: &str,
        paired: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let headers: BTreeSet<_> = changed
            .added_lines
            .iter()
            .filter(|row| row.text.contains("if") && !paired(row.line))
            .map(|row| row.line)
            .collect();
        if headers.is_empty() {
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
        let current = inspect_module(&changed.path, source, headers)?;
        if current.sites.is_empty() {
            return None;
        }
        let originals = current
            .exports
            .and_then(|new| unchanged_bindings(changed, source, new))
            .unwrap_or_default();
        let removed = changed
            .removed_lines
            .iter()
            .filter(|row| !trivia(&row.text))
            .map(|row| row.new_side_line)
            .collect();
        Some(Self {
            sites: current.sites,
            added,
            removed,
            originals,
        })
    }
}

/// The call must reach this same direct export on each side. A new
/// export list or a sibling assignment can redirect it even when the
/// function body itself changed only by the insertion. Parse each module
/// once per file and share the verified prior expressions between sites.
fn unchanged_bindings(
    changed: &ChangedFile,
    current: &str,
    new: Exports,
) -> Option<BTreeMap<String, (String, String)>> {
    let previous = comment_whitespace_only::reconstruct_old_source(
        current,
        &changed.added_lines,
        &changed.removed_lines,
    )?;
    let mut old = inspect_module(&changed.path, &previous, BTreeSet::new())?.exports?;
    Some(
        new.into_iter()
            .filter_map(|(name, (default, source))| {
                let (was_default, previous) = old.remove(&name)?;
                (default == was_default).then_some((name, (source, previous)))
            })
            .collect(),
    )
}

type Exports = BTreeMap<String, (bool, String)>;

struct Module {
    sites: BTreeMap<usize, Site>,
    exports: Option<Exports>,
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
            inside_guard: false,
            returns: 0,
            sites: BTreeMap::new(),
        };
        if !sites.headers.is_empty() {
            sites.visit_program(&parsed.program);
            if sites.sites.is_empty() {
                return None;
            }
        }
        Some(Module {
            sites: sites.sites,
            exports: direct_exports(file, module, &parsed.program),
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
    let mut exports = BTreeMap::new();
    for statement in &program.body {
        match statement {
            Statement::ExportDefaultDeclaration(export)
                if matches!(
                    export.declaration,
                    ExportDefaultDeclarationKind::FunctionDeclaration(_)
                ) => {}
            _ if !load.admit(statement, module, &[]) => return None,
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
                Declaration::FunctionDeclaration(_) => {}
                Declaration::VariableDeclaration(vars)
                    if vars.kind == oxc_ast::ast::VariableDeclarationKind::Const => {}
                _ => continue,
            },
            _ => continue,
        }
        for owner in owners::owners_from_statement(statement, file, &source, &[]) {
            let Some(text) = owner.source_text else {
                continue;
            };
            if exports
                .insert(owner.name, (owner.exported_as_default, text))
                .is_some()
            {
                return None;
            }
        }
    }
    Some(exports)
}

#[derive(Default)]
struct Comparison(bool);

impl<'a> Visit<'a> for Comparison {
    fn visit_binary_expression(&mut self, expr: &BinaryExpression<'a>) {
        if expr.operator.is_compare() {
            self.0 = true;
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
    inside_guard: bool,
    returns: usize,
    sites: BTreeMap<usize, Site>,
}

impl Sites<'_> {
    fn line(&self, pos: u32) -> usize {
        self.source.line_for_offset(pos as usize)
    }

    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = (self.inside_guard, self.returns);
        self.inside_guard = false;
        walk(self);
        (self.inside_guard, self.returns) = outer;
    }
}

impl<'a> Visit<'a> for Sites<'_> {
    fn visit_if_statement(&mut self, branch: &oxc_ast::ast::IfStatement<'a>) {
        let first = self.line(branch.span.start);
        let mut comparison = Comparison::default();
        if self.headers.contains(&first) {
            comparison.visit_expression(&branch.test);
        }
        let outer = self.inside_guard;
        let prior_returns = self.returns;
        self.inside_guard |= comparison.0;
        walk::walk_if_statement(self, branch);
        self.inside_guard = outer;
        if comparison.0 && self.returns > prior_returns {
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
        self.nested(|v| walk::walk_function(v, function, flags));
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.nested(|v| walk::walk_arrow_function_expression(v, arrow));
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

/// Only a comparison of the single binding with a decimal literal
/// supplies a bound. Reversing the operands needs no operator rewrite.
fn bound<'a>(test: &Expression<'_>, name: &str, source: &'a str) -> Option<&'a str> {
    let Expression::BinaryExpression(test) = test.get_inner_expression() else {
        return None;
    };
    if !test.operator.is_compare() {
        return None;
    }
    let literal = match (
        test.left.get_inner_expression(),
        test.right.get_inner_expression(),
    ) {
        (Expression::Identifier(p), n) | (n, Expression::Identifier(p)) if p.name == name => n,
        _ => return None,
    };
    let raw = literal.span().source_text(source);
    number(raw)?;
    Some(raw)
}

/// Keep a parsed scalar even for a grouped matcher operand. It can rule
/// out a duplicate suggestion without changing oracle admission (#7647).
fn exact_pair(check: &TypeScriptAssertion) -> Option<(String, String)> {
    if check.oracle_kind != OracleKind::ExactValue
        || check.oracle_strength != OracleStrength::Strong
        || !matches!(check.matcher.as_str(), "toBe" | "toEqual" | "toStrictEqual")
        || check.mock_payload.is_some()
        || check.error_payload.is_some()
    {
        return None;
    }
    Some((
        check.observed_expression.clone()?,
        check
            .expected_value_or_variant
            .as_ref()
            .or(check.dynamic_expected_text.as_ref())?
            .clone(),
    ))
}

/// Evaluate the parsed Number literal, including grouping, erased
/// TypeScript annotations and unary signs. No string coercion.
fn scalar(expr: &Expression<'_>) -> Option<f64> {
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
    safe(value.value).then_some(sign * value.value)
}

struct CheckedCall {
    local: String,
    member: Option<String>,
    input: f64,
    expected: f64,
    old: f64,
    new: f64,
}

impl CheckedCall {
    fn parse(
        file: &Path,
        arena: &oxc_allocator::Allocator,
        (actual, expected): &(String, String),
        results: &impl Fn(f64) -> Option<(f64, f64)>,
    ) -> Option<Self> {
        let expr = Parser::new(arena, actual, source_type_for(file))
            .parse_expression()
            .ok()?;
        let Expression::CallExpression(call) = expr.without_parentheses() else {
            return None;
        };
        let [arg] = call.arguments.as_slice() else {
            return None;
        };
        if call.optional {
            return None;
        }
        let (local, member) = match call.callee.without_parentheses() {
            Expression::Identifier(local) => (local, None),
            Expression::StaticMemberExpression(member) if !member.optional => {
                let Expression::Identifier(local) = member.object.without_parentheses() else {
                    return None;
                };
                (local, Some(member.property.name.to_string()))
            }
            _ => return None,
        };
        let input = scalar(arg.as_expression()?)?;
        let expected_expr = Parser::new(arena, expected, source_type_for(file))
            .parse_expression()
            .ok()?;
        let expected = scalar(&expected_expr)?;
        let (old, new) = results(input)?;
        Some(Self {
            local: local.name.to_string(),
            member,
            input,
            expected,
            old,
            new,
        })
    }

    /// A namespace member can already be present in the proposed edit.
    /// Its mere presence does not grant observation credit.
    fn imported_from(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: &Path,
    ) -> bool {
        let export = if owner.exported_as_default {
            "default"
        } else {
            &owner.name
        };
        test.imports_in_file.iter().any(|import| {
            import.local == self.local
                && match &self.member {
                    Some(name) => import.namespace && name == export,
                    None => import.imported.as_deref() == Some(export),
                }
                && related_tests::import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    alias_map,
                    Some(workspace_root),
                )
        })
    }

    fn matches(&self, value: f64) -> bool {
        self.expected.to_bits() == value.to_bits()
    }
}

/// The assertion extractor also reports nested and conditional assertions.
/// Require the callback itself to consist of the same direct checks in
/// source order. A catch, loop, shadowing declaration or promise chain
/// cannot supply evidence by containing a matching assertion.
fn direct_checks(test: &TypeScriptTest) -> bool {
    let checks = test
        .assertions
        .iter()
        .map(|check| {
            (
                check.matcher.clone(),
                check.observed_expression.clone(),
                check.expected_value_or_variant.clone(),
            )
        })
        .collect::<Vec<_>>();
    parse_on_worker(&test.file, &test.body_text, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        let [registration] = parsed.program.body.as_slice() else {
            return false;
        };
        let Some(body) = helper_inline::test_callback_body(registration) else {
            return false;
        };
        parsed.errors.is_empty()
            && body.len() == checks.len()
            && body
                .iter()
                .zip(checks)
                .all(|(statement, (matcher, observed, expected))| {
                    let Some((actual, value)) =
                        getter_query_guard::assertion(statement, &[&matcher])
                    else {
                        return false;
                    };
                    observed.as_deref() == Some(actual.span().source_text(text))
                        && expected.as_deref() == Some(value.span().source_text(text))
                })
    })
    .unwrap_or(false)
}

impl Guard {
    pub(super) fn observer<'a>(
        &self,
        candidate: TypeScriptRelatedCandidate<'a>,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<&'a TypeScriptAssertion> {
        let test = candidate.test;
        if self.checks.is_empty()
            || candidate.owner_path() != TypeScriptOwnerPathDisposition::TrustedOwnerPath
            || !candidate.relation.uses_oracle()
            || test.assertion_admission != TypeScriptAssertionAdmission::Recognized
            || !test.mocks_in_file.is_empty()
        {
            return None;
        }
        // A named default declaration creates a local function name, not
        // a second named export for tests to import.
        let names = if owner.exported_as_default {
            related_tests::default_import_locals(test, owner, alias_map, workspace_root, true)
        } else {
            named_import_owner_locals(test, owner, alias_map, workspace_root)
        };
        for check in &test.assertions {
            let call = self.checks.get(&exact_pair(check)?)?;
            if check.has_dynamic_matcher_arg
                || call.member.is_some()
                || !names.contains(&call.local.as_str())
                || !(call.matches(call.old) || call.matches(call.new))
            {
                // A preceding check failing on both sides blocks later checks.
                return None;
            }
            if !call.old.partial_cmp(&call.new)?.is_eq() {
                return direct_checks(test).then_some(check);
            }
            if !call.matches(call.old) || !call.matches(call.new) {
                // A sign-only zero change is not credited (#16325).
                return None;
            }
        }
        None
    }

    /// A missing aligned old line can also mean an ambiguous replacement.
    /// Require one contiguous insertion in an existing, parsed owner and
    /// verify every added line against the module post-image.
    pub(in super::super) fn read(
        owner: &TypeScriptOwner,
        changes: &Changes,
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
        let isolated = start > owner.start_line
            && end < owner.end_line
            && changes.removed.range(range).next().is_none()
            && added.count() == end - start + 1;
        let Some((source, previous)) = changes.originals.get(&owner.name).filter(|(current, _)| {
            isolated && owner.source_text.as_deref() == Some(current.as_str())
        }) else {
            return Some(Self {
                sites,
                ..Self::default()
            });
        };
        let previous = previous.clone();
        let base = owner.source_start_line();
        let inputs: BTreeSet<_> = candidates
            .iter()
            .flat_map(|candidate| &candidate.test.assertions)
            .filter_map(exact_pair)
            .collect();
        let mut proof = parse_on_worker(&owner.file, source, move |file, source, allocator| {
            let expr = Parser::new(allocator, source, source_type_for(file))
                .parse_expression()
                .ok()?;
            let (params, body, sync) = match &expr {
                Expression::FunctionExpression(f) => {
                    (&f.params, f.body.as_ref()?, !f.r#async && !f.generator)
                }
                Expression::ArrowFunctionExpression(f) => (&f.params, &f.body, !f.r#async),
                _ => return None,
            };
            let text = SourceText::new(source);
            let line = |pos: u32| base + text.line_for_offset(pos as usize) - 1;
            let [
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
                || !sync
                || params.rest.is_some()
            {
                return None;
            }
            let [param] = params.items.as_slice() else {
                return None;
            };
            let ret = match &branch.consequent {
                Statement::ReturnStatement(ret) => ret,
                Statement::BlockStatement(block) => match block.body.as_slice() {
                    [Statement::ReturnStatement(ret)] => ret,
                    _ => return None,
                },
                _ => return None,
            };
            // Check the actual prior declaration, including its parameter
            // list. Only this insertion may separate the two expressions.
            let unchanged = source.lines().enumerate().filter_map(|(offset, text)| {
                (!(start..=end).contains(&(base + offset))).then_some(text)
            });
            if !unchanged
                .filter(|text| !trivia(text))
                .eq(previous.lines().filter(|text| !trivia(text)))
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
            let Some([Statement::ReturnStatement(original)]) =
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
            let (BindingPattern::BindingIdentifier(id), Some(before), Some(after)) = (
                &param.pattern,
                original.argument.as_ref(),
                ret.argument.as_ref(),
            ) else {
                return None;
            };
            if param.initializer.is_some() || !pure(before, 0) || !pure(after, 0) {
                return None;
            }
            let name = id.name.as_str();
            let raw = bound(&branch.test, name, source)?;
            let mut result = Guard::default();
            let results = |input: f64| {
                let (old, new) =
                    literal_eval::guarded_results(&branch.test, before, after, name, input)?;
                (safe(old) && safe(new)).then_some((old, new))
            };
            // Search at most two integers either side. The condition itself
            // rules out non-entering values. Actual calls are independent of
            // this finite search and the integer-only packet format.
            if let Some(n) = boundary_input::integer_literal(raw) {
                result.example = [0, -1, 1, -2, 2]
                    .into_iter()
                    .filter_map(|offset| n.checked_add(offset))
                    .filter(|n| boundary_input::is_safe_number_integer(*n))
                    .find(|n| {
                        results(*n as f64).is_some_and(|(old, new)| {
                            old.partial_cmp(&new).is_some_and(|cmp| !cmp.is_eq())
                        })
                    })
                    .map(|n| (format!("{name} == {n}"), n));
            }
            for pair in inputs {
                if let Some(call) = CheckedCall::parse(file, allocator, &pair, &results) {
                    result.checks.insert(pair, call);
                }
            }
            Some(result)
        })
        .ok()
        .flatten()
        .unwrap_or_default();
        // An exact check can already contain the example even when a
        // namespace call or surrounding control flow prevents confirming
        // execution. Do not offer a packet asking to repeat that check.
        if let Some((_, example)) = &proof.example
            && candidates.iter().any(|candidate| {
                let test = candidate.test;
                test.assertions
                    .iter()
                    .filter_map(exact_pair)
                    .filter_map(|pair| proof.checks.get(&pair))
                    .any(|call| {
                        call.input.to_bits() == (*example as f64).to_bits()
                            && call.imported_from(test, owner, alias_map, workspace_root)
                    })
            })
        {
            proof.example = None;
        }
        Some(Self { sites, ..proof })
    }
}
