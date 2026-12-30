//! #20307: the owner's value on each version when it returns something the
//! integer fold does not hold: a string, a vector, an `Option`, a `Result` or
//! a struct.
//!
//! `assert_eq!(tiers(10).len(), 2)` passes on both versions of `if n >= 10 {
//! vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }`: the changed
//! comparison picks another branch, and both branches have two elements. To
//! see that, both returned values have to be read, so the body is run on the
//! call's arguments: `let NAME = EXPR;` statements, `if` statements that
//! return, a `match` on literals, writes to a local, a field or a `&mut`
//! parameter, and a tail whose taken branch is a value the evaluation reads.
//! Any other statement, and any name the body does not bind, leaves the
//! owner's value unread.

use super::agreement::{Seeds, combinations};
use super::float::Width;
use super::receiver::Shape;
use super::{
    BTreeMap, Operand, Reading, Scalar, Scope, Version, binary_value, integer, is_attributed,
    literal_value, parse_clean_source_file_memoized, parse_operand, shared_type,
};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{BinaryOp, HasArgList, HasGenericArgs, HasName},
};
use std::rc::Rc;

/// The owner's body on each version.
pub(super) struct BodyOwner {
    current: Body,
    baseline: Body,
}

/// One function's body, with what it declares.
pub(super) struct Body {
    receiver: Option<Lent>,
    parameters: Vec<(String, Lent, Declared)>,
    returned: Declared,
    block: ast::BlockExpr,
}

/// Whether a function may write the value it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lent {
    Read,
    /// `&mut`: the caller sees what the function writes.
    Written,
}

/// What a call leaves behind: the receiver, then each argument.
pub(super) struct Written {
    pub(super) receiver: Option<Operand>,
    pub(super) arguments: Vec<Operand>,
}

/// A type as its values are held: the integer type of a number inside it, and
/// the value `unwrap_or_default` gives for an `Option` that is `None`.
#[derive(Clone, Debug)]
pub(super) enum Declared {
    Scalar(Scalar),
    Float(Width),
    Text,
    Maybe(Box<Declared>),
    Outcome(Box<Declared>),
    List(Box<Declared>),
    /// A struct whose fields are read.
    Record(Rc<Shape>),
    Other,
}

/// How a block ends for the arguments it is run on.
enum Exit {
    Returned(Operand),
    Tail(Operand),
    /// It ends without a value.
    Through,
}

impl BodyOwner {
    pub(super) fn read(current: &str, baseline: &str, shape: Option<&Rc<Shape>>) -> Option<Self> {
        Some(Self {
            current: Body::read(current, shape)?,
            baseline: Body::read(baseline, shape)?,
        })
    }

    /// Whether the changed expression is a condition over the parameters that
    /// answers differently on the two versions for `arguments`.
    pub(super) fn condition_differs(
        &self,
        reading: &Reading<'_>,
        (before, after): &(ast::Expr, ast::Expr),
        arguments: Vec<Operand>,
    ) -> bool {
        let Some(names) = self.current.bound(None, arguments) else {
            return false;
        };
        let answer = |condition: &ast::Expr| match reading.eval(
            condition,
            Version::Current,
            Scope::Owner(&names),
            0,
        ) {
            Some(Operand::Bool(answer)) => Some(answer),
            _ => None,
        };
        answer(before)
            .zip(answer(after))
            .is_some_and(|(before, after)| before != after)
    }

    /// The value `version` returns for `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        self.of(version).at(reading, version, receiver, arguments)
    }

    pub(super) fn of(&self, version: Version) -> &Body {
        match version {
            Version::Current => &self.current,
            Version::Baseline => &self.baseline,
        }
    }
}

impl BodyOwner {
    /// Whether the versions take the same parameters and some input gives them
    /// two values. The inputs are the numbers and texts `seeds` spells, and
    /// their neighbors.
    pub(super) fn separates(&self, reading: &Reading<'_>, seeds: &Seeds) -> bool {
        // A method's receiver is tried like a first argument.
        let is_method = self.current.receiver.is_some();
        let receivers = is_method.then(|| {
            reading
                .receiver
                .as_ref()
                .map(|of| of.shape().samples(seeds))
        });
        let parameters = self
            .current
            .parameters
            .iter()
            .map(|(_, _, declared)| Some(declared.samples(seeds)));
        let choices: Option<Vec<Vec<Operand>>> = receivers
            .into_iter()
            .chain(parameters)
            .map(|of| of.filter(|of| !of.is_empty()))
            .collect();
        choices.is_some_and(|choices| {
            combinations(&choices).any(|mut arguments| {
                let receiver = is_method.then(|| arguments.remove(0));
                let leaves = |version| {
                    let body = self.of(version);
                    let (receiver, arguments) = (receiver.clone(), arguments.clone());
                    if !body.writes_any() {
                        return Some(vec![body.at(reading, version, receiver, arguments)?]);
                    }
                    let written = body.written(reading, version, receiver, arguments)?;
                    Some(
                        written
                            .receiver
                            .into_iter()
                            .chain(written.arguments)
                            .collect(),
                    )
                };
                leaves(Version::Current)
                    .zip(leaves(Version::Baseline))
                    .is_some_and(|(changed, unchanged): (Vec<_>, Vec<_>)| {
                        changed.len() == unchanged.len()
                            && changed
                                .iter()
                                .zip(&unchanged)
                                .any(|(changed, unchanged)| !changed.same(unchanged))
                    })
            })
        })
    }

    /// Whether the current version writes a value its caller sees.
    pub(super) fn writes_any(&self) -> bool {
        self.current.writes_any()
    }
}

