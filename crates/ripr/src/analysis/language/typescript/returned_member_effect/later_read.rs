//! A write to an owner-local Vue ref that no test reads afterwards (#21299).
//!
//! A test that calls `toggle` and never reads the `sidebar` it writes passes
//! with the write deleted. The read has to follow the write.
//! The owner side proves where the write can be seen: the ref is made in the
//! owner from a literal, every use of it is a `.value` in a closure or a
//! `computed`, and the closure that writes it does not read it later. The test
//! side reads the order in which a test uses the result's members. Any other
//! shape answers nothing, and the earlier reading stands.

use super::*;

const REF_MAKERS: &[&str] = &["ref", "shallowRef", "computed"];

/// Where a changed ref write can be seen, when the owner proves it. A replaced
/// or deleted line is also read in `old_file`, the file before the edit with
/// the line's place there: another edited line may have been its reader.
pub(crate) fn later_read_scope<'s, F>(
    owner: OwnerPlace<'_>,
    change: ChangedText<'_>,
    old_file: F,
) -> Option<EffectScope>
where
    F: Fn(&str, Option<usize>) -> Option<(&'s str, usize)>,
{
    if change.line <= owner.start_line || change.line > owner.end_line {
        return None;
    }
    let target = written_ref(owner.file, change)?;
    let unclaimed = owner.imports.iter().all(|import| {
        VUE_SOURCES.contains(&import.source.as_str())
            && import.imported.as_deref() == Some(import.local.as_str())
            || !REF_MAKERS.contains(&import.local.as_str())
    });
    unclaimed.then_some(())?;
    let on_disk = owner.source.lines().nth(change.line - 1)?.trim();
    if on_disk == change.text.trim() {
        let read = |source, start, line| read_file(owner.file, source, start, line, &target, false);
        let after = read(owner.source, owner.start_line, change.line)?;
        if let Some(old) = change.old {
            let (source, line) = old_file(old, None)?;
            return on_both_sides(read(source, 1, line)?, after);
        }
        return Some(after);
    }
    // A line that is not at its place and has no old side was deleted there.
    if change.old.is_some() {
        return None;
    }
    let (source, line) = old_file(change.text, Some(change.line))?;
    let before = read_file(owner.file, source, 1, line, &target, false)?;
    let after = read_file(
        owner.file,
        owner.source,
        owner.start_line,
        change.line,
        &target,
        true,
    )?;
    on_both_sides(before, after)
}

/// The effect of a write that both versions of the file hold, or `None` when
/// it went to another ref or ran from other members. A member can read the ref
/// in one version alone (`open.value = true` made `= !open.value`): a test that
/// uses it later may see the write.
fn on_both_sides(mut before: EffectScope, mut after: EffectScope) -> Option<EffectScope> {
    if let (EffectScope::LaterRead { scope: old, .. }, EffectScope::LaterRead { scope: new, .. }) =
        (&mut before, &mut after)
    {
        for (old, new) in [
            (&mut old.shown, &mut new.shown),
            (&mut old.shown_on_assign, &mut new.shown_on_assign),
        ] {
            old.extend(new.iter().cloned());
            new.extend(old.iter().cloned());
        }
    }
    (before == after).then_some(after)
}

/// The byte span of a 1-based line, without its line break.
fn line_span(source: &str, line: usize) -> Option<Span> {
    let at: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let length = source.get(at..)?.lines().next()?.len();
    Some(Span::new(
        u32::try_from(at).ok()?,
        u32::try_from(at + length).ok()?,
    ))
}

fn read_file(
    file: &Path,
    source: &str,
    owner_line: usize,
    line: usize,
    target: &str,
    deleted: bool,
) -> Option<EffectScope> {
    let written = line_span(source, line)?;
    let place = Place {
        target: written.start,
        owner_start: line_span(source, owner_line)?.start,
        deleted,
    };
    let target = target.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        // A declaration of the file may be its own `ref`.
        let mut declared = DeclaredNames::default();
        declared.visit_program(&parsed.program);
        let mut whole = WholeWrite {
            line: written,
            target: &target,
            found: deleted,
        };
        whole.visit_program(&parsed.program);
        if declared.shadows_vue || !whole.found {
            return None;
        }
        later_read(
            owner_function(&parsed.program.body, place)?,
            place,
            written.size(),
            &target,
        )
    })
    .ok()
    .flatten()
}

