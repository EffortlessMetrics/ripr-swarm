//! What an asserted name is bound to (#20322, #20323).
//!
//! Two exact assertions name the changed function's result and still pass
//! on both versions:
//!
//! - the expected side is the same owner call as the actual side, held in a
//!   local, a module constant, a hook variable or a one-line helper
//!   (`const first = fee(1); expect(fee(1)).toBe(first)`), so both sides
//!   move with the edit;
//! - the asserted name is a nearer declaration of the name that held the
//!   result (`const v = tax(10); for (const v of [2]) { expect(v).toBe(2) }`),
//!   so the assertion reads a value the test wrote.
//!
//! The reader parses the whole test file, records every binding with the
//! scope it is visible in, and resolves the two sides of an assertion
//! through single, never rewritten bindings. An assertion is read weak only
//! when it recognises everything on the way. Any other expression keeps the
//! reading it had: a relation between two different calls (`fee(2)` against
//! `fee(1) + 1`), a value the test changes or hands to another call, and an
//! owner that reads anything besides its arguments. Two equal calls of such
//! an owner can return different values, so comparing them is a real check
//! (a cache, a counter, a clock).
//!
//! Reading an assertion weak takes credit away, so every use of the owner in
//! the tests has to be known too; see [`uses`].

mod sibling_member;
mod uses;

use super::classifier::{compares_content, ts_results_alike, ts_use_beside_may_notice};
use super::*;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentExpression, AssignmentTarget, CallExpression,
    CatchParameter, Class, ForInStatement, ForOfStatement, ForStatementLeft, FormalParameters,
    ImportDeclaration, ImportDeclarationSpecifier, UnaryExpression, UpdateExpression,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::{ScopeFlags, ScopeId};
use sibling_member::SiblingMembers;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

/// An expression of the test file, reduced to what this reader follows.
#[derive(Clone, Debug)]
enum Read {
    /// A primitive literal, as canonical text.
    Literal(String),
    /// A name and the scope it is read in.
    Name(String, usize),
    /// An operator or template with its operands.
    Built(String, Vec<Read>),
    Array(Vec<Read>),
    Object(Vec<(String, Read)>),
    Member(Box<Read>, String),
    /// With the place of the callee.
    Call(Box<Read>, Vec<Read>, u32),
    /// An expression-bodied function of plain parameters.
    Function(Vec<String>, Box<Read>),
    Opaque,
}

#[derive(Clone, Debug)]
enum Origin {
    /// `const x = value`, or a loop variable's `x` in `for (x of [value])`.
    Value(Read),
    /// One element of the list a `for..of` head walks, or a destructured
    /// part of the value.
    PartOf(Read),
    /// `let x;`
    Unset,
    Import,
    /// The parameter at this position of an `it.each(rows)` callback.
    Row(Read, usize),
    Other,
}

struct Binding {
    origin: Origin,
    /// Whether another statement may declare the name in the same scope.
    repeated: bool,
}

/// One comparison: its two sides, as written.
#[derive(Clone)]
struct Compared {
    observed: Read,
    expected: Read,
    /// Where each side stands.
    observed_at: Range<u32>,
    expected_at: Range<u32>,
    /// An assertion's first argument is the observed one.
    in_order: bool,
}

#[derive(Default)]
struct FileBindings {
    parents: Vec<Option<usize>>,
    bindings: HashMap<(usize, String), Binding>,
    /// Assignments to a plain name: the scope of the write, the value, and
    /// whether it replaces the whole value.
    writes: Vec<(String, usize, Read, bool)>,
    /// Names whose value the test may change in place or hands on.
    touched: Vec<(String, usize)>,
    /// A destructuring write or a loop over an existing name: any name may
    /// be its target.
    unknown_writes: bool,
    /// Keyed by the start offset of the actual argument.
    comparisons: HashMap<u32, Compared>,
    uses: uses::Uses,
}

const DEPTH_LIMIT: usize = 24;
/// Marks an owner call in canonical text; no source text holds it.
const OWNER_MARK: char = '\u{1}';
/// Stands for the primitive of an unnamed table row.
const ROW_MARK: char = '\u{2}';

impl FileBindings {
    /// The binding `name` reads in `scope`, with the scope that declares it.
    fn resolve(&self, name: &str, scope: usize) -> Option<(usize, &Binding)> {
        let mut at = Some(scope);
        while let Some(scope) = at {
            if let Some(binding) = self.bindings.get(&(scope, name.to_string())) {
                return Some((scope, binding));
            }
            at = self.parents.get(scope).copied().flatten();
        }
        None
    }

    fn writes_of(&self, name: &str, declared_in: usize) -> Vec<&(String, usize, Read, bool)> {
        self.writes
            .iter()
            .filter(|(written, scope, ..)| {
                written == name
                    && self
                        .resolve(written, *scope)
                        .is_some_and(|(at, _)| at == declared_in)
            })
            .collect()
    }

    fn is_touched(&self, name: &str, declared_in: usize) -> bool {
        self.touched.iter().any(|(touched, scope)| {
            touched == name
                && self
                    .resolve(touched, *scope)
                    .is_some_and(|(at, _)| at == declared_in)
        })
    }

    /// The one value a name holds wherever it is read, or `None`.
    fn single_value(&self, name: &str, scope: usize) -> Option<&Read> {
        let (declared_in, binding) = self.resolve(name, scope)?;
        // Handing a primitive to a call cannot change it.
        let changeable = !matches!(binding.origin, Origin::Value(Read::Literal(_)));
        if binding.repeated
            || self.unknown_writes
            || (changeable && self.is_touched(name, declared_in))
        {
            return None;
        }
        let writes = self.writes_of(name, declared_in);
        match (&binding.origin, writes.as_slice()) {
            (Origin::Value(value), []) => Some(value),
            // `let want; beforeEach(() => { want = fee(1); })`
            (Origin::Unset, [(_, _, value, true)]) => Some(value),
            _ => None,
        }
    }
}

/// How a test file spells a call of the changed function.
struct OwnerNames {
    names: Vec<String>,
    receivers: Vec<String>,
}

/// The work one finding may do here: a step costs 1, and so does each
/// character of a text. Names that hold names many times over
/// (`const a2 = [a1, a1]`), or helpers that call helpers, grow with every
/// line of a test file. Spent work stays spent, so the finding then keeps the
/// reading it had.
struct Work(Cell<usize>);

impl Work {
    const LIMIT: usize = 200_000;
    /// One call run on both versions.
    const RUN: usize = 1_000;
    /// One name whose uses are looked up in the file.
    const NAME: usize = 100;

