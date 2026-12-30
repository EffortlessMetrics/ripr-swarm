//! The JavaScript, React and test-library functions the render run knows.

use super::Machine;
use super::react::Element;
use super::value::*;
use std::rc::Rc;

const STRING_METHODS: &[&str] = &[
    "toUpperCase",
    "toLowerCase",
    "trim",
    "trimStart",
    "trimEnd",
    "split",
    "slice",
    "includes",
    "startsWith",
    "endsWith",
    "charAt",
    "replace",
    "repeat",
    "padStart",
    "toString",
];
const ARRAY_METHODS: &[&str] = &[
    "map",
    "filter",
    "reduce",
    "slice",
    "join",
    "sort",
    "some",
    "every",
    "find",
    "findIndex",
    "includes",
    "indexOf",
    "concat",
    "reverse",
    "forEach",
    "push",
];
const HOOKS: &[&str] = &[
    "useState",
    "useReducer",
    "useRef",
    "useMemo",
    "useCallback",
    "useEffect",
    "useLayoutEffect",
    "useContext",
];
const MATH: &[&str] = &["round", "floor", "ceil", "abs", "min", "max", "trunc"];
/// Whole-page queries of `screen`, and the same names on a render result.
fn is_query(name: &str) -> bool {
    [
        "getBy",
        "getAllBy",
        "queryBy",
        "queryAllBy",
        "findBy",
        "findAllBy",
    ]
    .iter()
    .any(|verb| name.starts_with(verb))
}