/// Whether the file declares a function or variable with a Vue name.
#[derive(Default)]
struct DeclaredNames {
    shadows_vue: bool,
}

impl<'a> Visit<'a> for DeclaredNames {
    fn visit_import_declaration(&mut self, _import: &oxc_ast::ast::ImportDeclaration<'a>) {}

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.shadows_vue |= REF_MAKERS.contains(&name.name.as_str());
    }
}

/// Finds a write that is a statement of its own in a block. The line alone
/// cannot show it: it may go on with `? a() : b()`, be an arrow function's
/// value, or be all of an `if` without braces.
struct WholeWrite<'t> {
    line: Span,
    target: &'t str,
    found: bool,
}

impl<'a> Visit<'a> for WholeWrite<'_> {
    fn visit_statements(&mut self, statements: &oxc_allocator::Vec<'a, Statement<'a>>) {
        self.found |= statements.iter().any(|statement| match statement {
            Statement::ExpressionStatement(statement) => {
                self.line.start <= statement.span.start
                    && statement.span.end <= self.line.end
                    && plain_ref_write(statement).as_deref() == Some(self.target)
            }
            _ => false,
        });
        walk::walk_statements(self, statements);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if arrow.expression {
            // The body is held as a statement, but it is the returned value.
            for statement in &arrow.body.statements {
                walk::walk_statement(self, statement);
            }
        } else {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }
}

