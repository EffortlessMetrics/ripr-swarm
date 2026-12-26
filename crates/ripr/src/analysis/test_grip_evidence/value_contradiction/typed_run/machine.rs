//! Runs what the reader read.

use super::lists::{self, MAX_PARTS};
use super::reader::{
    Arm, Block, Expression, Function, Pattern, Place, Program, Statement, Step, Test, Type,
};
use super::values::{self, Data};
use super::{decimals, durations, integers, parsing, written};
use ra_ap_syntax::ast::ArithOp;

/// Expressions and statements one run may evaluate. A longer run gives no
/// answer: the comparison of two versions runs both at every input of a grid.
const MAX_STEPS: usize = 1_024;

/// How deep expressions nest, over every function that is running.
const MAX_NESTING: usize = 64;

/// What evaluating an expression did, when it is known.
enum Outcome {
    Value(Data),
    Return(Data),
    Break,
    Continue,
}

/// The expression's value, or the enclosing function's answer when the
/// expression left it first.
macro_rules! value_of {
    ($outcome:expr) => {
        match $outcome? {
            Outcome::Value(value) => value,
            leaves => return Some(leaves),
        }
    };
}

/// One run of a program.
pub(super) struct Machine<'p> {
    program: &'p Program,
    /// Those the test calls beside the program's.
    functions: &'p [Function],
    /// Every live local of the running function, the innermost last.
    locals: Vec<(String, Data)>,
    /// The functions running below the test.
    calls: usize,
    nesting: usize,
    steps: usize,
    /// What the owner returned to the test, call by call.
    returned: Vec<Data>,
    asserted: bool,
}

impl<'p> Machine<'p> {
    /// What the owner returns, and leaves in what it may write, at
    /// `arguments`.
    pub(super) fn owner_at(program: &'p Program, arguments: Vec<Data>) -> Option<Data> {
        let (value, written) = Self::new(program).call(program.functions.first()?, arguments)?;
        Some(result(value, written))
    }

    /// What the owner returned to the test, call by call, and whether an
    /// assertion ran, when every assertion holds and the test ends without an
    /// error. `None` when an assertion fails, code panics, or anything is not
    /// decided.
    pub(super) fn passing_test(program: &'p Program, test: &'p Test) -> Option<(Vec<Data>, bool)> {
        let mut machine = Self::new(program);
        machine.functions = &test.functions;
        match machine.block(&test.body)? {
            Outcome::Value(value) | Outcome::Return(value) => {
                // `Ok(Err(..))` fails too, and another type may.
                let passes = match &value {
                    Data::Variant("Ok", Some(held)) => matches!(**held, Data::Unit),
                    other => matches!(other, Data::Unit),
                };
                passes.then_some((machine.returned, machine.asserted))
            }
            _ => None,
        }
    }

    fn new(program: &'p Program) -> Self {
        Self {
            program,
            functions: &[],
            locals: Vec::new(),
            calls: 0,
            nesting: 0,
            steps: MAX_STEPS,
            returned: Vec::new(),
            asserted: false,
        }
    }

    /// What the function returns, and what it leaves in each parameter it may
    /// write.
    fn call(&mut self, function: &Function, arguments: Vec<Data>) -> Option<(Data, Vec<Data>)> {
        if arguments.len() != function.parameters.len() {
            return None;
        }
        let mut locals = Vec::new();
        for ((name, ty), argument) in function.parameters.iter().zip(arguments) {
            // No name of a source is empty.
            let name = name.clone().unwrap_or_default();
            locals.push((name, typed(ty, argument)?));
        }
        let callers = std::mem::replace(&mut self.locals, locals);
        self.calls += 1;
        let outcome = self.block(&function.body);
        self.calls -= 1;
        let left = std::mem::replace(&mut self.locals, callers);
        let value = match outcome? {
            Outcome::Value(value) | Outcome::Return(value) => typed(&function.returns, value)?,
            Outcome::Break | Outcome::Continue => return None,
        };
        let mut written = Vec::new();
        for ((writes, (_, ty)), (_, left)) in
            function.writes.iter().zip(&function.parameters).zip(left)
        {
            if *writes {
                written.push(typed(ty, left)?);
            }
        }
        Some((value, written))
    }

