//! `Map`, `Set` and what iterating gives. A collection keeps its identity:
//! every name for it sees a write. Only the call from outside that made it
//! may write to it, so no assertion depends on what an earlier one did.

use super::budget;
use super::interpreter::Run;
use super::values::{Value, builtin};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The most entries the reader keeps.
const ENTRY_LIMIT: usize = 2_000;

/// A `Map`, or a `Set` whose entries hold each value twice.
pub(super) struct Collection<'a> {
    pub(super) is_map: bool,
    /// The call from outside it was made in; `None` outside any call.
    made_in: Option<usize>,
    entries: RefCell<Vec<(Value<'a>, Value<'a>)>>,
    /// Counts the writes: a loop over the collection sees each of them.
    writes: Cell<usize>,
}

/// What `keys()`, `values()` or `entries()` of a collection gives. JavaScript
/// reads the collection as the loop goes on, so a write to it ends the reading.
pub(super) struct Passing<'a> {
    pub(super) items: Vec<Value<'a>>,
    over: Rc<Collection<'a>>,
    writes: usize,
}

impl<'a> Passing<'a> {
    pub(super) fn is_current(&self) -> bool {
        self.over.writes() == self.writes
    }

    /// The items while the collection is as it was.
    pub(super) fn current(&self) -> Option<Vec<Value<'a>>> {
        self.is_current().then(|| self.items.clone())
    }
}

impl<'a> Collection<'a> {
    /// `new Map(from)` or `new Set(from)`.
    pub(super) fn made(is_map: bool, from: Option<&Value<'a>>, run: &Run<'a>) -> Option<Self> {
        let made = Self {
            is_map,
            made_in: run.outer_call(),
            entries: RefCell::new(Vec::new()),
            writes: Cell::new(0),
        };
        let items = match from {
            None | Some(Value::Undefined | Value::Null) => Vec::new(),
            Some(from) => from.iterated()?,
        };
        for item in items {
            if is_map {
                let Value::Arr(pair) = &item else {
                    return None;
                };
                let part = |at: usize| pair.get(at).cloned().unwrap_or(Value::Undefined).filled();
                made.put(part(0), part(1))?;
            } else {
                made.put(item.clone(), item)?;
            }
        }
        Some(made)
    }

    pub(super) fn class(&self) -> &'static str {
        if self.is_map { "Map" } else { "Set" }
    }

    pub(super) fn entries(&self) -> Option<Vec<(Value<'a>, Value<'a>)>> {
        budget::spend(self.len())?;
        Some(self.entries.borrow().clone())
    }

    /// As [`Value::fits`]. One that holds itself never fits.
    pub(super) fn fits(&self, depth: usize) -> Option<()> {
        self.entries.borrow().iter().try_for_each(|(key, value)| {
            key.fits(depth)?;
            value.fits(depth)
        })
    }

    pub(super) fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub(super) fn writes(&self) -> usize {
        self.writes.get()
    }

    /// Where `key` is; the outer `None` when an identity is not known.
    fn place(&self, key: &Value<'a>) -> Option<Option<usize>> {
        for (at, (known, _)) in self.entries.borrow().iter().enumerate() {
            budget::spend(1)?;
            let same_number =
                matches!((known, key), (Value::Num(a), Value::Num(b)) if a.is_nan() && b.is_nan());
            if same_number || known.strictly_equals(key)? {
                return Some(Some(at));
            }
        }
        Some(None)
    }

    fn written(&self) {
        self.writes.set(self.writes.get() + 1);
    }

    fn put(&self, key: Value<'a>, value: Value<'a>) -> Option<()> {
        let place = self.place(&key)?;
        if self.is_map || place.is_none() {
            self.written();
        }
        let put = value.clone();
        // An object that changes could come to hold this collection.
        if key.may_change()? || value.may_change()? {
            return None;
        }
        key.fits(1)?;
        // `-0` is kept as `0`.
        let plain = |part: Value<'a>| match part {
            Value::Num(0.0) => Value::Num(0.0),
            part => part,
        };
        let mut entries = self.entries.borrow_mut();
        match place {
            Some(_) if !self.is_map => {
                drop(entries);
                return put.fits(1);
            }
            Some(at) => entries.get_mut(at)?.1 = value,
            None if entries.len() >= ENTRY_LIMIT => return None,
            None if self.is_map => entries.push((plain(key), value)),
            None => entries.push((plain(key), plain(value))),
        }
        drop(entries);
        put.fits(1)
    }

    /// What a `for (.. of ..)` over the collection runs through.
    pub(super) fn items(&self) -> Option<Vec<Value<'a>>> {
        let entry = |(key, value): (Value<'a>, Value<'a>)| {
            if self.is_map {
                Value::array(vec![key, value])
            } else {
                Some(value)
            }
        };
        self.entries()?.into_iter().map(entry).collect()
    }

    pub(super) fn member(&self, name: &str) -> Option<Value<'a>> {
        match name {
            "size" => Some(Value::Num(self.len() as f64)),
            "constructor" => builtin(self.class()).map(Value::Builtin),
            _ => None,
        }
    }
}

/// A call of the method `name` on `collection`.
pub(super) fn method<'a>(
    run: &mut Run<'a>,
    collection: &Rc<Collection<'a>>,
    name: &str,
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    let first = args.first().cloned().unwrap_or(Value::Undefined);
    let whole = || Value::Keyed(collection.clone());
    if matches!(name, "add" | "set" | "delete" | "clear")
        && (collection.made_in.is_none() || collection.made_in != run.outer_call())
    {
        return None;
    }
    match name {
        "has" => Some(Value::Bool(collection.place(&first)?.is_some())),
        "get" if collection.is_map => Some(match collection.place(&first)? {
            Some(at) => collection.entries.borrow().get(at)?.1.clone(),
            None => Value::Undefined,
        }),
        "add" if !collection.is_map => {
            collection.put(first.clone(), first)?;
            Some(whole())
        }
        "set" if collection.is_map => {
            collection.put(first, args.get(1).cloned().unwrap_or(Value::Undefined))?;
            Some(whole())
        }
        "delete" => {
            let place = collection.place(&first)?;
            if let Some(at) = place {
                collection.entries.borrow_mut().remove(at);
                collection.written();
            }
            Some(Value::Bool(place.is_some()))
        }
        "clear" => {
            collection.entries.borrow_mut().clear();
            collection.written();
            Some(Value::Undefined)
        }
        "forEach" if args.len() == 1 => {
            let entries = collection.entries()?;
            let writes = collection.writes();
            for (key, value) in &entries {
                run.call(&first, vec![value.clone(), key.clone(), whole()])?;
                // A write on the way may change the rest.
                if collection.writes() != writes {
                    return None;
                }
            }
            Some(Value::Undefined)
        }
        "keys" | "values" | "entries" if args.is_empty() => {
            let part = |(key, value): (Value<'a>, Value<'a>)| match name {
                "keys" => Some(key),
                "values" => Some(value),
                _ => Value::array(vec![key, value]),
            };
            let parts: Option<Vec<_>> = collection.entries()?.into_iter().map(part).collect();
            Some(Value::Iterated(Rc::new(Passing {
                items: parts?,
                over: collection.clone(),
                writes: collection.writes(),
            })))
        }
        _ => None,
    }
}