impl Body {
    /// The value the body returns, run on `receiver` and `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        // A caller of this one does not see what the call writes.
        if self.writes_any() {
            return None;
        }
        let mut names = self.bound(receiver, arguments)?;
        match run(reading, version, &self.block, &mut names)? {
            Exit::Returned(value) | Exit::Tail(value) => self.returned.hold(value),
            Exit::Through => None,
        }
    }

    /// #20986: what a call on `receiver` and `arguments` leaves in them. `None`
    /// when the body holds a statement that is not read.
    pub(super) fn written(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Written> {
        let mut names = self.bound(receiver, arguments)?;
        run(reading, version, &self.block, &mut names)?;
        Some(Written {
            receiver: names.remove("self"),
            arguments: self
                .parameters
                .iter()
                .map(|(name, _, declared)| declared.hold(names.remove(name)?))
                .collect::<Option<_>>()?,
        })
    }

    /// Whether the caller sees anything the function writes.
    pub(super) fn writes_any(&self) -> bool {
        self.receiver == Some(Lent::Written)
            || self
                .parameters
                .iter()
                .any(|(_, lent, _)| *lent == Lent::Written)
    }

    /// Whether the caller sees what the function writes to the parameter at
    /// `position`, or to `self`.
    pub(super) fn writes(&self, position: Option<usize>) -> bool {
        let lent = match position {
            None => self.receiver,
            Some(position) => self.parameters.get(position).map(|(_, lent, _)| *lent),
        };
        lent == Some(Lent::Written)
    }

    /// The type of the parameter at `position`.
    pub(super) fn parameter(&self, position: usize) -> Option<&Declared> {
        self.parameters
            .get(position)
            .map(|(_, _, declared)| declared)
    }

    fn bound(
        &self,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<BTreeMap<String, Operand>> {
        if arguments.len() != self.parameters.len() || receiver.is_some() != self.receiver.is_some()
        {
            return None;
        }
        let mut names = BTreeMap::new();
        names.extend(receiver.map(|receiver| (String::from("self"), receiver)));
        for ((name, _, declared), argument) in self.parameters.iter().zip(arguments) {
            // Only these are certain to hold the argument's value as the call
            // spells it.
            if !declared.is_typed() {
                return None;
            }
            names.insert(name.clone(), declared.hold(argument)?);
        }
        Some(names)
    }

    /// `shape` is the struct whose fields are read, if any.
    pub(super) fn read(function_text: &str, shape: Option<&Rc<Shape>>) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(function_text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        // An attribute in the body can remove a statement or a branch.
        if function
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| attribute.syntax().parent().as_ref() != Some(function.syntax()))
        {
            return None;
        }
        let list = function.param_list()?;
        let receiver = list.self_param();
        if receiver
            .as_ref()
            .is_some_and(|receiver| receiver.ty().is_some())
            || function.async_token().is_some()
        {
            return None;
        }
        let parameters = list
            .params()
            .map(|param| {
                let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                    return None;
                };
                let name = plain_binding(&pattern)?;
                let ty = param.ty()?;
                let shape = shape.filter(|shape| shape.is_of(&ty));
                let (lent, declared) = match ty {
                    ast::Type::RefType(reference) if reference.mut_token().is_some() => {
                        (Lent::Written, Declared::read(&reference.ty()?))
                    }
                    ty => (Lent::Read, Declared::read(&ty)),
                };
                let declared = shape.map_or(declared, |shape| Declared::Record(Rc::clone(shape)));
                Some((name, lent, declared))
            })
            .collect::<Option<Vec<_>>>()?;
        let block = function.body()?;
        let written = parameters
            .iter()
            .filter(|(_, lent, _)| *lent == Lent::Written)
            .map(|(name, ..)| name.as_str())
            .chain(["self"]);
        if keeps_a_reference(&block, &written.collect::<Vec<_>>()) {
            return None;
        }
        Some(Self {
            receiver: receiver.map(|receiver| {
                if receiver.amp_token().is_some() && receiver.mut_token().is_some() {
                    Lent::Written
                } else {
                    Lent::Read
                }
            }),
            parameters,
            returned: match function.ret_type() {
                Some(returned) => Declared::read(&returned.ty()?),
                None => Declared::Other,
            },
            block,
        })
    }
}

/// Whether a `let` of `block` may hold a reference to one of `lent`: a write
/// through it would change a value under another name.
fn keeps_a_reference(block: &ast::BlockExpr, lent: &[&str]) -> bool {
    block
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter_map(|binding| binding.initializer())
        .flat_map(|value| value.syntax().descendants().filter_map(ast::PathExpr::cast))
        .filter(|path| lent.contains(&path.syntax().text().to_string().as_str()))
        .any(|path| {
            path.syntax().parent().is_none_or(|around| {
                !(ast::FieldExpr::can_cast(around.kind())
                    || ast::IndexExpr::can_cast(around.kind())
                    || ast::MethodCallExpr::can_cast(around.kind())
                    || ast::PrefixExpr::can_cast(around.kind()))
            })
        })
}

/// The name a plain pattern binds.
fn plain_binding(pattern: &ast::IdentPat) -> Option<String> {
    if pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    Some(pattern.name()?.text().to_string())
}

impl Declared {
    /// Whether a value of this type is certain to be the one its literal
    /// spells: a number or a text, or a list of them.
    pub(super) fn is_typed(&self) -> bool {
        match self {
            Self::Scalar(_) | Self::Float(_) | Self::Text | Self::Record(_) => true,
            Self::List(element) => {
                matches!(**element, Self::Scalar(_) | Self::Float(_) | Self::Text)
            }
            Self::Maybe(_) | Self::Outcome(_) | Self::Other => false,
        }
    }