    fn new() -> Self {
        Self(Cell::new(Self::LIMIT))
    }

    fn spend(&self, work: usize) -> Option<()> {
        self.0.set(self.0.get().saturating_sub(work));
        self.is_left().then_some(())
    }

    fn is_left(&self) -> bool {
        self.0.get() > 0
    }
}

struct Canonical<'f> {
    file: &'f FileBindings,
    owner: &'f OwnerNames,
    /// The owner calls the last texts were made of.
    followed: RefCell<uses::Followed>,
    work: &'f Work,
}

type Bound = Vec<(String, String)>;

impl Canonical<'_> {
    /// Text that is equal for two expressions only when both read the same
    /// values; `None` for anything this reader does not follow.
    fn text(&self, read: &Read, bound: &Bound, depth: usize) -> Option<String> {
        self.work.spend(1)?;
        let text = self.text_of(read, bound, depth)?;
        self.work.spend(text.len())?;
        Some(text)
    }

    fn text_of(&self, read: &Read, bound: &Bound, depth: usize) -> Option<String> {
        if depth > DEPTH_LIMIT {
            return None;
        }
        let next = depth + 1;
        let list = |items: &[Read]| -> Option<String> {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(self.text(item, bound, next)?);
            }
            Some(parts.join(","))
        };
        match read {
            Read::Literal(text) => Some(text.clone()),
            Read::Name(name, scope) => {
                if let Some((_, value)) = bound.iter().rev().find(|(bound, _)| bound == name) {
                    return Some(value.clone());
                }
                if let Some((_, binding)) = self.file.resolve(name, *scope)
                    && let Origin::Row(rows, position) = &binding.origin
                {
                    return self.row_value(name, *scope, rows, *position, next);
                }
                self.text(self.file.single_value(name, *scope)?, &Vec::new(), next)
            }
            Read::Built(operator, operands) => {
                // What an operator makes of a result (`NaN`) is not judged.
                let text = match operands.as_slice() {
                    [left, right] if !operator.starts_with('[') => format!(
                        "({} {operator} {})",
                        self.text(left, bound, next)?,
                        self.text(right, bound, next)?
                    ),
                    _ => format!("({operator} {})", list(operands)?),
                };
                (!text.contains(OWNER_MARK)).then_some(text)
            }
            Read::Array(items) => Some(format!("[{}]", list(items)?)),
            Read::Object(properties) => {
                let mut parts = Vec::with_capacity(properties.len());
                for (key, value) in properties {
                    parts.push(format!("{key:?}:{}", self.text(value, bound, next)?));
                }
                Some(format!("{{{}}}", parts.join(",")))
            }
            Read::Member(object, property) => {
                // Reading a member can fail on one version alone.
                let object = self.text(object, bound, next)?;
                (!object.contains(OWNER_MARK)).then(|| format!("{object}.{property}"))
            }
            Read::Call(callee, arguments, at) => {
                if self.is_owner(callee, bound) {
                    let mut written = Vec::with_capacity(arguments.len());
                    for argument in arguments {
                        written.push(self.text(argument, bound, next)?);
                    }
                    let text = format!("{OWNER_MARK}({})", written.join(","));
                    self.followed.borrow_mut().add(*at, written);
                    return Some(text);
                }
                // `[1, 2].map((x) => fee(x))`, one element per literal item.
                if let Read::Member(object, method) = callee.as_ref()
                    && method == "map"
                    && let [mapper] = arguments.as_slice()
                    && let Some(Read::Array(items)) = self.resolved(object, bound)
                    && let Some(Read::Function(params, body)) = self.resolved(mapper, bound)
                    && let [param] = params.as_slice()
                {
                    let mut parts = Vec::with_capacity(items.len());
                    for item in &items {
                        let mut inner = bound.clone();
                        inner.push((param.clone(), self.text(item, bound, next)?));
                        parts.push(self.text(&body, &inner, next)?);
                    }
                    return Some(format!("[{}]", parts.join(",")));
                }
                // A one-line helper the test file wrote.
                let Some(Read::Function(params, body)) = self.resolved(callee, bound) else {
                    return None;
                };
                if params.len() != arguments.len() {
                    return None;
                }
                let mut inner = Vec::with_capacity(params.len());
                for (param, argument) in params.iter().zip(arguments) {
                    inner.push((param.clone(), self.text(argument, bound, next)?));
                }
                self.text(&body, &inner, next)
            }
            Read::Function(..) | Read::Opaque => None,
        }
    }

    /// `read`, through names, down to the expression it stands for.
    fn resolved(&self, read: &Read, bound: &Bound) -> Option<Read> {
        let mut read = read.clone();
        for _ in 0..DEPTH_LIMIT {
            let Read::Name(name, scope) = &read else {
                return Some(read);
            };
            if bound.iter().any(|(bound, _)| bound == name) {
                return None;
            }
            read = self.file.single_value(name, *scope)?.clone();
        }
        None
    }

    fn is_owner(&self, callee: &Read, bound: &Bound) -> bool {
        let imported = |name: &str, scope: usize| {
            !bound.iter().any(|(bound, _)| bound == name)
                && self.file.resolve(name, scope).is_some_and(|(at, binding)| {
                    matches!(binding.origin, Origin::Import)
                        && !binding.repeated
                        && self.file.writes_of(name, at).is_empty()
                })
        };
        match callee {
            Read::Name(name, scope) => {
                self.owner.names.iter().any(|owner| owner == name) && imported(name, *scope)
            }
            Read::Member(object, property) => {
                matches!(object.as_ref(), Read::Name(receiver, scope)
                    if self.owner.receivers.iter().any(|known| known == receiver)
                        && imported(receiver, *scope))
                    && self.owner.names.iter().any(|owner| owner == property)
            }
            _ => false,
        }
    }

    /// Whether the assertion reads the owner object only through members the
    /// edit cannot reach, and nothing else ripr cannot follow. `None` means
    /// that something else is read; `Some(false)` that no member is.
    fn reads_siblings(&self, read: &Read, siblings: &SiblingMembers, depth: usize) -> Option<bool> {
        if depth > DEPTH_LIMIT {
            return None;
        }
        let next = depth + 1;
        let all = |reads: &mut dyn Iterator<Item = &Read>| {
            let mut found = false;
            for read in reads {
                found |= self.reads_siblings(read, siblings, next)?;
            }
            Some(found)
        };
        if let Some(path) = self.owner_path(read) {
            return siblings.holds(&path).then_some(true);
        }
        match read {
            Read::Literal(_) => Some(false),
            Read::Name(name, scope) => {
                self.reads_siblings(self.file.single_value(name, *scope)?, siblings, next)
            }
            Read::Built(_, operands) => all(&mut operands.iter()),
            Read::Array(items) => all(&mut items.iter()),
            Read::Object(properties) => all(&mut properties.iter().map(|(_, value)| value)),
            Read::Member(object, _) => self.reads_siblings(object, siblings, next),
            Read::Call(callee, arguments, _) => {
                // A call of a sibling, or of a method on what one returned.
                let Read::Member(..) = callee.as_ref() else {
                    return None;
                };
                let called = self.reads_siblings(callee, siblings, next)?;
                Some(called | all(&mut arguments.iter())?)
            }
            Read::Function(..) | Read::Opaque => None,
        }
    }

    /// `["x", "sub"]` for `api.x.sub` or `module.api.x.sub`.
    fn owner_path(&self, read: &Read) -> Option<Vec<String>> {
        let mut path = Vec::new();
        let mut read = read;
        loop {
            if self.is_owner(read, &Vec::new()) {
                path.reverse();
                return Some(path);
            }
            let Read::Member(object, property) = read else {
                return None;
            };
            path.push(property.clone());
            read = object;
        }
    }

    /// The value one callback parameter has in every row of
    /// `[..].map((x) => [x, fee(x)])`, written for an unnamed row.
    fn row_value(
        &self,
        name: &str,
        scope: usize,
        rows: &Read,
        position: usize,
        depth: usize,
    ) -> Option<String> {
        let (declared_in, _) = self.file.resolve(name, scope)?;
        if self.file.unknown_writes || !self.file.writes_of(name, declared_in).is_empty() {
            return None;
        }
        let Read::Call(callee, arguments, _) = self.resolved(rows, &Vec::new())? else {
            return None;
        };
        let (Read::Member(list, method), [mapper]) = (callee.as_ref(), arguments.as_slice()) else {
            return None;
        };
        let Read::Array(items) = self.resolved(list, &Vec::new())? else {
            return None;
        };
        // A row of primitives: two owner calls cannot share an object.
        if method != "map" || !items.iter().all(|item| matches!(item, Read::Literal(_))) {
            return None;
        }
        let Read::Function(params, body) = self.resolved(mapper, &Vec::new())? else {
            return None;
        };
        let ([param], Read::Array(columns)) = (params.as_slice(), body.as_ref()) else {
            return None;
        };
        let column = columns.get(position)?;
        // The row's own primitive can be handed to a call unchanged.
        let primitive = matches!(column, Read::Name(name, _) if name == param);
        if !primitive && self.file.is_touched(name, declared_in) {
            return None;
        }
        for item in &items {
            let item = self.text(item, &Vec::new(), depth)?;
            self.followed.borrow_mut().rows.insert(item);
        }
        let row = vec![(param.clone(), ROW_MARK.to_string())];
        self.text(column, &row, depth)
    }
}

