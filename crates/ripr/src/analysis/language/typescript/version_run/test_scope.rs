//! The names an assertion's observed expression can see in its test file.

use super::*;

pub(super) struct TestFile<'a> {
    program: &'a Program<'a>,
    path: PathBuf,
    facts: facts::FileFacts,
    /// Names bound to the owner, and names bound to its whole module.
    owners: Vec<&'a str>,
    modules: Vec<&'a str>,
    counts_assertions: bool,
}

/// The scopes around the assertion, outermost first.
type Scopes<'a> = Vec<Scope<'a>>;

/// One scope around the assertion: the names it holds, a table that runs the
/// code below it once for each row, or a condition.
enum Scope<'a> {
    Names(Vec<(&'a str, Binding<'a>)>, &'a [Statement<'a>]),
    /// The body of the test that holds the assertion at this place.
    Test(&'a FunctionBody<'a>, u32),
    Rows(Rows<'a>),
    /// The code below runs when the value is truthy, or when it is not.
    When(&'a Expression<'a>, bool, Otherwise),
    /// ripr does not know that the code below runs to its end.
    Unsure,
}

/// What a test does when a condition keeps it from an assertion.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Otherwise {
    /// It passes over the assertion and checks nothing instead.
    PassesOver,
    /// It fails there.
    Throws,
    /// It runs code that this reader does not look at.
    Unread,
}

