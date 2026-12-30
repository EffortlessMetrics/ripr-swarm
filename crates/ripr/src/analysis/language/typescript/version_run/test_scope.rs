//! The names an assertion's observed expression can see in its test file.

use super::*;
use oxc_ast_visit::{Visit, walk};

pub(super) struct TestFile<'a> {
    program: &'a Program<'a>,
    pub(super) path: PathBuf,
    source: String,
    facts: facts::FileFacts,
    /// Names bound to the owner, and names bound to its whole module.
    owners: Vec<&'a str>,
    modules: Vec<&'a str>,
}

/// One scope around the assertion, outermost first.
type Scopes<'a> = Vec<Vec<(&'a str, Binding<'a>)>>;

impl<'a> TestFile<'a> {
    pub(super) fn read(
        file: &ObservingFile,
        owner: &str,
        allocator: &'a Allocator,
    ) -> Option<Self> {
        let program = parsed(&file.path, &file.source, allocator)?;
        let mut owners = Vec::new();
        let mut modules = Vec::new();
        let mut sources = Vec::new();
        for statement in &program.body {
            let Statement::ImportDeclaration(import) = statement else {
                for (source, key, local) in required_names(statement) {
                    let whole = file.defaults.iter().any(|name| name == local);
                    match key {
                        None if whole => owners.push(local),
                        None if file.receivers.iter().any(|name| name == local) => {
                            modules.push(local);
                        }
                        Some(key) if key == owner && file.defaults.is_empty() => owners.push(local),
                        _ => continue,
                    }
                    sources.push(source);
                }
                continue;
            };
            for specifier in import.specifiers.iter().flatten() {
                let local = specifier.local().name.as_str();
                match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(named)
                        if named.imported.name() == owner =>
                    {
                        owners.push(local);
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_)
                        if local == owner || file.defaults.iter().any(|name| name == local) =>
                    {
                        owners.push(local);
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(_)
                        if file.receivers.iter().any(|receiver| receiver == local) =>
                    {
                        modules.push(local);
                    }
                    _ => continue,
                }
                sources.push(import.source.value.as_str());
            }
        }
        // Two imports of the same name could be two functions.
        if owners.len() > 1 {
            return None;
        }
        let readers: Vec<String> = owners
            .iter()
            .map(|name| (*name).to_string())
            .chain(modules.iter().map(|module| format!("{module}.{owner}")))
            .collect();
        let facts = facts::FileFacts::read(program, &readers);
        let replaced = sources.iter().any(|module| facts.mocked.contains(*module))
            || modules.iter().any(|module| !facts.only_reads(module))
            // `let f = require("./m")` can hold another function later.
            || owners.iter().any(|name| facts.written.contains(*name))
            || !facts.keeps_builtins(&file.source);
        (!replaced).then(|| Self {
            program,
            path: file.path.clone(),
            source: file.source.clone(),
            facts,
            owners,
            modules,
        })
    }