impl FileBindings {
    /// Whether `read` is a value the test file wrote with literals alone, so
    /// no version of the changed function moves it.
    fn is_written_by_test(&self, read: &Read, work: &Work, depth: usize) -> bool {
        if depth > DEPTH_LIMIT || work.spend(1).is_none() {
            return false;
        }
        let all = |items: &[Read]| {
            items
                .iter()
                .all(|item| self.is_written_by_test(item, work, depth + 1))
        };
        match read {
            Read::Literal(_) => true,
            Read::Name(name, scope) => {
                let Some((declared_in, binding)) = self.resolve(name, *scope) else {
                    return false;
                };
                let (Origin::Value(value) | Origin::PartOf(value)) = &binding.origin else {
                    return false;
                };
                !binding.repeated
                    && !self.unknown_writes
                    && !self.is_touched(name, declared_in)
                    && self.is_written_by_test(value, work, depth + 1)
                    && self
                        .writes_of(name, declared_in)
                        .iter()
                        .all(|(_, _, value, _)| self.is_written_by_test(value, work, depth + 1))
            }
            Read::Built(_, operands) => all(operands),
            Read::Array(items) => all(items),
            Read::Object(properties) => properties
                .iter()
                .all(|(_, value)| self.is_written_by_test(value, work, depth + 1)),
            Read::Member(object, _) => self.is_written_by_test(object, work, depth + 1),
            Read::Call(..) | Read::Function(..) | Read::Opaque => false,
        }
    }
}

struct Collector {
    file: FileBindings,
    /// The open scopes, each with whether a `var` stops there.
    open: Vec<(usize, bool)>,
    /// The list the next loop head walks.
    loop_source: Option<Read>,
    /// The rows the next callback's parameters read, and where they stand.
    rows: Option<(Read, Range<u32>)>,
}

impl Collector {
    fn new() -> Self {
        Self {
            file: FileBindings::default(),
            open: Vec::new(),
            loop_source: None,
            rows: None,
        }
    }

    fn scope(&self) -> usize {
        self.open.last().map_or(0, |(scope, _)| *scope)
    }

    fn bind(&mut self, name: &str, scope: usize, origin: Origin) {
        match self.file.bindings.entry((scope, name.to_string())) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().repeated = true;
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Binding {
                    origin,
                    repeated: false,
                });
            }
        }
    }

    fn bind_pattern(&mut self, pattern: &BindingPattern<'_>, scope: usize, origin: Origin) {
        let BindingPattern::BindingIdentifier(identifier) = pattern else {
            let part = match origin {
                Origin::Value(value) | Origin::PartOf(value) => Origin::PartOf(value),
                _ => Origin::Other,
            };
            // A default inside the pattern is another source of the value.
            let mut names = Vec::new();
            let plain = plain_pattern_names(pattern, &mut names);
            for name in names {
                let origin = if plain { part.clone() } else { Origin::Other };
                self.bind(&name, scope, origin);
            }
            return;
        };
        self.bind(identifier.name.as_str(), scope, origin);
    }

    fn read(&self, expression: &Expression<'_>) -> Read {
        read_expression(expression, self.scope(), 0)
    }

    /// Records the root name of a member chain as changed or handed on.
    fn touch(&mut self, expression: &Expression<'_>) {
        if let Some(name) = chain_root(expression) {
            let scope = self.scope();
            self.file.touched.push((name, scope));
        }
    }

    fn touch_handed_over(&mut self, read: &Read) {
        match read {
            Read::Name(name, scope) => self.file.touched.push((name.clone(), *scope)),
            Read::Array(items) => {
                for item in items {
                    self.touch_handed_over(item);
                }
            }
            Read::Object(properties) => {
                for (_, value) in properties {
                    self.touch_handed_over(value);
                }
            }
            Read::Member(object, _) => self.touch_handed_over(object),
            _ => {}
        }
    }

    fn compare(
        &mut self,
        observed: &Expression<'_>,
        expected: Option<&Expression<'_>>,
        in_order: bool,
    ) {
        let place = |side: &Expression<'_>| side.span().start..side.span().end;
        let compared = Compared {
            observed: self.read(observed),
            expected: expected.map_or(Read::Opaque, |side| self.read(side)),
            observed_at: place(observed),
            expected_at: expected.map_or(0..0, place),
            in_order,
        };
        self.file
            .comparisons
            .entry(observed.span().start)
            .or_insert(compared);
    }
}