    pub(super) fn read(ty: &ast::Type) -> Self {
        let text = ty.syntax().text().to_string();
        if let Some(scalar) = Scalar::named(&text) {
            return Self::Scalar(scalar);
        }
        if let Some(width) = Width::named(&text) {
            return Self::Float(width);
        }
        match ty {
            ast::Type::RefType(reference) if reference.mut_token().is_none() => {
                match reference.ty() {
                    Some(inner) if inner.syntax().text() == "str" => Self::Text,
                    Some(ast::Type::SliceType(slice)) => match slice.ty() {
                        Some(element) => Self::List(Box::new(Self::read(&element))),
                        None => Self::Other,
                    },
                    _ => Self::Other,
                }
            }
            ast::Type::PathType(path) => {
                let Some(segment) = path.path().and_then(|path| path.segment()) else {
                    return Self::Other;
                };
                let name = segment.name_ref().map(|name| name.text().to_string());
                let payload = || {
                    let argument = segment.generic_arg_list()?.generic_args().next()?;
                    let ast::GenericArg::TypeArg(argument) = argument else {
                        return None;
                    };
                    Some(Box::new(Self::read(&argument.ty()?)))
                };
                match (name.as_deref(), payload()) {
                    (Some("String"), None) => Self::Text,
                    (Some("Option"), Some(payload)) => Self::Maybe(payload),
                    (Some("Result"), Some(payload)) => Self::Outcome(payload),
                    (Some("Vec"), Some(payload)) => Self::List(payload),
                    _ => Self::Other,
                }
            }
            _ => Self::Other,
        }
    }

    /// `value` as this type holds it. `None` when a number does not fit.
    pub(super) fn hold(&self, value: Operand) -> Option<Operand> {
        Some(match (self, value) {
            (Self::Scalar(Scalar::Int(ty)), Operand::Int { value, ty: given }) => {
                integer(value, shared_type(given, Some(ty))?)?
            }
            (Self::Scalar(Scalar::Bool), value @ Operand::Bool(_))
            | (Self::Text, value @ Operand::Text(_)) => value,
            (Self::Float(width), Operand::Float(value)) => Operand::Float(value.held(*width)?),
            (Self::Record(shape), value) => shape.hold(value)?,
            (Self::Scalar(_) | Self::Float(_) | Self::Text, _) => return None,
            (Self::Maybe(payload), Operand::Maybe(None)) => match payload.default_value() {
                Some(default) => Operand::Empty(Box::new(default)),
                None => Operand::Maybe(None),
            },
            (Self::Maybe(payload), Operand::Maybe(Some(value))) => {
                Operand::Maybe(Some(Box::new(payload.hold(*value)?)))
            }
            (Self::Outcome(payload), Operand::Outcome(Ok(value))) => {
                Operand::Outcome(Ok(Box::new(payload.hold(*value)?)))
            }
            (Self::List(element), Operand::Vector(values) | Operand::List(values)) => {
                Operand::Vector(
                    values
                        .into_iter()
                        .map(|value| element.hold(value))
                        .collect::<Option<_>>()?,
                )
            }
            (_, value) => value,
        })
    }

    /// Values of this type to try an owner on.
    pub(super) fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        match self {
            Self::Scalar(Scalar::Int(_)) => seeds
                .numbers
                .iter()
                .filter_map(|value| self.hold(integer(*value, None)?))
                .collect(),
            Self::Scalar(Scalar::Bool) => vec![Operand::Bool(false), Operand::Bool(true)],
            Self::Float(width) => seeds.floats(*width),
            Self::Text => seeds.texts.iter().cloned().map(Operand::Text).collect(),
            Self::List(element) => {
                let elements = element.samples(seeds);
                let runs = (1..=3).flat_map(|length| elements.windows(length));
                std::iter::once(Vec::new())
                    .chain(runs.map(<[Operand]>::to_vec))
                    .map(Operand::Vector)
                    .collect()
            }
            Self::Record(shape) => shape.samples(seeds),
            Self::Maybe(_) | Self::Outcome(_) | Self::Other => Vec::new(),
        }
    }

    /// `before`, a place the function writes through, as `after` leaves it.
    pub(super) fn updated(&self, before: Operand, after: Operand) -> Option<Operand> {
        match self {
            Self::Record(shape) => shape.updated(before, after),
            _ => Some(after),
        }
    }

    fn default_value(&self) -> Option<Operand> {
        match self {
            Self::Scalar(Scalar::Int(ty)) => integer(0, Some(ty)),
            Self::Scalar(Scalar::Bool) => Some(Operand::Bool(false)),
            Self::Text => Some(Operand::Text(String::new())),
            Self::List(_) => Some(Operand::Vector(Vec::new())),
            Self::Float(_) | Self::Maybe(_) | Self::Outcome(_) | Self::Record(_) | Self::Other => {
                None
            }
        }
    }
}

/// Run a block on the values in `names`, and leave in them what it writes. A
/// name the block binds itself is gone after it.
fn run(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    let mut hidden = Vec::new();
    let exit = run_statements(reading, version, block, names, &mut hidden)?;
    for (name, outer) in hidden.into_iter().rev() {
        match outer {
            Some(outer) => names.insert(name, outer),
            None => names.remove(&name),
        };
    }
    Some(exit)
}