fn known(names: &[&'static str], name: &str) -> Option<&'static str> {
    names.iter().copied().find(|known| *known == name)
}

/// `ArrowLeft`, not `createLucideIcon` or `icons`.
fn is_component_name(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_uppercase())
}

/// A package that is read as a library and never looked for in the project.
pub(super) fn is_known_module(module: &str) -> bool {
    matches!(
        module,
        "react"
            | "@testing-library/react"
            | "@testing-library/user-event"
            | "vitest"
            | "@jest/globals"
            | "classnames"
            | "clsx"
            | "lucide-react"
    ) || module.starts_with("react-icons/")
}

/// What a library module exports under `name`.
pub(super) fn library_export<'a>(module: &str, name: &str) -> Option<Val<'a>> {
    let found = match module {
        "react" => match name {
            "default" | "*" => return Some(Val::Host("React")),
            "Fragment" => return Some(Val::Host("React.Fragment")),
            _ => known(HOOKS, name).or_else(|| known(&["createContext", "memo"], name))?,
        },
        "@testing-library/user-event" => match name {
            "default" | "userEvent" => return Some(Val::Host("userEvent")),
            _ => return None,
        },
        "@testing-library/react" => match name {
            "screen" => return Some(Val::Host("screen")),
            "fireEvent" => return Some(Val::Host("fireEvent")),
            _ => known(&["render", "renderHook", "act", "within"], name)?,
        },
        "classnames" | "clsx" if matches!(name, "default" | "clsx") => "classnames",
        "vitest" | "@jest/globals" => match name {
            "expect" => "expect",
            "vi" | "jest" => return Some(Val::Host("vi")),
            _ => return None,
        },
        // An icon draws an `svg` without any text.
        "lucide-react" if is_component_name(name) && name != "Icon" => return Some(text("svg")),
        _ if module.starts_with("react-icons/") && is_component_name(name) => {
            return Some(text("svg"));
        }
        _ => return None,
    };
    Some(native(found))
}

pub(super) fn global<'a>(name: &str) -> Option<Val<'a>> {
    Some(match name {
        "undefined" => Val::Undefined,
        "NaN" => Val::Num(f64::NAN),
        "Infinity" => Val::Num(f64::INFINITY),
        "Math" => Val::Host("Math"),
        "Object" => Val::Host("Object"),
        "Array" => Val::Host("Array"),
        "Set" => Val::Host("Set"),
        "Map" => Val::Host("Map"),
        "vi" | "jest" => Val::Host("vi"),
        "String" => native("String"),
        "Number" => native("Number"),
        "Boolean" => native("Boolean"),
        "expect" => native("expect"),
        _ => return None,
    })
}

impl<'a> Machine<'a> {
    pub(super) fn member(&mut self, object: &Val<'a>, name: &str) -> Run<Val<'a>> {
        let method = || Val::Fun(Rc::new(Fun::Method(object.clone(), Rc::from(name))));
        match object {
            Val::Undefined | Val::Null => unknown("member of null or undefined"),
            Val::Str(held) => match name {
                "length" => Ok(Val::Num(held.encode_utf16().count() as f64)),
                _ if STRING_METHODS.contains(&name) => Ok(method()),
                _ => unknown("string member"),
            },
            Val::Num(_) if matches!(name, "toFixed" | "toString") => Ok(method()),
            Val::Arr(values) => match name {
                "length" => Ok(Val::Num(values.borrow().len() as f64)),
                _ if ARRAY_METHODS.contains(&name) => Ok(method()),
                _ => unknown("array member"),
            },
            Val::Keyed(held) => match name {
                "size" => Ok(Val::Num(held.entries.borrow().len() as f64)),
                _ if held.has_method(name) => Ok(method()),
                _ => unknown("collection member"),
            },
            Val::Obj(held) => match held.get(name) {
                Some(value) => Ok(value),
                None if !held.open => match name {
                    "toString" | "hasOwnProperty" | "constructor" | "valueOf" | "__proto__" => {
                        unknown("inherited member")
                    }
                    _ => Ok(Val::Undefined),
                },
                None => match name {
                    "preventDefault" | "stopPropagation" if held.get("$prevented").is_some() => {
                        Ok(method())
                    }
                    "Provider" if held.get("$default").is_some() => Ok(super::value::object(
                        vec![("$provider", object.clone())],
                        true,
                    )),
                    "unmount" | "rerender" if held.get("$root").is_some() => Ok(method()),
                    _ if is_query(name) && held.get("container").is_some() => Ok(method()),
                    _ => unknown("runtime object member"),
                },
            },
            Val::Fun(function) => match function.as_ref() {
                Fun::Matcher(value, negated, chain) if chain.is_empty() => {
                    Ok(Val::Fun(Rc::new(if name == "not" && !negated {
                        Fun::Matcher(value.clone(), true, Rc::from(""))
                    } else {
                        Fun::Matcher(value.clone(), *negated, Rc::from(name))
                    })))
                }
                Fun::Mock(_)
                    if matches!(name, "mockReturnValue" | "mockImplementation" | "mockClear") =>
                {
                    Ok(method())
                }
                Fun::Native("Number") if name == "isInteger" => Ok(method()),
                _ => unknown("function member"),
            },
            Val::Node(path) => self.node_member(path, name),
            Val::Host(host) => match (*host, name) {
                ("Math", _) => known(MATH, name).map_or(unknown("Math member"), |name| {
                    Ok(Val::Fun(Rc::new(Fun::Method(
                        object.clone(),
                        Rc::from(name),
                    ))))
                }),
                ("screen", _) if is_query(name) => Ok(method()),
                ("React", _) => library_export("react", name).map_or(unknown("React member"), Ok),
                ("Object", "keys" | "values" | "entries")
                | ("Array", "isArray" | "from")
                | ("vi", "fn" | "mocked" | "hoisted" | "clearAllMocks")
                | ("userEvent", "setup" | "click" | "type" | "clear")
                | ("fireEvent", "click" | "change" | "submit" | "keyDown" | "keyUp") => {
                    Ok(method())
                }
                _ => unknown("library member"),
            },
            Val::Element(element) if name == "props" => Ok(Val::Obj(Rc::new(Object {
                fields: std::cell::RefCell::new(element.props.clone()),
                open: false,
            }))),
            _ => unknown("member"),
        }
    }

    fn node_member(&mut self, path: &Rc<str>, name: &str) -> Run<Val<'a>> {
        let element = self.page_element(path)?;
        match name {
            "textContent" => Ok(text(&element.text_content())),
            "tagName" | "nodeName" => Ok(text(&element.tag.to_ascii_uppercase())),
            "className" => Ok(Val::Str(
                element.attribute("class")?.unwrap_or_else(|| Rc::from("")),
            )),
            "id" => Ok(Val::Str(
                element.attribute("id")?.unwrap_or_else(|| Rc::from("")),
            )),
            "value" => self.input_value(path),
            "checked" => self.checked(path).map(Val::Bool),
            "getAttribute" | "querySelector" | "querySelectorAll" => Ok(Val::Fun(Rc::new(
                Fun::Method(Val::Node(Rc::clone(path)), Rc::from(name)),
            ))),
            _ => unknown("element member"),
        }
    }

    pub(super) fn native_call(&mut self, name: &str, arguments: Vec<Val<'a>>) -> Run<Val<'a>> {
        let first = arguments.first().cloned();
        if HOOKS.contains(&name) {
            return self.hook(name, arguments);
        }
        match (name, first) {
            ("String", Some(value)) => value.to_text().map(Val::Str),
            ("Number", Some(value)) => value.to_number().map(Val::Num),
            ("Boolean", Some(value)) => Ok(Val::Bool(value.truthy())),
            ("expect", Some(value)) if matches!(arguments.as_slice(), [_] | [_, Val::Str(_)]) => {
                Ok(Val::Fun(Rc::new(Fun::Matcher(value, false, Rc::from("")))))
            }
            ("classnames", _) => {
                let mut names = Vec::new();
                for argument in &arguments {
                    class_names(argument, &mut names)?;
                }
                Ok(text(&names.join(" ")))
            }
            ("createContext", first) => {
                let fields = vec![("$default", first.unwrap_or(Val::Undefined))];
                Ok(object(fields, true))
            }
            ("memo", Some(component)) if arguments.len() == 1 => {
                Ok(object(vec![("$memo", component)], true))
            }
            ("render", Some(element)) if arguments.len() == 2 => {
                let Some(Val::Obj(options)) = arguments.get(1) else {
                    return unknown("render options");
                };
                let wrapper = match options.fields.borrow().as_slice() {
                    [(name, wrapper)] if name.as_ref() == "wrapper" => wrapper.clone(),
                    _ => return unknown("render options"),
                };
                let element = Val::Element(Rc::new(Element {
                    kind: self.component_kind(wrapper)?,
                    key: None,
                    props: vec![(Rc::from("children"), element)],
                }));
                self.native_call("render", vec![element])
            }
            ("render", Some(element)) if arguments.len() == 1 => {
                let index = self.mount(element, None)?;
                Ok(object(
                    vec![
                        ("$root", Val::Num(index as f64)),
                        ("container", Val::Node(Rc::from(format!("r{index}")))),
                    ],
                    true,
                ))
            }
            ("renderHook", Some(callback)) if arguments.len() == 1 => {
                let result = object(Vec::new(), false);
                let Val::Obj(held) = &result else {
                    return unknown("hook result");
                };
                let index = self.mount(callback, Some(Rc::clone(held)))?;
                Ok(object(
                    vec![("$root", Val::Num(index as f64)), ("result", result)],
                    true,
                ))
            }
            ("act", Some(callback)) if !self.in_act => {
                self.entering_test = true;
                self.in_act = true;
                self.call(&callback, Vec::new())?;
                self.in_act = false;
                self.settle()?;
                Ok(Val::Undefined)
            }
            ("within", Some(node @ Val::Node(_))) => Ok(object(vec![("container", node)], true)),
            _ => unknown("library call"),
        }
    }

    pub(super) fn method_call(
        &mut self,
        receiver: &Val<'a>,
        name: &str,
        arguments: Vec<Val<'a>>,
    ) -> Run<Val<'a>> {
        match receiver {
            Val::Str(held) => string_method(held, name, &arguments),
            Val::Num(held) => number_method(*held, name, &arguments),
            Val::Arr(values) => {
                let values = Rc::clone(values);
                self.array_method(&values, name, arguments)
            }
            Val::Keyed(held) => {
                let held = Rc::clone(held);
                self.keyed_method(&held, name, arguments)
            }
            Val::Node(path) => {
                let Some(Val::Str(argument)) = arguments.first() else {
                    return unknown("element method argument");
                };
                match name {
                    "getAttribute" => Ok(self
                        .page_element(path)?
                        .attribute(argument)?
                        .map_or(Val::Null, Val::Str)),
                    "querySelector" => Ok(self
                        .select(path, argument)?
                        .into_iter()
                        .next()
                        .map_or(Val::Null, Val::Node)),
                    _ => Ok(list(
                        self.select(path, argument)?
                            .into_iter()
                            .map(Val::Node)
                            .collect(),
                    )),
                }
            }
            Val::Obj(held) => match name {
                "preventDefault" => {
                    held.set("$prevented", Val::Bool(true));
                    Ok(Val::Undefined)
                }
                "stopPropagation" => {
                    held.set("$stopped", Val::Bool(true));
                    Ok(Val::Undefined)
                }
                "unmount" | "rerender" => {
                    let Some(Val::Num(root)) = held.get("$root") else {
                        return unknown("render result");
                    };
                    let index = whole(root)?;
                    if name == "unmount" {
                        self.unmount(index)?;
                        return Ok(Val::Undefined);
                    }
                    let (Some(element), Some(root)) =
                        (arguments.into_iter().next(), self.tree.roots.get_mut(index))
                    else {
                        return unknown("rerender");
                    };
                    if root.hook.is_some() {
                        return unknown("rerender of a hook");
                    }
                    root.element = element;
                    self.tree.changed = true;
                    self.settle()?;
                    Ok(Val::Undefined)
                }
                _ => match held.get("container") {
                    Some(Val::Node(path)) => self.query(Some(&path), name, &arguments),
                    _ => unknown("query on another object"),
                },
            },
            Val::Fun(function) => {
                let mock = match (function.as_ref(), arguments.first()) {
                    (Fun::Mock(mock), _) => mock,
                    // `Number.isInteger(value)`.
                    (Fun::Native("Number"), Some(value)) => {
                        return Ok(Val::Bool(matches!(value, Val::Num(held)
                            if held.is_finite() && same_number(held.fract(), 0.0))));
                    }
                    _ => return unknown("function method"),
                };
                match name {
                    "mockReturnValue" => {
                        *mock.result.borrow_mut() = arguments.into_iter().next().map(Answer::Value);
                    }
                    "mockImplementation" => {
                        *mock.result.borrow_mut() = arguments.into_iter().next().map(Answer::Call);
                    }
                    "mockClear" => {
                        mock.calls.borrow_mut().clear();
                        mock.shared.set(false);
                    }
                    _ => return unknown("mock method"),
                }
                Ok(receiver.clone())
            }
            Val::Host(host) => self.host_call(host, name, arguments),
            _ => unknown("method"),
        }
    }

    fn host_call(&mut self, host: &str, name: &str, arguments: Vec<Val<'a>>) -> Run<Val<'a>> {
        let first = arguments.first().cloned();
        match (host, first) {
            ("Math", _) => math(name, &arguments),
            ("vi", Some(value)) if name == "mocked" => Ok(value),
            ("vi", None) if name == "clearAllMocks" => {
                self.clear_calls();
                Ok(Val::Undefined)
            }
            ("vi", Some(body)) if name == "hoisted" => self.call(&body, Vec::new()),
            ("vi", body) if name == "fn" => Ok(self.new_mock(body)),
            ("Array", Some(Val::Arr(values))) if name == "from" && arguments.len() == 1 => {
                Ok(list(values.borrow().clone()))
            }
            ("Array", Some(Val::Keyed(held))) if name == "from" && arguments.len() == 1 => {
                Ok(list(held.items()))
            }
            ("Array", Some(value)) if name == "isArray" => {
                Ok(Val::Bool(matches!(value, Val::Arr(_))))
            }
            ("Object", Some(Val::Obj(held))) if !held.open => {
                // Integer-like keys would be listed first, in number order.
                let fields = held.fields.borrow();
                if fields
                    .iter()
                    .any(|(key, _)| key.starts_with(|ch: char| ch.is_ascii_digit()))
                {
                    return unknown("numeric object keys");
                }
                Ok(list(
                    fields
                        .iter()
                        .map(|(key, value)| match name {
                            "keys" => Val::Str(Rc::clone(key)),
                            "values" => value.clone(),
                            _ => list(vec![Val::Str(Rc::clone(key)), value.clone()]),
                        })
                        .collect(),
                ))
            }

            ("screen", _) => self.query(None, name, &arguments),
            ("userEvent", None) if name == "setup" => Ok(Val::Host("userEvent")),
            ("userEvent", Some(Val::Node(path))) => {
                if self.page_listens_to_pointer_or_focus() {
                    return unknown("pointer or focus handlers");
                }
                match (name, arguments.get(1)) {
                    ("click", None) => self.click(&path)?,
                    ("type", Some(Val::Str(typed))) if arguments.len() == 2 => {
                        let typed = Rc::clone(typed);
                        self.type_text(&path, &typed)?;
                    }
                    ("clear", None) => self.change_value(&path, text(""))?,
                    _ => return unknown("user action"),
                }
                Ok(Val::Undefined)
            }
            ("fireEvent", Some(Val::Node(path))) => {
                let init = match arguments.get(1) {
                    None => Vec::new(),
                    Some(Val::Obj(init)) if !init.open => init.fields.borrow().clone(),
                    Some(_) => return unknown("event fields"),
                };
                match name {
                    "click" if init.is_empty() => self.click(&path)?,
                    "change" => {
                        let value = match init.as_slice() {
                            [(field, Val::Obj(target))] if field.as_ref() == "target" => {
                                target.get("value")
                            }
                            _ => None,
                        };
                        match value {
                            Some(value @ Val::Str(_)) => self.change_value(&path, value)?,
                            _ => return unknown("change event fields"),
                        }
                    }
                    "keyDown" | "keyUp" | "submit" => {
                        let handler = match name {
                            "keyDown" => "onKeyDown",
                            "keyUp" => "onKeyUp",
                            _ => "onSubmit",
                        };
                        let fields = init
                            .iter()
                            .map(|(field, value)| (field.as_ref(), value.clone()))
                            .collect();
                        self.dispatch(&path, handler, fields)?;
                        self.settle()?;
                    }
                    _ => return unknown("event"),
                }
                Ok(Val::Undefined)
            }
            _ => unknown("library call"),
        }
    }

    fn page_listens_to_pointer_or_focus(&self) -> bool {
        self.tree.roots.iter().any(|root| {
            root.page.descendants().iter().any(|element| {
                element.props.iter().any(|(name, _)| {
                    [
                        "onMouse",
                        "onPointer",
                        "onFocus",
                        "onBlur",
                        "onKeyPress",
                        "style",
                    ]
                    .iter()
                    .any(|handler| name.starts_with(handler))
                })
            })
        })
    }

    fn array_method(
        &mut self,
        held: &Rc<std::cell::RefCell<Vec<Val<'a>>>>,
        name: &str,
        arguments: Vec<Val<'a>>,
    ) -> Run<Val<'a>> {
        if matches!(name, "push" | "reverse" | "sort") {
            self.may_change(&Val::Arr(Rc::clone(held)))?;
        }
        let values = held.borrow().clone();
        let first = arguments.first().cloned();
        let each = |machine: &mut Self, index: usize, value: &Val<'a>| match &first {
            Some(callback) => machine.call(
                callback,
                vec![
                    value.clone(),
                    Val::Num(index as f64),
                    Val::Arr(Rc::clone(held)),
                ],
            ),
            None => unknown("array callback"),
        };
        Ok(match name {
            "map" | "forEach" => {
                let mut out = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    out.push(each(self, index, value)?);
                }
                if name == "map" {
                    list(out)
                } else {
                    Val::Undefined
                }
            }
            "filter" => {
                let mut out = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    if each(self, index, value)?.truthy() {
                        out.push(value.clone());
                    }
                }
                list(out)
            }
            "some" | "every" | "find" | "findIndex" => {
                let mut hit = None;
                for (index, value) in values.iter().enumerate() {
                    if each(self, index, value)?.truthy() == (name != "every") {
                        hit = Some((index, value.clone()));
                        break;
                    }
                }
                match name {
                    "some" => Val::Bool(hit.is_some()),
                    "every" => Val::Bool(hit.is_none()),
                    "find" => hit.map_or(Val::Undefined, |(_, value)| value),
                    _ => Val::Num(hit.map_or(-1.0, |(index, _)| index as f64)),
                }
            }
            "push" => {
                held.borrow_mut().extend(arguments);
                Val::Num(held.borrow().len() as f64)
            }
            "reduce" => {
                let mut rest = values.iter().enumerate();
                let mut total = match arguments.get(1) {
                    Some(start) => start.clone(),
                    None => match rest.next() {
                        Some((_, value)) => value.clone(),
                        None => return unknown("reduce of an empty array"),
                    },
                };
                let Some(callback) = &first else {
                    return unknown("array callback");
                };
                for (index, value) in rest {
                    total =
                        self.call(callback, vec![total, value.clone(), Val::Num(index as f64)])?;
                }
                total
            }
            "slice" => list(
                slice_range(values.len(), &arguments)?
                    .filter_map(|index| values.get(index).cloned())
                    .collect(),
            ),
            "join" => {
                let by = match &first {
                    None | Some(Val::Undefined) => Rc::from(","),
                    Some(by) => by.to_text()?,
                };
                let mut parts = Vec::new();
                for value in &values {
                    parts.push(if value.is_nullish() {
                        Rc::from("")
                    } else {
                        value.to_text()?
                    });
                }
                text(&parts.join(&*by))
            }
            "includes" | "indexOf" => {
                let Some(wanted) = &first else {
                    return unknown("array search");
                };
                let at = values
                    .iter()
                    .position(|value| value.strictly_equals(wanted));
                if name == "includes" {
                    Val::Bool(at.is_some())
                } else {
                    Val::Num(at.map_or(-1.0, |index| index as f64))
                }
            }
            "concat" => {
                let mut out = values;
                for argument in arguments {
                    match argument {
                        Val::Arr(more) => out.extend(more.borrow().iter().cloned()),
                        other => out.push(other),
                    }
                }
                list(out)
            }
            "reverse" => {
                held.borrow_mut().reverse();
                Val::Arr(Rc::clone(held))
            }
            "sort" => {
                let sorted = self.sorted(values, first.as_ref())?;
                *held.borrow_mut() = sorted;
                Val::Arr(Rc::clone(held))
            }
            _ => return unknown("array method"),
        })
    }

    /// A stable insertion sort, so that the comparator may stop the run.
    fn sorted(&mut self, values: Vec<Val<'a>>, by: Option<&Val<'a>>) -> Run<Vec<Val<'a>>> {
        let mut out: Vec<Val<'a>> = Vec::with_capacity(values.len());
        for value in values {
            let mut at = out.len();
            while let Some(before) = at.checked_sub(1).and_then(|index| out.get(index)) {
                let later = match by {
                    Some(by) => {
                        self.call(by, vec![before.clone(), value.clone()])?
                            .to_number()?
                            > 0.0
                    }
                    None => {
                        let (a, b) = (before.to_text()?, value.to_text()?);
                        if !a.is_ascii() || !b.is_ascii() {
                            return unknown("order of non-ASCII text");
                        }
                        a > b
                    }
                };
                if !later {
                    break;
                }
                at -= 1;
            }
            out.insert(at, value);
        }
        Ok(out)
    }
}

