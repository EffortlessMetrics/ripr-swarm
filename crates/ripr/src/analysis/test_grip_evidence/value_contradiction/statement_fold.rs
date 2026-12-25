//! One owner version run statement by statement (#21486).
//!
//! The token fold evaluates a body that is one expression. A body with a
//! `let`, an assignment, an early `return` or a loop stopped it, so the two
//! versions of such an owner were never compared and a test on which both
//! agree kept its credit.
//!
//! This reads a free function whose parameters all have one primitive integer
//! type and whose result is that type or `bool`. Everything a run could do
//! that the source text does not decide is refused: a call, a method, a
//! macro, a cast, a reference, an attribute (it may remove the statement), a
//! name the function does not bind, a labelled or valued `break`, and an
//! input where the arithmetic may leave its type or divide by zero.
//!
//! The one integer type is what makes the answers exact. Rust converts no
//! integer implicitly, so a value linked to a parameter has the parameters'
//! type; a value linked to none (`let mut left = 3;`) defaults to `i32`. Each
//! arithmetic result must therefore fit both.

use super::{Value, declared_integer_range};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{
    self, ArithOp, BinaryOp, CmpOp, HasLoopBody, HasName, LogicOp, RangeItem, UnaryOp,
};

/// Expressions and statements one run may evaluate. A longer run gives no
/// answer: the comparison of two versions runs both at every input of a grid.
const MAX_STEPS: usize = 1_024;

/// How deep the read nests, so neither the read nor the run can overflow the
/// stack.
const MAX_DEPTH: usize = 48;

/// One function body as the statements the run evaluates.
pub(super) struct StatementBody {
    parameters: Vec<String>,
    /// The values the parameters' type holds.
    width: (i128, i128),
    returns_bool: bool,
    body: Block,
}

struct Block {
    statements: Vec<Statement>,
    tail: Option<Box<Expression>>,
}

enum Statement {
    Let(Option<String>, Expression),
    Expression(Expression),
}

