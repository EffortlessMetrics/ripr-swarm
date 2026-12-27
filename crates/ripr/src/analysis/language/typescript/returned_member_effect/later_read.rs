//! A write to an owner-local Vue ref that no test reads afterwards (#21299).
//!
//! `useSidebar()` returns `{ sidebar, toggle }`, and `toggle` writes a ref
//! that only `sidebar` shows. A test that calls `toggle` and never reads
//! `sidebar`, beside one that reads `sidebar` and never calls `toggle`, passes
//! with the write deleted. Naming the member is not enough: the read has to
//! follow the write.
//!
//! The owner side proves where the write can be seen: the ref is made in the
//! owner from a literal, every use of it is a `.value` in a closure or a
//! `computed`, and nothing in the closure that writes it reads it later. The
//! test side reads the order in which a test uses the result's members. A
//! watcher, an alias, a use inside a callback or a loop, and any shape not
//! named here answer nothing, and the earlier reading stands.

use super::*;

/// The Vue functions the owner's file calls by their own name.
#[derive(Clone, Copy)]
pub(super) struct VueNames {
    /// No import from another package takes these names.
    pub(super) unclaimed: bool,
}

/// The ref a statement writes: `open.value = ..` or `count.value++`.
pub(super) fn written_ref(file: &Path, change: ChangedText<'_>) -> Option<String> {
    let name = line_ref_write(file, change.text)?;
    match change.old {
        Some(old) => (line_ref_write(file, old)? == name).then_some(name),
        None => Some(name),
    }
}

fn line_ref_write(file: &Path, line: &str) -> Option<String> {
    parse_on_worker(file, line, |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
            return None;
        };
        plain_ref_write(statement)
    })
    .ok()
    .flatten()
}

/// The ref a statement writes a plain value to, and nothing else.
fn plain_ref_write(statement: &ExpressionStatement<'_>) -> Option<String> {
    match &statement.expression {
        Expression::AssignmentExpression(assignment) if is_value(&assignment.right) => {
            match &assignment.left {
                oxc_ast::ast::AssignmentTarget::StaticMemberExpression(member) => {
                    ref_value(member).map(|name| name.name.to_string())
                }
                _ => None,
            }
        }
        Expression::UpdateExpression(update) => match &update.argument {
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                ref_value(member).map(|name| name.name.to_string())
            }
            _ => None,
        },
        _ => None,
    }
}

/// `name` in `name.value`.
fn ref_value<'e, 'a>(
    member: &'e StaticMemberExpression<'a>,
) -> Option<&'e IdentifierReference<'a>> {
    match &member.object {
        Expression::Identifier(name) if member.property.name == "value" && !member.optional => {
            Some(name)
        }
        _ => None,
    }
}

// ---- The owner side ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UseKind {
    /// `name.value`, read or written.
    Value,
    /// `name.value = ..`, the whole statement's target.
    Assign,
    /// `name(..)`.
    Call,
    /// The name on its own.
    Bare,
}

#[derive(Clone, Debug)]
struct NameUse {
    name: String,
    kind: UseKind,
    /// `name.value = ..` with `=` alone, which reads nothing from the ref.
    overwrites: bool,
    at: u32,
    /// End of the statement the use sits in.
    until: u32,
    /// Functions around the use, counted from where the walk started.
    functions: usize,
    looped: bool,
}

/// Every use of every identifier, and how often each name is bound.
#[derive(Default)]
struct OwnerUses {
    uses: Vec<NameUse>,
    bound: BTreeMap<String, usize>,
    until: Option<u32>,
    functions: usize,
    loops: usize,
    this: bool,
}

impl OwnerUses {
    fn push(&mut self, name: &IdentifierReference<'_>, kind: UseKind) {
        self.uses.push(NameUse {
            name: name.name.to_string(),
            kind,
            overwrites: false,
            at: name.span.start,
            until: self.until.unwrap_or(name.span.end),
            functions: self.functions,
            looped: self.loops > 0,
        });
    }