struct Rows<'a> {
    table: &'a Expression<'a>,
    /// The names one row fills: one pattern takes the whole row, and an array
    /// row of `it.each` fills the parameters in order.
    names: Vec<&'a BindingPattern<'a>>,
    kind: RowKind,
    /// Whether the file writes to one of the names.
    written: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    /// `for (const row of table)` and `table.forEach((row) => ..)`.
    Item,
    /// `for (const key in table)`.
    Key,
    /// `it.each(table)(name, (..row) => ..)`.
    Spread,
}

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
            || owners.iter().any(|name| facts.mutated.contains(*name))
            || modules.iter().any(|module| !facts.only_reads(module))
            || !facts.keeps_builtins();
        (!replaced).then(|| Self {
            program,
            path: file.path.clone(),
            facts,
            owners,
            modules,
            counts_assertions: ["assertions(", "hasAssertions", ".plan("]
                .iter()
                .any(|word| file.source.contains(word)),
        })
    }

    pub(super) fn facts(&self) -> &facts::FileFacts {
        &self.facts
    }

    /// Whether a check outside `ran` may see what `member` did.
    pub(super) fn may_miss_a_check(&self, ran: &[Range<u32>], member: &str) -> bool {
        unread_checks::may_miss_a_check(self.program, ran, member)
    }

    /// The values the assertion observes when `version` is under test: one,
    /// or one for each row of the tables it runs under.
    pub(super) fn values(
        &self,
        observed: &Observed,
        version: &mut Version<'a>,
        allocator: &'a Allocator,
    ) -> Option<Vec<Value<'a>>> {
        let expression = parsed(
            &self.path,
            &format!("({});", observed.text.trim()),
            allocator,
        )?;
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
                scopes.push(Scope::Names(Vec::new(), &[]));
            }
        }
        let [Statement::ExpressionStatement(expression)] = expression.body.as_slice() else {
            return None;
        };
        if let Some(Scope::Names(names, _)) = scopes.first_mut() {
            names.splice(0..0, self.facts.own_builtins());
            if observed.start.is_some() {
                names.extend(version.test_imports.iter().cloned());
            }
            for owner in &self.owners {
                names.push((owner, Binding::Value(version.owner.clone())));
            }
            for module in &self.modules {
                // The module itself holds the callers of the owner too.
                let is_linked = names
                    .iter()
                    .any(|(name, held)| name == module && matches!(held, Binding::Module(_)));
                if is_linked && !matches!(version.owner, Value::Class(..)) {
                    continue;
                }
                let member = (version.name.to_string(), version.owner.clone());
                let whole = Value::object(vec![member])?;
                names.push((module, Binding::Value(whole)));
            }
        }
        let mut values = Vec::new();
        run_scopes(&scopes, None, &expression.expression, version, &mut values)?;
        if observed.throws {
            // `expect(() => f(1)).toThrow()` runs the callback and looks at
            // nothing it returns.
            for value in &mut values {
                if !matches!(value, Value::Func(callback) if callback.params.items.is_empty()) {
                    return None;
                }
                let outcome = if version.run.order.stateful {
                    version.run.in_order(|run| run.outcome(value, Vec::new()))
                } else {
                    version.run.outcome(value, Vec::new())
                };
                *value = match outcome? {
                    thrown @ Value::Thrown(_) => thrown,
                    _ => Value::Undefined,
                };
            }
        }
        Some(values)
    }

    /// Gives a version the project files this file imports. A name that
    /// stands for the owner keeps that meaning.
    pub(super) fn link(
        &self,
        version: &mut Version<'a>,
        load: &Load,
        allocator: &'a Allocator,
    ) -> Option<()> {
        modules::link_test(version, &self.path, self.program, load, allocator)
    }

    /// Whether a test may fail because an assertion did not run:
    /// `expect.assertions(1)`, `t.plan(2)`.
    pub(super) fn counts_assertions(&self) -> bool {
        self.counts_assertions
    }

    /// Whether the file leaves every module as it is.
    pub(super) fn mocks_nothing(&self) -> bool {
        self.facts.mocked.is_empty()
    }

    /// Whether the file only reads the arrays and objects a run took from it,
    /// in the frames that start at `from`.
    pub(super) fn leaves_alone(&self, run: &Run<'a>, from: usize) -> Option<()> {
        let here = |(file, _): &&(usize, &str)| *file >= from;
        let mut shared = run.shared.iter().filter(here);
        let mut instances = run.instances.iter().filter(here);
        (shared.all(|(_, name)| self.facts.only_reads(name))
            && instances.all(|(_, name)| self.facts.only_asks(name)))
        .then_some(())
    }

    /// Whether no test can write to an array or an object that an object of
    /// the run holds: the file never names the member, and the object is made
    /// here or is the `this` of a method.
    pub(super) fn reaches_nothing_inside(&self, run: &Run<'a>, from: usize) -> bool {
        run.kept_inside.iter().all(|(file, name, member)| {
            let member = member.trim_start_matches('#');
            (*file >= from || *name == "this")
                && !(self.program.source_text)
                    .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                    .any(|word| word == member)
        })
    }

    /// The names `statements` declare, as the code at `at` finds them.
    fn names(&self, statements: &'a [Statement<'a>], at: u32) -> Vec<(&'a str, Binding<'a>)> {
        let mut names = declared_names(statements);
        for (name, binding) in &mut names {
            if self.facts.mutated.contains(*name) || self.facts.hoisted.contains(*name) {
                *binding = Binding::Unread;
            } else if self.facts.written.contains(*name) && !is_const(statements, name) {
                *binding = last_value(statements, name, at)
                    .or_else(|| value_of_a_hook(statements, name))
                    .map_or(Binding::Unread, Binding::Pending);
            }
        }
        names
    }

    /// Follows the statement that holds `at`, adding each scope it opens.
    /// `None` when the way there runs through something not listed here.
    fn enter_statements(
        &self,
        statements: &'a [Statement<'a>],
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        scopes.push(Scope::Names(self.names(statements, at), statements));
        for statement in statements {
            if holds(statement.span(), at) {
                return self.enter_statement(statement, at, scopes);
            }
            if let Some((test, otherwise)) = leaves_when(statement) {
                scopes.push(Scope::When(test, false, otherwise));
            } else if !always_goes_on(statement) {
                scopes.push(Scope::Unsure);
            }
        }
        None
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
                let (taken, wanted) = if holds(branch.consequent.span(), at) {
                    (&branch.consequent, true)
                } else {
                    (branch.alternate.as_ref()?, false)
                };
                let otherwise = if branch.alternate.is_none() && only_asserts(taken) {
                    Otherwise::PassesOver
                } else {
                    Otherwise::Unread
                };
                scopes.push(Scope::When(&branch.test, wanted, otherwise));
                self.enter_statement(taken, at, scopes)
            }
            Statement::ForOfStatement(each) if !each.r#await && holds(each.body.span(), at) => {
                scopes.push(self.rows(&each.right, loop_pattern(&each.left)?, RowKind::Item));
                self.enter_statement(&each.body, at, scopes)
            }
            Statement::ForInStatement(each) if holds(each.body.span(), at) => {
                scopes.push(self.rows(&each.right, loop_pattern(&each.left)?, RowKind::Key));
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
                self.enter_function(&function.params, function.body.as_ref()?, None, at, scopes)
            }
            _ => None,
        }
    }

    fn rows(
        &self,
        table: &'a Expression<'a>,
        names: Vec<&'a BindingPattern<'a>>,
        kind: RowKind,
    ) -> Scope<'a> {
        let written = names
            .iter()
            .flat_map(|name| name.get_binding_identifiers())
            .any(|name| self.facts.written.contains(name.name.as_str()));
        Scope::Rows(Rows {
            table,
            names,
            kind,
            written,
        })
    }

    fn enter_function(
        &self,
        params: &'a FormalParameters<'a>,
        body: &'a FunctionBody<'a>,
        callee: Option<&'a Expression<'a>>,
        at: u32,
        scopes: &mut Scopes<'a>,
    ) -> Option<()> {
        let table = callee.and_then(table_of);
        if table.is_none_or(|(_, kind)| kind == RowKind::Spread)
            && !callee.is_some_and(runs_its_body)
        {
            scopes.push(Scope::Unsure);
        }
        let test = callee.is_some_and(is_test).then_some(Scope::Test(body, at));
        if let Some((table, kind)) = table
            && params.rest.is_none()
            && !params.items.is_empty()
            && params.items.iter().all(|item| item.initializer.is_none())
        {
            let names = params.items.iter().map(|item| &item.pattern).collect();
            scopes.push(self.rows(table, names, kind));
            scopes.extend(test);
            return self.enter_statements(&body.statements, at, scopes);
        }
        let mut names: Vec<(&'a str, Binding<'a>)> = params
            .items
            .iter()
            .flat_map(|parameter| unread(&parameter.pattern))
            .collect();
        if let Some(rest) = &params.rest {
            names.extend(unread(&rest.rest.argument));
        }
        scopes.push(Scope::Names(names, &[]));
        scopes.extend(test);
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
                self.enter_function(&arrow.params, &arrow.body, None, at, scopes)
            }
            Expression::FunctionExpression(function) => {
                self.enter_function(&function.params, function.body.as_ref()?, None, at, scopes)
            }
            Expression::CallExpression(call) => {
                let argument = call
                    .arguments
                    .iter()
                    .filter_map(Argument::as_expression)
                    .find(|argument| holds(argument.span(), at));
                match argument {
                    Some(argument) if argument.span().start == at => Some(()),
                    Some(Expression::ArrowFunctionExpression(arrow)) => {
                        let callee = Some(&call.callee);
                        self.enter_function(&arrow.params, &arrow.body, callee, at, scopes)
                    }
                    Some(Expression::FunctionExpression(function)) => {
                        let callee = Some(&call.callee);
                        let body = function.body.as_ref()?;
                        self.enter_function(&function.params, body, callee, at, scopes)
                    }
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

/// Opens `scopes` from the outside in and adds the value of `observed` at the
/// innermost one, once for each row on the way.
fn run_scopes<'a>(
    scopes: &[Scope<'a>],
    frame: Option<usize>,
    observed: &'a Expression<'a>,
    version: &mut Version<'a>,
    values: &mut Vec<Value<'a>>,
) -> Option<()> {
    let Some((scope, inner)) = scopes.split_first() else {
        // An object that changes is read in a test that runs in order.
        if version.run.order.stateful {
            return None;
        }
        values.push(version.run.value(observed, frame?)?);
        return (values.len() <= MAX_ROWS).then_some(());
    };
    let rows = match scope {
        Scope::Names(names, statements) => {
            let frame = version.run.frame(frame, true, names.clone());
            let around = version.run.order.hooks.len();
            if version.run.order.stateful {
                let (hooks, names) = setup(statements)?;
                version.run.reset(frame, names)?;
                let hooks = hooks.into_iter().map(|hook| (frame, hook));
                version.run.order.hooks.extend(hooks);
            }
            let read = run_scopes(inner, Some(frame), observed, version, values);
            version.run.order.hooks.truncate(around);
            return read;
        }
        Scope::Test(body, at) => {
            if !version.run.order.stateful {
                return run_scopes(inner, frame, observed, version, values);
            }
            let around = frame?;
            values.push(version.run.in_order(|run| {
                let frame = run.test_up_to(body, *at, around)?;
                run.value(observed, frame)
            })?);
            return (values.len() <= MAX_ROWS).then_some(());
        }
        Scope::When(test, wanted, otherwise) => {
            // A condition that cannot be read leaves the assertion running.
            let read = version.run.value(test, frame?);
            if read.is_some() && *otherwise == Otherwise::PassesOver {
                let place = test.span();
                version.run.conditions.insert((place.start, place.end));
            }
            return match read {
                Some(value) if value.truthy() != *wanted => {
                    (*otherwise != Otherwise::Throws).then_some(())
                }
                read => {
                    version.run.unsure |= read.is_none();
                    run_scopes(inner, frame, observed, version, values)
                }
            };
        }
        Scope::Unsure => {
            version.run.unsure = true;
            return run_scopes(inner, frame, observed, version, values);
        }
        Scope::Rows(rows) => rows,
    };
    let table = if rows.written {
        None
    } else {
        version.run.value(rows.table, frame?)
    };
    let items: Vec<Value<'a>> = match (rows.kind, table) {
        (RowKind::Key, Some(Value::Obj(members)))
            if !members
                .iter()
                .any(|(name, _)| name.starts_with(values::SYMBOL_KEY)) =>
        {
            members
                .iter()
                .map(|(name, _)| text(name.clone()))
                .collect::<Option<_>>()?
        }
        (RowKind::Item | RowKind::Spread, Some(Value::Arr(items)))
            if !items.iter().any(|item| matches!(item, Value::Hole)) =>
        {
            items.to_vec()
        }
        // The assertion may not read the row at all.
        _ => {
            version.run.unsure = true;
            let names = rows.names.iter().flat_map(|name| unread(name)).collect();
            let frame = version.run.frame(frame, true, names);
            return run_scopes(inner, Some(frame), observed, version, values);
        }
    };
    for (at, item) in items.into_iter().enumerate() {
        let frame = version.run.frame(frame, true, Vec::new());
        let parts = match (rows.kind, item) {
            (RowKind::Spread, Value::Arr(parts)) => parts.to_vec(),
            // `forEach` also hands over the place of the row.
            (RowKind::Item, item) => vec![item, Value::Num(at as f64)],
            (_, item) => vec![item],
        };
        for (at, name) in rows.names.iter().enumerate() {
            let part = parts.get(at)?.clone();
            version.run.bind(name, part, frame)?;
        }
        run_scopes(inner, Some(frame), observed, version, values)?;
    }
    Some(())
}

/// What `statements` run before each test, and the names that gives a value.
/// `None` for a setup that runs once for all tests, or is not read.
fn setup<'a>(statements: &'a [Statement<'a>]) -> Option<(Vec<&'a FunctionBody<'a>>, Vec<&'a str>)> {
    let mut hooks = Vec::new();
    let mut names = Vec::new();
    for statement in statements {
        let Statement::ExpressionStatement(only) = statement else {
            continue;
        };
        let Expression::CallExpression(call) = unwrapped(&only.expression) else {
            continue;
        };
        let name = match &call.callee {
            Expression::Identifier(name) => name.name.as_str(),
            callee => callee
                .as_member_expression()
                .and_then(MemberExpression::static_property_name)
                .unwrap_or_default(),
        };
        if name != "beforeEach" {
            if name.starts_with("before") || name.to_ascii_lowercase().contains("setup") {
                return None;
            }
            continue;
        }
        let body = match call.arguments.first()? {
            Argument::ArrowFunctionExpression(hook) if hook.params.items.is_empty() => &hook.body,
            Argument::FunctionExpression(hook) if hook.params.items.is_empty() => {
                hook.body.as_ref()?
            }
            _ => return None,
        };
        hooks.push(&**body);
        names.extend(body.statements.iter().filter_map(assigned_name));
    }
    Some((hooks, names))
}

/// `name` of the statement `name = value;`.
fn assigned_name<'a>(statement: &'a Statement<'a>) -> Option<&'a str> {
    let Statement::ExpressionStatement(only) = statement else {
        return None;
    };
    match unwrapped(&only.expression) {
        Expression::AssignmentExpression(given) if given.operator == AssignmentOperator::Assign => {
            match &given.left {
                AssignmentTarget::AssignmentTargetIdentifier(name) => Some(name.name.as_str()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `callee` runs a test: `it`, `test.only`, `it.each(table)`.
pub(super) fn is_test(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => matches!(name.name.as_str(), "it" | "test" | "specify"),
        Expression::CallExpression(call) => is_test(&call.callee),
        other => other
            .as_member_expression()
            .is_some_and(|member| is_test(member.object())),
    }
}

/// Whether `callee` runs its callback as a plain test or group: `it`,
/// `describe.only`, `test.each(table)`; not `it.fails` or `it.skipIf(old)`.
fn runs_its_body(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => matches!(
            name.name.as_str(),
            "it" | "test" | "specify" | "describe" | "suite" | "context"
        ),
        Expression::CallExpression(call) => {
            table_of(callee).is_some() && runs_its_body(&call.callee)
        }
        Expression::StaticMemberExpression(member) => {
            matches!(
                member.property.name.as_str(),
                "only" | "each" | "concurrent" | "sequential" | "describe" | "it" | "test"
            ) && runs_its_body(&member.object)
        }
        _ => false,
    }
}

/// Whether the code after `statement` runs once the statement has. A loop or
/// a branch may leave the test.
fn always_goes_on(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::ExpressionStatement(_) | Statement::EmptyStatement(_)
    ) || statement.is_declaration()
        || statement.is_module_declaration()
}

/// The condition under which `if (..) return;` ends the code after it, and
/// what that means for the test.
fn leaves_when<'a>(statement: &'a Statement<'a>) -> Option<(&'a Expression<'a>, Otherwise)> {
    let Statement::IfStatement(branch) = statement else {
        return None;
    };
    let (last, alone) = match &branch.consequent {
        Statement::BlockStatement(block) => (block.body.last()?, block.body.len() == 1),
        only => (only, true),
    };
    let otherwise = match last {
        Statement::ThrowStatement(_) => Otherwise::Throws,
        Statement::ReturnStatement(left) if alone && left.argument.is_none() => {
            Otherwise::PassesOver
        }
        Statement::ReturnStatement(_) => Otherwise::Unread,
        _ => return None,
    };
    branch
        .alternate
        .is_none()
        .then_some((&branch.test, otherwise))
}

/// Whether `taken` holds `expect(..)` statements and nothing else.
fn only_asserts(taken: &Statement<'_>) -> bool {
    fn is_expect(expression: &Expression<'_>) -> bool {
        match unwrapped(expression) {
            Expression::AwaitExpression(inner) => is_expect(&inner.argument),
            Expression::CallExpression(call) => match &call.callee {
                Expression::Identifier(name) => name.name == "expect",
                callee => is_expect(callee),
            },
            other => other
                .as_member_expression()
                .is_some_and(|member| is_expect(member.object())),
        }
    }
    match taken {
        Statement::BlockStatement(block) => block.body.iter().all(only_asserts),
        Statement::ExpressionStatement(only) => is_expect(&only.expression),
        _ => false,
    }
}

/// The one pattern a loop head declares.
fn loop_pattern<'a>(left: &'a ForStatementLeft<'a>) -> Option<Vec<&'a BindingPattern<'a>>> {
    let ForStatementLeft::VariableDeclaration(left) = left else {
        return None;
    };
    let [declarator] = left.declarations.as_slice() else {
        return None;
    };
    Some(vec![&declarator.id])
}

/// The table a call runs its callback over: `table.forEach(..)`, or
/// `it.each(table)(..)` and `describe.each(table)(..)`.
fn table_of<'a>(callee: &'a Expression<'a>) -> Option<(&'a Expression<'a>, RowKind)> {
    match callee {
        Expression::StaticMemberExpression(member) if member.property.name == "forEach" => {
            Some((&member.object, RowKind::Item))
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return None;
            };
            let [table] = call.arguments.as_slice() else {
                return None;
            };
            (member.property.name == "each").then_some((table.as_expression()?, RowKind::Spread))
        }
        _ => None,
    }
}

