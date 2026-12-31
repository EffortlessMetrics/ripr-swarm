//! Function components and the page elements they render.

use super::Machine;
use super::value::*;
use std::rc::Rc;

pub(super) enum ElementKind<'a> {
    Tag(&'a str),
    Fragment,
    Component(Val<'a>),
    /// `<Context.Provider>`; the value is the context object.
    Provider(Val<'a>),
}

/// What JSX evaluates to: a description, rendered later.
pub(super) struct Element<'a> {
    pub(super) kind: ElementKind<'a>,
    pub(super) key: Option<Rc<str>>,
    pub(super) props: Vec<(Rc<str>, Val<'a>)>,
}

/// A rendered page element, named by its position in the page.
pub(super) struct PageElement<'a> {
    pub(super) tag: &'a str,
    pub(super) path: Rc<str>,
    pub(super) props: Vec<(Rc<str>, Val<'a>)>,
    pub(super) children: Vec<PageChild<'a>>,
}

pub(super) enum PageChild<'a> {
    Text(String),
    Element(PageElement<'a>),
}

pub(super) fn prop<'a>(props: &[(Rc<str>, Val<'a>)], name: &str) -> Option<Val<'a>> {
    props
        .iter()
        .find(|(held, _)| held.as_ref() == name)
        .map(|(_, value)| value.clone())
}

/// React writes the value of a `textarea` as its text.
fn textarea_text<'a>(props: &[(Rc<str>, Val<'a>)]) -> Run<Option<PageChild<'a>>> {
    let given = |name| match prop(props, name) {
        None | Some(Val::Undefined | Val::Null) => None,
        value => value,
    };
    match (given("value"), given("defaultValue")) {
        (None, None) => Ok(None),
        (Some(value @ (Val::Str(_) | Val::Num(_))), None)
        | (None, Some(value @ (Val::Str(_) | Val::Num(_)))) => {
            Ok(Some(PageChild::Text(value.to_text()?.to_string())))
        }
        _ => unknown("textarea value"),
    }
}

impl<'a> Machine<'a> {
    pub(super) fn component_kind(&self, value: Val<'a>) -> Run<ElementKind<'a>> {
        match &value {
            Val::Fun(function) if matches!(function.as_ref(), Fun::Closure(_)) => {
                Ok(ElementKind::Component(value))
            }
            Val::Host("React.Fragment") => Ok(ElementKind::Fragment),
            Val::Str(tag) if tag.as_ref() == "svg" => Ok(ElementKind::Tag("svg")),
            Val::Obj(held) => match (held.get("$provider"), held.get("$memo")) {
                (Some(context), _) => Ok(ElementKind::Provider(context)),
                (_, Some(component)) => self.component_kind(component),
                _ => unknown("element type"),
            },
            _ => unknown("element type"),
        }
    }

    pub(super) fn render_value(
        &mut self,
        value: &Val<'a>,
        path: &str,
        out: &mut Vec<PageChild<'a>>,
    ) -> Run<()> {
        self.step()?;
        match value {
            Val::Undefined | Val::Null | Val::Bool(_) => {}
            Val::Num(_) | Val::Str(_) => out.push(PageChild::Text(value.to_text()?.to_string())),
            Val::Arr(values) => {
                let mut keys: Vec<Rc<str>> = Vec::new();
                for (index, value) in values.borrow().iter().enumerate() {
                    let key = match value {
                        Val::Element(element) => element.key.as_ref(),
                        _ => None,
                    };
                    if let Some(key) = key {
                        if keys.contains(key) {
                            return unknown("two children with one key");
                        }
                        keys.push(Rc::clone(key));
                    }
                    let step = match key {
                        Some(key) => format!("{path}.k:{key}"),
                        None => format!("{path}.{index}"),
                    };
                    self.render_value(value, &step, out)?;
                }
            }
            Val::Element(element) => match &element.kind {
                ElementKind::Fragment => {
                    if let Some(children) = prop(&element.props, "children") {
                        self.render_value(&children, &format!("{path}/f"), out)?;
                    }
                }
                ElementKind::Provider(context) => {
                    let held = prop(&element.props, "value").unwrap_or(Val::Undefined);
                    self.tree.contexts.push((context.clone(), held));
                    if let Some(children) = prop(&element.props, "children") {
                        self.render_value(&children, &format!("{path}/p"), out)?;
                    }
                    self.tree.contexts.pop();
                }
                ElementKind::Component(component) => {
                    let props = Val::Obj(Rc::new(Object {
                        fields: std::cell::RefCell::new(element.props.clone()),
                        open: false,
                    }));
                    let path: Rc<str> = Rc::from(format!("{path}/c"));
                    self.with_instance(&path, component, |machine| {
                        let rendered = machine.call(component, vec![props])?;
                        machine.depth += 1;
                        machine.render_value(&rendered, &path, out)?;
                        machine.depth -= 1;
                        Ok(())
                    })?;
                }
                ElementKind::Tag(tag) => {
                    // React leaves out what is in the first two and moves the
                    // others to the head of the page, except a drawing's title.
                    let elsewhere = match *tag {
                        "noscript" | "template" | "meta" | "link" => true,
                        "title" => !path.split('/').any(|part| part == "svg"),
                        _ => false,
                    };
                    if elsewhere {
                        return unknown("element that is not on the page");
                    }
                    let path = format!("{path}/{tag}");
                    let mut children = Vec::new();
                    if let Some(inner) = prop(&element.props, "children") {
                        if matches!(*tag, "textarea" | "input") {
                            return unknown("children of an input");
                        }
                        self.render_value(&inner, &path, &mut children)?;
                    }
                    if *tag == "textarea" {
                        children.extend(textarea_text(&element.props)?);
                    }
                    out.push(PageChild::Element(PageElement {
                        tag,
                        path: Rc::from(path),
                        props: element.props.clone(),
                        children,
                    }));
                }
            },
            _ => return unknown("rendered value"),
        }
        Ok(())
    }
}