fn run_statements(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &mut BTreeMap<String, Operand>,
    hidden: &mut Vec<(String, Option<Operand>)>,
) -> Option<Exit> {
    if block.modifier().is_some() {
        return None;
    }
    let statements = block.stmt_list()?;
    for statement in statements.statements() {
        if is_attributed(statement.syntax()) {
            return None;
        }
        match statement {
            ast::Stmt::LetStmt(binding) => {
                let ast::Pat::IdentPat(pattern) = binding.pat()? else {
                    return None;
                };
                if binding.let_else().is_some() {
                    return None;
                }
                let value =
                    reading.eval(&binding.initializer()?, version, Scope::Owner(names), 0)?;
                let value = match binding.ty() {
                    Some(ty) => Declared::read(&ty).hold(value)?,
                    None => value,
                };
                let name = plain_binding(&pattern)?;
                hidden.push((name.clone(), names.insert(name, value)));
            }
            ast::Stmt::ExprStmt(statement) => {
                match end(reading, version, &statement.expr()?, names)? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Tail(_) | Exit::Through => {}
                }
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    match statements.tail_expr() {
        Some(tail) => end(reading, version, &tail, names),
        None => Some(Exit::Through),
    }
}

/// How one statement or tail expression ends.
fn end(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    if let Some(written) = write(reading, version, expr, names) {
        return written.then_some(Exit::Through);
    }
    let eval = |expr: &ast::Expr, names: &BTreeMap<String, Operand>| {
        reading.eval(expr, version, Scope::Owner(names), 0)
    };
    match expr {
        ast::Expr::ReturnExpr(returned) => Some(Exit::Returned(eval(&returned.expr()?, names)?)),
        ast::Expr::BlockExpr(block) => run(reading, version, block, names),
        ast::Expr::IfExpr(branch) => {
            let Operand::Bool(taken) = eval(&branch.condition()?, names)? else {
                return None;
            };
            if taken {
                return run(reading, version, &branch.then_branch()?, names);
            }
            match branch.else_branch() {
                None => Some(Exit::Through),
                Some(ast::ElseBranch::Block(block)) => run(reading, version, &block, names),
                Some(ast::ElseBranch::IfExpr(nested)) => {
                    end(reading, version, &ast::Expr::IfExpr(nested), names)
                }
            }
        }
        ast::Expr::MatchExpr(choice) => {
            let value = eval(&choice.expr()?, names)?;
            for arm in choice.match_arm_list()?.arms() {
                let pattern = arm.pat()?;
                // #21014: `x if x > 5` binds the whole value.
                let bound = match &pattern {
                    ast::Pat::IdentPat(pattern) => Some(bound_whole(pattern)?),
                    _ => None,
                };
                if bound.is_none() && !pattern_takes(&pattern, &value)? {
                    continue;
                }
                let mut inner = names.clone();
                if let Some(name) = &bound {
                    inner.insert(name.clone(), value.clone());
                }
                if let Some(guard) = arm.guard() {
                    match eval(&guard.condition()?, &inner)? {
                        Operand::Bool(true) => {}
                        Operand::Bool(false) => continue,
                        _ => return None,
                    }
                }
                let Some(name) = bound else {
                    return end(reading, version, &arm.expr()?, names);
                };
                let exit = end(reading, version, &arm.expr()?, &mut inner)?;
                // What the arm writes stays, the name it binds does not.
                let outer = names.get(&name).cloned();
                *names = inner;
                match outer {
                    Some(outer) => names.insert(name, outer),
                    None => names.remove(&name),
                };
                return Some(exit);
            }
            None
        }
        other => eval(other, names).map(Exit::Tail),
    }
}

/// #20986: run `expr` when it writes: `x = ..`, `self.k += ..`, `*count -= ..`,
/// `v.push(..)`, `text.push_str(..)` or `v.clear()`. The outer `None` when it is
/// no write, `Some(false)` when it is one that is not read.
fn write(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<bool> {
    let eval = |expr: Option<ast::Expr>, names: &BTreeMap<String, Operand>| {
        reading.eval(&expr?, version, Scope::Owner(names), 0)
    };
    let (place, value) = match expr {
        ast::Expr::BinExpr(assignment) => {
            let BinaryOp::Assignment { op } = assignment.op_kind()? else {
                return None;
            };
            let read = || {
                let place = assignment.lhs()?;
                let given = eval(assignment.rhs(), names)?;
                let held = held_at(&place, names)?.clone();
                let value = match op {
                    Some(op) => binary_value(BinaryOp::ArithOp(op), held.clone(), given)?,
                    None => given,
                };
                Some((place, typed_like(&held, value)?))
            };
            let Some(read) = read() else {
                return Some(false);
            };
            read
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            if !matches!(method.as_str(), "push" | "push_str" | "clear") {
                return None;
            }
            let read = || {
                let place = call.receiver()?;
                let mut arguments = call.arg_list()?.args();
                let argument = arguments.next();
                let value = match (method.as_str(), held_at(&place, names)?.clone(), argument) {
                    ("push", Operand::Vector(mut values), Some(value)) => {
                        values.push(eval(Some(value), names)?);
                        Operand::Vector(values)
                    }
                    ("push" | "push_str", Operand::Text(text), Some(value)) => {
                        let Operand::Text(more) = eval(Some(value), names)? else {
                            return None;
                        };
                        Operand::Text(text + &more)
                    }
                    ("clear", Operand::Vector(_), None) => Operand::Vector(Vec::new()),
                    ("clear", Operand::Text(_), None) => Operand::Text(String::new()),
                    _ => return None,
                };
                Some((place, value))
            };
            let Some(read) = read() else {
                return Some(false);
            };
            read
        }
        _ => return None,
    };
    Some(place_in(&place, names).map(|held| *held = value).is_some())
}

/// `value` in a place that holds `held`: a number keeps the place's type.
fn typed_like(held: &Operand, value: Operand) -> Option<Operand> {
    match (held, value) {
        (Operand::Int { ty, .. }, Operand::Int { value, ty: given }) => {
            integer(value, shared_type(*ty, given)?)
        }
        (Operand::Int { .. }, _) => None,
        (_, value) => Some(value),
    }
}

/// The names from the outside in of `total`, `*total` or `self.total`.
fn place_names(place: &ast::Expr) -> Option<(String, Vec<String>)> {
    match place {
        ast::Expr::PathExpr(_) => Some((super::plain_name(place)?, Vec::new())),
        ast::Expr::ParenExpr(paren) => place_names(&paren.expr()?),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
            place_names(&prefix.expr()?)
        }
        ast::Expr::FieldExpr(field) => {
            let (name, mut fields) = place_names(&field.expr()?)?;
            fields.push(field.name_ref()?.text().to_string());
            Some((name, fields))
        }
        _ => None,
    }
}

fn held_at<'a>(place: &ast::Expr, names: &'a BTreeMap<String, Operand>) -> Option<&'a Operand> {
    let (name, fields) = place_names(place)?;
    let mut held = names.get(&name)?;
    for field in &fields {
        let Operand::Record(_, inner) = held else {
            return None;
        };
        held = inner.get(field)?;
    }
    Some(held)
}