/// Whether `statements` declare `name` with `const`.
fn is_const(statements: &[Statement<'_>], name: &str) -> bool {
    statements.iter().any(|statement| {
        matches!(statement, Statement::VariableDeclaration(declaration)
        if declaration.kind.is_const()
            && declaration.declarations.iter().any(|declarator| {
                let names = declarator.id.get_binding_identifiers();
                names.iter().any(|known| known.name == name)
            }))
    })
}

/// What the `let` variable `name` holds at the assertion at `at`: its
/// initializer, or the last `name = value;` before the assertion. `None` when
/// anything else in `statements` writes to it, or when the code at `at` may
/// run later than where it stands.
fn last_value<'a>(
    statements: &'a [Statement<'a>],
    name: &str,
    at: u32,
) -> Option<&'a Expression<'a>> {
    let place = statements.iter().position(|one| holds(one.span(), at))?;
    let Statement::ExpressionStatement(assertion) = statements.get(place)? else {
        return None;
    };
    let assertion = match &assertion.expression {
        Expression::AwaitExpression(awaited) => &awaited.argument,
        other => other,
    };
    let Expression::CallExpression(matcher) = assertion else {
        return None;
    };
    if !facts::is_matcher(&matcher.callee) {
        return None;
    }
    let mut value = None;
    let mut read = 0;
    for (index, statement) in statements.iter().enumerate() {
        match statement {
            Statement::VariableDeclaration(declaration) if index < place => {
                for declarator in &declaration.declarations {
                    if let BindingPattern::BindingIdentifier(known) = &declarator.id
                        && known.name == name
                    {
                        value = declarator.init.as_ref();
                    }
                }
            }
            statement => {
                if let Some(given) = assigned(statement, name) {
                    read += 1;
                    if index < place {
                        value = Some(given);
                    }
                }
            }
        }
    }
    (read == facts::assignments(statements, name)).then_some(value?)
}