/// What the `classnames` and `clsx` packages collect from one argument.
fn class_names(value: &Val<'_>, names: &mut Vec<String>) -> Run<()> {
    match value {
        _ if !value.truthy() => {}
        Val::Str(_) | Val::Num(_) => names.push(value.to_text()?.to_string()),
        Val::Arr(values) => {
            for value in values.borrow().iter() {
                class_names(value, names)?;
            }
        }
        Val::Obj(held) if !held.open => {
            let fields = held.fields.borrow();
            let named = fields.iter().filter(|(_, value)| value.truthy());
            names.extend(named.map(|(name, _)| name.to_string()));
        }
        Val::Bool(_) => {}
        _ => return unknown("class name"),
    }
    Ok(())
}

/// The index range of `slice(start, end)`.
fn slice_range(length: usize, arguments: &[Val<'_>]) -> Run<std::ops::Range<usize>> {
    let bound = |argument: Option<&Val<'_>>, missing: usize| match argument {
        None | Some(Val::Undefined) => Ok(missing),
        Some(value) => {
            let at = value.to_number()?.trunc();
            let at = if at < 0.0 { at + length as f64 } else { at };
            whole(at.clamp(0.0, length as f64))
        }
    };
    let start = bound(arguments.first(), 0)?;
    Ok(start..bound(arguments.get(1), length)?.max(start))
}