    fn within(&self, span: Span) -> impl Iterator<Item = &NameUse> {
        self.uses
            .iter()
            .filter(move |found| span.start <= found.at && found.at < span.end)
    }

    fn mentions(&self, span: Span, names: &BTreeSet<String>) -> bool {
        self.within(span).any(|found| names.contains(&found.name))
    }
}

impl<'a> Visit<'a> for OwnerUses {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.push(name, UseKind::Bare);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bound.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_this_expression(&mut self, _this: &ThisExpression) {
        self.this = true;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        match ref_value(member) {
            Some(name) => self.push(name, UseKind::Value),
            None => walk::walk_static_member_expression(self, member),
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(member) = &assignment.left
            && let Some(name) = ref_value(member)
        {
            self.push(name, UseKind::Assign);
            if let Some(found) = self.uses.last_mut() {
                found.overwrites = assignment.operator.is_assign();
            }
            self.visit_expression(&assignment.right);
        } else {
            walk::walk_assignment_expression(self, assignment);
        }
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::StaticMemberExpression(member) = &update.argument
            && let Some(name) = ref_value(member)
        {
            self.push(name, UseKind::Assign);
        } else {
            walk::walk_update_expression(self, update);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &call.callee {
            self.push(callee, UseKind::Call);
            self.visit_arguments(&call.arguments);
        } else {
            walk::walk_call_expression(self, call);
        }
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        let outer = self.until.replace(statement.span.end);
        walk::walk_expression_statement(self, statement);
        self.until = outer;
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let outer = (self.until.take(), std::mem::take(&mut self.loops));
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
        (self.until, self.loops) = outer;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        let outer = (self.until.take(), std::mem::take(&mut self.loops));
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
        (self.until, self.loops) = outer;
    }

    fn visit_statement(&mut self, statement: &Statement<'a>) {
        let looped = is_loop(statement);
        self.loops += usize::from(looped);
        walk::walk_statement(self, statement);
        self.loops -= usize::from(looped);
    }
}

fn is_loop(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::ForStatement(_)
            | Statement::ForInStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
    )
}

/// What a top-level name of the owner holds, or a function in its result.
struct Unit<'p> {
    name: String,
    span: Span,
    value: UnitValue<'p>,
}

enum UnitValue<'p> {
    Function,
    /// `computed(() => ..)` and `computed({ get, set })`.
    Derived {
        setter: Option<Setter<'p>>,
    },
    /// `ref(false)`: made here, from a value nothing else holds.
    Ref,
    Other,
}

struct Setter<'p> {
    span: Span,
    body: &'p FunctionBody<'p>,
}