fn place_in<'a>(
    place: &ast::Expr,
    names: &'a mut BTreeMap<String, Operand>,
) -> Option<&'a mut Operand> {
    let (name, fields) = place_names(place)?;
    let mut held = names.get_mut(&name)?;
    for field in &fields {
        let Operand::Record(_, inner) = held else {
            return None;
        };
        held = inner.get_mut(field)?;
    }
    Some(held)
}

/// The name of an arm's pattern that takes every value. A name that may be a
/// constant or a variant (`LIMIT`, `None`) takes one.
fn bound_whole(pattern: &ast::IdentPat) -> Option<String> {
    plain_binding(pattern).filter(|name| name.starts_with(|first: char| first.is_ascii_lowercase()))
}

/// Whether a pattern of literals, `|`, `_`, `None`, `Some(..)`, `Ok(..)` and
/// `Err(..)` takes `value`. `None` for any other pattern: a name binds, or is a
/// constant.
pub(super) fn pattern_takes(pattern: &ast::Pat, value: &Operand) -> Option<bool> {
    match pattern {
        ast::Pat::WildcardPat(_) => Some(true),
        ast::Pat::LiteralPat(pattern) => {
            let literal = literal_value(&pattern.literal()?)?;
            pattern.minus_token().is_none().then(|| literal.same(value))
        }
        ast::Pat::OrPat(choices) => {
            for choice in choices.pats() {
                if pattern_takes(&choice, value)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        ast::Pat::IdentPat(pattern) if pattern.syntax().text() == "None" => match value {
            Operand::Maybe(held) => Some(held.is_none()),
            Operand::Empty(_) => Some(true),
            _ => None,
        },
        ast::Pat::TupleStructPat(pattern) => {
            let (field, held) = payload(pattern, value)?;
            held.map_or(Some(false), |held| pattern_takes(&field, held))
        }
        _ => None,
    }
}

/// The name `n` that `Some(n)`, `Ok(n)` or `Err(n)` binds, with the value it
/// takes from `value`. `None` when the pattern binds no name or takes no value.
pub(super) fn bound_payload(pattern: &ast::Pat, value: &Operand) -> Option<(String, Operand)> {
    let ast::Pat::TupleStructPat(pattern) = pattern else {
        return None;
    };
    let (ast::Pat::IdentPat(name), Some(held)) = payload(pattern, value)? else {
        return None;
    };
    Some((bound_whole(&name)?, held.clone()))
}

/// The one field of `Some(..)`, `Ok(..)` or `Err(..)`, with what `value` holds
/// there. The outer `None` for any other pattern or value.
fn payload<'a>(
    pattern: &ast::TupleStructPat,
    value: &'a Operand,
) -> Option<(ast::Pat, Option<&'a Operand>)> {
    let mut fields = pattern.fields();
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return None;
    };
    let held = match (pattern.path()?.syntax().text().to_string().as_str(), value) {
        ("Some", Operand::Maybe(held)) => held.as_deref(),
        ("Some", Operand::Empty(_)) => None,
        ("Ok", Operand::Outcome(held)) => held.as_deref().ok(),
        ("Err", Operand::Outcome(held)) => held.as_ref().err().map(AsRef::as_ref),
        _ => return None,
    };
    Some((field, held))
}

