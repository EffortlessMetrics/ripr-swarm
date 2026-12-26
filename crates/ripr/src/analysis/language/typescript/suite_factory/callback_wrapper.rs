use super::super::owners::binding_identifier_name;
use super::{factory_call, span_text};
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, BindingIdentifier, CallExpression, Expression,
    FormalParameters, Function, FunctionBody, IdentifierReference, ImportDeclarationSpecifier,
    ImportOrExportKind, ObjectPropertyKind, PropertyKind, Statement, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use std::collections::BTreeMap;

pub(super) struct Expansion {
    pub(super) text: String,
    pub(super) call: Span,
    pub(super) covered: Vec<Span>,
    pub(super) reach_only: bool,
    /// A top-level helper other wrappers name too, with how often the file
    /// names it: the wrapper using it is written out in full, and the helper
    /// is covered once that holds for every wrapper. A plain forwarder only: an
    /// adapter's own code (a snapshot call, another registration) is not in
    /// the expansion, so it stays in the file (#20184 review).
    pub(super) shared_helper: Option<(Span, usize)>,
    /// The helper's title guard was decided for this call.
    guarded: bool,
}

/// Loading the file runs nothing ahead of its registrations but imports and
/// top-level calls of `wrapper`: every other statement is a type, a function
/// declaration, or a `const`/`let`/`var` of plain names, each without an
/// initializer or bound to a function or a plain literal. Nothing in such a file can replace a built-in before a
/// helper's guard is evaluated.
fn runs_only_calls_of(program: &[Statement<'_>], wrapper: &str) -> bool {
    program.iter().all(|stmt| match stmt {
        Statement::ImportDeclaration(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_)
        | Statement::FunctionDeclaration(_) => true,
        Statement::VariableDeclaration(decl) => {
            decl.kind != VariableDeclarationKind::Using
                && decl.kind != VariableDeclarationKind::AwaitUsing
                && decl.declarations.iter().all(|declarator| {
                    binding_identifier_name(&declarator.id).is_some()
                        && declarator.init.as_ref().is_none_or(|init| {
                            matches!(
                                init,
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                                    | Expression::StringLiteral(_)
                                    | Expression::NumericLiteral(_)
                                    | Expression::BooleanLiteral(_)
                                    | Expression::NullLiteral(_)
                            )
                        })
                })
        }
        other => factory_call(other, wrapper).is_some(),
    })
}

struct FunctionView<'a> {
    params: &'a FormalParameters<'a>,
    body: &'a FunctionBody<'a>,
}

impl<'a> FunctionView<'a> {
    fn arrow(arrow: &'a ArrowFunctionExpression<'a>) -> Option<Self> {
        (!arrow.r#async).then_some(Self {
            params: &arrow.params,
            body: &arrow.body,
        })
    }

    fn function(function: &'a Function<'a>) -> Option<Self> {
        (!function.r#async && !function.generator && !function.declare).then_some(Self {
            params: &function.params,
            body: function.body.as_ref()?,
        })
    }

    fn params(&self) -> Option<Vec<&'a str>> {
        if self.params.rest.is_some() || !self.body.directives.is_empty() {
            return None;
        }
        let mut names = Vec::new();
        for param in &self.params.items {
            let name = binding_identifier_name(&param.pattern)?;
            if param.initializer.is_some() || names.contains(&name) {
                return None;
            }
            names.push(name);
        }
        Some(names)
    }
}

struct Definition<'a> {
    view: FunctionView<'a>,
    span: Span,
    hoisted: bool,
}

fn definition<'a>(stmt: &'a Statement<'a>) -> Option<(&'a str, Definition<'a>)> {
    let (name, view, hoisted) = match stmt {
        Statement::FunctionDeclaration(function) => (
            function.id.as_ref()?.name.as_str(),
            FunctionView::function(function)?,
            true,
        ),
        Statement::VariableDeclaration(decl)
            if decl.kind == VariableDeclarationKind::Const && !decl.declare =>
        {
            let [declarator] = decl.declarations.as_slice() else {
                return None;
            };
            let view = match declarator.init.as_ref()? {
                Expression::ArrowFunctionExpression(arrow) => FunctionView::arrow(arrow)?,
                Expression::FunctionExpression(function) if function.id.is_none() => {
                    FunctionView::function(function)?
                }
                _ => return None,
            };
            (binding_identifier_name(&declarator.id)?, view, false)
        }
        _ => return None,
    };
    Some((
        name,
        Definition {
            view,
            span: stmt.span(),
            hoisted,
        },
    ))
}