/// Where a write to `target` can be seen, for a write on the changed line.
pub(super) fn later_read<'p>(
    owner: OwnerFunction<'p, 'p>,
    place: Place,
    line_length: u32,
    target: &str,
    vue: VueNames,
) -> Option<EffectScope> {
    if !vue.unclaimed {
        return None;
    }
    let mut uses = OwnerUses::default();
    uses.visit_formal_parameters(owner.params);
    uses.visit_function_body(owner.body);
    if uses.this
        || ["ref", "shallowRef", "computed"]
            .iter()
            .any(|name| uses.bound.contains_key(*name))
    {
        return None;
    }
    let mut units = Vec::new();
    let mut others = Vec::new();
    let mut returned = None;
    for statement in &owner.body.statements {
        match statement {
            Statement::FunctionDeclaration(function) => units.push(Unit {
                name: function.id.as_ref()?.name.to_string(),
                span: function.span,
                value: UnitValue::Function,
            }),
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    match (&declarator.id, &declarator.init) {
                        (BindingPattern::BindingIdentifier(id), Some(init)) => units.push(Unit {
                            name: id.name.to_string(),
                            span: init.span(),
                            value: unit_value(untyped(init)),
                        }),
                        _ => others.push(declarator.span),
                    }
                }
            }
            Statement::ReturnStatement(statement) => {
                if returned.is_some() {
                    return None;
                }
                let Expression::ObjectExpression(object) = untyped(statement.argument.as_ref()?)
                else {
                    return None;
                };
                returned = Some(object);
            }
            other => others.push(other.span()),
        }
    }
    // A function written in the result object, under a name no code can use.
    let mut keyed = Vec::new();
    for property in &returned?.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            others.push(property.span());
            continue;
        };
        let key = (!property.computed && property.kind == oxc_ast::ast::PropertyKind::Init)
            .then(|| static_key(&property.key))
            .flatten()?;
        let value = untyped(&property.value);
        match value {
            Expression::Identifier(name) => keyed.push((key, name.name.to_string())),
            _ => match unit_value(value) {
                UnitValue::Other => others.push(value.span()),
                held => {
                    let name = format!(".{key}");
                    keyed.push((key, name.clone()));
                    units.push(Unit {
                        name,
                        span: value.span(),
                        value: held,
                    });
                }
            },
        }
    }

    let unit = |name: &str| units.iter().find(|unit| unit.name == name);
    let is_ref = |name: &str| unit(name).is_some_and(|unit| matches!(unit.value, UnitValue::Ref));
    // The refs the write changes. A `computed` passes it on to the refs its
    // setter writes.
    let mut shown = BTreeSet::from([target.to_string()]);
    match &unit(target)?.value {
        UnitValue::Ref => {}
        UnitValue::Derived {
            setter: Some(setter),
        } => {
            for statement in &setter.body.statements {
                let Statement::ExpressionStatement(statement) = statement else {
                    return None;
                };
                let written = plain_ref_write(statement).filter(|name| is_ref(name))?;
                shown.insert(written);
            }
        }
        _ => return None,
    }

    // Every name through which the changed refs can be read.
    loop {
        let grown: Vec<String> = units
            .iter()
            .filter(|unit| !shown.contains(&unit.name) && uses.mentions(unit.span, &shown))
            .map(|unit| match unit.value {
                UnitValue::Function | UnitValue::Derived { .. } => Some(unit.name.clone()),
                UnitValue::Ref | UnitValue::Other => None,
            })
            .collect::<Option<_>>()?;
        if grown.is_empty() {
            break;
        }
        shown.extend(grown);
    }
    if others.iter().any(|span| uses.mentions(*span, &shown))
        || shown
            .iter()
            .any(|name| !name.starts_with('.') && uses.bound.get(name) != Some(&1))
        || units.iter().any(|unit| {
            uses.within(unit.span)
                .any(|found| found.kind == UseKind::Bare && shown.contains(&found.name))
        })
    {
        return None;
    }

    // The functions that run the write, each with the place it runs at.
    let mut runs: BTreeMap<String, (Span, u32, u32)> = BTreeMap::new();
    let written_until = if place.deleted {
        place.target
    } else {
        place.target + line_length
    };
    let home = units.iter().find(|unit| place.inside(unit.span))?;
    let mut setters = BTreeSet::new();
    match &home.value {
        UnitValue::Function => {
            runs.insert(home.name.clone(), (home.span, place.target, written_until));
        }
        UnitValue::Derived {
            setter: Some(setter),
        } if place.inside(setter.span) => {
            if after_write(&uses, setter.span, place.target, written_until, &shown) {
                return None;
            }
            setters.insert(home.name.clone());
        }
        _ => return None,
    }
    loop {
        let more: Vec<_> = units
            .iter()
            .filter(|unit| !runs.contains_key(&unit.name) && !setters.contains(&unit.name))
            .filter_map(|unit| {
                let found = uses.within(unit.span).find(|found| {
                    (found.kind == UseKind::Call && runs.contains_key(&found.name))
                        || (found.kind == UseKind::Assign && setters.contains(&found.name))
                })?;
                Some((unit, found.at, found.until))
            })
            .collect();
        if more.is_empty() {
            break;
        }
        for (unit, at, until) in more {
            if !matches!(unit.value, UnitValue::Function) {
                return None;
            }
            runs.insert(unit.name.clone(), (unit.span, at, until));
        }
    }
    if runs
        .values()
        .any(|(span, at, until)| after_write(&uses, *span, *at, *until, &shown))
    {
        return None;
    }

    let keys_of = |held: &dyn Fn(&str) -> bool| -> BTreeSet<String> {
        keyed
            .iter()
            .filter(|(_, name)| held(name))
            .map(|(key, _)| key.clone())
            .collect()
    };
    // A function that only overwrites the refs shows nothing of the write.
    let shows = |name: &str| {
        shown.contains(name)
            && !unit(name).is_some_and(|unit| {
                matches!(unit.value, UnitValue::Function)
                    && uses
                        .within(unit.span)
                        .filter(|found| shown.contains(&found.name))
                        .all(|found| found.overwrites && is_ref(&found.name))
            })
    };
    let scope = LaterRead {
        shown: keys_of(&shows),
        calls: keys_of(&|name| runs.contains_key(name)),
        assigns: keys_of(&|name| setters.contains(name)),
    };
    // The ref itself reads best, then a `computed`, then a function.
    let readable = keyed
        .iter()
        .filter(|(key, _)| scope.shown.contains(key) && !scope.calls.contains(key))
        .min_by_key(|(key, name)| {
            let function = unit(name).is_some_and(|unit| matches!(unit.value, UnitValue::Function));
            (name != target, function, key)
        })
        .map(|(key, _)| key)?;
    let runner = scope.calls.iter().next()?;
    Some(EffectScope::LaterRead {
        name: target.to_string(),
        key: readable.clone(),
        runner: runner.clone(),
        scope,
    })
}