/// What a setup hook beside the declaration of `name` gives it:
/// `beforeEach(() => { order = new Order(0); })`. `None` when anything else
/// writes to it, or when the hook has names of its own.
fn value_of_a_hook<'a>(statements: &'a [Statement<'a>], name: &str) -> Option<&'a Expression<'a>> {
    if facts::assignments(statements, name) != 1 {
        return None;
    }
    statements.iter().find_map(|statement| {
        let Statement::ExpressionStatement(only) = statement else {
            return None;
        };
        let Expression::CallExpression(call) = &only.expression else {
            return None;
        };
        let hook = matches!(&call.callee, Expression::Identifier(hook)
            if matches!(hook.name.as_str(), "beforeEach" | "beforeAll" | "before"));
        let (true, Some(Argument::ArrowFunctionExpression(run))) = (hook, call.arguments.first())
        else {
            return None;
        };
        if !run.params.items.is_empty() || !declared_names(&run.body.statements).is_empty() {
            return None;
        }
        run.body
            .statements
            .iter()
            .find_map(|statement| assigned(statement, name))
    })
}

/// The right side of the statement `name = value;`.
fn assigned<'a>(statement: &'a Statement<'a>, name: &str) -> Option<&'a Expression<'a>> {
    let Statement::ExpressionStatement(only) = statement else {
        return None;
    };
    match &only.expression {
        Expression::AssignmentExpression(assignment)
            if assignment.operator == AssignmentOperator::Assign
                && matches!(&assignment.left, AssignmentTarget::AssignmentTargetIdentifier(known)
                    if known.name == name) =>
        {
            Some(&assignment.right)
        }
        _ => None,
    }
}

fn holds(span: oxc_span::Span, at: u32) -> bool {
    span.start <= at && at < span.end
}

fn unread<'a>(pattern: &'a BindingPattern<'a>) -> Vec<(&'a str, Binding<'a>)> {
    pattern
        .get_binding_identifiers()
        .into_iter()
        .map(|name| (name.name.as_str(), Binding::Unread))
        .collect()
}