#[derive(Default)]
struct Names<'a> {
    references: BTreeMap<&'a str, usize>,
    bindings: BTreeMap<&'a str, usize>,
    sole_arguments: BTreeMap<&'a str, usize>,
}

impl Names<'_> {
    fn mentions(&self, name: &str) -> usize {
        self.references.get(name).copied().unwrap_or(0)
            + self.bindings.get(name).copied().unwrap_or(0)
    }
}

impl<'a> Visit<'a> for Names<'a> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        *self.references.entry(id.name.as_str()).or_default() += 1;
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.bindings.entry(id.name.as_str()).or_default() += 1;
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let [Argument::Identifier(id)] = call.arguments.as_slice() {
            *self.sole_arguments.entry(id.name.as_str()).or_default() += 1;
        }
        walk::walk_call_expression(self, call);
    }
}

pub(super) fn expansions<'a>(
    program: &'a [Statement<'a>],
    source: &'a str,
) -> impl Iterator<Item = Expansion> + 'a {
    let mut runners = BTreeMap::new();
    for statement in program {
        let Statement::ImportDeclaration(decl) = statement else {
            continue;
        };
        if decl.import_kind == ImportOrExportKind::Type
            || !matches!(
                decl.source.value.as_str(),
                "vitest" | "@jest/globals" | "node:test" | "bun:test"
            )
        {
            continue;
        }
        for specifier in decl.specifiers.iter().flatten() {
            if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier
                && specifier.import_kind != ImportOrExportKind::Type
                && matches!(
                    specifier.imported.name().as_str(),
                    "describe" | "it" | "test"
                )
            {
                runners.insert(
                    specifier.local.name.as_str(),
                    (
                        specifier.imported.name().as_str() == "describe",
                        decl.source.value.as_str(),
                    ),
                );
            }
        }
    }
    let defs: BTreeMap<_, _> = program.iter().filter_map(definition).collect();
    let calls = program
        .iter()
        .take_while(|stmt| !super::super::oracle::statement_completes_abruptly(stmt))
        .filter_map(|stmt| {
            let Statement::ExpressionStatement(statement) = stmt else {
                return None;
            };
            let Expression::CallExpression(call) = &statement.expression else {
                return None;
            };
            let Expression::Identifier(callee) = &call.callee else {
                return None;
            };
            let name = callee.name.as_str();
            (defs.contains_key(name)
                && matches!(
                    call.arguments.last(),
                    Some(Argument::ArrowFunctionExpression(_))
                ))
            .then_some((name, stmt, statement.span))
        })
        .fold(
            BTreeMap::<_, Vec<_>>::new(),
            |mut calls, (name, stmt, span)| {
                calls.entry(name).or_default().push((stmt, span));
                calls
            },
        );
    let mut names = Names::default();
    if !runners.is_empty() && !calls.is_empty() {
        for statement in program {
            names.visit_statement(statement);
        }
    }
    calls.into_iter().flat_map(move |(name, calls)| {
        let mut expanded = Vec::new();
        let def = &defs[name];
        if names.mentions("eval") != 0 || names.mentions(name) != 1 + calls.len() {
            return expanded;
        }
        let total = calls.len();
        for (stmt, span) in calls.into_iter().take(super::MAX_EXPANSIONS) {
            if let Some(call) = factory_call(stmt, name)
                && (def.hoisted || def.span.end <= span.start)
                && let Some(mut expansion) = expand_call(def, call, &defs, &runners, &names, source)
            {
                expansion.call = span;
                expanded.push(expansion);
            }
        }
        let complete = expanded.len() == total;
        // A decided guard trusts the regex built-in, so the whole file must
        // show that nothing ran before it (#10439 review).
        if expanded.iter().any(|expansion| expansion.guarded)
            && !(complete && runs_only_calls_of(program, name))
        {
            return Vec::new();
        }
        if let Some((last, earlier)) = expanded.split_last_mut() {
            for expansion in earlier {
                expansion.covered.clear();
                expansion.shared_helper = None;
            }
            if complete {
                last.covered.push(def.span);
            } else {
                last.covered.clear();
                last.shared_helper = None;
            }
        }
        expanded
    })
}