/// Whether a function may read a shown name after its write: a mention past
/// the write's statement, or one whose time is not its place in the text.
fn after_write(
    uses: &OwnerUses,
    span: Span,
    at: u32,
    until: u32,
    shown: &BTreeSet<String>,
) -> bool {
    uses.within(span).any(|found| {
        let before = found.at < at;
        let own = at <= found.at && found.at < until;
        shown.contains(&found.name) && (!(before || own) || found.functions != 1 || found.looped)
    })
}

fn unit_value<'p>(value: &'p Expression<'p>) -> UnitValue<'p> {
    if is_function(value) {
        return UnitValue::Function;
    }
    let Expression::CallExpression(call) = value else {
        return UnitValue::Other;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return UnitValue::Other;
    };
    let argument = match call.arguments.as_slice() {
        [] => None,
        [argument] => match argument.as_expression() {
            Some(argument) => Some(untyped(argument)),
            None => return UnitValue::Other,
        },
        _ => return UnitValue::Other,
    };
    match (callee.name.as_str(), argument) {
        ("ref" | "shallowRef", None) => UnitValue::Ref,
        ("ref" | "shallowRef", Some(start)) if is_literal(start) || is_empty_value(start) => {
            UnitValue::Ref
        }
        ("computed", Some(getter)) if is_function(getter) => UnitValue::Derived { setter: None },
        ("computed", Some(Expression::ObjectExpression(object))) => {
            accessor_pair(object).unwrap_or(UnitValue::Other)
        }
        _ => UnitValue::Other,
    }
}

/// `[]` and `{}`.
fn is_empty_value(value: &Expression<'_>) -> bool {
    match value {
        Expression::ArrayExpression(array) => array.elements.is_empty(),
        Expression::ObjectExpression(object) => object.properties.is_empty(),
        _ => false,
    }
}