/// The names `pattern` declares; `false` when it holds a default or a rest.
fn plain_pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) -> bool {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => {
            out.push(identifier.name.to_string());
            true
        }
        BindingPattern::ArrayPattern(array) => {
            let mut plain = array.rest.is_none();
            if let Some(rest) = &array.rest {
                plain_pattern_names(&rest.argument, out);
            }
            for element in array.elements.iter().flatten() {
                plain &= plain_pattern_names(element, out);
            }
            plain
        }
        BindingPattern::ObjectPattern(object) => {
            let mut plain = object.rest.is_none();
            if let Some(rest) = &object.rest {
                plain_pattern_names(&rest.argument, out);
            }
            for property in &object.properties {
                plain &= plain_pattern_names(&property.value, out);
            }
            plain
        }
        BindingPattern::AssignmentPattern(assignment) => {
            plain_pattern_names(&assignment.left, out);
            false
        }
    }
}

fn unwrapped<'e, 'a>(mut expression: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::TSTypeAssertion(inner) => &inner.expression,
            other => return other,
        };
    }
}

fn chain_root(expression: &Expression<'_>) -> Option<String> {
    let mut expression = unwrapped(expression);
    loop {
        expression = match expression {
            Expression::StaticMemberExpression(member) => unwrapped(&member.object),
            Expression::ComputedMemberExpression(member) => unwrapped(&member.object),
            Expression::PrivateFieldExpression(member) => unwrapped(&member.object),
            Expression::Identifier(identifier) => return Some(identifier.name.to_string()),
            _ => return None,
        };
    }
}

fn read_expression(expression: &Expression<'_>, scope: usize, depth: usize) -> Read {
    if depth > DEPTH_LIMIT {
        return Read::Opaque;
    }
    let read = |inner: &Expression<'_>| read_expression(inner, scope, depth + 1);
    match unwrapped(expression) {
        Expression::NumericLiteral(number) => Read::Literal(number.value.to_string()),
        Expression::StringLiteral(text) => Read::Literal(format!("{:?}", text.value.as_str())),
        Expression::BooleanLiteral(flag) => Read::Literal(flag.value.to_string()),
        Expression::NullLiteral(_) => Read::Literal("null".to_string()),
        Expression::BigIntLiteral(number) => Read::Literal(format!("{}n", number.value)),
        Expression::Identifier(identifier) => match identifier.name.as_str() {
            name @ ("undefined" | "NaN" | "Infinity") => Read::Literal(name.to_string()),
            name => Read::Name(name.to_string(), scope),
        },
        Expression::AwaitExpression(inner) => read(&inner.argument),
        Expression::UnaryExpression(unary) => match unary.operator {
            oxc_syntax::operator::UnaryOperator::Delete
            | oxc_syntax::operator::UnaryOperator::Void => Read::Opaque,
            operator => Read::Built(operator.as_str().to_string(), vec![read(&unary.argument)]),
        },
        Expression::BinaryExpression(binary) => Read::Built(
            binary.operator.as_str().to_string(),
            vec![read(&binary.left), read(&binary.right)],
        ),
        Expression::LogicalExpression(logical) => Read::Built(
            logical.operator.as_str().to_string(),
            vec![read(&logical.left), read(&logical.right)],
        ),
        Expression::ConditionalExpression(conditional) => Read::Built(
            "?:".to_string(),
            vec![
                read(&conditional.test),
                read(&conditional.consequent),
                read(&conditional.alternate),
            ],
        ),
        Expression::TemplateLiteral(template) => Read::Built(
            format!(
                "{:?}",
                template
                    .quasis
                    .iter()
                    .map(|part| part.value.raw.as_str())
                    .collect::<Vec<_>>()
            ),
            template.expressions.iter().map(read).collect(),
        ),
        Expression::ArrayExpression(array) => {
            let mut items = Vec::with_capacity(array.elements.len());
            for element in &array.elements {
                match element {
                    ArrayExpressionElement::SpreadElement(_)
                    | ArrayExpressionElement::Elision(_) => return Read::Opaque,
                    other => match other.as_expression() {
                        Some(item) => items.push(read(item)),
                        None => return Read::Opaque,
                    },
                }
            }
            Read::Array(items)
        }
        Expression::ObjectExpression(object) => {
            let mut properties = Vec::with_capacity(object.properties.len());
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return Read::Opaque;
                };
                if property.computed
                    || property.method
                    || property.kind != oxc_ast::ast::PropertyKind::Init
                {
                    return Read::Opaque;
                }
                let key = match &property.key {
                    PropertyKey::StaticIdentifier(name) => name.name.to_string(),
                    PropertyKey::StringLiteral(name) => name.value.to_string(),
                    _ => return Read::Opaque,
                };
                properties.push((key, read(&property.value)));
            }
            Read::Object(properties)
        }
        Expression::StaticMemberExpression(member) if !member.optional => Read::Member(
            Box::new(read(&member.object)),
            member.property.name.to_string(),
        ),
        // `api["sub"]` is `api.sub`.
        Expression::ComputedMemberExpression(member) if !member.optional => {
            match unwrapped(&member.expression) {
                Expression::StringLiteral(name) => {
                    Read::Member(Box::new(read(&member.object)), name.value.to_string())
                }
                _ => Read::Opaque,
            }
        }
        Expression::CallExpression(call) => read_call(call, scope, depth),
        Expression::ArrowFunctionExpression(arrow) => {
            match (parameter_names(&arrow.params), arrow.get_expression()) {
                (Some(params), Some(body)) => Read::Function(params, Box::new(read(body))),
                _ => Read::Opaque,
            }
        }
        _ => Read::Opaque,
    }
}