type Runners<'a> = BTreeMap<&'a str, (bool, &'a str)>;

fn expand_call<'a>(
    wrapper: &Definition<'a>,
    call: &'a CallExpression<'a>,
    defs: &BTreeMap<&'a str, Definition<'a>>,
    runners: &Runners<'a>,
    names: &Names<'a>,
    source: &str,
) -> Option<Expansion> {
    let params = wrapper.view.params()?;
    let (title_param, title, callback, user_body) =
        match (params.as_slice(), call.arguments.as_slice()) {
            ([callback], [Argument::ArrowFunctionExpression(body)]) => {
                (None, None, *callback, body)
            }
            (
                [title_param, callback],
                [
                    Argument::StringLiteral(title),
                    Argument::ArrowFunctionExpression(body),
                ],
            ) => (Some(*title_param), Some(title.span), *callback, body),
            _ => return None,
        };
    let outer = sole_call(&wrapper.view.body.statements)?;
    let (suite, suite_body) = if callees(outer, callback) {
        (None, wrapper.view.body.statements.as_slice())
    } else {
        let Expression::Identifier(suite) = &outer.callee else {
            return None;
        };
        let (true, module) = *runners.get(suite.name.as_str())? else {
            return None;
        };
        let [
            Argument::Identifier(label),
            Argument::ArrowFunctionExpression(body),
        ] = outer.arguments.as_slice()
        else {
            return None;
        };
        let body = FunctionView::arrow(body)?;
        if title_param != Some(label.name.as_str())
            || params.contains(&suite.name.as_str())
            || !body.params()?.is_empty()
        {
            return None;
        }
        (
            Some((suite.name.as_str(), module)),
            body.body.statements.as_slice(),
        )
    };
    let (local, skip_member, invoke) = match suite_body {
        [invoke] => (None, None, sole_call(std::slice::from_ref(invoke))?),
        [decl, invoke] => (
            Some(definition(decl)?),
            None,
            sole_call(std::slice::from_ref(invoke))?,
        ),
        // `register.skip = (label, body) => it.skip(label, () => {});`
        // between the helper and the call that hands it over (#10439).
        [decl, skip, invoke] => (
            Some(definition(decl)?),
            Some(skip),
            sole_call(std::slice::from_ref(invoke))?,
        ),
        _ => return None,
    };
    let [Argument::Identifier(register)] = invoke.arguments.as_slice() else {
        return None;
    };
    let register = register.name.as_str();
    if !callees(invoke, callback) || params.contains(&register) {
        return None;
    }
    let mut covered = Vec::new();
    let mut shared_helper = None;
    let mut skipped_titles: Vec<&str> = Vec::new();
    let mut skip_member_runner = None;
    let (runner, reach_only) = if let Some((name, adapter)) = local {
        if name != register || name == callback {
            return None;
        }
        let forwarded = forwarding_runner(&adapter, &params, runners, Some(&mut skipped_titles))?;
        if forwarded.0 == name {
            return None;
        }
        if let Some(skip) = skip_member {
            let skips = skip_member_runner_of(skip, name, runners)?;
            if skips != forwarded.0 || params.contains(&skips) {
                return None;
            }
            skip_member_runner = Some(skips);
        }
        forwarded
    } else if let Some(adapter) = defs.get(register) {
        let sole_use = names.mentions(register) == 2;
        if adapter.hoisted {
            if !sole_use {
                return None;
            }
        } else if adapter.span.end > call.span.start
            || names.bindings.get(register) != Some(&1)
            || names.references.get(register) != names.sole_arguments.get(register)
        {
            return None;
        }
        if sole_use {
            covered.push(adapter.span);
        } else {
            let uses = names.references.get(register).copied().unwrap_or(0);
            shared_helper = Some((adapter.span, uses));
        }
        forwarding_runner(adapter, &[], runners, None)?
    } else {
        (register, false)
    };
    let (false, module) = *runners.get(runner)? else {
        return None;
    };
    if suite.is_some_and(|(_, suite_module)| suite_module != module) {
        return None;
    }

    let user_body = FunctionView::arrow(user_body)?;
    let user_params = user_body.params()?;
    let [register_param] = user_params.as_slice() else {
        return None;
    };
    let mut text = String::new();
    if let Some((suite, _)) = suite {
        text.push_str(&format!(
            "{suite}({}, () => {{\n",
            span_text(source, title?)?
        ));
    }
    if user_body.body.statements.is_empty() {
        return None;
    }
    for stmt in &user_body.body.statements {
        if !matches!(stmt, Statement::ExpressionStatement(_)) {
            return None;
        }
        let test = sole_call(std::slice::from_ref(stmt))?;
        let [
            Argument::StringLiteral(title),
            body @ (Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)),
        ] = test.arguments.as_slice()
        else {
            return None;
        };
        if matches!(body, Argument::FunctionExpression(function) if function.generator) {
            return None;
        }
        // `it.skip(...)` through the member the wrapper defines registers
        // a skipped test, as does a title the helper's guard matches.
        let skipped = if callees(test, register_param) {
            skipped_titles
                .iter()
                .any(|part| title.value.as_str().contains(part))
        } else if skip_member_runner.is_some() && member_callee(test, register_param, "skip") {
            true
        } else {
            return None;
        };
        let mut capture = ReferencesName {
            name: register_param,
            found: false,
        };
        capture.visit_argument(body);
        if capture.found {
            return None;
        }
        if skipped {
            text.push_str(&format!(
                "{runner}.skip({}, () => {{}});\n",
                span_text(source, title.span)?
            ));
            continue;
        }
        let body = span_text(source, body.span())?;
        text.push_str(&format!(
            "{runner}({}, {body});\n",
            span_text(source, title.span)?
        ));
    }
    if suite.is_some() {
        text.push_str("});\n");
    }
    if reach_only {
        shared_helper = None;
    }
    Some(Expansion {
        text,
        call: call.span,
        covered,
        reach_only,
        shared_helper,
        guarded: !skipped_titles.is_empty(),
    })
}

