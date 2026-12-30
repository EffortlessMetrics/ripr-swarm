//! Values, scopes and stops of the bounded render run.

use super::names::TextPattern;
use super::react::Element;
use oxc_ast::ast::{Expression, FormalParameters, FunctionBody};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Why a run ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// Something outside the modeled subset; the run says nothing.
    Unknown(&'static str),
    /// A query or an assertion that throws in the real test.
    Thrown,
}

pub(super) type Run<T> = Result<T, Stop>;

/// `===` of two numbers: `0` equals `-0`, and `NaN` equals nothing.
pub(super) fn same_number(a: f64, b: f64) -> bool {
    a.partial_cmp(&b) == Some(std::cmp::Ordering::Equal)
}

/// A number that is a whole count, as an index or a length.
pub(super) fn whole(held: f64) -> Run<usize> {
    // Adding zero turns `-0` into `0`.
    (held + 0.0)
        .to_string()
        .parse()
        .or(unknown("number that is no count"))
}

pub(super) fn unknown<T>(why: &'static str) -> Run<T> {
    Err(Stop::Unknown(why))
}

#[derive(Clone)]
pub(super) enum Val<'a> {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Arr(Rc<RefCell<Vec<Val<'a>>>>),
    Obj(Rc<Object<'a>>),
    Fun(Rc<Fun<'a>>),
    /// A `Set` or a `Map`.
    Keyed(Rc<super::keyed::Keyed<'a>>),
    Element(Rc<Element<'a>>),
    /// A page element, named by its position in the rendered tree.
    Node(Rc<str>),
    /// A pattern to match page text with.
    Regex(Rc<TextPattern>),
    /// A built-in or library object read by name (`Math`, `screen`, `vi`).
    Host(&'static str),
}

pub(super) struct Object<'a> {
    pub(super) fields: RefCell<Vec<(Rc<str>, Val<'a>)>>,
    /// A modeled runtime object (an event, a render result): a field it does
    /// not list may exist, so reading it is unknown rather than `undefined`.
    pub(super) open: bool,
}

pub(super) enum Fun<'a> {
    Closure(Closure<'a>),
    /// `useState`'s setter or `useReducer`'s dispatch for one hook slot.
    Update {
        instance: Rc<str>,
        slot: usize,
        reducer: Option<Val<'a>>,
    },
    Mock(Mock<'a>),
    /// A library function read by name.
    Native(&'static str),
    /// A method bound to its receiver.
    Method(Val<'a>, Rc<str>),
    /// `expect(value)`, and whether `.not` was read.
    Matcher(Val<'a>, bool, Rc<str>),
}

pub(super) struct Closure<'a> {
    pub(super) params: &'a FormalParameters<'a>,
    pub(super) body: &'a FunctionBody<'a>,
    /// The value of a concise arrow.
    pub(super) concise: bool,
    pub(super) is_async: bool,
    pub(super) scope: Scope<'a>,
}

/// What a test told a mock to do.
#[derive(Clone)]
pub(super) enum Answer<'a> {
    Value(Val<'a>),
    Call(Val<'a>),
}

pub(super) struct Mock<'a> {
    pub(super) calls: RefCell<Vec<Vec<Val<'a>>>>,
    pub(super) result: RefCell<Option<Answer<'a>>>,
    pub(super) body: Option<Val<'a>>,
    pub(super) shared: Cell<bool>,
    /// Called by a component, which React may render more often.
    pub(super) in_render: Cell<bool>,
    /// Made once for the whole test file.
    pub(super) outside: bool,
}

pub(super) type Scope<'a> = Rc<ScopeData<'a>>;

pub(super) struct ScopeData<'a> {
    pub(super) names: RefCell<Vec<(&'a str, Val<'a>)>>,
    pub(super) parent: Option<Scope<'a>>,
    /// The module whose top level encloses this scope.
    pub(super) module: usize,
}

impl<'a> ScopeData<'a> {
    pub(super) fn declare(&self, name: &'a str, value: Val<'a>) {
        self.names.borrow_mut().push((name, value));
    }

    /// Whether a local binding was rewritten; a module binding never is.
    pub(super) fn assign(&self, name: &str, value: Val<'a>) -> bool {
        let mut names = self.names.borrow_mut();
        if let Some((_, held)) = names.iter_mut().rev().find(|(bound, _)| *bound == name) {
            *held = value;
            return true;
        }
        drop(names);
        self.parent
            .as_ref()
            .is_some_and(|parent| parent.assign(name, value))
    }

    pub(super) fn read(&self, name: &str) -> Option<Val<'a>> {
        let found = self
            .names
            .borrow()
            .iter()
            .rev()
            .find(|(bound, _)| *bound == name)
            .map(|(_, value)| value.clone());
        found.or_else(|| self.parent.as_ref().and_then(|parent| parent.read(name)))
    }
}

pub(super) fn text<'a>(value: &str) -> Val<'a> {
    Val::Str(Rc::from(value))
}

pub(super) fn native<'a>(name: &'static str) -> Val<'a> {
    Val::Fun(Rc::new(Fun::Native(name)))
}

pub(super) fn list(values: Vec<Val<'_>>) -> Val<'_> {
    Val::Arr(Rc::new(RefCell::new(values)))
}

pub(super) fn object<'a>(fields: Vec<(&str, Val<'a>)>, open: bool) -> Val<'a> {
    Val::Obj(Rc::new(Object {
        fields: RefCell::new(
            fields
                .into_iter()
                .map(|(name, value)| (Rc::from(name), value))
                .collect(),
        ),
        open,
    }))
}

impl<'a> Object<'a> {
    pub(super) fn get(&self, name: &str) -> Option<Val<'a>> {
        self.fields
            .borrow()
            .iter()
            .find(|(field, _)| field.as_ref() == name)
            .map(|(_, value)| value.clone())
    }

    pub(super) fn set(&self, name: &str, value: Val<'a>) {
        let mut fields = self.fields.borrow_mut();
        match fields.iter_mut().find(|(field, _)| field.as_ref() == name) {
            Some((_, held)) => *held = value,
            None => fields.push((Rc::from(name), value)),
        }
    }
}

