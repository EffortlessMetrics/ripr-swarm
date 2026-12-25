//! The JavaScript, React and test-library functions the render run knows.

use super::Machine;
use super::value::*;
use std::rc::Rc;

const STRING_METHODS: &[&str] = &[
    "toUpperCase",
    "toLowerCase",
    "trim",
    "split",
    "slice",
    "includes",
    "startsWith",
    "endsWith",
    "replace",
    "toString",
];
const ARRAY_METHODS: &[&str] = &["map", "filter", "slice", "join"];
const HOOKS: &[&str] = &[
    "useState",
    "useReducer",
    "useRef",
    "useMemo",
    "useCallback",
    "useEffect",
    "useLayoutEffect",
];
const MATH: &[&str] = &["round", "floor", "ceil", "abs", "min", "max"];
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

/// What a library module exports under `name`.
pub(super) fn library_export<'a>(module: &str, name: &str) -> Option<Val<'a>> {
    let found = match module {
        "react" => match name {
            "Fragment" => return Some(Val::Host("React.Fragment")),
            _ => known(HOOKS, name)?,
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
        "vitest" | "@jest/globals" => match name {
            "expect" => "expect",
            "vi" | "jest" => return Some(Val::Host("vi")),
            _ => return None,
        },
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
                Fun::Mock(_) if matches!(name, "mockReturnValue" | "mockClear" | "mockReset") => {
                    Ok(method())
                }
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
                ("vi", "fn")
                | ("userEvent", "setup" | "click" | "type" | "clear")
                | ("fireEvent", "click" | "change" | "submit" | "keyDown" | "keyUp") => {
                    Ok(method())
                }
                _ => unknown("library member"),
            },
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
            ("expect", Some(value)) if arguments.len() == 1 => {
                Ok(Val::Fun(Rc::new(Fun::Matcher(value, false, Rc::from("")))))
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
                let Fun::Mock(mock) = function.as_ref() else {
                    return unknown("function method");
                };
                match name {
                    "mockReturnValue" => {
                        *mock.result.borrow_mut() = arguments.into_iter().next();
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
            ("vi", body) => Ok(self.new_mock(body)),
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
            "map" => {
                let mut out = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    out.push(each(self, index, value)?);
                }
                list(out)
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
            _ => return unknown("array method"),
        })
    }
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
        ("replace", [Val::Str(from), Val::Str(to)]) if !to.contains('$') => {
            text(&held.replacen(from.as_ref(), to, 1))
        }
        _ => return unknown("string method"),
    })
}