fn math<'a>(name: &str, arguments: &[Val<'a>]) -> Run<Val<'a>> {
    let mut numbers = Vec::new();
    for argument in arguments {
        let number = argument.to_number()?;
        if number.is_nan() {
            return unknown("Math of NaN");
        }
        numbers.push(number);
    }
    let result = match (name, numbers.as_slice()) {
        ("min", [_, ..]) => numbers.iter().copied().fold(f64::INFINITY, f64::min),
        ("max", [_, ..]) => numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ("round", [value]) => {
            let floor = value.floor();
            if value - floor >= 0.5 {
                floor + 1.0
            } else {
                floor
            }
        }
        ("floor", [value]) => value.floor(),
        ("ceil", [value]) => value.ceil(),
        ("abs", [value]) => value.abs(),
        _ => return unknown("Math call"),
    };
    Ok(Val::Num(result))
}

fn number_method<'a>(held: f64, name: &str, arguments: &[Val<'a>]) -> Run<Val<'a>> {
    match (name, arguments) {
        ("toString", []) => Val::Num(held).to_text().map(Val::Str),
        ("toFixed", [] | [_]) => {
            let digits = match arguments.first() {
                Some(digits) => digits.to_number()?,
                None => 0.0,
            };
            let digits = whole(digits.trunc())?;
            if digits > 10 || !held.is_finite() || held.abs() >= 1e15 {
                return unknown("toFixed range");
            }
            // `-0` is written without its sign.
            let held = held + 0.0;
            // An exact tie rounds up in JavaScript and to even in Rust.
            let scaled = held * 10f64.powi(i32::try_from(digits).unwrap_or(0));
            if same_number(scaled.fract().abs(), 0.5) {
                return unknown("toFixed tie");
            }
            Ok(text(&format!("{held:.digits$}")))
        }
        _ => unknown("number method"),
    }
}