fn read_call(call: &CallExpression<'_>, scope: usize, depth: usize) -> Read {
    if call.optional {
        return Read::Opaque;
    }
    let read = |inner: &Expression<'_>| read_expression(inner, scope, depth + 1);
    let mut arguments = Vec::with_capacity(call.arguments.len());
    for argument in &call.arguments {
        match argument.as_expression() {
            Some(argument) => arguments.push(read(argument)),
            None => return Read::Opaque,
        }
    }
    Read::Call(
        Box::new(read(&call.callee)),
        arguments,
        call.callee.span().start,
    )
}

/// The names of a parameter list of plain identifiers.
fn parameter_names(params: &FormalParameters<'_>) -> Option<Vec<String>> {
    if params.rest.is_some() {
        return None;
    }
    params
        .items
        .iter()
        .map(|param| match &param.pattern {
            BindingPattern::BindingIdentifier(identifier) if param.initializer.is_none() => {
                Some(identifier.name.to_string())
            }
            _ => None,
        })
        .collect()
}

/// The one-line body of `function expected(x) { return fee(x); }`.
fn returned_only(function: &oxc_ast::ast::Function<'_>, scope: usize) -> Read {
    let Some(body) = &function.body else {
        return Read::Opaque;
    };
    match (
        parameter_names(&function.params),
        body.statements.as_slice(),
    ) {
        (Some(params), [Statement::ReturnStatement(statement)])
            if !function.generator && statement.argument.is_some() =>
        {
            statement
                .argument
                .as_ref()
                .map_or(Read::Opaque, |argument| {
                    Read::Function(params, Box::new(read_expression(argument, scope, 0)))
                })
        }
        _ => Read::Opaque,
    }
}

/// The `expect(actual)` call at the root of a matcher chain without `.not`.
fn expect_call<'e, 'a>(callee: &'e Expression<'a>) -> Option<&'e CallExpression<'a>> {
    let mut expression = callee;
    loop {
        match unwrapped(expression) {
            Expression::StaticMemberExpression(member) if member.property.name != "not" => {
                expression = &member.object;
            }
            Expression::CallExpression(call) => return Some(call),
            _ => return None,
        }
    }
}

/// Roots of the calls that only compare or report what they are given.
fn is_assertion_root(callee: &Expression<'_>) -> bool {
    let root = match expect_call(callee) {
        Some(call) => chain_root(&call.callee),
        None => chain_root(callee),
    };
    root.is_some_and(|root| matches!(root.as_str(), "expect" | "assert" | "t" | "console"))
}

impl<'a> Visit<'a> for Collector {
    fn enter_scope(&mut self, flags: ScopeFlags, _scope_id: &Cell<Option<ScopeId>>) {
        let parent = self.open.last().map(|(scope, _)| *scope);
        self.file.parents.push(parent);
        let stops_var = flags.intersects(
            ScopeFlags::Top
                | ScopeFlags::Function
                | ScopeFlags::Arrow
                | ScopeFlags::ClassStaticBlock,
        );
        self.open.push((self.file.parents.len() - 1, stops_var));
    }

