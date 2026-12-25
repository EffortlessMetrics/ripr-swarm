//! The names an assertion's observed expression can see in its test file.

use super::*;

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
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_) if local == owner => {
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
            || file.source.contains(".prototype");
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
                    (self.owners.contains(&name) || self.modules.contains(&name))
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
        for (depth, mut names) in scopes.into_iter().enumerate() {
            if depth == 0 {
                names.extend(self.owner_names(version)?);
            }
            frame = Some(version.run.frame(frame, true, names));
        }
        version.run.value(&expression.expression, frame?)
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