    /// The value the assertion observes when `version` is under test.
    pub(super) fn value(
        &self,
        observed: &Observed,
        version: &mut Version<'a>,
        allocator: &'a Allocator,
    ) -> Option<Value<'a>> {
        let expression = parsed(
            &self.path,
            &format!("({});", observed.text.trim()),
            allocator,
        )?;
        version.run.made = 0;
        if matches!(version.owner, Value::Class(_)) {
            let frame = self.replayed(observed.start?, version)?;
            let [Statement::ExpressionStatement(expression)] = expression.body.as_slice() else {
                return None;
            };
            return version.run.value(&expression.expression, frame);
        }
        let mut scopes: Scopes<'a> = Vec::new();
        match observed.start {
            Some(start) => self.enter_statements(&self.program.body, start, &mut scopes)?,
            // Without a place in the file, only names that mean the same
            // everywhere in it can be followed.
            None => {
                let names = facts::FileFacts::read(expression, &[]);
                let known = |name: &str| {
                    name == "Boolean"
                        || (self.owners.contains(&name) || self.modules.contains(&name))
                            && self.facts.declared_once(name)
                };
                if !names.referenced().all(known) {
                    return None;
                }
                scopes.push(Vec::new());
            }
        }
        let [Statement::ExpressionStatement(expression)] = expression.body.as_slice() else {
            return None;
        };
        let mut frame = None;
        let mut first = usize::MAX;
        for (depth, mut names) in scopes.into_iter().enumerate() {
            if depth == 0 {
                names.splice(0..0, self.own_builtins());
                names.extend(self.owner_names(version)?);
            }
            let opened = version.run.frame(frame, true, names);
            first = first.min(opened);
            frame = Some(opened);
        }
        version.run.test_frames = first..frame? + 1;
        version.run.alive.clear();
        let value = version.run.value(&expression.expression, frame?)?;
        // `next(); expect(state.value)`: the call is not run here.
        let may_differ = !version.run.alive.is_empty()
            && observed
                .start
                .is_some_and(|start| !self.only_checks_before(&version.run.alive, start));
        (!may_differ).then_some(value)
    }

    /// The names under which the file knows the owner of `version`.
    pub(super) fn owner_names(&self, version: &Version<'a>) -> Option<Vec<(&'a str, Binding<'a>)>> {
        let mut names: Vec<(&'a str, Binding<'a>)> = Vec::new();
        for owner in &self.owners {
            names.push((owner, Binding::Value(version.owner.clone())));
        }
        for module in &self.modules {
            let member = (version.name.to_string(), version.owner.clone());
            let whole = Value::object(vec![member])?;
            names.push((module, Binding::Value(whole)));
        }
        Some(names)
    }

    /// See [`facts::FileFacts::own_builtins`].
    pub(super) fn own_builtins(&self) -> impl Iterator<Item = (&'a str, Binding<'a>)> {
        self.facts.own_builtins()
    }

    pub(super) fn source(&self) -> &str {
        &self.source
    }

    /// What the observed callback returns when it is called.
    pub(super) fn callback_result(
        &self,
        observed: &Observed,
        version: &mut Version<'a>,
        allocator: &'a Allocator,
    ) -> Option<Value<'a>> {
        let callback = self.value(observed, version, allocator)?;
        version.run.call(&callback, Vec::new())
    }

    pub(super) fn program(&self) -> &'a Program<'a> {
        self.program
    }

    pub(super) fn statements(&self) -> &'a [Statement<'a>] {
        &self.program.body
    }

    /// Where the code of a one-based line starts.
    pub(super) fn line_start(&self, line: usize) -> Option<u32> {
        let mut start = 0;
        for (at, text) in self.source.split_inclusive('\n').enumerate() {
            if at + 1 == line {
                return u32::try_from(start + (text.len() - text.trim_start().len())).ok();
            }
            start += text.len();
        }
        None
    }

    /// Whether the file only reads the arrays and objects a run took from it.
    pub(super) fn leaves_alone(&self, shared: &BTreeSet<&'a str>) -> Option<()> {
        shared
            .iter()
            .all(|name| self.facts.only_reads(name))
            .then_some(())
    }

    /// See [`facts::FileFacts::keeps_parts`].
    pub(super) fn keeps_parts(&self, name: &str) -> bool {
        self.modules.contains(&name) || self.facts.keeps_parts(name)
    }

    /// Whether the code before `at` does nothing with `names`, and with the
    /// names declared together with them, but look at them in an `expect(..)`.
    /// For a name another function declares, the whole file counts as before.
    fn only_checks_before(&self, names: &BTreeSet<&'a str>, at: u32) -> bool {
        let mut around = Around { at, inner: None };
        around.visit_program(self.program);
        let mut uses = Uses {
            names: names.iter().map(|name| (*name).to_string()).collect(),
            at,
            inner: around.inner,
            limits: BTreeMap::new(),
            looked_at: BTreeSet::new(),
            used: false,
        };
        uses.visit_program(self.program);
        !uses.used
    }

    pub(super) fn names(&self, statements: &'a [Statement<'a>]) -> Vec<(&'a str, Binding<'a>)> {
        steady_names(statements, &self.facts)
    }

    /// Follows the statement that holds `at`, adding each scope it opens.
    /// `None` when the way there runs through something not listed here.
    fn enter_statements(
        &self,
        statements: &'a [Statement<'a>],
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        scopes.push(self.names(statements));
        let statement = statements.iter().find(|item| holds(item.span(), at))?;
        self.enter_statement(statement, at, scopes)
    }

    fn enter_statement(
        &self,
        statement: &'a Statement<'a>,
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        match statement {
            Statement::ExpressionStatement(only) => {
                self.enter_expression(&only.expression, at, scopes)
            }
            Statement::ReturnStatement(returned) => {
                self.enter_expression(returned.argument.as_ref()?, at, scopes)
            }
            Statement::BlockStatement(block) => self.enter_statements(&block.body, at, scopes),
            Statement::IfStatement(branch) => {
                let taken = [Some(&branch.consequent), branch.alternate.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|taken| holds(taken.span(), at))?;
                self.enter_statement(taken, at, scopes)
            }
            Statement::ForOfStatement(each) if holds(each.body.span(), at) => {
                let ForStatementLeft::VariableDeclaration(left) = &each.left else {
                    return None;
                };
                let names = left
                    .declarations
                    .iter()
                    .flat_map(|declarator| unread(&declarator.id))
                    .collect();
                scopes.push(names);
                self.enter_statement(&each.body, at, scopes)
            }
            Statement::VariableDeclaration(declaration) => {
                let init = declaration
                    .declarations
                    .iter()
                    .filter_map(|declarator| declarator.init.as_ref())
                    .find(|init| holds(init.span(), at))?;
                self.enter_expression(init, at, scopes)
            }
            Statement::FunctionDeclaration(function) => {
                self.enter_function(&function.params, function.body.as_ref()?, at, scopes)
            }
            _ => None,
        }
    }

    fn enter_function(
        &self,
        params: &'a FormalParameters<'a>,
        body: &'a FunctionBody<'a>,
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        let mut names: Vec<(&'a str, Binding<'a>)> = params
            .items
            .iter()
            .flat_map(|parameter| unread(&parameter.pattern))
            .collect();
        if let Some(rest) = &params.rest {
            names.extend(unread(&rest.rest.argument));
        }
        scopes.push(names);
        self.enter_statements(&body.statements, at, scopes)
    }

    fn enter_expression(
        &self,
        expression: &'a Expression<'a>,
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        if expression.span().start == at && !matches!(expression, Expression::CallExpression(_)) {
            return Some(());
        }
        match expression {
            Expression::ParenthesizedExpression(inner) => {
                self.enter_expression(&inner.expression, at, scopes)
            }
            Expression::AwaitExpression(inner) => {
                self.enter_expression(&inner.argument, at, scopes)
            }
            Expression::UnaryExpression(inner) => {
                self.enter_expression(&inner.argument, at, scopes)
            }
            Expression::ArrowFunctionExpression(arrow) => {
                self.enter_function(&arrow.params, &arrow.body, at, scopes)
            }
            Expression::FunctionExpression(function) => {
                self.enter_function(&function.params, function.body.as_ref()?, at, scopes)
            }
            Expression::CallExpression(call) => {
                let argument = call
                    .arguments
                    .iter()
                    .filter_map(Argument::as_expression)
                    .find(|argument| holds(argument.span(), at));
                match argument {
                    Some(argument) if argument.span().start == at => Some(()),
                    Some(argument) => self.enter_expression(argument, at, scopes),
                    None => self.enter_expression(&call.callee, at, scopes),
                }
            }
            other => {
                let object = other.as_member_expression()?.object();
                self.enter_expression(object, at, scopes)
            }
        }
    }
}