    fn leave_scope(&mut self) {
        self.open.pop();
    }

    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        let scope = self.scope();
        let place = (name.name.to_string(), scope, name.span.start);
        self.file.uses.places.push(place);
    }

    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if matches!(
            expression,
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)
        ) && chain_root(expression).is_some()
        {
            let at = expression.span().start..expression.span().end;
            let read = self.read(expression);
            self.file.uses.members.push((at, read));
        }
        walk::walk_expression(self, expression);
    }

    fn visit_big_int_literal(&mut self, _: &oxc_ast::ast::BigIntLiteral<'a>) {
        self.file.uses.big_numbers = true;
    }

    fn visit_expression_statement(&mut self, statement: &oxc_ast::ast::ExpressionStatement<'a>) {
        let mut expression = unwrapped(&statement.expression);
        if let Expression::AwaitExpression(awaited) = expression {
            expression = unwrapped(&awaited.argument);
        }
        if let Expression::CallExpression(call) = expression {
            self.file.uses.dropped.insert(call.callee.span().start);
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_import_declaration(&mut self, declaration: &ImportDeclaration<'a>) {
        let scope = self.scope();
        for specifier in declaration.specifiers.iter().flatten() {
            let local = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => &specifier.local,
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => &specifier.local,
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => &specifier.local,
            };
            self.bind(local.name.as_str(), scope, Origin::Import);
        }
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        let source = self.loop_source.take();
        let scope = if declaration.kind == VariableDeclarationKind::Var {
            self.open
                .iter()
                .rev()
                .find(|(_, stops)| *stops)
                .map_or(0, |(scope, _)| *scope)
        } else {
            self.scope()
        };
        for declarator in &declaration.declarations {
            let origin = match (&declarator.init, &source) {
                (Some(init), _) if is_require_call(init) => Origin::Import,
                (Some(init), _) => Origin::Value(self.read(init)),
                (None, Some(source)) => Origin::PartOf(source.clone()),
                (None, None) => Origin::Unset,
            };
            if matches!(origin, Origin::Import) {
                let mut names = Vec::new();
                plain_pattern_names(&declarator.id, &mut names);
                for name in names {
                    self.bind(&name, scope, Origin::Import);
                }
            } else {
                if let (Origin::Value(value), Some(init), BindingPattern::BindingIdentifier(name)) =
                    (&origin, &declarator.init, &declarator.id)
                {
                    let function = matches!(
                        unwrapped(init),
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                    );
                    let at = init.span().start..init.span().end;
                    self.hold(
                        at,
                        value.clone(),
                        vec![name.name.to_string()],
                        scope,
                        function,
                    );
                }
                self.bind_pattern(&declarator.id, scope, origin);
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        if matches!(statement.left, ForStatementLeft::VariableDeclaration(_)) {
            self.loop_source = Some(self.read(&statement.right));
        } else {
            self.file.unknown_writes = true;
        }
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        if matches!(statement.left, ForStatementLeft::VariableDeclaration(_)) {
            self.loop_source = Some(Read::Opaque);
        } else {
            self.file.unknown_writes = true;
        }
        walk::walk_for_in_statement(self, statement);
    }

    fn visit_catch_parameter(&mut self, parameter: &CatchParameter<'a>) {
        let scope = self.scope();
        self.bind_pattern(&parameter.pattern, scope, Origin::Other);
        walk::walk_catch_parameter(self, parameter);
    }

    fn visit_function(&mut self, function: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &function.id
            && function.is_declaration()
        {
            let scope = self.scope();
            let body = returned_only(function, scope);
            let at = function.span.start..function.span.end;
            self.hold(at, body.clone(), vec![id.name.to_string()], scope, true);
            self.bind(id.name.as_str(), scope, Origin::Value(body));
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(id) = &class.id {
            let scope = self.scope();
            self.bind(id.name.as_str(), scope, Origin::Other);
        }
        walk::walk_class(self, class);
    }

    fn visit_formal_parameters(&mut self, params: &FormalParameters<'a>) {
        let rows = self.rows.take();
        let scope = self.scope();
        for (position, param) in params.items.iter().enumerate() {
            let origin = match &rows {
                Some((rows, _)) if param.initializer.is_none() => {
                    Origin::Row(rows.clone(), position)
                }
                _ => Origin::Other,
            };
            self.bind_pattern(&param.pattern, scope, origin);
        }
        if let Some(rest) = &params.rest {
            self.bind_pattern(&rest.rest.argument, scope, Origin::Other);
        }
        if let Some((rows, at)) = rows
            && let Some(names) = parameter_names(params)
        {
            self.hold(at, rows, names, scope, false);
        }
        walk::walk_formal_parameters(self, params);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        let scope = self.scope();
        let replaces = assignment.operator == oxc_syntax::operator::AssignmentOperator::Assign;
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(target) => {
                let value = self.read(&assignment.right);
                self.file.uses.targets.insert(target.span.start);
                if replaces {
                    let at = assignment.right.span().start..assignment.right.span().end;
                    self.hold(
                        at,
                        value.clone(),
                        vec![target.name.to_string()],
                        scope,
                        false,
                    );
                }
                self.file
                    .writes
                    .push((target.name.to_string(), scope, value, replaces));
            }
            target => match target.as_member_expression() {
                Some(member) => self.touch(member.object()),
                None => self.file.unknown_writes = true,
            },
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        let scope = self.scope();
        match &update.argument {
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(target) => {
                let step = Read::Literal("1".to_string());
                self.file
                    .writes
                    .push((target.name.to_string(), scope, step, false));
            }
            target => match target.as_member_expression() {
                Some(member) => self.touch(member.object()),
                None => self.file.unknown_writes = true,
            },
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == oxc_syntax::operator::UnaryOperator::Delete {
            self.touch(&unary.argument);
            self.file.uses.deleted.insert(unary.argument.span().start);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let read @ Read::Call(..) = read_call(call, self.scope(), 0) {
            self.file.uses.calls.push(read);
        }
        // `expect(actual).toBe(expected)`, then `assert.equal(actual, expected)`.
        let asserts = is_assertion_root(&call.callee);
        if let Some(expect) = expect_call(&call.callee) {
            if let Some(observed) = expect.arguments.first().and_then(Argument::as_expression) {
                // `expect(actual).toBeDefined()` compares with nothing.
                let expected = call.arguments.first().and_then(Argument::as_expression);
                self.compare(observed, expected, asserts);
            }
        } else if let [first, second, ..] = call.arguments.as_slice()
            && let (Some(first), Some(second)) = (first.as_expression(), second.as_expression())
        {
            self.compare(first, Some(second), asserts);
            self.compare(second, Some(first), false);
        }
        if let Expression::CallExpression(each) = unwrapped(&call.callee)
            && let Expression::StaticMemberExpression(member) = unwrapped(&each.callee)
            && member.property.name == "each"
            && let [rows] = each.arguments.as_slice()
            && let Some(rows) = rows.as_expression()
            && let [
                _,
                Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_),
                ..,
            ] = call.arguments.as_slice()
        {
            self.rows = Some((self.read(rows), rows.span().start..rows.span().end));
        }
        // A list a `map` reads is not changed by it, and neither are the rows
        // `it.each(rows)` registers; any other call may change its argument.
        let registers_rows = call.arguments.len() == 1
            && matches!(unwrapped(&call.callee),
                Expression::StaticMemberExpression(member) if member.property.name == "each");
        if !is_assertion_root(&call.callee) && !registers_rows {
            if let Expression::StaticMemberExpression(member) = unwrapped(&call.callee)
                && member.property.name != "map"
            {
                self.touch(&member.object);
            }
            for argument in &call.arguments {
                match argument.as_expression() {
                    Some(argument) => {
                        let read = self.read(argument);
                        self.touch_handed_over(&read);
                    }
                    None => {
                        if let Argument::SpreadElement(spread) = argument {
                            self.touch(&spread.argument);
                        }
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &oxc_ast::ast::NewExpression<'a>) {
        for argument in new.arguments.iter().filter_map(Argument::as_expression) {
            let read = self.read(argument);
            self.touch_handed_over(&read);
        }
        walk::walk_new_expression(self, new);
    }
}

fn is_require_call(expression: &Expression<'_>) -> bool {
    match unwrapped(expression) {
        Expression::CallExpression(call) => {
            matches!(unwrapped(&call.callee), Expression::Identifier(callee) if callee.name == "require")
        }
        _ => false,
    }
}

thread_local! {
    /// One reading per test file text: the same file is asked about once per
    /// changed line.
    static FILES: std::cell::RefCell<HashMap<u64, Option<Rc<FileBindings>>>> =
        std::cell::RefCell::new(HashMap::new());
}

fn file_bindings(file: &Path, source: &str) -> Option<Rc<FileBindings>> {
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (file, source).hash(&mut hasher);
        hasher.finish()
    };
    if let Some(known) = FILES.with(|files| files.borrow().get(&key).cloned()) {
        return known;
    }
    let bindings = parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut collector = Collector::new();
        collector.visit_program(&parsed.program);
        Some(collector.file)
    })
    .ok()
    .flatten()
    .map(Rc::new);
    FILES.with(|files| {
        let mut files = files.borrow_mut();
        if files.len() >= 64 {
            files.clear();
        }
        files.insert(key, bindings.clone());
    });
    bindings
}

/// Globals whose use gives the same result for the same arguments.
const STEADY_GLOBALS: [&str; 24] = [
    "Array",
    "BigInt",
    "Boolean",
    "Error",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "RangeError",
    "RegExp",
    "Set",
    "String",
    "TypeError",
    "decodeURIComponent",
    "encodeURIComponent",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "undefined",
];

/// Methods that change their receiver or an argument, or read something a
/// second call would not find again.
const UNSTEADY_METHODS: [&str; 19] = [
    "add",
    "append",
    "assign",
    "clear",
    "copyWithin",
    "defineProperties",
    "defineProperty",
    "delete",
    "fill",
    "next",
    "pop",
    "push",
    "random",
    "reverse",
    "set",
    "shift",
    "sort",
    "splice",
    "unshift",
];

#[derive(Default)]
struct OwnerReads {
    declared: HashSet<String>,
    names: Vec<String>,
    unsteady: bool,
}

impl<'a> Visit<'a> for OwnerReads {
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.declared.insert(identifier.name.to_string());
    }

    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.names.push(identifier.name.to_string());
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.unsteady = true;
    }

    fn visit_yield_expression(&mut self, _: &oxc_ast::ast::YieldExpression<'a>) {
        self.unsteady = true;
    }

    fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
        if member
            .static_property_name()
            .is_none_or(|name| UNSTEADY_METHODS.contains(&name))
            && !matches!(
                member,
                oxc_ast::ast::MemberExpression::ComputedMemberExpression(_)
            )
        {
            self.unsteady = true;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.unsteady |= !matches!(
            assignment.left,
            AssignmentTarget::AssignmentTargetIdentifier(_)
        );
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.unsteady |= !matches!(
            update.argument,
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
        );
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        self.unsteady |= unary.operator == oxc_syntax::operator::UnaryOperator::Delete;
        walk::walk_unary_expression(self, unary);
    }
}

/// Whether the function written as `source` reads nothing but its arguments
/// and changes nothing it did not create, so two calls with the same
/// primitive or freshly written arguments return equal values.
fn reads_only_its_arguments(file: &Path, name: &str, source: &str) -> bool {
    for variant in [source.to_string(), format!("const __ripr_owner = {source}")] {
        let name = name.to_string();
        let steady = parse_on_worker(file, &variant, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reads = OwnerReads::default();
            reads.visit_program(&parsed.program);
            Some(
                !reads.unsteady
                    && reads.names.iter().all(|read| {
                        *read == name
                            || reads.declared.contains(read)
                            || STEADY_GLOBALS.contains(&read.as_str())
                    }),
            )
        });
        if let Ok(Some(steady)) = steady {
            return steady;
        }
    }
    false
}

/// [`reads_only_its_arguments`] for the owner before and after the edit.
fn owner_is_steady(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> bool {
    let (Some(source), Some(old)) = (owner.source_text.as_deref(), old_line_text) else {
        return false;
    };
    // An import could stand behind a global's name.
    if owner
        .imports
        .iter()
        .any(|import| STEADY_GLOBALS.contains(&import.local.as_str()))
    {
        return false;
    }
    let Some(changed) = line.checked_sub(owner.source_start_line()) else {
        return false;
    };
    let mut lines: Vec<&str> = source.split('\n').collect();
    let Some(current) = lines.get_mut(changed) else {
        return false;
    };
    // The text starts at the declaration, which may stand after `export` on
    // its first line; the old line is then cut at the same place.
    let old = if changed == 0 {
        let Some(at) = line_text.find(current.trim_end()) else {
            return false;
        };
        let Some((_, tail)) = old
            .is_char_boundary(at)
            .then(|| old.split_at_checked(at))
            .flatten()
            .filter(|(head, _)| Some(*head) == line_text.get(..at))
        else {
            return false;
        };
        tail
    } else {
        old
    };
    *current = old;
    let before = lines.join("\n");
    reads_only_its_arguments(&owner.file, &owner.name, source)
        && reads_only_its_arguments(&owner.file, &owner.name, &before)
}

/// Why an assertion was read weak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    /// The expected side is the same owner call as the actual side.
    SameCall,
    /// The asserted name holds a value the test wrote.
    WrittenValue,
    /// The assertion reads another member of the changed object.
    OtherMember,
}

/// Per-change copies of the related tests that hold an assertion no version
/// of the owner can fail, each with its position in `candidates`.
#[derive(Default)]
pub(crate) struct AssertedBindingDemotions {
    pub(crate) tests: Vec<(usize, TypeScriptTest)>,
    /// The changed member of an object owner, for the message.
    changed_member: Option<String>,
    first: Option<(Reason, String, String)>,
}

impl AssertedBindingDemotions {
    /// The sentence a finding carries when such an assertion was read weak.
    pub(crate) fn missing(&self, owner_name: &str) -> Option<String> {
        let (reason, observed, expected) = self.first.as_ref()?;
        Some(match reason {
            Reason::OtherMember => format!(
                "`{observed}` reads another member of `{owner_name}`, and the change is in `{owner_name}.{}`, which that member does not use. The assertion passes on both versions. Assert a result of the changed member.",
                self.changed_member.as_deref().unwrap_or_default()
            ),
            Reason::SameCall => format!(
                "The expected side `{expected}` comes from the same `{owner_name}(...)` call as `{observed}`, so both sides move with the change and the assertion passes on both versions. Compare the result with a written value."
            ),
            Reason::WrittenValue => format!(
                "`{observed}` in the assertion is a nearer declaration with a value the test wrote, not the result of `{owner_name}(...)`, so the assertion passes on both versions. Assert the result itself."
            ),
        })
    }
}

/// Reads the related tests' strong assertions through the test file's own
/// bindings; see the module text.
#[allow(
    clippy::too_many_arguments,
    reason = "the same structurally distinct finding inputs the loose-literal demotion takes"
)]
pub(crate) fn asserted_binding_demotions(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    single_line_replacement: bool,
    sources: Option<&HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> AssertedBindingDemotions {
    let mut demotions = AssertedBindingDemotions::default();
    let (Some(root), Some(sources), Some(old), true) = (
        workspace_root,
        sources,
        old_line_text,
        single_line_replacement,
    ) else {
        return demotions;
    };
    let siblings = sibling_members(owner, line, line_text, root);
    if siblings.is_none()
        && !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
    {
        return demotions;
    }
    let strong = |assertion: &TypeScriptAssertion| {
        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            && matches!(
                assertion.oracle_kind,
                OracleKind::ExactValue | OracleKind::WholeObjectEquality
            )
    };
    let compares_dynamic = |assertion: &TypeScriptAssertion| {
        assertion.dynamic_expected_text.is_some() || assertion.has_dynamic_matcher_arg
    };
    // The nearer-declaration reading only applies where one test declares the
    // asserted name more than once.
    let redeclared = |test: &TypeScriptTest, assertion: &TypeScriptAssertion| {
        assertion
            .observed_expression
            .as_deref()
            .and_then(leading_identifier)
            .is_some_and(|name| declared_more_than_once(&test.body_text, name))
    };
    let work = Work::new();
    let mut steady = None;
    let mut judged: Vec<uses::JudgedFile> = Vec::new();
    let mut demoted: Vec<(usize, Vec<Option<Reason>>)> = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || !test.assertions.iter().any(|assertion| {
                strong(assertion)
                    && (siblings.is_some()
                        || compares_dynamic(assertion)
                        || redeclared(test, assertion))
            })
        {
            continue;
        }
        let at = match judged.iter().position(|judged| judged.path == test.file) {
            Some(at) => at,
            None => {
                let names = OwnerNames {
                    names: ts_owner_call_names(candidate, owner, alias_map, workspace_root)
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                    receivers: unshadowed_owner_namespace_receivers(
                        test,
                        owner,
                        alias_map,
                        workspace_root,
                    ),
                };
                let Some(file) = uses::JudgedFile::read(root, &test.file, names) else {
                    continue;
                };
                judged.push(file);
                judged.len() - 1
            }
        };
        let Some(judged) = judged.get_mut(at) else {
            continue;
        };
        let file = Rc::clone(&judged.bindings);
        let mut reasons: Vec<Option<Reason>> = Vec::with_capacity(test.assertions.len());
        for assertion in &test.assertions {
            let compared = strong(assertion)
                .then(|| judged.comparison_of(assertion))
                .flatten()
                .and_then(|start| file.comparisons.get(&start));
            let reason = compared.and_then(|compared| {
                if redeclared(test, assertion)
                    && file.is_written_by_test(&compared.observed, &work, 0)
                    // `const total = 5; { const total = 7;
                    // assert.equal(total, fee(2)) }` reads the owner.
                    && file.is_written_by_test(&compared.expected, &work, 0)
                {
                    return Some(Reason::WrittenValue);
                }
                let canonical = Canonical {
                    file: &file,
                    owner: &judged.names,
                    followed: RefCell::default(),
                    work: &work,
                };
                if let Some(siblings) = &siblings {
                    let reads = |side: &Read| canonical.reads_siblings(side, siblings, 0);
                    return (reads(&compared.observed) == Some(true)
                        && reads(&compared.expected).is_some())
                    .then_some(Reason::OtherMember);
                }
                if !compares_dynamic(assertion) {
                    return None;
                }
                let observed = canonical.text(&compared.observed, &Vec::new(), 0)?;
                let expected = canonical.text(&compared.expected, &Vec::new(), 0)?;
                let by_content = compares_content(&assertion.matcher);
                let is_same = observed == expected
                    && observed.contains(OWNER_MARK)
                    // Two arrays or objects are never the same one.
                    && (by_content || !observed.starts_with(['[', '{']))
                    && *steady.get_or_insert_with(|| {
                        owner_is_steady(owner, line, line_text, old_line_text)
                    });
                let followed = canonical.followed.into_inner();
                is_same.then(|| {
                    judged.follow(followed, by_content, &work);
                    judged.read.push(compared.expected_at.clone());
                    Reason::SameCall
                })
            });
            reasons.push(reason);
        }
        if reasons.iter().any(Option::is_some) {
            demoted.push((index, reasons));
        }
    }
    if demoted.is_empty() {
        return demotions;
    }
    // Credit goes only when nothing else in the tests may notice the edit.
    let result = |arguments: &[String]| {
        work.spend(Work::RUN)?;
        ts_results_alike((line, line_text, old), owner, arguments, workspace_root)
    };
    let mut accounted = Vec::new();
    for file in &mut judged {
        file.add_judged_assertions(candidates);
        let uses = match &siblings {
            Some(siblings) => file.object_uses(siblings, line_text, &work),
            None => file.owner_uses(&result, &work),
        };
        let Some(uses) = uses else {
            return demotions;
        };
        accounted.push((file.path.clone(), uses));
    }
    if ts_use_beside_may_notice(owner, candidates, &accounted, sources, alias_map) {
        return demotions;
    }
    for (index, reasons) in demoted {
        let Some(candidate) = candidates.get(index) else {
            continue;
        };
        let mut copy = candidate.test.clone();
        for (assertion, reason) in copy.assertions.iter_mut().zip(&reasons) {
            let Some(reason) = reason else { continue };
            if demotions.first.is_none() {
                demotions.first = Some((
                    *reason,
                    assertion.observed_expression.clone().unwrap_or_default(),
                    assertion
                        .dynamic_expected_text
                        .clone()
                        .or_else(|| assertion.expected_value_or_variant.clone())
                        .unwrap_or_else(|| "the matcher argument".to_string()),
                ));
            }
            assertion.oracle_kind = OracleKind::RelationalCheck;
            assertion.oracle_strength = OracleStrength::Weak;
            assertion.oracle_confidence = derive_oracle_confidence(
                &assertion.oracle_strength,
                &assertion.expected_value_or_variant,
                assertion.error_payload.as_ref(),
            );
        }
        demotions.tests.push((index, copy));
    }
    demotions.changed_member = siblings.map(|siblings| siblings.changed.join("."));
    demotions
}