/// `{ get, set }` with a function on both sides and nothing else.
fn accessor_pair<'p>(object: &'p oxc_ast::ast::ObjectExpression<'p>) -> Option<UnitValue<'p>> {
    let [first, second] = object.properties.as_slice() else {
        return None;
    };
    let mut setter = None;
    let mut getter = false;
    for property in [first, second] {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed || property.kind != oxc_ast::ast::PropertyKind::Init {
            return None;
        }
        match (
            static_key(&property.key)?.as_str(),
            untyped(&property.value),
        ) {
            ("get", value) if is_function(value) => getter = true,
            ("set", Expression::ArrowFunctionExpression(arrow)) if !arrow.expression => {
                setter = Some(Setter {
                    span: arrow.span,
                    body: &arrow.body,
                });
            }
            ("set", Expression::FunctionExpression(function)) => {
                setter = Some(Setter {
                    span: function.span,
                    body: function.body.as_deref()?,
                });
            }
            _ => return None,
        }
    }
    (getter && setter.is_some()).then_some(UnitValue::Derived { setter })
}

// ---- The test side ----

/// Which members of the owner's result run the write, and which show it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LaterRead {
    shown: BTreeSet<String>,
    /// Calling one of these runs the write.
    calls: BTreeSet<String>,
    /// Assigning to `.value` of one of these runs the write.
    assigns: BTreeSet<String>,
}

impl LaterRead {
    /// Whether the test runs the write and uses a member that shows it later.
    /// `None` when the order of its uses cannot be read.
    pub(crate) fn read_by(&self, members: &TestedMembers) -> Option<bool> {
        let order = members.order.as_ref()?;
        let run = order.iter().position(|used| match used {
            MemberUse::Call(key) => self.calls.contains(key),
            MemberUse::Assign(key) => self.assigns.contains(key),
            MemberUse::Read(_) => false,
        });
        Some(run.is_some_and(|run| {
            order
                .iter()
                .skip(run + 1)
                .any(|used| self.shown.contains(used.key()))
        }))
    }
}

/// One use of a member of the result, in the order the test runs them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MemberUse {
    /// `member.value`
    Read(String),
    /// `member.value = ..`
    Assign(String),
    /// `member(..)`
    Call(String),
}

impl MemberUse {
    fn key(&self) -> &str {
        match self {
            Self::Read(key) | Self::Assign(key) | Self::Call(key) => key,
        }
    }
}

/// The order in which the test uses the result's members. `None` when one use
/// is not a call or a `.value`, or its time is not its place in the text.
pub(super) fn member_order(
    program: &oxc_ast::ast::Program<'_>,
    binder: &ResultBindings<'_>,
    locals: &[(String, String)],
) -> Option<Vec<MemberUse>> {
    if locals
        .iter()
        .any(|(_, local)| binder.bound.get(local) != Some(&1))
    {
        return None;
    }
    let mut reader = OrderReader {
        binder,
        locals,
        order: Vec::new(),
        functions: 0,
        base: None,
        loops: 0,
        refused: false,
    };
    reader.visit_program(program);
    (!reader.refused).then_some(reader.order)
}

struct OrderReader<'r, 'o> {
    binder: &'r ResultBindings<'o>,
    locals: &'r [(String, String)],
    order: Vec<MemberUse>,
    functions: usize,
    /// How many functions surround the first use or owner call.
    base: Option<usize>,
    loops: usize,
    refused: bool,
}

impl OrderReader<'_, '_> {
    /// The member of the result `expression` names.
    fn member(&self, expression: &Expression<'_>) -> Option<String> {
        match untyped(expression) {
            Expression::Identifier(name) => self
                .locals
                .iter()
                .find(|(_, local)| local == name.name.as_str())
                .map(|(key, _)| key.clone()),
            Expression::StaticMemberExpression(member) => {
                let direct = matches!(
                    self.binder.owner_call(&member.object),
                    Some((_, OwnerCall::Direct))
                );
                let bound = ResultUses::chain(&member.object).is_some_and(|(root, _, path)| {
                    self.binder
                        .roots
                        .get(root)
                        .is_some_and(|to_result| *to_result == path)
                });
                (direct || bound).then(|| member.property.name.to_string())
            }
            _ => None,
        }
    }