/// The ref a statement writes: `open.value = ..` or `count.value++`.
fn written_ref(file: &Path, change: ChangedText<'_>) -> Option<String> {
    let name = line_ref_write(file, change.text)?;
    let same = |old| line_ref_write(file, old).as_ref() == Some(&name);
    change.old.is_none_or(same).then_some(name)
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
        Expression::AssignmentExpression(assignment) if is_plain(&assignment.right) => {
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

/// A value whose reading cannot throw or run code: deleting it with the write
/// then changes nothing but the ref. `name.value` is one only when `name` is a
/// ref of the owner, which [`later_read`] checks.
fn is_plain(value: &Expression<'_>) -> bool {
    use oxc_syntax::operator::{BinaryOperator, UnaryOperator};
    match untyped(value) {
        Expression::StaticMemberExpression(member) => ref_value(member).is_some(),
        Expression::BinaryExpression(binary) => {
            !matches!(
                binary.operator,
                BinaryOperator::In | BinaryOperator::Instanceof
            ) && is_plain(&binary.left)
                && is_plain(&binary.right)
        }
        Expression::LogicalExpression(logical) => {
            is_plain(&logical.left) && is_plain(&logical.right)
        }
        Expression::ConditionalExpression(conditional) => {
            is_plain(&conditional.test)
                && is_plain(&conditional.consequent)
                && is_plain(&conditional.alternate)
        }
        Expression::UnaryExpression(unary) => {
            unary.operator != UnaryOperator::Delete && is_plain(&unary.argument)
        }
        Expression::TemplateLiteral(template) => template.expressions.iter().all(is_plain),
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(is_plain)),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    !property.computed
                        && property.kind == oxc_ast::ast::PropertyKind::Init
                        && is_plain(&property.value)
                }
                ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        Expression::Identifier(_) => true,
        other => is_literal(other),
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
    /// Where the use is over: past a call's arguments and an assigned value.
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
    functions: usize,
    loops: usize,
    this: bool,
    /// Every returned value, with the functions around it.
    returned: Vec<(Span, usize)>,
    /// Where each async or generator function starts.
    suspended: Vec<u32>,
}

impl OwnerUses {
    fn push(&mut self, name: &IdentifierReference<'_>, kind: UseKind, until: u32) {
        self.uses.push(NameUse {
            name: name.name.to_string(),
            kind,
            overwrites: false,
            at: name.span.start,
            until,
            functions: self.functions,
            looped: self.loops > 0,
        });
    }

    fn within(&self, span: Span) -> impl Iterator<Item = &NameUse> {
        self.uses
            .iter()
            .filter(move |found| span.start <= found.at && found.at < span.end)
    }

    /// Whether a function may use a shown name after it returned: a use in a
    /// nested function, an async function, or a call of such a function.
    fn defers(&self, span: Span, shown: &BTreeSet<String>, deferring: &BTreeSet<String>) -> bool {
        self.suspended
            .iter()
            .any(|at| span.start <= *at && *at < span.end)
            || self.within(span).any(|found| {
                shown.contains(&found.name) && found.functions != 1
                    || deferring.contains(&found.name)
            })
    }

    /// The uses inside the values this function itself returns.
    fn in_returned(&self, span: Span) -> impl Iterator<Item = &NameUse> {
        self.returned
            .iter()
            .filter(move |(value, functions)| {
                *functions == 1 && span.start <= value.start && value.end <= span.end
            })
            .flat_map(|(value, _)| self.within(*value))
            .filter(|found| found.functions == 1)
    }

    fn mentions(&self, span: Span, names: &BTreeSet<String>) -> bool {
        self.within(span).any(|found| names.contains(&found.name))
    }
}

impl<'a> Visit<'a> for OwnerUses {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.push(name, UseKind::Bare, name.span.end);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bound.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_this_expression(&mut self, _this: &ThisExpression) {
        self.this = true;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        match ref_value(member) {
            Some(name) => self.push(name, UseKind::Value, member.span.end),
            None => walk::walk_static_member_expression(self, member),
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(member) = &assignment.left
            && let Some(name) = ref_value(member)
        {
            self.push(name, UseKind::Assign, assignment.span.end);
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
            self.push(name, UseKind::Assign, update.span.end);
        } else {
            walk::walk_update_expression(self, update);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &call.callee {
            self.push(callee, UseKind::Call, call.span.end);
            self.visit_arguments(&call.arguments);
        } else {
            walk::walk_call_expression(self, call);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let outer = std::mem::take(&mut self.loops);
        if function.r#async || function.generator {
            self.suspended.push(function.span.start);
        }
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
        self.loops = outer;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        let outer = std::mem::take(&mut self.loops);
        if arrow.r#async {
            self.suspended.push(arrow.span.start);
        }
        self.functions += 1;
        if let Some(value) = arrow.get_expression() {
            self.returned.push((value.span(), self.functions));
        }
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
        self.loops = outer;
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if let Some(value) = &statement.argument {
            self.returned.push((value.span(), self.functions));
        }
        walk::walk_return_statement(self, statement);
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
        getter: Span,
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
fn later_read<'p>(
    owner: OwnerFunction<'p, 'p>,
    place: Place,
    line_length: u32,
    target: &str,
) -> Option<EffectScope> {
    let mut uses = OwnerUses::default();
    uses.visit_formal_parameters(owner.params);
    uses.visit_function_body(owner.body);
    if uses.this || REF_MAKERS.iter().any(|name| uses.bound.contains_key(*name)) {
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
            ..
        } => {
            if uses
                .within(setter.span)
                .any(|found| found.kind == UseKind::Value && !is_ref(&found.name))
            {
                return None;
            }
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
    // The same functions, the one that holds the write first.
    let mut nearest = Vec::new();
    match &home.value {
        UnitValue::Function => {
            runs.insert(home.name.clone(), (home.span, place.target, written_until));
            nearest.push(home.name.clone());
        }
        UnitValue::Derived {
            setter: Some(setter),
            ..
        } if place.inside(setter.span) => {
            if after_write(&uses, setter.span, written_until, &shown) {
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
                let runs_it = uses.within(unit.span).filter(|found| {
                    (found.kind == UseKind::Call && runs.contains_key(&found.name))
                        || (found.kind == UseKind::Assign && setters.contains(&found.name))
                });
                let found = runs_it.min_by_key(|found| found.until)?;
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
            nearest.push(unit.name.clone());
        }
    }
    // A function that runs the write, and runs it before on the way there, may
    // read what the earlier run left.
    let runs_before = |span: Span, at: u32| {
        uses.within(span).any(|found| {
            found.at < at
                && (found.kind == UseKind::Call && runs.contains_key(&found.name)
                    || found.kind == UseKind::Assign && setters.contains(&found.name))
        })
    };
    // What the written value reads has to be a ref: a `computed` runs code.
    let reads_code = uses
        .uses
        .iter()
        .filter(|found| place.target <= found.at && found.at < written_until)
        .any(|found| found.kind == UseKind::Value && !is_ref(&found.name));
    if reads_code
        || runs.values().any(|(span, at, until)| {
            after_write(&uses, *span, *until, &shown) || runs_before(*span, *at)
        })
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
    // A name shows the write when it is the ref, a `computed` whose getter
    // reads a name that shows it, or a function that does, itself or in a
    // function it calls. A function that only overwrites the ref shows nothing.
    // A setter shows what it reads only to whoever writes the `computed`.
    let is_function =
        |name: &str| unit(name).is_some_and(|unit| matches!(unit.value, UnitValue::Function));
    let refs = || shown.iter().filter(|name| is_ref(name)).cloned();
    let reader = |unit: &Unit<'_>| match unit.value {
        UnitValue::Derived { getter, .. } => getter,
        _ => unit.span,
    };
    let showing = grow(refs(), &units, |unit, showing| {
        reads_in(&uses, &units, reader(unit), showing, &mut Vec::new())
    });
    let shows_on_assign: BTreeSet<String> = units
        .iter()
        .filter(|unit| {
            setter_span(unit)
                .is_some_and(|span| reads_in(&uses, &units, span, &showing, &mut Vec::new()))
        })
        .map(|unit| unit.name.clone())
        .collect();
    // A name whose value holds what the write left: it returns a name that
    // does, and writes none of them on the way.
    let answering = grow(refs(), &units, |unit, answering| {
        let holds = |found: &NameUse| {
            answering.contains(&found.name) && matches!(found.kind, UseKind::Value | UseKind::Call)
        };
        uses.in_returned(reader(unit)).any(holds)
            && uses
                .within(reader(unit))
                .filter(|found| shown.contains(&found.name))
                .all(holds)
    });
    let deferring = grow(std::iter::empty(), &units, |unit, deferring| {
        shown.contains(&unit.name) && uses.defers(unit.span, &shown, deferring)
    });
    let scope = LaterRead {
        shown: keys_of(&|name| showing.contains(name)),
        shown_on_assign: keys_of(&|name| shows_on_assign.contains(name)),
        deferring: keys_of(&|name| deferring.contains(name)),
        calls: keys_of(&|name| runs.contains_key(name)),
        assigns: keys_of(&|name| setters.contains(name)),
    };
    // The ref itself reads best, then a `computed`, then a function.
    let readable = keyed
        .iter()
        .filter(|(key, name)| answering.contains(name) && !scope.calls.contains(key))
        .min_by_key(|(key, name)| (name != target, is_function(name), key))
        .map(|(key, _)| key)?;
    let runner = nearest
        .iter()
        .find_map(|name| keyed.iter().find(|(_, held)| held == name))
        .map(|(key, _)| key)?;
    Some(EffectScope::LaterRead {
        name: target.to_string(),
        key: readable.clone(),
        runner: runner.clone(),
        scope,
    })
}

fn setter_span(unit: &Unit<'_>) -> Option<Span> {
    match &unit.value {
        UnitValue::Derived { setter, .. } => setter.as_ref().map(|setter| setter.span),
        _ => None,
    }
}

/// Whether the code in `span` reads a name in `showing`, itself or in a setter
/// it runs. Overwriting the ref reads nothing. `followed` holds the setters
/// already looked into.
fn reads_in(
    uses: &OwnerUses,
    units: &[Unit<'_>],
    span: Span,
    showing: &BTreeSet<String>,
    followed: &mut Vec<Span>,
) -> bool {
    uses.within(span).any(|found| {
        let unit = units.iter().find(|unit| unit.name == found.name);
        let is_ref = unit.is_some_and(|unit| matches!(unit.value, UnitValue::Ref));
        showing.contains(&found.name) && !(found.overwrites && is_ref)
            || found.kind == UseKind::Assign
                && unit.and_then(setter_span).is_some_and(|span| {
                    !followed.contains(&span) && {
                        followed.push(span);
                        reads_in(uses, units, span, showing, followed)
                    }
                })
    })
}

/// `start` and every unit that `joins` the names found so far. A function
/// joins through the functions it calls, so this runs until nothing is added.
fn grow(
    start: impl Iterator<Item = String>,
    units: &[Unit<'_>],
    joins: impl Fn(&Unit<'_>, &BTreeSet<String>) -> bool,
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = start.collect();
    loop {
        let more: Vec<String> = units
            .iter()
            .filter(|unit| !names.contains(&unit.name) && joins(unit, &names))
            .map(|unit| unit.name.clone())
            .collect();
        if more.is_empty() {
            return names;
        }
        names.extend(more);
    }
}

/// Whether a function may read a shown name after its write: a mention past
/// the write, or one whose time is not its place in the text.
fn after_write(uses: &OwnerUses, span: Span, until: u32, shown: &BTreeSet<String>) -> bool {
    uses.within(span).any(|found| {
        shown.contains(&found.name) && (found.at >= until || found.functions != 1 || found.looped)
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
        ("computed", Some(getter)) if is_function(getter) => UnitValue::Derived {
            getter: getter.span(),
            setter: None,
        },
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
    let mut getter = None;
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
            ("get", value) if is_function(value) => getter = Some(value.span()),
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
    Some(UnitValue::Derived {
        getter: getter?,
        setter: Some(setter?),
    })
}

// ---- The test side ----

/// Which members of the owner's result run the write, and which show it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LaterRead {
    shown: BTreeSet<String>,
    /// Members that may read the ref some time after the test used them.
    deferring: BTreeSet<String>,
    /// Calling one of these runs the write.
    calls: BTreeSet<String>,
    /// Assigning to `.value` of one of these runs the write.
    assigns: BTreeSet<String>,
    /// Assigning to `.value` of one of these reads the ref.
    shown_on_assign: BTreeSet<String>,
}

impl LaterRead {
    /// Whether the test runs the write and uses a member that shows it later.
    /// `None` when the order of its uses cannot be read, or when a member used
    /// before the write may read the ref after it.
    pub(crate) fn read_by(&self, members: &TestedMembers) -> Option<bool> {
        let order = members.order.as_ref()?;
        let run = order.iter().position(|used| match used {
            MemberUse::Call(key) => self.calls.contains(key),
            MemberUse::Assign(key) => self.assigns.contains(key),
            MemberUse::Read(_) => false,
        });
        if order
            .iter()
            .take(run.unwrap_or(0))
            .any(|used| self.deferring.contains(used.key()))
        {
            return None;
        }
        Some(run.is_some_and(|run| {
            order.iter().skip(run + 1).any(|used| {
                self.shown.contains(used.key())
                    || matches!(used, MemberUse::Assign(key) if self.shown_on_assign.contains(key))
            })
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
            self.refused |= !call.arguments.iter().all(argument_is_value);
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
            self.owner_arguments(&member.object);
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
            self.owner_arguments(&member.object);
            self.push(MemberUse::Assign(key));
            return;
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let name = name.name.as_str();
        if is_owner_root(self.binder.owners, name) {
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

/// Whether a test file names the owner outside its imports and the tests that
/// `tests` hold in full. A helper, a hook or a test ripr did not list could
/// run the write, or read the ref, where no listed test body shows it.
pub(crate) fn names_owner_outside_tests(
    file: &Path,
    source: &str,
    owner_names: &[String],
    tests: &[&super::super::TypeScriptTest],
) -> bool {
    let owners = owner_names.to_vec();
    let bodies: Vec<String> = tests.iter().map(|test| test.body_text.clone()).collect();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return true;
        }
        let mut finder = OutsideUse {
            owners: &owners,
            source,
            bodies: &bodies,
            found: false,
        };
        finder.visit_program(&parsed.program);
        finder.found
    })
    .unwrap_or(true)
}

struct OutsideUse<'o> {
    owners: &'o [String],
    source: &'o str,
    /// Each listed test's call, as the file spells it.
    bodies: &'o [String],
    found: bool,
}

impl<'a> Visit<'a> for OutsideUse<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // A listed test's own reads are judged with it, wherever its text is.
        let text = call.span.source_text(self.source);
        if self.bodies.iter().any(|body| body.starts_with(text)) {
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= is_owner_root(self.owners, name.name.as_str());
    }
}
