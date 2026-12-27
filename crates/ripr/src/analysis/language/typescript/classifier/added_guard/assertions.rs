//! Exact rows for #21930. Preserve the callback's execution order and
//! scope. Only a direct call at a known other input can justify editing
//! the input in an existing assertion.

use super::bindings::Target;
use super::*;
use std::ops::RangeInclusive;

/// The same assertion text can observe two different constants or results
/// in separate tests. Expanded registrations can also share a line.
pub(super) type TestKey = (PathBuf, usize, String);

pub(super) fn key(test: &TypeScriptTest) -> TestKey {
    (test.file.clone(), test.line, test.body_text.clone())
}

pub(super) fn trusted(candidate: TypeScriptRelatedCandidate<'_>) -> bool {
    candidate.owner_path() == TypeScriptOwnerPathDisposition::TrustedOwnerPath
        && candidate.relation.uses_oracle()
        && candidate.test.assertion_admission == TypeScriptAssertionAdmission::Recognized
        && candidate.test.mocks_in_file.is_empty()
}

#[derive(Default)]
pub(super) struct Setup {
    // One parse per related file, shared across the changed module's owners.
    by_file: BTreeMap<PathBuf, Option<Vec<RangeInclusive<usize>>>>,
}

impl Setup {
    pub(super) fn read(
        &mut self,
        candidate: TypeScriptRelatedCandidate<'_>,
        sources: &std::collections::HashMap<String, &String>,
        owner: &TypeScriptOwner,
        target: Option<&Target>,
        alias_map: Option<&TsAliasMap>,
        root: &Path,
    ) -> Option<Checks> {
        let test = candidate.test;
        if !trusted(candidate) || test.assertions.is_empty() {
            return None;
        }
        let blocked = self
            .by_file
            .entry(test.file.clone())
            .or_insert_with(|| {
                let src = sources.get(&normalized_path(&test.file))?;
                setup_ranges(test, src)
            })
            .as_ref()?;
        if blocked.iter().any(|range| range.contains(&test.line)) {
            return None;
        }
        let names = match target {
            Some(Target::Instance(_)) => {
                let receivers =
                    related_tests::method_call_receivers(test, owner, alias_map, Some(root))?;
                receivers
                    .constructors
                    .into_iter()
                    .map(|name| format!("new {name}().{}", owner.name))
                    .collect()
            }
            Some(Target::Property(property)) => test
                .imports_in_file
                .iter()
                .filter(|import| {
                    !import.namespace
                        && import.imported.as_deref() == Some(&owner.name)
                        && !related_tests::enclosing_scope_shadows(test, &import.local)
                        && related_tests::import_source_matches_owner(
                            import,
                            &test.file,
                            owner,
                            alias_map,
                            Some(root),
                        )
                })
                .map(|import| format!("{}.{}", import.local, property))
                .collect(),
            _ => {
                let locals = if owner.exported_as_default {
                    related_tests::default_import_locals(test, owner, alias_map, Some(root), true)
                } else {
                    named_import_owner_locals(test, owner, alias_map, Some(root))
                };
                locals
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<String>>()
            }
        };
        if names.is_empty() {
            return None;
        }
        direct_checks(test, names)
    }
}

// A setup hook in this suite or an enclosing suite may skip the test or
// fail first. Registration order is irrelevant. Leave sibling suites alone.
fn setup_ranges(test: &TypeScriptTest, source: &str) -> Option<Vec<RangeInclusive<usize>>> {
    if !source.contains("before") && !source.contains("\\u") {
        return Some(Vec::new());
    }
    let mut names = vec![
        "beforeEach".to_owned(),
        "beforeAll".to_owned(),
        "before".to_owned(),
    ];
    names.extend(
        test.imports_in_file
            .iter()
            .filter(|import| {
                matches!(
                    import.imported.as_deref(),
                    Some("beforeEach" | "beforeAll" | "before")
                )
            })
            .map(|import| import.local.clone()),
    );
    parse_on_worker(&test.file, source, move |file, text, arena| {
        let tree = Parser::new(arena, text, source_type_for(file)).parse();
        if tree.panicked || !tree.errors.is_empty() {
            return None;
        }
        let mut scan = Hooks {
            names,
            source: SourceText::new(text),
            ranges: Vec::new(),
        };
        scan.visit_program(&tree.program);
        Some(scan.ranges)
    })
    .ok()
    .flatten()
}

