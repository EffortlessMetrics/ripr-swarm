//! The values the version reader computes with, and the plain conversions
//! JavaScript applies to them. A conversion that would need more than a
//! primitive gives `None`, and the reader stops there.

use super::budget;
use super::collections::{Collection, Passing};
use super::pattern::Pattern;
use oxc_span::ContentEq;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

/// A function of the owner's file or of the test file.
#[derive(Clone)]
pub(super) struct Func<'a> {
    pub(super) params: &'a oxc_ast::ast::FormalParameters<'a>,
    pub(super) body: &'a oxc_ast::ast::FunctionBody<'a>,
    /// `(x) => x + 1`: the body is the returned expression.
    pub(super) expression: bool,
    pub(super) is_async: bool,
    pub(super) generator: bool,
    pub(super) role: Role,
    /// The frame the function was written in.
    pub(super) frame: usize,
}

/// What `this` is in a function.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// Not known.
    Plain,
    /// What it is around the function; `arguments` too.
    Arrow,
    /// The object the frame around the function holds.
    Method,
    /// The object that is being made.
    Constructor,
}

/// An object of a class of the project.
pub(super) struct Instance<'a> {
    pub(super) class: &'a oxc_ast::ast::Class<'a>,
    /// The frame the class was written in.
    pub(super) frame: usize,
    pub(super) members: RefCell<Vec<(String, Value<'a>)>>,
    /// The arguments of the constructor.
    pub(super) given: Vec<Value<'a>>,
    /// Whether the code of the class may change the object after it is made.
    pub(super) changes: bool,
}

impl<'a> Instance<'a> {
    /// The object's own member `name`.
    pub(super) fn own(&self, name: &str) -> Option<Value<'a>> {
        let members = self.members.borrow();
        let found = members.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value.clone())
    }

    /// Two versions of a file hold one class twice.
    fn same_class(&self, other: &Self) -> bool {
        let name =
            |class: &oxc_ast::ast::Class<'_>| class.id.as_ref().map(|id| id.name.to_string());
        name(self.class) == name(other.class)
    }
}