/// The value of an expression only a returned value, or a test of one, spells:
/// `None`, `Error::Empty`, `'a'`, `&"a"`, `vec!["a", "b"]`, `Size { w: 1 }`. The outer `None`
/// when `expr` is not one of these.
pub(super) fn standard_value(
    expr: &ast::Expr,
    eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>,
) -> Option<Option<Operand>> {
    match expr {
        ast::Expr::RefExpr(reference) if reference.mut_token().is_none() => {
            Some(eval(reference.expr()))
        }
        ast::Expr::PathExpr(path) => {
            let text = path.syntax().text().to_string();
            if text == "None" {
                Some(Some(Operand::Maybe(None)))
            } else if text.contains("::") && !text.contains('<') {
                // A constant or a unit variant: one value wherever it is
                // spelled the same way.
                Some(Some(limit(&text).unwrap_or(Operand::Path(text))))
            } else {
                None
            }
        }
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Char(value) => {
                Some(value.value().ok().map(|value| Operand::Text(value.into())))
            }
            _ => Some(literal_value(literal)),
        },
        // #20934: `Version { major, minor: 4 }`. `..base` takes fields the
        // literal does not spell, and `Self` is a different type in each `impl`.
        ast::Expr::RecordExpr(record) => {
            let name = record.path()?.syntax().text().to_string();
            let list = record.record_expr_field_list()?;
            if name == "Self" || list.dotdot_token().is_some() {
                return Some(None);
            }
            let fields = list
                .fields()
                .map(|field| {
                    let name = field.field_name()?.text().to_string();
                    Some((name, eval(field.expr())?))
                })
                .collect::<Option<BTreeMap<_, _>>>()
                // Text that names a field twice is no version of the owner.
                .filter(|fields| fields.len() == list.fields().count());
            Some(fields.map(|fields| Operand::Record(name, fields)))
        }
        ast::Expr::MacroExpr(invocation) => {
            let call = invocation.macro_call()?;
            if call.path()?.syntax().text() == "format" {
                let arguments = call.token_tree()?.syntax().text().to_string();
                return Some(formatted(&arguments, eval));
            }
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let elements =
                parse_operand(&bracketed(&call.token_tree()?.syntax().text().to_string())?)?;
            Some(match eval(Some(elements)) {
                Some(Operand::List(values)) => Some(Operand::Vector(values)),
                _ => None,
            })
        }
        _ => None,
    }
}

/// #21014: the value of `u64::MAX` or `i32::MIN`.
fn limit(path: &str) -> Option<Operand> {
    let (ty, name) = path.split_once("::")?;
    let Scalar::Int(ty) = Scalar::named(ty)? else {
        return None;
    };
    let (low, high) = super::exact_range(Some(ty))?;
    match name {
        "MIN" => integer(low, Some(ty)),
        "MAX" => integer(high, Some(ty)),
        _ => None,
    }
}

/// The text of `format!("v{} {name}", n + 2)`. `{}` and `{name}` are read, and
/// `{:?}` of an integer or a `bool`, which prints the same. A width, a precision
/// and `{:?}` of another value leave the text unread.
fn formatted(tokens: &str, eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>) -> Option<Operand> {
    let ast::Expr::ArrayExpr(array) = parse_operand(&bracketed(tokens)?)? else {
        return None;
    };
    let ast::ArrayExprKind::ElementList(mut arguments) = array.kind() else {
        return None;
    };
    let Some(ast::Expr::Literal(template)) = arguments.next() else {
        return None;
    };
    let ast::LiteralKind::String(template) = template.kind() else {
        return None;
    };
    let template = template.value().ok()?.into_owned();
    let mut text = String::new();
    let mut rest = template.as_str();
    while let Some(at) = rest.find(['{', '}']) {
        text.push_str(rest.get(..at)?);
        rest = rest.get(at..)?;
        if let Some(after) = rest.strip_prefix("{{") {
            text.push('{');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("}}") {
            text.push('}');
            rest = after;
        } else {
            let (name, after) = rest.strip_prefix('{')?.split_once('}')?;
            let (name, debug) = match name.strip_suffix(":?") {
                Some(name) => (name, true),
                None => (name, false),
            };
            let value = if name.is_empty() {
                arguments.next()
            } else {
                parse_operand(name).filter(|name| super::plain_name(name).is_some())
            };
            let value = eval(value)?;
            if debug && !matches!(value, Operand::Int { .. } | Operand::Bool(_)) {
                return None;
            }
            text.push_str(&displayed(&value)?);
            rest = after;
        }
    }
    text.push_str(rest);
    arguments.next().is_none().then_some(Operand::Text(text))
}

/// What `{}` prints for a value.
fn displayed(value: &Operand) -> Option<String> {
    match value {
        Operand::Int { value, .. } => Some(value.to_string()),
        Operand::Bool(value) => Some(value.to_string()),
        Operand::Float(value) => value.display(),
        Operand::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// `Meters(4)` or `Shape::Circle(4)`: a call of a name spelled as a type or a
/// variant builds a value of its arguments.
pub(super) fn tuple_struct(call: &ast::CallExpr, arguments: Vec<Operand>) -> Option<Operand> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.syntax().text().to_string();
    let name = path.rsplit("::").next()?;
    if arguments.is_empty()
        || path.contains('<')
        || name == "Self"
        || !name.starts_with(|first: char| first.is_ascii_uppercase())
    {
        return None;
    }
    let fields = arguments
        .into_iter()
        .enumerate()
        .map(|(position, value)| (position.to_string(), value))
        .collect();
    Some(Operand::Record(path, fields))
}

/// A closure of one named argument, `|n| n + 2`, in the scope it is written in.
pub(super) struct OneArgument<'a> {
    name: String,
    body: ast::Expr,
    names: &'a BTreeMap<String, Operand>,
}

/// Reads an expression with the given names in scope.
type Eval<'a> = dyn Fn(&ast::Expr, &BTreeMap<String, Operand>) -> Option<Operand> + 'a;

impl<'a> OneArgument<'a> {
    pub(super) fn read(
        closure: &ast::ClosureExpr,
        names: &'a BTreeMap<String, Operand>,
    ) -> Option<Self> {
        let mut parameters = closure.param_list()?.params();
        let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
            return None;
        };
        if closure.async_token().is_some() {
            return None;
        }
        let mut pattern = parameter.pat()?;
        // `|&n|` names the value behind the reference.
        if let ast::Pat::RefPat(reference) = &pattern {
            pattern = reference.pat()?;
        }
        let name = match pattern {
            ast::Pat::IdentPat(pattern) => plain_binding(&pattern)?,
            // No expression reads `_`.
            ast::Pat::WildcardPat(_) => String::from("_"),
            _ => return None,
        };
        Some(Self {
            name,
            body: closure.body()?,
            names,
        })
    }

    /// `receiver.map(..)`, `.filter(..)`, `.any(..)` or `.all(..)`, and the
    /// methods of `Option` and `Result` that hand their closure the payload.
    pub(super) fn each(
        &self,
        method: &str,
        receiver: &Operand,
        eval: &Eval<'_>,
    ) -> Option<Operand> {
        let at = |value: &Operand| {
            let mut names = self.names.clone();
            names.insert(self.name.clone(), value.clone());
            eval(&self.body, &names)
        };
        let holds = |value: &Operand| match at(value)? {
            Operand::Bool(holds) => Some(holds),
            _ => None,
        };
        match (method, receiver) {
            ("map", Operand::Maybe(Some(value))) => {
                Some(Operand::Maybe(Some(Box::new(at(value)?))))
            }
            ("map" | "and_then", Operand::Maybe(None) | Operand::Empty(_)) => {
                Some(Operand::Maybe(None))
            }
            ("and_then", Operand::Maybe(Some(value)) | Operand::Outcome(Ok(value)))
            | ("unwrap_or_else", Operand::Outcome(Err(value))) => at(value),
            ("map", Operand::Outcome(Ok(value))) => {
                Some(Operand::Outcome(Ok(Box::new(at(value)?))))
            }
            ("map_err", Operand::Outcome(Err(value))) => {
                Some(Operand::Outcome(Err(Box::new(at(value)?))))
            }
            ("map" | "and_then", Operand::Outcome(Err(_)))
            | ("map_err", Operand::Outcome(Ok(_))) => Some(receiver.clone()),
            ("unwrap_or_else", Operand::Outcome(Ok(value))) => Some(value.as_ref().clone()),
            ("is_some_and", Operand::Maybe(Some(value)))
            | ("is_ok_and", Operand::Outcome(Ok(value))) => holds(value).map(Operand::Bool),
            ("is_some_and", Operand::Maybe(None) | Operand::Empty(_))
            | ("is_ok_and", Operand::Outcome(Err(_))) => Some(Operand::Bool(false)),
            ("map", Operand::Vector(values)) => values
                .iter()
                .map(at)
                .collect::<Option<_>>()
                .map(Operand::Vector),
            ("filter" | "any" | "all", Operand::Vector(values)) => {
                let kept = values.iter().map(holds).collect::<Option<Vec<_>>>()?;
                Some(match method {
                    "any" => Operand::Bool(kept.contains(&true)),
                    "all" => Operand::Bool(!kept.contains(&false)),
                    _ => Operand::Vector(
                        values
                            .iter()
                            .zip(kept)
                            .filter(|(_, kept)| *kept)
                            .map(|(value, _)| value.clone())
                            .collect(),
                    ),
                })
            }
            _ => None,
        }
    }
}