struct Hooks<'s> {
    names: Vec<String>,
    source: SourceText<'s>,
    ranges: Vec<RangeInclusive<usize>>,
}

impl Hooks<'_> {
    fn setup(&self, stmt: &Statement<'_>) -> bool {
        let Statement::ExpressionStatement(stmt) = stmt else {
            return false;
        };
        let Expression::CallExpression(call) = stmt.expression.get_inner_expression() else {
            return false;
        };
        let name = match call.callee.get_inner_expression() {
            Expression::Identifier(id) => id.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => return false,
        };
        self.names.iter().any(|hook| hook == name)
            && !matches!(call.arguments.as_slice(),
            [oxc_ast::ast::Argument::ArrowFunctionExpression(arrow)]
                if arrow.params.items.is_empty() && arrow.body.statements.is_empty())
    }
}

impl<'a> Visit<'a> for Hooks<'_> {
    fn visit_statements(&mut self, stmts: &oxc_allocator::Vec<'a, Statement<'a>>) {
        if let (Some(first), Some(last)) = (stmts.first(), stmts.last())
            && stmts.iter().any(|stmt| self.setup(stmt))
        {
            let start = self.source.line_for_offset(first.span().start as usize);
            let end = self.source.line_for_offset(last.span().end as usize);
            self.ranges.push(start..=end);
        } else {
            walk::walk_statements(self, stmts);
        }
    }
}

struct Check {
    owner: bool,
    input: Vec<u64>,
    awaited: bool,
    expected: f64,
}

pub(super) struct Checks {
    direct: bool,
    calls: Vec<Check>,
}

impl Checks {
    pub(super) fn inputs(&self) -> impl Iterator<Item = Vec<u64>> + '_ {
        self.calls
            .iter()
            .filter(|call| call.owner)
            .map(|call| call.input.clone())
    }

    pub(super) fn misses(&self, example: i64) -> bool {
        self.direct
            && self.calls.first().is_some_and(|call| call.owner)
            && self
                .inputs()
                .all(|input| input.as_slice() != [(example as f64).to_bits()])
    }

    pub(super) fn observer(
        self,
        pairs: &BTreeMap<Vec<u64>, (f64, f64)>,
        sync: bool,
    ) -> Option<usize> {
        for (index, call) in self.calls.iter().enumerate() {
            if !call.owner || call.awaited == sync {
                return None;
            }
            let &(old, new) = pairs.get(&call.input)?;
            let matches = |value: f64| call.expected.to_bits() == value.to_bits();
            if !old.partial_cmp(&new)?.is_eq() {
                return (matches(old) || matches(new)).then_some(index);
            }
            // Earlier checks must pass on both sides. Opposite signed
            // zeros alone never count as a separating observation.
            if !matches(old) || !matches(new) {
                return None;
            }
        }
        None
    }
}

/// Only a straight-line prefix of immutable numeric inputs or whole calls
/// can feed an assertion. Keep the parsed Number, including signed zero.
#[derive(Default)]
struct Locals {
    inputs: BTreeMap<String, f64>,
    results: BTreeMap<String, (String, Vec<u64>)>,
    read: BTreeSet<String>,
}

impl Locals {
    fn call(&mut self, expr: &Expression<'_>) -> Option<(String, Vec<u64>)> {
        let Expression::CallExpression(call) = expr.without_parentheses() else {
            return None;
        };
        if call.optional {
            return None;
        }
        let name = match call.callee.without_parentheses() {
            Expression::Identifier(local) => local.name.to_string(),
            Expression::StaticMemberExpression(member)
                if !member.optional && self.inputs.is_empty() && self.results.is_empty() =>
            {
                let receiver = match &member.object {
                    Expression::Identifier(id) => id.name.to_string(),
                    Expression::NewExpression(new) if new.arguments.is_empty() => {
                        let Expression::Identifier(id) = &new.callee else {
                            return None;
                        };
                        format!("new {}()", id.name)
                    }
                    _ => return None,
                };
                format!("{receiver}.{}", member.property.name)
            }
            _ => return None,
        };
        if self.inputs.contains_key(&name) || self.results.contains_key(&name) {
            return None;
        }
        let mut values = Vec::new();
        for arg in &call.arguments {
            let input = match arg.as_expression()?.get_inner_expression() {
                Expression::Identifier(variable) => {
                    self.read.insert(variable.name.to_string());
                    *self.inputs.get(variable.name.as_str())?
                }
                value => scalar(value)?,
            };
            values.push(input.to_bits());
        }
        Some((name, values))
    }

