//! `Set` and `Map` of the render run.
use super::value::{Scope, Val, list};
use super::{Machine, Run, unknown};
use oxc_ast::ast::{Expression, NewExpression};
use std::cell::RefCell;
use std::rc::Rc;

/// The entries in insertion order. A `Set` holds each value under itself.
pub(super) struct Keyed<'a> {
    pub(super) entries: RefCell<Vec<(Val<'a>, Val<'a>)>>,
    map: bool,
}

impl<'a> Keyed<'a> {
    pub(super) fn has_method(&self, name: &str) -> bool {
        matches!(name, "has" | "delete" | "clear" | "forEach")
            || (self.map && matches!(name, "get" | "set"))
            || (!self.map && name == "add")
    }

    /// What a spread or `Array.from` reads.
    pub(super) fn items(&self) -> Vec<Val<'a>> {
        self.entries
            .borrow()
            .iter()
            .map(|(key, value)| {
                if self.map {
                    list(vec![key.clone(), value.clone()])
                } else {
                    key.clone()
                }
            })
            .collect()
    }

    /// The place of `key`; `NaN` is found and `-0` is `0`.
    fn place(&self, key: &Val<'a>) -> Option<usize> {
        self.entries
            .borrow()
            .iter()
            .position(|(held, _)| held.strictly_equals(key) || held.same(key))
    }

    fn put(&self, key: Val<'a>, value: Val<'a>) {
        let place = self.place(&key);
        let mut entries = self.entries.borrow_mut();
        match place.and_then(|place| entries.get_mut(place)) {
            Some((_, held)) => *held = value,
            None => entries.push((key, value)),
        }
    }
}

impl<'a> Machine<'a> {
    /// `new Set()`, `new Set(list)`, `new Map()` and `new Map(pairs)`.
    pub(super) fn new_collection(
        &mut self,
        made: &'a NewExpression<'a>,
        scope: &Scope<'a>,
    ) -> Run<Val<'a>> {
        let Expression::Identifier(name) = &made.callee else {
            return unknown("new object");
        };
        let map = match self.read_name(name.name.as_str(), scope)? {
            Val::Host("Set") => false,
            Val::Host("Map") => true,
            _ => return unknown("new object"),
        };
        let given = match made.arguments.as_slice() {
            [] => Vec::new(),
            [one] => match one.as_expression() {
                Some(value) => match self.eval(value, scope)? {
                    Val::Undefined | Val::Null => Vec::new(),
                    Val::Arr(values) => values.borrow().clone(),
                    Val::Keyed(held) => held.items(),
                    _ => return unknown("entries of a collection"),
                },
                None => return unknown("entries of a collection"),
            },
            _ => return unknown("entries of a collection"),
        };
        let held = Keyed {
            entries: RefCell::new(Vec::new()),
            map,
        };
        for value in given {
            self.step()?;
            if !map {
                held.put(value.clone(), value);
                continue;
            }
            let Val::Arr(pair) = value else {
                return unknown("entry of a map");
            };
            let pair = pair.borrow();
            let at = |index: usize| pair.get(index).cloned().unwrap_or(Val::Undefined);
            held.put(at(0), at(1));
        }
        Ok(Val::Keyed(Rc::new(held)))
    }

    pub(super) fn keyed_method(
        &mut self,
        held: &Rc<Keyed<'a>>,
        name: &str,
        arguments: Vec<Val<'a>>,
    ) -> Run<Val<'a>> {
        let this = Val::Keyed(Rc::clone(held));
        let mut arguments = arguments.into_iter();
        let key = arguments.next().unwrap_or(Val::Undefined);
        Ok(match name {
            "has" => Val::Bool(held.place(&key).is_some()),
            "get" => held
                .place(&key)
                .and_then(|place| held.entries.borrow().get(place).cloned())
                .map_or(Val::Undefined, |(_, value)| value),
            "add" => {
                held.put(key.clone(), key);
                this
            }
            "set" => {
                held.put(key, arguments.next().unwrap_or(Val::Undefined));
                this
            }
            "delete" => match held.place(&key) {
                Some(place) => {
                    held.entries.borrow_mut().remove(place);
                    Val::Bool(true)
                }
                None => Val::Bool(false),
            },
            "clear" => {
                held.entries.borrow_mut().clear();
                Val::Undefined
            }
            "forEach" => {
                let entries = held.entries.borrow().clone();
                for (at, value) in &entries {
                    self.call(&key, vec![value.clone(), at.clone(), this.clone()])?;
                    if held.entries.borrow().len() != entries.len() {
                        return unknown("collection changed while it is read");
                    }
                }
                Val::Undefined
            }
            _ => return unknown("collection method"),
        })
    }
}