#[derive(Clone)]
pub(super) enum Value<'a> {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    /// ASCII only, so a byte is a UTF-16 unit.
    Str(Rc<str>),
    Arr(Rc<Vec<Value<'a>>>),
    Obj(Rc<Vec<(String, Value<'a>)>>),
    /// A `Map` or a `Set`.
    Keyed(Rc<Collection<'a>>),
    /// What `keys()`, `values()` or `entries()` gives, to be run through once.
    Iterated(Rc<Passing<'a>>),
    /// The `arguments` of a call.
    Args(Rc<Vec<Value<'a>>>),
    Regex(Rc<Pattern>),
    Func(Rc<Func<'a>>),
    /// A class of the project, and the frame it was written in.
    Class(&'a oxc_ast::ast::Class<'a>, usize),
    Instance(Rc<Instance<'a>>),
    /// `Symbol.for("name")`; every call with one name gives the same symbol.
    Symbol(Rc<str>),
    /// A built-in named by its global path: `Math`, `Math.max`, `String`.
    Builtin(&'static str),
    /// A `bigint`.
    Big(i128),
    /// A `Date` with a known time, NaN for an invalid one.
    Date(f64),
    /// An object of a built-in class, known by its class alone.
    Host(&'static str),
    /// What a call threw: the class and what its constructor was given. It
    /// stands only for the outcome of a call, never for a value.
    Thrown(Rc<(String, Vec<Value<'a>>)>),
    /// A place of `new Array(n)` nothing was written to. It stands only
    /// inside an array; a read of it is `undefined`.
    Hole,
    /// What an `async` function returned; only `await` reads inside.
    Promise(Rc<Value<'a>>),
}

/// The built-ins read by name; anything else unbound is not read.
const BUILTINS: [&str; 85] = [
    "Math",
    "Math.min",
    "Math.max",
    "Math.abs",
    "Math.floor",
    "Math.ceil",
    "Math.trunc",
    "Math.round",
    "Math.sign",
    "Math.pow",
    "Math.sqrt",
    "Number",
    "Number.isInteger",
    "Number.isFinite",
    "Number.isNaN",
    "Number.parseInt",
    "Number.parseFloat",
    "Number.isSafeInteger",
    "Number.MAX_SAFE_INTEGER",
    "Number.MIN_SAFE_INTEGER",
    "Number.MAX_VALUE",
    "Number.EPSILON",
    "Number.POSITIVE_INFINITY",
    "Number.NEGATIVE_INFINITY",
    "Number.NaN",
    "String",
    "Boolean",
    "Array",
    "Array.isArray",
    "Array.from",
    "Array.of",
    "Object",
    "Object.keys",
    "Object.values",
    "Object.entries",
    "Object.freeze",
    "Object.is",
    "Object.assign",
    "Object.prototype.toString",
    "Object.prototype.toString.call",
    "Object.prototype.hasOwnProperty",
    "Object.prototype.hasOwnProperty.call",
    "Object.getPrototypeOf",
    "Symbol.iterator",
    "globalThis",
    "globalThis.Buffer",
    "globalThis.Buffer.isBuffer",
    "Buffer",
    "Buffer.isBuffer",
    "Array.prototype.slice",
    "Array.prototype.slice.call",
    "Object.create",
    "Symbol.asyncIterator",
    "Symbol.toStringTag",
    "Promise.resolve",
    "BigInt",
    "Blob",
    "File",
    "RangeError",
    "SyntaxError",
    "Object.getOwnPropertySymbols",
    "Object.hasOwn",
    "Date",
    "Error",
    "Function",
    "Map",
    "Promise",
    "RegExp",
    "Set",
    "Symbol",
    "Symbol.for",
    "JSON",
    "JSON.stringify",
    "JSON.parse",
    "Object.fromEntries",
    "WeakMap",
    "WeakSet",
    "TypeError",
    "isNaN",
    "isFinite",
    "parseInt",
    "parseFloat",
    "encodeURI",
    "encodeURIComponent",
    "decodeURIComponent",
];

/// The built-in classes, each with its prototype.
const CLASSES: [(&str, &str); 19] = [
    ("Object", "Object.prototype"),
    ("Array", "Array.prototype"),
    ("String", "String.prototype"),
    ("Number", "Number.prototype"),
    ("Boolean", "Boolean.prototype"),
    ("Function", "Function.prototype"),
    ("Date", "Date.prototype"),
    ("RegExp", "RegExp.prototype"),
    ("Promise", "Promise.prototype"),
    ("Map", "Map.prototype"),
    ("Set", "Set.prototype"),
    ("WeakMap", "WeakMap.prototype"),
    ("WeakSet", "WeakSet.prototype"),
    ("Blob", "Blob.prototype"),
    ("File", "File.prototype"),
    ("Error", "Error.prototype"),
    ("TypeError", "TypeError.prototype"),
    ("RangeError", "RangeError.prototype"),
    ("SyntaxError", "SyntaxError.prototype"),
];

pub(super) fn builtin(path: &str) -> Option<&'static str> {
    BUILTINS
        .into_iter()
        .chain(CLASSES.into_iter().map(|(_, prototype)| prototype))
        .find(|name| *name == path)
}

/// Whether the language itself gives `name` a meaning.
pub(super) fn is_global(name: &str) -> bool {
    matches!(name, "undefined" | "NaN" | "Infinity")
        || BUILTINS
            .iter()
            .any(|known| known.split('.').next() == Some(name))
}

/// The prototype of a built-in class.
pub(super) fn prototype_of(class: &str) -> Option<&'static str> {
    CLASSES
        .into_iter()
        .find_map(|(known, prototype)| (known == class).then_some(prototype))
}

/// The class a prototype belongs to.
pub(super) fn class_of(prototype: &str) -> Option<&'static str> {
    CLASSES
        .into_iter()
        .find_map(|(class, known)| (known == prototype).then_some(class))
}

/// The class a class extends; `None` for `Object`.
pub(super) fn parent_class(class: &str) -> Option<&'static str> {
    match class {
        "Object" => None,
        "TypeError" | "RangeError" | "SyntaxError" => Some("Error"),
        "File" => Some("Blob"),
        _ => Some("Object"),
    }
}

/// The time a `Date` made without arguments holds: a number, but not which.
pub(super) const SOME_TIME: &str = "some time";

/// What the name of a member under a symbol starts with.
pub(super) const SYMBOL_KEY: &str = "@@";

/// The member that marks an object made without a prototype.
pub(super) const BARE: &str = "@@\u{0}bare";

/// The members in the order JavaScript lists them: whole-number names first,
/// each lower one before the next, and no symbols.
pub(super) fn listed<'m, 'a>(members: &'m [(String, Value<'a>)]) -> Vec<&'m (String, Value<'a>)> {
    let place = |name: &str| {
        let number = name.parse::<u32>().ok()?;
        (number.to_string() == name && number != u32::MAX).then_some(number)
    };
    let mut listed: Vec<_> = members
        .iter()
        .filter(|(name, _)| !name.starts_with(SYMBOL_KEY))
        .collect();
    listed.sort_by_key(|(name, _)| place(name).map_or((1, 0), |place| (0, place)));
    listed
}

/// The longest string the reader builds.
pub(super) const TEXT_LIMIT: usize = 10_000;

pub(super) fn text<'a>(value: impl AsRef<str>) -> Option<Value<'a>> {
    let value = value.as_ref();
    budget::spend_letters(value.len())?;
    (value.is_ascii() && value.len() <= TEXT_LIMIT).then(|| Value::Str(Rc::from(value)))
}

impl<'a> Value<'a> {
    /// `None` for a value nested too deeply, or past the budget.
    pub(super) fn array(items: Vec<Value<'a>>) -> Option<Self> {
        for item in &items {
            item.fits(1)?;
        }
        Some(Value::Arr(Rc::new(items)))
    }

    /// As [`Value::array`], for the members of an object.
    pub(super) fn object(members: Vec<(String, Value<'a>)>) -> Option<Self> {
        for (_, member) in &members {
            member.fits(1)?;
        }
        Some(Value::Obj(Rc::new(members)))
    }

    /// Whether the value may be held `depth` levels deep.
    pub(super) fn fits(&self, depth: usize) -> Option<()> {
        budget::spend(1)?;
        if depth >= budget::DEPTH {
            return None;
        }
        match self {
            Value::Iterated(passing) => passing
                .items
                .iter()
                .try_for_each(|item| item.fits(depth + 1)),
            Value::Arr(items) | Value::Args(items) => {
                items.iter().try_for_each(|item| item.fits(depth + 1))
            }
            Value::Keyed(collection) => collection.fits(depth + 1),
            Value::Obj(members) => members
                .iter()
                .try_for_each(|(_, member)| member.fits(depth + 1)),
            Value::Instance(instance) => instance
                .members
                .borrow()
                .iter()
                .try_for_each(|(_, member)| member.fits(depth + 1)),
            Value::Promise(value) => value.fits(depth + 1),
            _ => Some(()),
        }
    }

    /// The value a read of an array's place gives.
    pub(super) fn filled(self) -> Self {
        match self {
            Value::Hole => Value::Undefined,
            value => value,
        }
    }

    /// What `await` gives.
    pub(super) fn settled(&self) -> &Self {
        match self {
            Value::Promise(value) => value.settled(),
            value => value,
        }
    }

    /// What a `for (.. of ..)` or a `...` of the value runs through.
    pub(super) fn iterated(&self) -> Option<Vec<Value<'a>>> {
        match self {
            Value::Arr(items) | Value::Args(items) => {
                budget::spend(items.len())?;
                Some(items.iter().cloned().map(Value::filled).collect())
            }
            // One that a name still holds could be run through again, and
            // would then be empty.
            Value::Iterated(passing) if Rc::strong_count(passing) == 1 => passing.current(),
            Value::Keyed(collection) => collection.items(),
            Value::Str(letters) => letters
                .chars()
                .map(|letter| text(letter.to_string()))
                .collect(),
            _ => None,
        }
    }

    /// Which kind of container the value is; two kinds are never the same
    /// object.
    fn container(&self) -> Option<u8> {
        match self {
            Value::Arr(_) => Some(0),
            Value::Obj(_) => Some(1),
            Value::Keyed(_) => Some(2),
            Value::Args(_) => Some(3),
            Value::Func(_) => Some(4),
            Value::Regex(_) => Some(5),
            Value::Instance(_) => Some(6),
            Value::Class(..) => Some(7),
            _ => None,
        }
    }

    pub(super) fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(flag) => *flag,
            Value::Num(number) => *number != 0.0 && !number.is_nan(),
            Value::Str(text) => !text.is_empty(),
            Value::Big(number) => *number != 0,
            _ => true,
        }
    }

    pub(super) fn nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    /// Whether the value has an identity a matcher or `===` can see.
    pub(super) fn has_identity(&self) -> bool {
        !matches!(
            self,
            Value::Undefined
                | Value::Null
                | Value::Bool(_)
                | Value::Num(_)
                | Value::Str(_)
                | Value::Symbol(_)
                | Value::Big(_)
                | Value::Thrown(_)
        )
    }

    pub(super) fn kind(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Symbol(_) => "symbol",
            Value::Big(_) => "bigint",
            Value::Host(SOME_TIME) => "number",
            Value::Func(_) | Value::Class(..) => "function",
            Value::Builtin(name)
                if !matches!(*name, "Math" | "JSON" | "globalThis") && class_of(name).is_none() =>
            {
                "function"
            }
            _ => "object",
        }
    }

    /// The name under which an object holds a member written with this key.
    /// A symbol's starts with [`SYMBOL_KEY`], which no written name does.
    pub(super) fn to_key(&self) -> Option<String> {
        match self {
            Value::Symbol(name) => Some(format!("{SYMBOL_KEY}{name}")),
            Value::Str(name) if name.starts_with(SYMBOL_KEY) => None,
            Value::Str(_) | Value::Num(_) => self.to_text(),
            _ => None,
        }
    }

    /// `String(value)` of a primitive, or of an array or object that brings
    /// no text conversion of its own.
    pub(super) fn to_text(&self) -> Option<String> {
        Some(match self {
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Num(number) => number_text(*number)?,
            Value::Str(text) => {
                budget::spend_letters(text.len())?;
                text.to_string()
            }
            Value::Big(number) => number.to_string(),
            Value::Arr(items) => {
                let parts: Option<Vec<String>> = items
                    .iter()
                    .map(|item| match item {
                        Value::Undefined | Value::Null | Value::Hole => Some(String::new()),
                        item => item.to_text(),
                    })
                    .collect();
                parts?.join(",")
            }
            Value::Obj(members)
                if !members.iter().any(|(name, _)| {
                    matches!(name.as_str(), "toString" | "valueOf") || name.starts_with(SYMBOL_KEY)
                }) =>
            {
                "[object Object]".to_string()
            }
            _ => return None,
        })
    }

    /// `Number(value)` of a primitive.
    pub(super) fn converted_number(&self) -> Option<f64> {
        match self {
            Value::Big(number) if number.unsigned_abs() < 1 << 53 => Some(*number as f64),
            other => other.to_number(),
        }
    }

    /// The number arithmetic uses for the value; a `bigint` throws there.
    pub(super) fn to_number(&self) -> Option<f64> {
        Some(match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(flag) => f64::from(u8::from(*flag)),
            Value::Num(number) => *number,
            Value::Str(text) => {
                budget::spend_letters(text.len())?;
                number_of_text(text)?
            }
            _ => return None,
        })
    }

    /// The same value for an equality matcher: `Object.is` on primitives and
    /// member by member below that. Past the budget the answer is no answer.
    pub(super) fn same(&self, other: &Self) -> bool {
        if budget::spend(1).is_none() {
            return false;
        }
        match (self, other) {
            (Value::Undefined, Value::Undefined)
            | (Value::Null, Value::Null)
            | (Value::Hole, Value::Hole) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Value::Str(a), Value::Str(b)) => {
                a.len() == b.len() && budget::spend_letters(a.len()).is_some() && a == b
            }
            (Value::Symbol(a), Value::Symbol(b)) => a == b,
            (Value::Arr(a), Value::Arr(b)) | (Value::Args(a), Value::Args(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|((name, a), (other, b))| name == other && a.same(b))
            }
            (Value::Instance(a), Value::Instance(b)) => {
                let (left, right) = (a.members.borrow(), b.members.borrow());
                a.same_class(b)
                    && left.len() == right.len()
                    && left
                        .iter()
                        .zip(right.iter())
                        .all(|((name, a), (other, b))| name == other && a.same(b))
            }
            (Value::Thrown(a), Value::Thrown(b)) => {
                a.0 == b.0
                    && a.1.len() == b.1.len()
                    && a.1.iter().zip(&b.1).all(|(a, b)| a.same_content(b))
            }
            (Value::Keyed(a), Value::Keyed(b)) => {
                let (Some(left), Some(right)) = (a.entries(), b.entries()) else {
                    return false;
                };
                let alike = |((key, value), (other, held)): (&(Self, Self), &(Self, Self))| {
                    key.same(other) && value.same(held)
                };
                a.is_map == b.is_map
                    && left.len() == right.len()
                    && left.iter().zip(&right).all(alike)
            }
            (Value::Promise(a), Value::Promise(b)) => a.same(b),
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            (Value::Big(a), Value::Big(b)) => a == b,
            (Value::Date(a), Value::Date(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            _ => false,
        }
    }

    /// Whether every equality matcher tells the two values apart. `toEqual` sees
    /// neither the order of the members nor one that holds `undefined`, and Chai's
    /// `equal` takes `0` and `-0` for the same.
    pub(super) fn always_differs(&self, other: &Self) -> bool {
        let lists = |a: &[Self], b: &[Self]| {
            a.len() != b.len() || a.iter().zip(b).any(|(a, b)| a.always_differs(b))
        };
        match (self, other) {
            (Value::Arr(a), Value::Arr(b)) | (Value::Args(a), Value::Args(b)) => lists(a, b),
            (Value::Iterated(a), Value::Iterated(b)) => lists(&a.items, &b.items),
            (Value::Thrown(a), Value::Thrown(b)) => a.0 != b.0 || lists(&a.1, &b.1),
            (Value::Promise(a), Value::Promise(b)) => a.always_differs(b),
            // Written the same, two functions may still hold other values, and
            // two objects known by their class may differ or not.
            (Value::Func(a), Value::Func(b)) => {
                !a.body.content_eq(b.body) || !a.params.content_eq(b.params)
            }
            (Value::Regex(a), Value::Regex(b)) => a != b,
            (Value::Host(a), Value::Host(b)) => a != b,
            (Value::Keyed(a), Value::Keyed(b)) if !self.same_content(other) => {
                let (Some(a_held), Some(b_held)) = (a.entries(), b.entries()) else {
                    return false;
                };
                // No equality looks at the order of the entries.
                let is_apart = |entry: &(Self, Self), others: &[(Self, Self)]| {
                    others.iter().all(|other| {
                        entry.0.always_differs(&other.0) || entry.1.always_differs(&other.1)
                    })
                };
                a.is_map != b.is_map
                    || a_held.len() != b_held.len()
                    || a_held.iter().any(|entry| is_apart(entry, &b_held))
                    || b_held.iter().any(|entry| is_apart(entry, &a_held))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                let absent = Value::Undefined;
                let differs = |from: &[(String, Value<'a>)], to: &[(String, Value<'a>)]| {
                    from.iter().any(|(name, member)| {
                        budget::spend_names(to.len()).is_some()
                            && member.always_differs(
                                to.iter()
                                    .find(|(known, _)| known == name)
                                    .map_or(&absent, |(_, member)| member),
                            )
                    })
                };
                differs(a, b) || differs(b, a)
            }
            (Value::Num(a), Value::Num(b)) if a.partial_cmp(b).is_some_and(Ordering::is_eq) => {
                false
            }
            (Value::Hole, Value::Undefined) | (Value::Undefined, Value::Hole) => false,
            _ => !self.same_content(other),
        }
    }

    /// Whether the value is, or holds, an array or object with another inside.
    pub(super) fn holds_a_reference(&self) -> bool {
        match self {
            Value::Arr(items) => items.iter().any(Value::has_identity),
            Value::Obj(members) => members.iter().any(|(_, member)| member.has_identity()),
            Value::Keyed(_) | Value::Instance(_) => true,
            _ => false,
        }
    }

    /// Whether the value is, or holds, an object that may still change. No such
    /// object holds another one, so none can hold itself.
    pub(super) fn may_change(&self) -> Option<bool> {
        budget::spend(1)?;
        let any = |items: &[Value<'a>]| {
            for item in items {
                if item.may_change()? {
                    return Some(true);
                }
            }
            Some(false)
        };
        let named = |members: &[(String, Value<'a>)]| {
            for (_, member) in members {
                if member.may_change()? {
                    return Some(true);
                }
            }
            Some(false)
        };
        match self {
            Value::Arr(items) | Value::Args(items) => any(items),
            Value::Iterated(passing) => any(&passing.items),
            Value::Obj(members) => named(members),
            Value::Instance(instance) => {
                Some(instance.changes || named(&instance.members.borrow())?)
            }
            Value::Keyed(collection) => {
                for (key, value) in collection.entries()? {
                    if key.may_change()? || value.may_change()? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            Value::Promise(value) => value.may_change(),
            _ => Some(false),
        }
    }

    /// Whether the value is, or holds, the array `items`.
    pub(super) fn reaches(&self, items: &Rc<Vec<Value<'a>>>) -> Option<bool> {
        budget::spend(1)?;
        let any = |values: &mut dyn Iterator<Item = &Value<'a>>| {
            for value in values {
                if value.reaches(items)? {
                    return Some(true);
                }
            }
            Some(false)
        };
        match self {
            Value::Arr(own) => Some(Rc::ptr_eq(own, items) || any(&mut own.iter())?),
            Value::Args(given) => any(&mut given.iter()),
            Value::Iterated(passing) => any(&mut passing.items.iter()),
            Value::Obj(members) => any(&mut members.iter().map(|(_, member)| member)),
            Value::Instance(instance) => {
                any(&mut instance.members.borrow().iter().map(|(_, member)| member))
            }
            Value::Keyed(collection) => {
                let entries = collection.entries()?;
                any(&mut entries.iter().flat_map(|(key, value)| [key, value]))
            }
            Value::Promise(value) => value.reaches(items),
            _ => Some(false),
        }
    }

    /// Whether the value is, or holds, more than primitives, arrays and plain
    /// objects. Two functions or patterns that [`Value::same`] calls different
    /// prove no difference.
    pub(super) fn holds_function(&self) -> bool {
        match self {
            Value::Arr(items) => items.iter().any(Value::holds_function),
            Value::Obj(members) => members.iter().any(|(_, member)| member.holds_function()),
            other => other.has_identity(),
        }
    }

    /// Whether `toEqual` passes for the value when a test expects the plain
    /// data `expected`: neither the class of an object nor a member that holds
    /// `undefined` counts.
    pub(super) fn passes_to_equal(&self, expected: &Self) -> bool {
        let held = |members: &[(String, Value<'a>)]| -> Vec<(String, Value<'a>)> {
            let members = members.iter();
            let held = members.filter(|(_, member)| !matches!(member, Value::Undefined));
            held.cloned().collect()
        };
        let members = |value: &Self| match value {
            Value::Obj(members) => Some(held(members)),
            Value::Instance(object) => Some(held(&object.members.borrow())),
            _ => None,
        };
        match (self, expected) {
            (Value::Hole, Value::Undefined) => true,
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.passes_to_equal(b))
            }
            _ => match (members(self), members(expected)) {
                (Some(a), Some(b)) => {
                    budget::spend_names(a.len().saturating_mul(b.len())).is_some()
                        && a.len() == b.len()
                        && a.iter().all(|(name, a)| {
                            b.iter()
                                .any(|(other, b)| name == other && a.passes_to_equal(b))
                        })
                }
                _ => self.same_content(expected),
            },
        }
    }

    /// Whether the value holds only what a test can write as a literal, so
    /// `same_content` and `always_differs` are both exact for it.
    pub(super) fn is_plain_data(&self) -> bool {
        match self {
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) | Value::Str(_) => true,
            Value::Arr(items) => items.iter().all(Value::is_plain_data),
            Value::Obj(members) => members
                .iter()
                .all(|(name, member)| !name.starts_with(SYMBOL_KEY) && member.is_plain_data()),
            _ => false,
        }
    }

    /// The same value for a matcher that compares content: the order in
    /// which an object got its members does not count.
    pub(super) fn same_content(&self, other: &Self) -> bool {
        if budget::spend(1).is_none() {
            return false;
        }
        match (self, other) {
            (Value::Arr(a), Value::Arr(b)) | (Value::Args(a), Value::Args(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same_content(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(name, a)| {
                        b.iter()
                            .any(|(other, b)| name == other && a.same_content(b))
                    })
            }
            (Value::Keyed(a), Value::Keyed(b)) => {
                let (Some(entries), Some(mut left)) = (a.entries(), b.entries()) else {
                    return false;
                };
                a.is_map == b.is_map
                    && entries.len() == left.len()
                    && entries.iter().all(|(key, value)| {
                        let place = left.iter().position(|(other, held)| {
                            key.same_content(other) && value.same_content(held)
                        });
                        place.map(|at| left.remove(at)).is_some()
                    })
            }
            (Value::Instance(a), Value::Instance(b)) => {
                let (left, right) = (a.members.borrow(), b.members.borrow());
                a.same_class(b)
                    && left.len() == right.len()
                    && left.iter().all(|(name, a)| {
                        right
                            .iter()
                            .any(|(other, b)| name == other && a.same_content(b))
                    })
            }
            (Value::Promise(a), Value::Promise(b)) => a.same_content(b),
            _ => self.same(other),
        }
    }

    /// Whether two objects a run left behind may be alike. Two functions or
    /// patterns are not compared, so they show no difference.
    pub(super) fn may_be_alike(&self, other: &Self) -> bool {
        let named = |a: &[(String, Self)], b: &[(String, Self)]| {
            a.len() == b.len()
                && a.iter().all(|(name, a)| {
                    b.iter()
                        .any(|(other, b)| name == other && a.may_be_alike(b))
                })
        };
        match (self, other) {
            (Value::Func(_), Value::Func(_))
            | (Value::Regex(_), Value::Regex(_))
            | (Value::Class(..), Value::Class(..))
            | (Value::Host(_), Value::Host(_)) => true,
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.may_be_alike(b))
            }
            (Value::Obj(a), Value::Obj(b)) => named(a, b),
            (Value::Instance(a), Value::Instance(b)) => {
                named(&a.members.borrow(), &b.members.borrow())
            }
            (Value::Promise(a), Value::Promise(b)) => a.may_be_alike(b),
            _ => self.same_content(other),
        }
    }

    /// The same input for each version: a function counts as the same when it
    /// is written in the same place.
    pub(super) fn same_input(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Func(a), Value::Func(b)) => a.body.span == b.body.span,
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same_input(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                let alike = |((name, a), (other, b)): (&(String, Self), &(String, Self))| {
                    name == other && a.same_input(b)
                };
                a.len() == b.len() && a.iter().zip(b.iter()).all(alike)
            }
            (Value::Regex(a), Value::Regex(b)) => a == b,
            (Value::Host(a), Value::Host(b)) => a == b,
            _ => self.same(other),
        }
    }

    /// `a === b`; `None` when the identities of the two are not known.
    pub(super) fn strictly_equals(&self, other: &Self) -> Option<bool> {
        Some(match (self, other) {
            // No array or object is a built-in function or prototype.
            (a, Value::Builtin(_)) | (Value::Builtin(_), a) if a.container().is_some() => false,
            (Value::Host(SOME_TIME), _) | (_, Value::Host(SOME_TIME)) => return None,
            (Value::Num(a), Value::Num(b)) => a.partial_cmp(b).is_some_and(Ordering::is_eq),
            // An array or an object is copied only where JavaScript makes
            // a new one.
            (Value::Arr(a), Value::Arr(b)) => Rc::ptr_eq(a, b),
            (Value::Obj(a), Value::Obj(b)) => Rc::ptr_eq(a, b),
            (Value::Args(a), Value::Args(b)) => Rc::ptr_eq(a, b),
            (Value::Keyed(a), Value::Keyed(b)) => Rc::ptr_eq(a, b),
            (Value::Instance(a), Value::Instance(b)) => Rc::ptr_eq(a, b),
            (Value::Class(a, _), Value::Class(b, _)) => std::ptr::eq(*a, *b),
            (Value::Func(a), Value::Func(b)) if Rc::ptr_eq(a, b) => true,
            (Value::Regex(a), Value::Regex(b)) if Rc::ptr_eq(a, b) => true,
            (a, b)
                if a.container()
                    .zip(b.container())
                    .is_some_and(|(a, b)| a != b) =>
            {
                false
            }
            (Value::Builtin(a), Value::Builtin(b)) => {
                // `Number.parseInt` is `parseInt`.
                let last = |path: &'static str| path.rsplit('.').next();
                if a != b && class_of(a).is_none() && last(a) == last(b) {
                    return None;
                }
                a == b
            }
            (a, b) if a.has_identity() && b.has_identity() => return None,
            (a, b) => a.same(b),
        })
    }

    /// The value as the test author would write it, when it is short.
    pub(super) fn written(&self) -> Option<String> {
        budget::spend(1)?;
        Some(match self {
            Value::Str(text)
                if text.len() <= 40 && !text.contains(['\\', '\n', '\r', '\t', '`']) =>
            {
                format!("\"{}\"", text.replace('"', "\\\""))
            }
            Value::Arr(items) if items.len() <= 6 => {
                let items: Option<Vec<String>> = items.iter().map(Value::written).collect();
                format!("[{}]", items?.join(", "))
            }
            Value::Obj(members) if members.is_empty() => "{}".to_string(),
            Value::Obj(members)
                if members.len() <= 4
                    && !members.iter().any(|(name, _)| name.starts_with(SYMBOL_KEY)) =>
            {
                let members: Option<Vec<String>> = members
                    .iter()
                    .map(|(name, value)| Some(format!("{name}: {}", value.written()?)))
                    .collect();
                format!("{{ {} }}", members?.join(", "))
            }
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) => self.to_text()?,
            Value::Big(number) => format!("{number}n"),
            Value::Thrown(thrown) if !thrown.0.is_empty() => format!("a thrown {}", thrown.0),
            _ => return None,
        })
    }
}