enum Expression {
    Constant(Value),
    Local(String),
    Negate(Box<Expression>),
    Not(Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
    Compare(CmpOp, Box<Expression>, Box<Expression>),
    Arithmetic(ArithOp, Box<Expression>, Box<Expression>),
    Assign(String, Option<ArithOp>, Box<Expression>),
    If(Box<Expression>, Block, Option<Box<Expression>>),
    Match(Box<Expression>, Vec<Arm>),
    Block(Block),
    While(Box<Expression>, Block),
    Loop(Block),
    For {
        name: Option<String>,
        start: Box<Expression>,
        end: Box<Expression>,
        inclusive: bool,
        body: Block,
    },
    Return(Box<Expression>),
    Break,
    Continue,
}

struct Arm {
    /// The values the pattern takes, as closed ranges; `None` takes all.
    patterns: Option<Vec<(Value, Value)>>,
    guard: Option<Expression>,
    value: Expression,
}

/// What evaluating an expression did, when it is known.
enum Outcome {
    Value(Value),
    /// `()`: an assignment, a loop, a block without a tail.
    Unit,
    Return(Value),
    Break,
    Continue,
}

/// The expression's value, or the enclosing function's answer when the
/// expression left it first.
macro_rules! value_of {
    ($outcome:expr) => {
        match $outcome? {
            Outcome::Value(value) => value,
            Outcome::Unit => return None,
            leaves => return Some(leaves),
        }
    };
}

impl StatementBody {
    /// `None` for a body the token fold already reads and for every shape
    /// the module documentation refuses.
    pub(super) fn read(text: &str) -> Option<Self> {
        let parse = parse_clean_source_file(text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let nested = function.syntax().ancestors().skip(1).any(|ancestor| {
            ast::Impl::can_cast(ancestor.kind())
                || ast::Trait::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
        });
        let parameter_list = function.param_list()?;
        if nested
            || function.async_token().is_some()
            || function.gen_token().is_some()
            || parameter_list.self_param().is_some()
        {
            return None;
        }
        let mut parameters = Vec::new();
        let mut integer = None;
        for parameter in parameter_list.params() {
            let ty = parameter.ty()?.syntax().text().to_string();
            if *integer.get_or_insert_with(|| ty.clone()) != ty {
                return None;
            }
            parameters.push(bound_name(&parameter.pat()?)??);
        }
        let integer = integer?;
        let width = integer_width(&integer)?;
        let result = function.ret_type()?.ty()?.syntax().text().to_string();
        let returns_bool = result == "bool";
        if !returns_bool && result != integer {
            return None;
        }
        let block = function.body()?;
        let mut runs_statements = false;
        for node in block.syntax().descendants() {
            if ast::Attr::can_cast(node.kind()) {
                return None;
            }
            runs_statements |= ast::LetStmt::can_cast(node.kind())
                || ast::ReturnExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::LoopExpr::can_cast(node.kind())
                || ast::ForExpr::can_cast(node.kind())
                || ast::BinExpr::cast(node)
                    .is_some_and(|bin| matches!(bin.op_kind(), Some(BinaryOp::Assignment { .. })));
        }
        if !runs_statements {
            return None;
        }
        let body = Reader { integer, width }.block(&block, MAX_DEPTH)?;
        Some(Self {
            parameters,
            width,
            returns_bool,
            body,
        })
    }

    /// The function's result at `arguments`.
    pub(super) fn run(&self, arguments: &[i128]) -> Option<Value> {
        let (low, high) = self.width;
        if arguments.len() != self.parameters.len()
            || arguments.iter().any(|value| !(low..=high).contains(value))
        {
            return None;
        }
        let locals = self
            .parameters
            .iter()
            .cloned()
            .zip(arguments.iter().copied().map(Value::Int))
            .collect();
        let mut run = Run {
            locals,
            width: (
                low.max(i128::from(i32::MIN)),
                high.min(i128::from(i32::MAX)),
            ),
            steps: MAX_STEPS,
        };
        let value = match run.block(&self.body)? {
            Outcome::Value(value) | Outcome::Return(value) => value,
            Outcome::Unit | Outcome::Break | Outcome::Continue => return None,
        };
        (matches!(value, Value::Bool(_)) == self.returns_bool).then_some(value)
    }
}

/// The values of a primitive integer type. The size of `usize` and `isize`
/// depends on the target, so they are held to 32 bits.
fn integer_width(ty: &str) -> Option<(i128, i128)> {
    match ty {
        "usize" => declared_integer_range("u32"),
        "isize" => declared_integer_range("i32"),
        ty => declared_integer_range(ty),
    }
}

/// The local a pattern binds, `Some(None)` for `_`. Any other pattern is
/// `None`, as is a name that could be a constant.
fn bound_name(pattern: &ast::Pat) -> Option<Option<String>> {
    match pattern {
        ast::Pat::WildcardPat(_) => Some(None),
        ast::Pat::IdentPat(ident) if ident.pat().is_none() && ident.ref_token().is_none() => {
            let name = ident.name()?.text().to_string();
            name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                .then_some(Some(name))
        }
        _ => None,
    }
}

/// Turns the syntax into what the run evaluates, or refuses it.
struct Reader {
    /// The one integer type the function names.
    integer: String,
    width: (i128, i128),
}

impl Reader {
    fn block(&self, block: &ast::BlockExpr, depth: usize) -> Option<Block> {
        let depth = depth.checked_sub(1)?;
        if block.modifier().is_some() {
            return None;
        }
        let list = block.stmt_list()?;
        let statements = list
            .statements()
            .map(|statement| match statement {
                ast::Stmt::LetStmt(statement) => {
                    if statement.let_else().is_some() || !self.names_known_type(statement.ty()) {
                        return None;
                    }
                    let name = bound_name(&statement.pat()?)?;
                    let value = self.expression(&statement.initializer()?, depth)?;
                    Some(Statement::Let(name, value))
                }
                ast::Stmt::ExprStmt(statement) => self
                    .expression(&statement.expr()?, depth)
                    .map(Statement::Expression),
                ast::Stmt::Item(_) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let tail = match list.tail_expr() {
            Some(tail) => Some(Box::new(self.expression(&tail, depth)?)),
            None => None,
        };
        Some(Block { statements, tail })
    }

    fn names_known_type(&self, ty: Option<ast::Type>) -> bool {
        ty.is_none_or(|ty| {
            let ty = ty.syntax().text().to_string();
            ty == self.integer || ty == "bool"
        })
    }

    fn boxed(&self, expression: Option<ast::Expr>, depth: usize) -> Option<Box<Expression>> {
        self.expression(&expression?, depth).map(Box::new)
    }

    fn expression(&self, expression: &ast::Expr, depth: usize) -> Option<Expression> {
        let depth = depth.checked_sub(1)?;
        Some(match expression {
            ast::Expr::Literal(literal) => Expression::Constant(self.literal(literal)?),
            ast::Expr::PathExpr(path) => Expression::Local(local_name(path)?),
            ast::Expr::ParenExpr(inner) => self.expression(&inner.expr()?, depth)?,
            ast::Expr::PrefixExpr(prefix) => {
                let inner = self.boxed(prefix.expr(), depth)?;
                match prefix.op_kind()? {
                    UnaryOp::Neg => Expression::Negate(inner),
                    UnaryOp::Not => Expression::Not(inner),
                    UnaryOp::Deref => return None,
                }
            }
            ast::Expr::BinExpr(binary) => self.binary(binary, depth)?,
            ast::Expr::BlockExpr(block) => Expression::Block(self.block(block, depth)?),
            ast::Expr::IfExpr(branch) => {
                let otherwise = match branch.else_branch() {
                    Some(ast::ElseBranch::Block(block)) => {
                        Some(Box::new(Expression::Block(self.block(&block, depth)?)))
                    }
                    Some(ast::ElseBranch::IfExpr(next)) => {
                        Some(Box::new(self.expression(&next.into(), depth)?))
                    }
                    None => None,
                };
                Expression::If(
                    self.boxed(branch.condition(), depth)?,
                    self.block(&branch.then_branch()?, depth)?,
                    otherwise,
                )
            }
            ast::Expr::MatchExpr(matched) => Expression::Match(
                self.boxed(matched.expr(), depth)?,
                matched
                    .match_arm_list()?
                    .arms()
                    .map(|arm| self.arm(&arm, depth))
                    .collect::<Option<Vec<_>>>()?,
            ),
            ast::Expr::WhileExpr(repeated) if repeated.label().is_none() => Expression::While(
                self.boxed(repeated.condition(), depth)?,
                self.block(&repeated.loop_body()?, depth)?,
            ),
            ast::Expr::LoopExpr(repeated) if repeated.label().is_none() => {
                Expression::Loop(self.block(&repeated.loop_body()?, depth)?)
            }
            ast::Expr::ForExpr(repeated) if repeated.label().is_none() => {
                let range = range_of(repeated.iterable()?)?;
                Expression::For {
                    name: bound_name(&repeated.pat()?)?,
                    start: self.boxed(range.start(), depth)?,
                    end: self.boxed(range.end(), depth)?,
                    inclusive: range.op_kind()? == ast::RangeOp::Inclusive,
                    body: self.block(&repeated.loop_body()?, depth)?,
                }
            }
            ast::Expr::ReturnExpr(returned) => {
                Expression::Return(self.boxed(returned.expr(), depth)?)
            }
            ast::Expr::BreakExpr(left) if left.expr().is_none() && left.lifetime().is_none() => {
                Expression::Break
            }
            ast::Expr::ContinueExpr(next) if next.lifetime().is_none() => Expression::Continue,
            _ => return None,
        })
    }

    fn literal(&self, literal: &ast::Literal) -> Option<Value> {
        match literal.kind() {
            ast::LiteralKind::Bool(value) => Some(Value::Bool(value)),
            ast::LiteralKind::IntNumber(number)
                if number.suffix().is_none_or(|suffix| suffix == self.integer) =>
            {
                let value = i128::try_from(number.value().ok()?).ok()?;
                // `-128i8` spells 128, one past the type.
                (value <= self.width.1 + 1).then_some(Value::Int(value))
            }
            _ => None,
        }
    }

    fn binary(&self, binary: &ast::BinExpr, depth: usize) -> Option<Expression> {
        let right = self.boxed(binary.rhs(), depth)?;
        if let BinaryOp::Assignment { op } = binary.op_kind()? {
            let ast::Expr::PathExpr(target) = binary.lhs()? else {
                return None;
            };
            return Some(Expression::Assign(local_name(&target)?, op, right));
        }
        let left = self.boxed(binary.lhs(), depth)?;
        Some(match binary.op_kind()? {
            BinaryOp::LogicOp(LogicOp::And) => Expression::And(left, right),
            BinaryOp::LogicOp(LogicOp::Or) => Expression::Or(left, right),
            BinaryOp::CmpOp(op) => Expression::Compare(op, left, right),
            BinaryOp::ArithOp(op) => Expression::Arithmetic(op, left, right),
            BinaryOp::Assignment { .. } => return None,
        })
    }

    fn arm(&self, arm: &ast::MatchArm, depth: usize) -> Option<Arm> {
        let guard = match arm.guard() {
            Some(guard) => Some(self.expression(&guard.condition()?, depth)?),
            None => None,
        };
        let pattern = arm.pat()?;
        let patterns = match &pattern {
            ast::Pat::WildcardPat(_) => None,
            ast::Pat::OrPat(alternatives) => Some(
                alternatives
                    .pats()
                    .map(|pattern| self.pattern(&pattern))
                    .collect::<Option<Vec<_>>>()?,
            ),
            single => Some(vec![self.pattern(single)?]),
        };
        Some(Arm {
            patterns,
            guard,
            value: self.expression(&arm.expr()?, depth)?,
        })
    }

    fn pattern(&self, pattern: &ast::Pat) -> Option<(Value, Value)> {
        match pattern {
            ast::Pat::LiteralPat(literal) => {
                let value = self.literal(&literal.literal()?)?;
                let value = match (literal.minus_token().is_some(), value) {
                    (true, Value::Int(value)) => Value::Int(-value),
                    (true, Value::Bool(_)) => return None,
                    (false, value) => value,
                };
                Some((value, value))
            }
            ast::Pat::RangePat(range) => {
                let bound = |pattern: Option<ast::Pat>| {
                    let ast::Pat::LiteralPat(literal) = pattern? else {
                        return None;
                    };
                    match self.pattern(&ast::Pat::LiteralPat(literal))?.0 {
                        Value::Int(value) => Some(value),
                        Value::Bool(_) => None,
                    }
                };
                let low = match range.start() {
                    Some(start) => bound(Some(start))?,
                    None => self.width.0,
                };
                let high = match (range.end(), range.op_kind()?) {
                    (Some(end), ast::RangeOp::Inclusive) => bound(Some(end))?,
                    (Some(end), ast::RangeOp::Exclusive) => bound(Some(end))? - 1,
                    (None, _) => self.width.1,
                };
                Some((Value::Int(low), Value::Int(high)))
            }
            _ => None,
        }
    }
}

/// The one plain name `path` spells.
fn local_name(path: &ast::PathExpr) -> Option<String> {
    let name = path.path()?.as_single_name_ref()?;
    Some(name.text().to_string())
}

/// `a..b` or `a..=b`, in parentheses or not.
fn range_of(mut iterable: ast::Expr) -> Option<ast::RangeExpr> {
    loop {
        iterable = match iterable {
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            ast::Expr::RangeExpr(range) => return Some(range),
            _ => return None,
        };
    }
}

/// One run of a body.
struct Run {
    /// Every live local, the innermost last.
    locals: Vec<(String, Value)>,
    width: (i128, i128),
    steps: usize,
}

impl Run {
    fn block(&mut self, block: &Block) -> Option<Outcome> {
        let outer = self.locals.len();
        let outcome = self.statements(block);
        self.locals.truncate(outer);
        outcome
    }

    fn statements(&mut self, block: &Block) -> Option<Outcome> {
        for statement in &block.statements {
            match statement {
                Statement::Let(name, value) => {
                    let value = value_of!(self.expression(value));
                    if let Some(name) = name {
                        self.locals.push((name.clone(), value));
                    }
                }
                Statement::Expression(expression) => match self.expression(expression)? {
                    Outcome::Value(_) | Outcome::Unit => {}
                    leaves => return Some(leaves),
                },
            }
        }
        match &block.tail {
            Some(tail) => self.expression(tail),
            None => Some(Outcome::Unit),
        }
    }

    fn expression(&mut self, expression: &Expression) -> Option<Outcome> {
        self.steps = self.steps.checked_sub(1)?;
        Some(Outcome::Value(match expression {
            Expression::Constant(value) => *value,
            Expression::Local(name) => {
                let local = self.locals.iter().rfind(|(local, _)| local == name)?;
                local.1
            }
            Expression::Negate(inner) => {
                let value = integer(value_of!(self.expression(inner)))?;
                Value::Int(self.fitting(value.checked_neg()?)?)
            }
            // `!n` flips an integer's bits, which depends on its type.
            Expression::Not(inner) => Value::Bool(!truth(value_of!(self.expression(inner)))?),
            Expression::And(left, right) => {
                if !truth(value_of!(self.expression(left)))? {
                    return Some(Outcome::Value(Value::Bool(false)));
                }
                Value::Bool(truth(value_of!(self.expression(right)))?)
            }
            Expression::Or(left, right) => {
                if truth(value_of!(self.expression(left)))? {
                    return Some(Outcome::Value(Value::Bool(true)));
                }
                Value::Bool(truth(value_of!(self.expression(right)))?)
            }
            Expression::Compare(op, left, right) => {
                let left = value_of!(self.expression(left));
                let right = value_of!(self.expression(right));
                Value::Bool(compare(*op, left, right)?)
            }
            Expression::Arithmetic(op, left, right) => {
                let left = value_of!(self.expression(left));
                let right = value_of!(self.expression(right));
                self.arithmetic(*op, left, right)?
            }
            Expression::Assign(name, op, right) => {
                let right = value_of!(self.expression(right));
                let place = self.locals.iter().rposition(|(local, _)| local == name)?;
                let value = match op {
                    Some(op) => self.arithmetic(*op, self.locals.get(place)?.1, right)?,
                    None => right,
                };
                self.locals.get_mut(place)?.1 = value;
                return Some(Outcome::Unit);
            }
            Expression::If(condition, then, otherwise) => {
                if truth(value_of!(self.expression(condition)))? {
                    return self.block(then);
                }
                return match otherwise {
                    Some(otherwise) => self.expression(otherwise),
                    None => Some(Outcome::Unit),
                };
            }
            Expression::Match(subject, arms) => {
                let subject = value_of!(self.expression(subject));
                for arm in arms {
                    if !arm.takes(subject) {
                        continue;
                    }
                    if let Some(guard) = &arm.guard
                        && !truth(value_of!(self.expression(guard)))?
                    {
                        continue;
                    }
                    return self.expression(&arm.value);
                }
                return None;
            }
            Expression::Block(block) => return self.block(block),
            Expression::While(condition, body) => {
                while truth(value_of!(self.expression(condition)))? {
                    if let Some(ended) = self.iteration(body)? {
                        return Some(ended);
                    }
                }
                return Some(Outcome::Unit);
            }
            Expression::Loop(body) => loop {
                self.steps = self.steps.checked_sub(1)?;
                if let Some(ended) = self.iteration(body)? {
                    return Some(ended);
                }
            },
            Expression::For {
                name,
                start,
                end,
                inclusive,
                body,
            } => {
                let start = integer(value_of!(self.expression(start)))?;
                let end = integer(value_of!(self.expression(end)))?;
                let mut next = start;
                while next < end || (*inclusive && next == end) {
                    self.steps = self.steps.checked_sub(1)?;
                    let outer = self.locals.len();
                    if let Some(name) = name {
                        self.locals.push((name.clone(), Value::Int(next)));
                    }
                    let ended = self.iteration(body)?;
                    self.locals.truncate(outer);
                    if ended.is_some() {
                        return ended;
                    }
                    next += 1;
                }
                return Some(Outcome::Unit);
            }
            Expression::Return(value) => {
                return Some(Outcome::Return(value_of!(self.expression(value))));
            }
            Expression::Break => return Some(Outcome::Break),
            Expression::Continue => return Some(Outcome::Continue),
        }))
    }

    /// One pass of a loop body: `Some(Some(..))` ends the loop with that
    /// outcome, `Some(None)` goes on.
    fn iteration(&mut self, body: &Block) -> Option<Option<Outcome>> {
        Some(match self.block(body)? {
            Outcome::Break => Some(Outcome::Unit),
            Outcome::Return(value) => Some(Outcome::Return(value)),
            Outcome::Value(_) | Outcome::Unit | Outcome::Continue => None,
        })
    }

    fn arithmetic(&self, op: ArithOp, left: Value, right: Value) -> Option<Value> {
        let (left, right) = match (left, right) {
            (Value::Int(left), Value::Int(right)) => (left, right),
            (Value::Bool(left), Value::Bool(right)) => {
                return match op {
                    ArithOp::BitAnd => Some(Value::Bool(left & right)),
                    ArithOp::BitOr => Some(Value::Bool(left | right)),
                    ArithOp::BitXor => Some(Value::Bool(left ^ right)),
                    _ => None,
                };
            }
            _ => return None,
        };
        // Eight bits is the narrowest type a shifted value can have.
        let shift = || u32::try_from(right).ok().filter(|places| *places < 8);
        let value = match op {
            ArithOp::Add => left.checked_add(right)?,
            ArithOp::Sub => left.checked_sub(right)?,
            ArithOp::Mul => left.checked_mul(right)?,
            ArithOp::Div => left.checked_div(right)?,
            ArithOp::Rem => left.checked_rem(right)?,
            ArithOp::Shl => left.checked_shl(shift()?)?,
            ArithOp::Shr => left.checked_shr(shift()?)?,
            ArithOp::BitAnd => left & right,
            ArithOp::BitOr => left | right,
            ArithOp::BitXor => left ^ right,
        };
        self.fitting(value).map(Value::Int)
    }

    /// `value` when every type it can have holds it.
    fn fitting(&self, value: i128) -> Option<i128> {
        (self.width.0..=self.width.1)
            .contains(&value)
            .then_some(value)
    }
}

impl Arm {
    fn takes(&self, subject: Value) -> bool {
        self.patterns.as_ref().is_none_or(|patterns| {
            patterns.iter().any(|bounds| match (bounds, subject) {
                ((Value::Int(low), Value::Int(high)), Value::Int(value)) => {
                    (*low..=*high).contains(&value)
                }
                ((Value::Bool(taken), _), Value::Bool(value)) => *taken == value,
                _ => false,
            })
        })
    }
}

fn integer(value: Value) -> Option<i128> {
    match value {
        Value::Int(value) => Some(value),
        Value::Bool(_) => None,
    }
}

fn truth(value: Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(value),
        Value::Int(_) => None,
    }
}

fn compare(op: CmpOp, left: Value, right: Value) -> Option<bool> {
    let (left, right) = match (left, right) {
        (Value::Int(left), Value::Int(right)) => (left, right),
        (Value::Bool(left), Value::Bool(right)) => (i128::from(left), i128::from(right)),
        _ => return None,
    };
    Some(match op {
        CmpOp::Eq { negated } => (left == right) != negated,
        CmpOp::Ord { ordering, strict } => match (ordering, strict) {
            (ast::Ordering::Less, true) => left < right,
            (ast::Ordering::Less, false) => left <= right,
            (ast::Ordering::Greater, true) => left > right,
            (ast::Ordering::Greater, false) => left >= right,
        },
    })
}

#[cfg(test)]
mod tests;