/// The sum or the product of integers. A total out of range, on the way or at
/// the end, panics or wraps, so it is not read.
fn total(name: &str, values: &[Operand]) -> Option<Operand> {
    let mut value: i128 = if name == "sum" { 0 } else { 1 };
    let mut ty = None;
    for element in values {
        let Operand::Int {
            value: next,
            ty: of,
        } = element
        else {
            return None;
        };
        // Without a type, only values that never shrink the total are certain
        // to stay in range when the total does.
        if *next < 0 || *next == 0 && name == "product" {
            return None;
        }
        ty = shared_type(ty, *of)?;
        value = if name == "sum" {
            value.checked_add(*next)?
        } else {
            value.checked_mul(*next)?
        };
    }
    integer(value, ty)
}

/// `(a, b)`, `{a, b}` and `[a, b]` as an array expression.
fn bracketed(tokens: &str) -> Option<String> {
    let inner = tokens.trim().get(1..tokens.trim().len().checked_sub(1)?)?;
    Some(format!("[{inner}]"))
}

/// `Ok(a)`, `Err(e)`, `String::new()`, `String::from("a")` and `Vec::new()`.
pub(super) fn standard_constructor(path: &str, arguments: &[Operand]) -> Option<Operand> {
    match (path, arguments) {
        ("Ok", [payload]) => Some(Operand::Outcome(Ok(Box::new(payload.clone())))),
        ("Err", [payload]) => Some(Operand::Outcome(Err(Box::new(payload.clone())))),
        ("String::new", []) => Some(Operand::Text(String::new())),
        ("String::from", [text @ Operand::Text(_)]) => Some(text.clone()),
        ("Vec::new", []) => Some(Operand::Vector(Vec::new())),
        _ => None,
    }
}

/// `|| 5`, the fallback of `unwrap_or_else`: a closure that reads nothing.
pub(super) fn constant_closure(expr: &ast::Expr) -> Option<ast::Expr> {
    let ast::Expr::ClosureExpr(closure) = expr else {
        return None;
    };
    if closure.param_list()?.params().next().is_some() || closure.async_token().is_some() {
        return None;
    }
    closure
        .body()
        .filter(|body| matches!(body, ast::Expr::Literal(_)))
}