/// `String(number)` where Rust and JavaScript print the same digits.
fn number_text(number: f64) -> Option<String> {
    let size = number.abs();
    if number.is_nan() {
        Some("NaN".to_string())
    } else if size == 0.0 {
        Some("0".to_string())
    } else if (1e-6..1e21).contains(&size) {
        Some(number.to_string())
    } else {
        None
    }
}

/// A place or a length: the whole number, 0 for a negative one.
pub(super) fn whole(number: f64) -> usize {
    usize::try_from(number as i64).unwrap_or(0)
}

/// `Number(text)`. The blanks of the two languages differ outside ASCII.
fn number_of_text(text: &str) -> Option<f64> {
    if text.starts_with(|c: char| !c.is_ascii()) || text.ends_with(|c: char| !c.is_ascii()) {
        return None;
    }
    let text = text.trim_matches(|c: char| matches!(c, ' ' | '\t'..='\r'));
    if text.is_empty() {
        return Some(0.0);
    }
    for (marks, radix) in [(["0x", "0X"], 16), (["0o", "0O"], 8), (["0b", "0B"], 2)] {
        if let Some(digits) = marks.iter().find_map(|mark| text.strip_prefix(mark)) {
            if !digits.is_empty() && digits.chars().all(|digit| digit.is_digit(radix)) {
                // Longer ones are rounded, which this does not do.
                let whole = u32::from_str_radix(digits, radix).ok()?;
                return Some(f64::from(whole));
            }
            return Some(f64::NAN);
        }
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    if unsigned == "Infinity" {
        let below = text.starts_with('-');
        return Some(if below {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    // Rust also reads `inf` and `nan`; beside these letters it takes what
    // JavaScript takes.
    if unsigned
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return Some(text.parse().unwrap_or(f64::NAN));
    }
    Some(f64::NAN)
}