impl<'a> Val<'a> {
    pub(super) fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => *value,
            Self::Num(value) => *value != 0.0 && !value.is_nan(),
            Self::Str(value) => !value.is_empty(),
            _ => true,
        }
    }

    pub(super) fn is_nullish(&self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }

    /// `Object.is`.
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Num(a), Self::Num(b)) => {
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
            }
            _ => self.strictly_equals(other),
        }
    }

    /// `===`.
    pub(super) fn strictly_equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Num(a), Self::Num(b)) => same_number(*a, *b),
            (Self::Str(a), Self::Str(b)) | (Self::Node(a), Self::Node(b)) => a == b,
            (Self::Arr(a), Self::Arr(b)) => Rc::ptr_eq(a, b),
            (Self::Obj(a), Self::Obj(b)) => Rc::ptr_eq(a, b),
            (Self::Keyed(a), Self::Keyed(b)) => Rc::ptr_eq(a, b),
            (Self::Fun(a), Self::Fun(b)) => match (a.as_ref(), b.as_ref()) {
                (Fun::Native(a), Fun::Native(b)) => a == b,
                (
                    Fun::Update {
                        instance: a,
                        slot: x,
                        ..
                    },
                    Fun::Update {
                        instance: b,
                        slot: y,
                        ..
                    },
                ) => a == b && x == y,
                _ => Rc::ptr_eq(a, b),
            },
            (Self::Element(a), Self::Element(b)) => Rc::ptr_eq(a, b),
            (Self::Host(a), Self::Host(b)) => a == b,
            _ => false,
        }
    }

    /// `String(value)` for a primitive.
    pub(super) fn to_text(&self) -> Run<Rc<str>> {
        Ok(match self {
            Self::Undefined => Rc::from("undefined"),
            Self::Null => Rc::from("null"),
            Self::Bool(value) => Rc::from(if *value { "true" } else { "false" }),
            Self::Num(value) => Rc::from(number_text(*value)?),
            Self::Str(value) => Rc::clone(value),
            _ => return unknown("text of an object"),
        })
    }

    pub(super) fn to_number(&self) -> Run<f64> {
        match self {
            Self::Num(value) => Ok(*value),
            Self::Bool(value) => Ok(if *value { 1.0 } else { 0.0 }),
            Self::Null => Ok(0.0),
            Self::Undefined => Ok(f64::NAN),
            Self::Str(value) => {
                let digits = value.trim();
                let plain = !digits.is_empty()
                    && digits.len() <= 15
                    && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '.');
                match digits.parse::<f64>() {
                    Ok(number) if plain => Ok(number),
                    _ => unknown("number of a string"),
                }
            }
            _ => unknown("number of an object"),
        }
    }

    /// Deep equality of `toEqual` (`strict` for `toStrictEqual`).
    pub(super) fn deep_equals(&self, other: &Self, strict: bool) -> Run<bool> {
        match (self, other) {
            (Self::Arr(a), Self::Arr(b)) => {
                let (a, b) = (a.borrow(), b.borrow());
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (a, b) in a.iter().zip(b.iter()) {
                    if !a.deep_equals(b, strict)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Self::Obj(a), Self::Obj(b)) => {
                if a.open || b.open {
                    return unknown("equality of a runtime object");
                }
                let (left, right) = (a.fields.borrow(), b.fields.borrow());
                let one_side = |from: &[(Rc<str>, Val<'a>)], other: &Object<'a>| -> Run<bool> {
                    for (name, value) in from {
                        let found = other.get(name);
                        if found.is_none() && !strict && matches!(value, Val::Undefined) {
                            continue;
                        }
                        let Some(found) = found else {
                            return Ok(false);
                        };
                        if !value.deep_equals(&found, strict)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                };
                Ok(one_side(&left, b)? && one_side(&right, a)?)
            }
            (Self::Element(_) | Self::Node(_) | Self::Regex(_) | Self::Host(_), _)
            | (_, Self::Element(_) | Self::Node(_) | Self::Regex(_) | Self::Host(_)) => {
                unknown("equality of page elements")
            }
            (Self::Keyed(_), _) | (_, Self::Keyed(_)) => unknown("equality of a collection"),
            _ => Ok(self.same(other)),
        }
    }
}

/// `String(number)` where the shortest decimal spelling needs no exponent.
pub(super) fn number_text(value: f64) -> Run<String> {
    if value == 0.0 {
        return Ok("0".to_string());
    }
    if value.is_nan() {
        return Ok("NaN".to_string());
    }
    if value.is_infinite() {
        return Ok(if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string());
    }
    if value.abs() >= 1e21 || value.abs() < 1e-6 {
        return unknown("number spelled with an exponent");
    }
    Ok(format!("{value}"))
}

/// The value of a plain wrapper (`(x)`, `x as T`, `x!`, `x satisfies T`).
pub(super) fn unwrapped<'a, 'b>(mut expression: &'b Expression<'a>) -> &'b Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::TSTypeAssertion(inner) => &inner.expression,
            _ => return expression,
        };
    }
}