/// Whether std gives this method to an iterator and not to a slice or a vector.
pub(super) fn only_iterators_have(method: &str) -> bool {
    matches!(
        method,
        "rev"
            | "skip"
            | "take"
            | "map"
            | "filter"
            | "any"
            | "all"
            | "copied"
            | "cloned"
            | "collect"
            | "count"
            | "sum"
            | "product"
            | "nth"
            | "next"
            | "min"
            | "max"
    )
}

/// Whether the call that produced a held vector returns an iterator over it.
/// A binding does not say, so it is not one.
pub(super) fn is_iterator_call(receiver: &ast::Expr) -> bool {
    match receiver {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| is_iterator_call(&inner)),
        ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| {
            matches!(
                name.text(),
                "iter"
                    | "into_iter"
                    | "chars"
                    | "bytes"
                    | "lines"
                    | "split"
                    | "rev"
                    | "skip"
                    | "take"
                    | "map"
                    | "filter"
                    | "copied"
                    | "cloned"
            )
        }),
        _ => false,
    }
}

/// An inherent method of a string, a vector, an `Option` or a `Result`.
pub(super) fn container_method(
    name: &str,
    receiver: &Operand,
    arguments: &[Operand],
) -> Option<Operand> {
    let count = |of: usize| integer(i128::try_from(of).ok()?, Some("usize"));
    let maybe = |value: Option<&Operand>| Operand::Maybe(value.cloned().map(Box::new));
    match (name, receiver, arguments) {
        ("to_string" | "to_owned" | "as_str", Operand::Text(_), []) => Some(receiver.clone()),
        // Case mapping of other text follows the Unicode tables of the
        // toolchain that runs the test.
        ("to_lowercase" | "to_ascii_lowercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_lowercase()))
        }
        ("to_uppercase" | "to_ascii_uppercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_uppercase()))
        }
        ("trim" | "trim_start" | "trim_end", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(String::from(match name {
                "trim" => text.trim(),
                "trim_start" => text.trim_start(),
                _ => text.trim_end(),
            })))
        }
        ("chars", Operand::Text(text), []) => Some(Operand::Vector(
            text.chars()
                .map(|letter| Operand::Text(letter.into()))
                .collect(),
        )),
        ("contains", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.contains(part.as_str())))
        }
        ("contains", Operand::Vector(values) | Operand::List(values), [sought])
            if values.iter().all(|value| same_kind(value, sought)) =>
        {
            Some(Operand::Bool(values.iter().any(|value| value.same(sought))))
        }
        ("starts_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.starts_with(part.as_str())))
        }
        ("ends_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.ends_with(part.as_str())))
        }
        ("sum" | "product", Operand::Vector(values), []) => total(name, values),
        ("rev", Operand::Vector(values), []) => {
            Some(Operand::Vector(values.iter().rev().cloned().collect()))
        }
        ("skip" | "take", Operand::Vector(values), [Operand::Int { value, .. }]) => {
            let at = usize::try_from(*value).ok()?.min(values.len());
            let (taken, skipped) = values.split_at_checked(at)?;
            let kept = if name == "take" { taken } else { skipped };
            Some(Operand::Vector(kept.to_vec()))
        }
        ("copied" | "cloned", Operand::Maybe(_) | Operand::Empty(_), [])
        | ("copied" | "cloned" | "collect", Operand::Vector(_), []) => Some(receiver.clone()),
        // A tuple has none of these methods, so a list is an array.
        ("len", Operand::Vector(values) | Operand::List(values), [])
        | ("count", Operand::Vector(values), []) => count(values.len()),
        ("is_empty", Operand::Vector(values) | Operand::List(values), []) => {
            Some(Operand::Bool(values.is_empty()))
        }
        (
            "iter" | "into_iter" | "to_vec" | "as_slice",
            Operand::Vector(values) | Operand::List(values),
            [],
        ) => Some(Operand::Vector(values.clone())),
        ("first", Operand::Vector(values) | Operand::List(values), []) => {
            Some(maybe(values.first()))
        }
        ("last", Operand::Vector(values) | Operand::List(values), []) => Some(maybe(values.last())),
        ("is_some", Operand::Empty(_), []) => Some(Operand::Bool(false)),
        ("is_none", Operand::Empty(_), []) => Some(Operand::Bool(true)),
        ("unwrap_or_default", Operand::Empty(default), []) => Some(default.as_ref().clone()),
        (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect",
            Operand::Maybe(Some(value)),
            _,
        )
        | (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect" | "unwrap",
            Operand::Outcome(Ok(value)),
            _,
        ) => Some(value.as_ref().clone()),
        (
            "unwrap_or" | "unwrap_or_else",
            Operand::Maybe(None) | Operand::Empty(_) | Operand::Outcome(Err(_)),
            [fallback],
        ) => Some(fallback.clone()),
        ("or", Operand::Maybe(Some(_)), [_]) => Some(receiver.clone()),
        ("or", Operand::Maybe(None) | Operand::Empty(_), [other]) => Some(other.clone()),
        ("is_ok", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_ok())),
        ("is_err", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_err())),
        ("ok", Operand::Outcome(value), []) => Some(maybe(value.as_deref().ok())),
        ("unwrap_err", Operand::Outcome(Err(value)), []) => Some(value.as_ref().clone()),
        _ => None,
    }
}

/// Whether both are integers, texts or `bool`s, whose values are compared.
fn same_kind(left: &Operand, right: &Operand) -> bool {
    matches!(
        (left, right),
        (Operand::Int { .. }, Operand::Int { .. })
            | (Operand::Text(_), Operand::Text(_))
            | (Operand::Bool(_), Operand::Bool(_))
    )
}