fn string_method<'a>(held: &str, name: &str, arguments: &[Val<'a>]) -> Run<Val<'a>> {
    let ascii = held.is_ascii();
    Ok(match (name, arguments) {
        ("toString", []) => text(held),
        ("toUpperCase", []) if ascii => text(&held.to_ascii_uppercase()),
        ("toLowerCase", []) if ascii => text(&held.to_ascii_lowercase()),
        ("trim", []) => text(held.trim()),
        ("trimStart", []) => text(held.trim_start()),
        ("trimEnd", []) => text(held.trim_end()),
        ("includes", [Val::Str(part)]) => Val::Bool(held.contains(part.as_ref())),
        ("startsWith", [Val::Str(part)]) => Val::Bool(held.starts_with(part.as_ref())),
        ("endsWith", [Val::Str(part)]) => Val::Bool(held.ends_with(part.as_ref())),
        ("split", [Val::Str(by)]) if !by.is_empty() => {
            list(held.split(by.as_ref()).map(text).collect())
        }
        ("split", [Val::Str(_)]) if ascii => list(
            held.chars()
                .map(|ch| text(ch.encode_utf8(&mut [0; 4])))
                .collect(),
        ),
        ("slice", [] | [_] | [_, _]) if ascii => {
            text(held.get(slice_range(held.len(), arguments)?).unwrap_or(""))
        }
        ("charAt", [Val::Num(at)]) if ascii && at.fract() == 0.0 => {
            let found = held
                .char_indices()
                .find(|(index, _)| same_number(*index as f64, *at));
            text(&found.map(|(_, ch)| ch.to_string()).unwrap_or_default())
        }
        ("replace", [Val::Str(from), Val::Str(to)]) if !to.contains('$') => {
            text(&held.replacen(from.as_ref(), to, 1))
        }
        ("repeat", [Val::Num(times)]) if (0.0..=100.0).contains(times) => {
            text(&held.repeat(whole(*times)?))
        }
        ("padStart", [Val::Num(width), Val::Str(fill)])
            if ascii && fill.len() == 1 && (0.0..=100.0).contains(width) =>
        {
            let missing = whole(*width)?.saturating_sub(held.len());
            text(&format!("{}{held}", fill.repeat(missing)))
        }
        _ => return unknown("string method"),
    })
}