fn plain(call: &CallExpression<'_>) -> bool {
    !call.optional && call.type_arguments.is_none()
}

fn sole_call<'s, 'a>(stmts: &'s [Statement<'a>]) -> Option<&'s CallExpression<'a>> {
    let expression = match stmts {
        [Statement::ExpressionStatement(stmt)] => &stmt.expression,
        [Statement::ReturnStatement(stmt)] => stmt.argument.as_ref()?,
        _ => return None,
    };
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    plain(call).then_some(call)
}

fn callees(call: &CallExpression<'_>, name: &str) -> bool {
    matches!(&call.callee, Expression::Identifier(callee) if callee.name == name)
}

struct ReferencesName<'a> {
    name: &'a str,
    found: bool,
}

impl<'a> Visit<'a> for ReferencesName<'a> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.found |= id.name == self.name;
    }
}

fn member_callee(call: &CallExpression<'_>, object: &str, property: &str) -> bool {
    matches!(&call.callee, Expression::StaticMemberExpression(member)
        if !member.optional
            && member.property.name == property
            && matches!(&member.object, Expression::Identifier(id) if id.name == object))
}

/// `RUNNER.skip(LABEL, () => {})`: registers a skipped test under the label
/// and runs nothing. Returns the runner's name.
fn skip_registration<'a>(call: &CallExpression<'a>, label: &str) -> Option<&'a str> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(runner) = &member.object else {
        return None;
    };
    let [
        Argument::Identifier(title),
        Argument::ArrowFunctionExpression(empty),
    ] = call.arguments.as_slice()
    else {
        return None;
    };
    (!member.optional
        && member.property.name == "skip"
        && title.name == label
        && !empty.r#async
        && empty.params.items.is_empty()
        && empty.params.rest.is_none()
        && empty.body.statements.is_empty())
    .then_some(runner.name.as_str())
}