    /// The function at `place`, of the program or of the test. `lent` says
    /// where the arguments that it may write stand.
    fn at(&mut self, place: usize, arguments: Vec<Data>, lent: &[Option<&Place>]) -> Option<Data> {
        let program = self.program;
        let own = &program.functions;
        let function = match own.get(place) {
            Some(function) => function,
            None => self.functions.get(place.checked_sub(own.len())?)?,
        };
        let from_the_test = self.calls == 0;
        let (value, written) = self.call(function, arguments)?;
        if place == 0 && from_the_test {
            self.returned.push(result(value.clone(), written.clone()));
        }
        let mut written = written.into_iter();
        for (writes, lent) in function.writes.iter().zip(lent) {
            if *writes {
                let lent = (*lent)?;
                let path = self.path_to(lent)?;
                *self.at_place(&lent.local, &path)? = written.next()?;
            }
        }
        Some(value)
    }

    /// The path to a place, with the indices in it evaluated.
    fn path_to<'e>(&mut self, place: &'e Place) -> Option<Vec<PathStep<'e>>> {
        let mut path = Vec::new();
        for step in &place.steps {
            path.push(match step {
                Step::Field(field) => PathStep::Field(field),
                Step::Index(index) => match self.expression(index)? {
                    Outcome::Value(index) => PathStep::Index(index.index()?),
                    _ => return None,
                },
            });
        }
        Some(path)
    }

    fn block(&mut self, block: &Block) -> Option<Outcome> {
        let outer = self.locals.len();
        let outcome = self.statements(block);
        self.locals.truncate(outer);
        outcome
    }

    fn statements(&mut self, block: &Block) -> Option<Outcome> {
        for statement in &block.statements {
            match statement {
                Statement::Let(pattern, ty, value, otherwise) => {
                    let value = typed(ty, value_of!(self.expression(value)))?;
                    let outer = self.locals.len();
                    if !self.binds(pattern, &value)? {
                        self.locals.truncate(outer);
                        // The block of a `let .. else` leaves this one.
                        return match self.block(otherwise.as_ref()?)? {
                            Outcome::Value(_) => None,
                            left => Some(left),
                        };
                    }
                }
                Statement::Expression(expression) => {
                    value_of!(self.expression(expression));
                }
            }
        }
        match &block.tail {
            Some(tail) => self.expression(tail),
            None => Some(Outcome::Value(Data::Unit)),
        }
    }

    fn expression(&mut self, expression: &Expression) -> Option<Outcome> {
        if self.nesting == MAX_NESTING {
            return None;
        }
        self.nesting += 1;
        let outcome = self.evaluate(expression);
        self.nesting -= 1;
        outcome
    }

    /// Each kind of expression has a function of its own: a run nests them, and
    /// one function for all would take a large part of the stack each time.
    fn evaluate(&mut self, expression: &Expression) -> Option<Outcome> {
        self.steps = self.steps.checked_sub(1)?;
        match expression {
            Expression::And(..)
            | Expression::Or(..)
            | Expression::Compare(..)
            | Expression::Arithmetic(..)
            | Expression::Operator(..)
            | Expression::Assign(..) => self.operation(expression),
            Expression::If(..) | Expression::Match(..) | Expression::Block(_) => {
                self.branch(expression)
            }
            Expression::While(..) | Expression::Loop(_) | Expression::For(..) => {
                self.repetition(expression)
            }
            Expression::Record(..)
            | Expression::Tuple(_)
            | Expression::Array(_)
            | Expression::Repeat(..)
            | Expression::Range(..)
            | Expression::Variant(..) => self.composite(expression),
            Expression::Call(..)
            | Expression::Method(..)
            | Expression::Apply(..)
            | Expression::Total(..)
            | Expression::Lent(_)
            | Expression::Change(..) => self.invocation(expression),
            _ => self.value(expression),
        }
    }

    /// A name, a constant, or one operand and what is done to it.
    fn value(&mut self, expression: &Expression) -> Option<Outcome> {
        let unlinked = self.program.unlinked;
        Some(Outcome::Value(match expression {
            Expression::Constant(value) => value.clone(),
            Expression::Local(name) => {
                let local = self.locals.iter().rfind(|(local, _)| local == name)?;
                local.1.clone()
            }
            Expression::Typed(ty, inner) => typed(ty, value_of!(self.expression(inner)))?,
            Expression::Cast(ty, inner) => decimals::cast(&value_of!(self.expression(inner)), ty)?,
            Expression::Convert(ty, inner) => {
                decimals::convert(&value_of!(self.expression(inner)), ty)?
            }
            Expression::Fit(ty, inner) => {
                integers::fitted(&value_of!(self.expression(inner)), *ty)?
            }
            Expression::Parse(ty, inner) => parsing::parse(&value_of!(self.expression(inner)), ty)?,
            Expression::Digits(ty, text, radix) => {
                let text = value_of!(self.expression(text));
                parsing::digits(&text, &value_of!(self.expression(radix)), *ty)?
            }
            Expression::Negate(inner) => {
                values::negate(&value_of!(self.expression(inner)), unlinked)?
            }
            Expression::Not(inner) => values::not(&value_of!(self.expression(inner)))?,
            // A pattern in a condition binds for the branch it guards.
            Expression::Matches(..) => return None,
            Expression::Return(value) => {
                return Some(Outcome::Return(match value {
                    Some(value) => value_of!(self.expression(value)),
                    None => Data::Unit,
                }));
            }
            Expression::Try(tried) => match value_of!(self.expression(tried)) {
                Data::Variant("Some" | "Ok", Some(payload)) => *payload,
                none @ Data::Variant("None", _) => return Some(Outcome::Return(none)),
                // `?` converts the error, by an `impl` that is not read.
                _ => return None,
            },
            Expression::Break => return Some(Outcome::Break),
            Expression::Continue => return Some(Outcome::Continue),
            Expression::Part(whole, step) => {
                let mut whole = value_of!(self.expression(whole));
                let step = match step {
                    Step::Field(field) => PathStep::Field(field),
                    Step::Index(index) => {
                        PathStep::Index(value_of!(self.expression(index)).index()?)
                    }
                };
                part(&mut whole, &step)?.clone()
            }
            Expression::Dropped(values) => {
                for value in values {
                    value_of!(self.expression(value));
                }
                Data::Unit
            }
            Expression::Written(parts, values) => {
                let mut operands = Vec::new();
                for value in values {
                    operands.push(value_of!(self.expression(value)));
                }
                written::text(parts, &operands)?
            }
            // A panic that a run reaches ends it without an answer.
            Expression::Panic => return None,
            Expression::Cut(whole, bounds, inclusive) => {
                let whole = value_of!(self.expression(whole));
                let mut found = [None, None];
                for (bound, found) in bounds.iter().zip(&mut found) {
                    if let Some(bound) = bound {
                        *found = Some(value_of!(self.expression(bound)).index()?);
                    }
                }
                cut(&whole, found, *inclusive)?
            }
            Expression::Duration(unit, amount) => {
                durations::from_units(unit, &value_of!(self.expression(amount)))?
            }
            Expression::Assert(claim) => {
                self.asserted |= self.calls == 0;
                if !value_of!(self.expression(claim)).truth()? {
                    return None;
                }
                Data::Unit
            }
            _ => return None,
        }))
    }

    /// Two operands.
    fn operation(&mut self, expression: &Expression) -> Option<Outcome> {
        let unlinked = self.program.unlinked;
        Some(Outcome::Value(match expression {
            Expression::And(left, right) => {
                let left = value_of!(self.condition(left));
                if !left.truth()? {
                    left
                } else {
                    let right = value_of!(self.condition(right));
                    Data::Bool(right.truth()?)
                }
            }
            Expression::Or(left, right) => {
                let left = value_of!(self.expression(left));
                if left.truth()? {
                    left
                } else {
                    let right = value_of!(self.expression(right));
                    Data::Bool(right.truth()?)
                }
            }
            Expression::Compare(op, left, right) => {
                let left = value_of!(self.expression(left));
                let right = value_of!(self.expression(right));
                Data::Bool(values::compare(*op, &left, &right)?)
            }
            Expression::Arithmetic(op, left, right) => {
                let left = value_of!(self.expression(left));
                let right = value_of!(self.expression(right));
                values::arithmetic(*op, &left, &right, unlinked)?
            }
            Expression::Operator(op, left, right, places) => {
                let left = value_of!(self.expression(left));
                let right = value_of!(self.expression(right));
                match &left {
                    Data::Record(shape, _) => {
                        let (_, place) = places.iter().find(|(ty, _)| shape.ty() == ty)?;
                        self.at((*place)?, vec![left, right], &[None, None])?
                    }
                    _ => values::arithmetic(*op, &left, &right, unlinked)?,
                }
            }
            Expression::Assign(place, op, right) => {
                let right = value_of!(self.expression(right));
                let path = self.path_to(place)?;
                self.assign(&place.local, &path, *op, right)?;
                Data::Unit
            }
            _ => return None,
        }))
    }

    /// What runs at most once.
    fn branch(&mut self, expression: &Expression) -> Option<Outcome> {
        match expression {
            Expression::If(condition, then, otherwise) => {
                let outer = self.locals.len();
                let holds = value_of!(self.condition(condition)).truth()?;
                if holds {
                    let outcome = self.block(then);
                    self.locals.truncate(outer);
                    return outcome;
                }
                self.locals.truncate(outer);
                match otherwise {
                    Some(otherwise) => self.expression(otherwise),
                    None => Some(Outcome::Value(Data::Unit)),
                }
            }
            Expression::Match(subject, arms) => {
                let subject = value_of!(self.expression(subject));
                self.arm(&subject, arms)
            }
            Expression::Block(block) => self.block(block),
            _ => None,
        }
    }

    /// What runs again.
    fn repetition(&mut self, expression: &Expression) -> Option<Outcome> {
        Some(Outcome::Value(match expression {
            Expression::While(condition, body) => {
                let outer = self.locals.len();
                loop {
                    let holds = value_of!(self.condition(condition)).truth()?;
                    let ended = if holds {
                        self.iteration(body)?
                    } else {
                        Some(Outcome::Value(Data::Unit))
                    };
                    self.locals.truncate(outer);
                    if ended.is_some() {
                        return ended;
                    }
                }
            }
            Expression::Loop(body) => loop {
                self.steps = self.steps.checked_sub(1)?;
                if let Some(ended) = self.iteration(body)? {
                    return Some(ended);
                }
            },
            Expression::For(pattern, iterable, body) => {
                if let Expression::Range(start, end, inclusive) = &**iterable {
                    let start = value_of!(self.expression(start));
                    let end = value_of!(self.expression(end));
                    return self.count(pattern, (start, end, *inclusive), body);
                }
                let Data::Array(parts) = value_of!(self.expression(iterable)) else {
                    return None;
                };
                for part in parts {
                    if let Some(ended) = self.pass(pattern, &part, body)? {
                        return Some(ended);
                    }
                }
                Data::Unit
            }
            _ => return None,
        }))
    }

    /// A value put together from parts.
    fn composite(&mut self, expression: &Expression) -> Option<Outcome> {
        Some(Outcome::Value(match expression {
            Expression::Record(shape, spelled, rest) => {
                let mut fields: Vec<(String, Data)> = Vec::new();
                for (name, value) in spelled {
                    fields.push((name.clone(), value_of!(self.expression(value))));
                }
                if let Some(rest) = rest {
                    let Data::Record(other, others) = value_of!(self.expression(rest)) else {
                        return None;
                    };
                    if other != *shape {
                        return None;
                    }
                    for (name, value) in others {
                        if !fields.iter().any(|(spelled, _)| *spelled == name) {
                            fields.push((name, value));
                        }
                    }
                }
                Data::Record(shape.clone(), fields)
            }
            Expression::Tuple(parts) if parts.is_empty() => Data::Unit,
            Expression::Tuple(parts) => {
                let mut found = Vec::new();
                for part in parts {
                    found.push(value_of!(self.expression(part)));
                }
                Data::Tuple(found)
            }
            Expression::Array(parts) => {
                if parts.len() > MAX_PARTS {
                    return None;
                }
                let mut found = Vec::new();
                for part in parts {
                    found.push(value_of!(self.expression(part)));
                }
                Data::Array(found)
            }
            Expression::Repeat(part, count) => {
                let part = value_of!(self.expression(part));
                let count = value_of!(self.expression(count)).index()?;
                (count <= MAX_PARTS && part.clones_by_part())
                    .then(|| Data::Array(vec![part; count]))?
            }
            // As the iterator that a method is called on.
            Expression::Range(start, end, inclusive) => {
                let start = value_of!(self.expression(start));
                let end = value_of!(self.expression(end));
                numbers(&start, &end, *inclusive)?
            }
            Expression::Variant(name, payload) => Data::Variant(
                name,
                match payload {
                    Some(payload) => Some(Box::new(value_of!(self.expression(payload)))),
                    None => None,
                },
            ),
            _ => return None,
        }))
    }

    /// A call.
    fn invocation(&mut self, expression: &Expression) -> Option<Outcome> {
        Some(Outcome::Value(match expression {
            Expression::Call(place, arguments) => {
                let mut found = Vec::new();
                for argument in arguments {
                    found.push(value_of!(self.expression(argument)));
                }
                let lent = arguments.iter().map(lent_place).collect::<Vec<_>>();
                self.at(*place, found, &lent)?
            }
            Expression::Lent(place) => {
                let path = self.path_to(place)?;
                self.at_place(&place.local, &path)?.clone()
            }
            Expression::Method(name, receiver, arguments, places, stands) => {
                let mut found = vec![value_of!(self.expression(receiver))];
                // On an iterator that a local holds it takes parts out of it.
                if lists::stops_early(name)
                    && matches!(found.first(), Some(Data::Array(_)))
                    && !matches!(**receiver, Expression::Method(..))
                {
                    return None;
                }
                let (closure, arguments) = match arguments.split_last() {
                    Some((closure @ (Expression::Closure(..) | Expression::Held(_)), before)) => {
                        (Some(closure), before)
                    }
                    _ => (None, arguments.as_slice()),
                };
                for argument in arguments {
                    found.push(value_of!(self.expression(argument)));
                }
                let place = match found.first()? {
                    Data::Record(shape, _) => places.iter().find(|(ty, _)| shape.ty() == ty),
                    _ if places.iter().any(|(ty, _)| ty.is_empty()) => return None,
                    _ => None,
                };
                match (place, closure) {
                    (Some(_), Some(_)) => return None,
                    (Some((_, place)), None) => {
                        // `T::new().take()`: nothing reads what is left there.
                        let made = matches!(
                            **receiver,
                            Expression::Call(..) | Expression::Record(..) | Expression::Constant(_)
                        );
                        let dropped = Place {
                            local: String::new(),
                            steps: Vec::new(),
                        };
                        let outer = self.locals.len();
                        self.locals.push((String::new(), Data::Unit));
                        let stands = stands.as_ref().or(made.then_some(&dropped));
                        let mut lent = vec![stands];
                        lent.extend(arguments.iter().map(lent_place));
                        let value = self.at((*place)?, found, &lent)?;
                        self.locals.truncate(outer);
                        value
                    }
                    // What the standard library would write is not read.
                    (None, _) if arguments.iter().any(|lent| lent_place(lent).is_some()) => {
                        return None;
                    }
                    (None, Some(closure)) => {
                        self.adapted(name, found.first()?, found.get(1..)?, closure)?
                    }
                    (None, None) => values::method(name, found.first()?, found.get(1..)?)?,
                }
            }
            Expression::Apply(closure, arguments) => {
                let mut found = Vec::new();
                for argument in arguments {
                    if lent_place(argument).is_some() {
                        return None;
                    }
                    found.push(value_of!(self.expression(argument)));
                }
                self.apply(closure, found)?
            }
            // An empty list has no part to take the type from.
            Expression::Total(op, ty, list) => {
                let Data::Array(parts) = value_of!(self.expression(list)) else {
                    return None;
                };
                let neutral = match (ty, parts.first()) {
                    // 0.0 or -0.0, by the version of the standard library.
                    (Type::Float(_), None) if *op != ArithOp::Mul => return None,
                    (Type::Float(_), _) | (_, Some(Data::Float(..))) => {
                        decimals::literal(if *op == ArithOp::Mul { 1.0 } else { -0.0 }, None)
                    }
                    _ => Data::Int(i128::from(*op == ArithOp::Mul), None),
                };
                let mut total = typed(ty, neutral)?;
                for part in &parts {
                    total = values::arithmetic(*op, &total, part, self.program.unlinked)?;
                }
                total
            }
            Expression::Change(place, method, arguments) => {
                let path = self.path_to(place)?;
                if let [closure @ (Expression::Closure(..) | Expression::Held(_))] =
                    arguments.as_slice()
                {
                    let Data::Array(parts) = self.at_place(&place.local, &path)?.clone() else {
                        return None;
                    };
                    let parts = self.rearranged(method, parts, closure)?;
                    *self.at_place(&place.local, &path)? = Data::Array(parts);
                    return Some(Outcome::Value(Data::Unit));
                }
                let mut found = Vec::new();
                for argument in arguments {
                    found.push(value_of!(self.expression(argument)));
                }
                lists::change(method, self.at_place(&place.local, &path)?, found)?
            }
            _ => return None,
        }))
    }

    /// What `closure` gives for `arguments`.
    pub(super) fn apply(&mut self, closure: &Expression, arguments: Vec<Data>) -> Option<Data> {
        let (parameters, body) = match closure {
            Expression::Closure(parameters, body) => (parameters, body),
            Expression::Held(closure) => return self.apply(closure, arguments),
            _ => return None,
        };
        if parameters.len() != arguments.len() {
            return None;
        }
        let outer = self.locals.len();
        for ((pattern, ty), argument) in parameters.iter().zip(arguments) {
            if !self.binds(pattern, &typed(ty, argument)?)? {
                return None;
            }
        }
        let outcome = self.expression(body);
        self.locals.truncate(outer);
        match outcome? {
            Outcome::Value(value) | Outcome::Return(value) => Some(value),
            Outcome::Break | Outcome::Continue => None,
        }
    }

    /// A condition, whose `let` patterns bind what follows them.
    fn condition(&mut self, condition: &Expression) -> Option<Outcome> {
        match condition {
            Expression::Matches(pattern, value) => {
                let value = value_of!(self.expression(value));
                Some(Outcome::Value(Data::Bool(self.binds(pattern, &value)?)))
            }
            other => self.expression(other),
        }
    }

    fn arm(&mut self, subject: &Data, arms: &[Arm]) -> Option<Outcome> {
        let outer = self.locals.len();
        for arm in arms {
            let mut taken = self.binds(&arm.pattern, subject)?;
            if taken && let Some(guard) = &arm.guard {
                taken = value_of!(self.expression(guard)).truth()?;
            }
            if taken {
                let outcome = self.expression(&arm.value);
                self.locals.truncate(outer);
                return outcome;
            }
            self.locals.truncate(outer);
        }
        None
    }

    fn count(
        &mut self,
        pattern: &Pattern,
        (start, end, inclusive): (Data, Data, bool),
        body: &Block,
    ) -> Option<Outcome> {
        let (Data::Int(from, from_type), Data::Int(to, to_type)) = (&start, &end) else {
            return None;
        };
        let ty = from_type.or(*to_type);
        let mut next = *from;
        while next < *to || inclusive && next == *to {
            self.steps = self.steps.checked_sub(1)?;
            if let Some(ended) = self.pass(pattern, &Data::Int(next, ty), body)? {
                return Some(ended);
            }
            next += 1;
        }
        Some(Outcome::Value(Data::Unit))
    }

    /// One pass of a `for`.
    fn pass(&mut self, pattern: &Pattern, part: &Data, body: &Block) -> Option<Option<Outcome>> {
        let outer = self.locals.len();
        if !self.binds(pattern, part)? {
            return None;
        }
        let ended = self.iteration(body)?;
        self.locals.truncate(outer);
        Some(ended)
    }

    /// One pass of a loop body: `Some(Some(..))` ends the loop with that
    /// outcome, `Some(None)` goes on.
    fn iteration(&mut self, body: &Block) -> Option<Option<Outcome>> {
        Some(match self.block(body)? {
            Outcome::Break => Some(Outcome::Value(Data::Unit)),
            Outcome::Return(value) => Some(Outcome::Return(value)),
            Outcome::Value(_) | Outcome::Continue => None,
        })
    }

    /// The part of a local that `path` names.
    fn at_place(&mut self, name: &str, path: &[PathStep<'_>]) -> Option<&mut Data> {
        let (_, mut place) = self
            .locals
            .iter_mut()
            .rfind(|(local, _)| local == name)
            .map(|(local, value)| (local, value))?;
        for step in path {
            place = part(place, step)?;
        }
        Some(place)
    }

    fn assign(
        &mut self,
        name: &str,
        path: &[PathStep<'_>],
        op: Option<ArithOp>,
        right: Data,
    ) -> Option<()> {
        let unlinked = self.program.unlinked;
        let place = self.at_place(name, path)?;
        let value = match op {
            Some(op) => values::arithmetic(op, place, &right, unlinked)?,
            None => right.in_place_of(place),
        };
        *place = value;
        Some(())
    }

    /// Whether `value` has the shape of `pattern`; if so its names are bound.
    fn binds(&mut self, pattern: &Pattern, value: &Data) -> Option<bool> {
        Some(match (pattern, value) {
            (Pattern::Any, _) => true,
            (Pattern::Name(name), value) => {
                self.locals.push((name.clone(), value.clone()));
                true
            }
            (Pattern::Range(low, high), Data::Char(character)) => {
                (*low..=*high).contains(&i128::from(u32::from(*character)))
            }
            (Pattern::Range(low, high), Data::Int(value, ty)) => {
                // A bound past the type wraps under `allow(overflowing_literals)`.
                for bound in [*low, *high] {
                    if !matches!(bound, i128::MIN | i128::MAX) {
                        values::fitting(bound, *ty, self.program.unlinked, bound < 0)?;
                    }
                }
                (*low..=*high).contains(value)
            }
            (Pattern::Exactly(expected), value) => expected.equals(value)?,
            // An alternative that matches in part has bound names already.
            (Pattern::Either(alternatives), value) => {
                for alternative in alternatives {
                    let outer = self.locals.len();
                    if self.binds(alternative, value)? {
                        return Some(true);
                    }
                    self.locals.truncate(outer);
                }
                false
            }
            (Pattern::Tuple(patterns), Data::Tuple(parts)) if patterns.len() == parts.len() => {
                for (pattern, part) in patterns.iter().zip(parts) {
                    if !self.binds(pattern, part)? {
                        return Some(false);
                    }
                }
                true
            }
            (Pattern::Record(name, patterns), Data::Record(shape, fields))
                if *name == shape.name =>
            {
                for (name, pattern) in patterns {
                    let (_, value) = fields.iter().find(|(field, _)| field == name)?;
                    if !self.binds(pattern, value)? {
                        return Some(false);
                    }
                }
                true
            }
            // Another variant of the enum.
            (Pattern::Record(name, _), Data::Record(shape, _))
                if name.split_once("::").map(|(ty, _)| ty) == shape.variant_of.as_deref()
                    && shape.variant_of.is_some() =>
            {
                false
            }
            (Pattern::Variant(name, pattern), Data::Variant(variant, payload)) => {
                match (name == variant, pattern, payload) {
                    (true, Some(pattern), Some(payload)) => self.binds(pattern, payload)?,
                    (true, None, None) => true,
                    (true, ..) => return None,
                    (false, ..) => false,
                }
            }
            _ => return None,
        })
    }
}

/// All that a call gives its caller.
fn result(value: Data, written: Vec<Data>) -> Data {
    if written.is_empty() {
        return value;
    }
    let mut parts = vec![value];
    parts.extend(written);
    Data::Tuple(parts)
}

fn lent_place(argument: &Expression) -> Option<&Place> {
    match argument {
        Expression::Lent(place) => Some(place),
        _ => None,
    }
}

enum PathStep<'e> {
    Field(&'e str),
    Index(usize),
}

/// The part of `whole` that `step` names.
fn part<'d>(whole: &'d mut Data, step: &PathStep<'_>) -> Option<&'d mut Data> {
    match (step, whole) {
        (PathStep::Field(field), whole) => whole.field_mut(field),
        (PathStep::Index(at), Data::Array(parts)) => parts.get_mut(*at),
        _ => None,
    }
}

/// `whole[start..end]`. A cut outside the whole or inside a character panics.
fn cut(whole: &Data, [start, end]: [Option<usize>; 2], inclusive: bool) -> Option<Data> {
    let start = start.unwrap_or(0);
    let until = |length: usize| match end {
        Some(end) if inclusive => end.checked_add(1),
        Some(end) => Some(end),
        None => Some(length),
    };
    match whole {
        Data::Array(parts) => {
            let parts = parts.get(start..until(parts.len())?)?;
            Some(Data::Array(parts.to_vec()))
        }
        Data::Text(text) => {
            let part = text.get(start..until(text.len())?)?;
            Some(Data::Text(part.to_string()))
        }
        _ => None,
    }
}

/// The integers from `start` to `end`.
fn numbers(start: &Data, end: &Data, inclusive: bool) -> Option<Data> {
    let (Data::Int(from, from_type), Data::Int(to, to_type)) = (start, end) else {
        return None;
    };
    let ty = from_type.or(*to_type);
    let end = if inclusive { to.checked_add(1)? } else { *to };
    if end.checked_sub(*from)? > i128::try_from(MAX_PARTS).ok()? {
        return None;
    }
    Some(Data::Array(
        (*from..end).map(|value| Data::Int(value, ty)).collect(),
    ))
}

/// `value` as a value of the declared type.
fn typed(ty: &Type, value: Data) -> Option<Data> {
    match (ty, &value) {
        (Type::Int(ty), Data::Int(number, known)) => {
            if known.is_some_and(|known| known != *ty) || !ty.holds(*number) {
                return None;
            }
            Some(Data::Int(*number, Some(*ty)))
        }
        (Type::List(ty), Data::Array(parts) | Data::Gathered(parts)) => {
            let parts = parts.iter().map(|part| typed(ty, part.clone()));
            Some(Data::Array(parts.collect::<Option<_>>()?))
        }
        (Type::Float(ty), Data::Float(number, known)) => decimals::held(*number, *known, Some(*ty)),
        (Type::Tuple(types), Data::Tuple(parts)) if types.len() == parts.len() => {
            let parts = types.iter().zip(parts);
            let parts = parts.map(|(ty, part)| typed(ty, part.clone()));
            Some(Data::Tuple(parts.collect::<Option<_>>()?))
        }
        (Type::Option(_), Data::Variant("None", _)) => Some(value),
        (Type::Option(ty), Data::Variant("Some", Some(payload))) => {
            Some(values::optional(Some(typed(ty, (**payload).clone())?)))
        }
        (Type::Result(parts), Data::Variant(variant @ ("Ok" | "Err"), Some(payload))) => {
            let [value, error] = &**parts;
            let ty = if *variant == "Ok" { value } else { error };
            let payload = typed(ty, (**payload).clone())?;
            Some(Data::Variant(variant, Some(Box::new(payload))))
        }
        // The first `None` or `Err` is the answer.
        (Type::Option(_) | Type::Result(_), Data::Gathered(parts)) => {
            let mut held = Vec::new();
            for part in parts {
                match part {
                    Data::Variant("Some" | "Ok", Some(payload)) => held.push((**payload).clone()),
                    Data::Variant("None" | "Err", _) => return typed(ty, part.clone()),
                    _ => return None,
                }
            }
            let variant = if matches!(ty, Type::Option(_)) {
                "Some"
            } else {
                "Ok"
            };
            typed(
                ty,
                Data::Variant(variant, Some(Box::new(Data::Gathered(held)))),
            )
        }
        (Type::Text, Data::Gathered(parts)) => lists::gathered_text(parts).map(Data::Text),
        (Type::Duration, Data::Duration(_))
        | (Type::Bool, Data::Bool(_))
        | (Type::Char, Data::Char(_))
        | (Type::Text, Data::Text(_)) => Some(value),
        (Type::Record(name), Data::Record(shape, _)) if shape.name == *name => Some(value),
        (Type::Enum(name), Data::Record(shape, _)) if shape.ty() == name => Some(value),
        (Type::Array(ty, length), Data::Array(parts)) if parts.len() == *length => {
            let parts = parts.iter().map(|part| typed(ty, part.clone()));
            Some(Data::Array(parts.collect::<Option<_>>()?))
        }
        (Type::Other | Type::Implementer(_), _) => value.settled().then_some(value),
        _ => None,
    }
}