    fn at_base(&mut self) {
        let base = *self.base.get_or_insert(self.functions);
        self.refused |= base != self.functions || self.loops > 0;
    }

    fn push(&mut self, used: MemberUse) {
        self.at_base();
        self.order.push(used);
    }

    /// The arguments of `owner(..)` in `owner(..).member`.
    fn owner_arguments(&mut self, expression: &Expression<'_>) {
        if let Expression::StaticMemberExpression(member) = untyped(expression)
            && let Expression::CallExpression(call) = untyped(&member.object)
        {
            let nested = call
                .arguments
                .iter()
                .any(|argument| !argument_is_value(argument));
            self.refused |= nested;
            self.at_base();
        }
    }
}

impl<'a> Visit<'a> for OrderReader<'_, '_> {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if member.property.name == "value"
            && let Some(key) = self.member(&member.object)
        {
            self.owner_arguments(&member.object);
            self.push(MemberUse::Read(key));
            return;
        }
        if let Expression::Identifier(root) = untyped(&member.object)
            && self.binder.roots.contains_key(root.name.as_str())
        {
            // `result.member` on its own hands the ref on. A render handle's
            // own members (`hook.unmount`) are not read either.
            self.refused = true;
        }
        self.refused |= matches!(
            self.binder.owner_call(&member.object),
            Some((_, OwnerCall::Direct))
        );
        walk::walk_static_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(key) = self.member(&call.callee) {
            self.visit_arguments(&call.arguments);
            self.owner_arguments(&call.callee);
            self.push(MemberUse::Call(key));
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(member) = &assignment.left
            && member.property.name == "value"
            && let Some(key) = self.member(&member.object)
        {
            self.visit_expression(&assignment.right);
            self.push(MemberUse::Assign(key));
            return;
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::StaticMemberExpression(member) = &update.argument
            && member.property.name == "value"
            && let Some(key) = self.member(&member.object)
        {
            self.push(MemberUse::Assign(key));
            return;
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let name = name.name.as_str();
        if self.binder.owners.iter().any(|owner| owner == name) {
            self.at_base();
        }
        self.refused |= self.locals.iter().any(|(_, local)| local == name);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
    }

    fn visit_statement(&mut self, statement: &Statement<'a>) {
        let looped = is_loop(statement);
        self.loops += usize::from(looped);
        walk::walk_statement(self, statement);
        self.loops -= usize::from(looped);
    }
}

/// Whether a test file names the owner outside its imports and its test
/// callbacks. A helper or a hook that does could run the write, or read the
/// ref, where no test body shows it.
pub(crate) fn names_owner_outside_tests(file: &Path, source: &str, owner_names: &[&str]) -> bool {
    let owners: Vec<String> = owner_names.iter().map(|name| (*name).to_string()).collect();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return true;
        }
        let mut finder = OutsideUse {
            owners: &owners,
            found: false,
        };
        finder.visit_program(&parsed.program);
        finder.found
    })
    .unwrap_or(true)
}

struct OutsideUse<'o> {
    owners: &'o [String],
    found: bool,
}

/// The name at the start of `test`, `it.only` and `test.each([..])`.
fn callee_root<'e>(callee: &'e Expression<'_>) -> Option<&'e str> {
    match callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => callee_root(&member.object),
        Expression::CallExpression(call) => callee_root(&call.callee),
        _ => None,
    }
}

impl<'a> Visit<'a> for OutsideUse<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let titled = call.arguments.first().is_some_and(|title| {
            matches!(
                title,
                Argument::StringLiteral(_) | Argument::TemplateLiteral(_)
            )
        });
        if titled && matches!(callee_root(&call.callee), Some("it" | "test")) {
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= self.owners.iter().any(|owner| owner == name.name.as_str());
    }
}