/// `NAME.skip = (label, body) => RUNNER.skip(label, () => {});` as a
/// statement. Returns the runner's name.
fn skip_member_runner_of<'a>(
    stmt: &'a Statement<'a>,
    name: &str,
    runners: &Runners<'a>,
) -> Option<&'a str> {
    let Statement::ExpressionStatement(statement) = stmt else {
        return None;
    };
    let Expression::AssignmentExpression(assignment) = &statement.expression else {
        return None;
    };
    let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(target) = &assignment.left else {
        return None;
    };
    if assignment.operator != oxc_syntax::operator::AssignmentOperator::Assign
        || target.optional
        || target.property.name != "skip"
        || !matches!(&target.object, Expression::Identifier(id) if id.name == name)
    {
        return None;
    }
    let Expression::ArrowFunctionExpression(arrow) = &assignment.right else {
        return None;
    };
    let view = FunctionView::arrow(arrow)?;
    let params = view.params()?;
    let [label, _body] = params.as_slice() else {
        return None;
    };
    let call = sole_call(&view.body.statements)?;
    let runner = skip_registration(call, label)?;
    (matches!(runners.get(runner), Some((false, _))) && !params.contains(&runner)).then_some(runner)
}

/// The plain alternatives of `/a|b/.test(LABEL)`: a flagless regex whose
/// alternatives are letters, digits, `_`, `-` and spaces only, so a title
/// matches exactly when it contains one of them.
fn title_guard<'a>(test: &'a Expression<'a>, label: &str) -> Option<Vec<&'a str>> {
    let Expression::CallExpression(call) = test else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::RegExpLiteral(regex) = &member.object else {
        return None;
    };
    if !plain(call)
        || member.optional
        || member.property.name != "test"
        || !regex.regex.flags.is_empty()
        || !matches!(call.arguments.as_slice(), [Argument::Identifier(id)] if id.name == label)
    {
        return None;
    }
    let parts: Vec<&str> = regex.regex.pattern.text.as_str().split('|').collect();
    parts
        .iter()
        .all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
        })
        .then_some(parts)
}

fn forwarding_runner<'a>(
    adapter: &Definition<'a>,
    outer: &[&str],
    runners: &Runners<'a>,
    skipped_titles: Option<&mut Vec<&'a str>>,
) -> Option<(&'a str, bool)> {
    let params = adapter.view.params()?;
    let [label, body] = params.as_slice() else {
        return None;
    };
    // #10439: `if (/a|b/.test(label)) { RUNNER.skip(label, () => {}); return; }`
    // ahead of the forwarded registration. The caller decides it per title.
    let (guard, forwarded) = match adapter.view.body.statements.as_slice() {
        [Statement::IfStatement(guard), rest @ ..] if skipped_titles.is_some() => {
            (Some(guard), rest)
        }
        all => (None, all),
    };
    let call = sole_call(forwarded)?;
    let Expression::Identifier(runner) = &call.callee else {
        return None;
    };
    let runner = runner.name.as_str();
    if let (Some(guard), Some(skipped_titles)) = (guard, skipped_titles) {
        let Statement::BlockStatement(block) = &guard.consequent else {
            return None;
        };
        let [skip, Statement::ReturnStatement(exit)] = block.body.as_slice() else {
            return None;
        };
        let skip = sole_call(std::slice::from_ref(skip))?;
        if guard.alternate.is_some()
            || exit.argument.is_some()
            || skip_registration(skip, label) != Some(runner)
        {
            return None;
        }
        *skipped_titles = title_guard(&guard.test, label)?;
    }
    if !runners.contains_key(runner) || outer.contains(&runner) || params.contains(&runner) {
        return None;
    }
    let [Argument::Identifier(title), arg] = call.arguments.as_slice() else {
        return None;
    };
    if title.name != *label {
        return None;
    }
    if matches!(arg, Argument::Identifier(id) if id.name == *body) {
        return Some((runner, false));
    }
    let Argument::ArrowFunctionExpression(thunk) = arg else {
        return None;
    };
    let thunk = FunctionView::arrow(thunk)?;
    let call_body = sole_call(&thunk.body.statements)?;
    let [Argument::ObjectExpression(object)] = call_body.arguments.as_slice() else {
        return None;
    };
    if !thunk.params()?.is_empty()
        || !callees(call_body, body)
        || !object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && property.kind == PropertyKind::Init
                && matches!(property.value, Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)))
        })
    {
        return None;
    }
    Some((runner, true))
}