/// The members of an object owner that the changed line cannot reach.
fn sibling_members(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    root: &Path,
) -> Option<SiblingMembers> {
    // Cheap test first: a constant that holds something other than a function.
    if owner.owner_kind != OwnerKind::ModuleFunction || owner.source_text.is_some() {
        return None;
    }
    let source = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)?;
    let start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let text = source.get(start..)?.lines().next()?;
    if text.trim() != line_text.trim() || text.trim().is_empty() {
        return None;
    }
    let indent = text.len() - text.trim_start().len();
    let siblings = SiblingMembers::read(
        &owner.file,
        &source,
        &owner.name,
        start + indent,
        start + text.trim_end().len(),
    )?;
    (!siblings.changed.is_empty()).then_some(siblings)
}

/// The identifier an expression starts with, unless it is called.
fn leading_identifier(expression: &str) -> Option<&str> {
    let expression = expression.trim();
    let end = expression
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .unwrap_or(expression.len());
    let (name, rest) = expression.split_at(end);
    (!name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && !rest.starts_with('('))
        .then_some(name)
}

/// A cheap test before the parse: `name` follows a declaration keyword or
/// stands in a destructuring head at least twice.
fn declared_more_than_once(body: &str, name: &str) -> bool {
    let mut declarations = 0usize;
    for keyword in ["const ", "let ", "var "] {
        for (at, _) in body.match_indices(keyword) {
            let head = &body[at + keyword.len()..];
            let head = &head[..head
                .find(['=', ';', '\n'])
                .or_else(|| head.find(" of "))
                .unwrap_or(head.len())];
            if head
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .any(|word| word == name)
            {
                declarations += 1;
            }
        }
    }
    declarations > 1
}