    fn bind(&mut self, stmt: &Statement<'_>, owners: &[String]) -> Option<()> {
        let Statement::VariableDeclaration(decl) = stmt else {
            return None;
        };
        let [binding] = decl.declarations.as_slice() else {
            return None;
        };
        let BindingPattern::BindingIdentifier(id) = &binding.id else {
            return None;
        };
        let name = id.name.as_str();
        if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const
            || name == "expect"
            || owners.iter().any(|owner| owner == name)
            || self.inputs.contains_key(name)
            || self.results.contains_key(name)
        {
            return None;
        }
        let expr = binding.init.as_ref()?;
        if let Some(input) = scalar(expr) {
            self.inputs.insert(name.to_owned(), input);
        } else {
            let (callee, input) = self.call(expr)?;
            if !owners.contains(&callee) {
                return None;
            }
            self.results.insert(name.to_owned(), (callee, input));
        }
        Some(())
    }

    fn observed(&mut self, expr: &Expression<'_>) -> Option<(String, Vec<u64>)> {
        if let Expression::Identifier(local) = expr.get_inner_expression() {
            self.read.insert(local.name.to_string());
            return self.results.get(local.name.as_str()).cloned();
        }
        self.call(expr)
    }
}

fn awaited_body<'s, 'a>(stmt: &'s Statement<'a>) -> Option<&'s [Statement<'a>]> {
    let Statement::ExpressionStatement(stmt) = stmt else {
        return None;
    };
    let Expression::CallExpression(call) = &stmt.expression else {
        return None;
    };
    let [_, oxc_ast::ast::Argument::ArrowFunctionExpression(callback)] = call.arguments.as_slice()
    else {
        return None;
    };
    let Expression::Identifier(id) = &call.callee else {
        return None;
    };
    (matches!(id.name.as_str(), "it" | "test")
        && callback.r#async
        && callback.params.items.is_empty()
        && callback.params.rest.is_none())
    .then_some(callback.body.statements.as_slice())
}

fn direct_checks(test: &TypeScriptTest, owners: Vec<String>) -> Option<Checks> {
    let checks = test
        .assertions
        .iter()
        .map(|check| {
            if check.oracle_kind != OracleKind::ExactValue
                || check.oracle_strength != OracleStrength::Strong
                || !matches!(check.matcher.as_str(), "toBe" | "toEqual" | "toStrictEqual")
                || check.has_dynamic_matcher_arg
                || check.mock_payload.is_some()
                || check.error_payload.is_some()
            {
                return None;
            }
            Some((
                check.matcher.clone(),
                check.observed_expression.clone()?,
                check.expected_value_or_variant.clone()?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    parse_on_worker(&test.file, &test.body_text, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [registration] = parsed.program.body.as_slice() else {
            return None;
        };
        let body = helper_inline::test_callback_body(registration)
            .or_else(|| awaited_body(registration))?;
        let (bindings, statements) = body.split_at(body.len().checked_sub(checks.len())?);
        let mut locals = Locals::default();
        for stmt in bindings {
            locals.bind(stmt, &owners)?;
        }
        let mut calls = Vec::new();
        for (statement, (matcher, observed, expected)) in statements.iter().zip(checks) {
            let (actual, value) = getter_query_guard::assertion(statement, &[&matcher])?;
            if observed != actual.span().source_text(text)
                || expected != value.span().source_text(text)
            {
                return None;
            }
            let (actual, awaited) = match actual {
                Expression::AwaitExpression(expr) => (&expr.argument, true),
                expr => (expr, false),
            };
            let (local, input) = locals.observed(actual)?;
            calls.push(Check {
                owner: owners.contains(&local),
                input,
                awaited,
                expected: scalar(value)?,
            });
        }
        if locals.read.len() != bindings.len() {
            return None;
        }
        Some(Checks {
            direct: bindings.is_empty()
                && calls
                    .iter()
                    .all(|call| !call.awaited && call.input.len() == 1),
            calls,
        })
    })
    .ok()
    .flatten()
}