/// What a `const` or `let` takes from `require("./m")`: the path, the export
/// (`None` for the whole module) and the local name.
fn required_names<'a>(statement: &'a Statement<'a>) -> Vec<(&'a str, Option<&'a str>, &'a str)> {
    let Statement::VariableDeclaration(declaration) = statement else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for declarator in &declaration.declarations {
        let Some(Expression::CallExpression(call)) = &declarator.init else {
            continue;
        };
        let [Argument::StringLiteral(source)] = call.arguments.as_slice() else {
            continue;
        };
        if !call.callee.is_specific_id("require") {
            continue;
        }
        let source = source.value.as_str();
        match &declarator.id {
            BindingPattern::BindingIdentifier(local) => {
                names.push((source, None, local.name.as_str()));
            }
            BindingPattern::ObjectPattern(pattern) => {
                for property in &pattern.properties {
                    if let (
                        PropertyKey::StaticIdentifier(key),
                        BindingPattern::BindingIdentifier(local),
                    ) = (&property.key, &property.value)
                    {
                        names.push((source, Some(key.name.as_str()), local.name.as_str()));
                    }
                }
            }
            _ => {}
        }
    }
    names
}

/// Finds the innermost function around `at`.
struct Around {
    at: u32,
    inner: Option<oxc_span::Span>,
}

impl<'a> Visit<'a> for Around {
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        if holds(body.span, self.at) {
            self.inner = Some(body.span);
            walk::walk_function_body(self, body);
        }
    }
}

struct Uses {
    names: BTreeSet<String>,
    at: u32,
    inner: Option<oxc_span::Span>,
    /// Up to where a use of each declared name counts.
    limits: BTreeMap<String, u32>,
    /// Where names stand that an `expect(..)` only looks at.
    looked_at: BTreeSet<u32>,
    used: bool,
}

impl<'a> Visit<'a> for Uses {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let declared = declarator.id.get_binding_identifiers();
        if declared
            .iter()
            .any(|name| self.names.contains(name.name.as_str()))
        {
            let is_near = self
                .inner
                .is_some_and(|inner| holds(inner, declarator.span.start));
            let limit = if is_near { self.at } else { u32::MAX };
            for name in declared {
                let known = self.limits.entry(name.name.to_string()).or_default();
                *known = (*known).max(limit);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(name) if name.name == "expect") {
            for argument in call.arguments.iter().filter_map(Argument::as_expression) {
                let mut looked = argument;
                while let Some(member) = looked.as_member_expression() {
                    looked = member.object();
                }
                if let Expression::Identifier(name) = looked {
                    self.looked_at.insert(name.span.start);
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let limit = self.limits.get(name.name.as_str()).copied().unwrap_or(0);
        self.used |= name.span.start < limit && !self.looked_at.contains(&name.span.start);
    }
}

pub(super) fn holds(span: oxc_span::Span, at: u32) -> bool {
    span.start <= at && at < span.end
}

pub(super) fn unread<'a>(pattern: &'a BindingPattern<'a>) -> Vec<(&'a str, Binding<'a>)> {
    pattern
        .get_binding_identifiers()
        .into_iter()
        .map(|name| (name.name.as_str(), Binding::Unread))
        .collect()
}
