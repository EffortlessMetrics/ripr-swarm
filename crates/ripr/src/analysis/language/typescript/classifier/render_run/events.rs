//! Events of the bounded render run: clicks, changes and typed text.

use super::Machine;
use super::react::prop;
use super::value::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn is_text_input(tag: &str, props: &[(Rc<str>, Val<'_>)]) -> Run<bool> {
    let kind = match prop(props, "type") {
        None => None,
        Some(value) => Some(value.to_text()?),
    };
    let plain = tag == "textarea"
        || (tag == "input" && matches!(kind.as_deref(), None | Some("text" | "search")));
    Ok(plain
        && ![
            "maxLength",
            "readOnly",
            "defaultValue",
            "pattern",
            "onInput",
        ]
        .iter()
        .any(|name| prop(props, name).is_some()))
}

/// The props written on a page element, in order.
type Props<'a> = Vec<(Rc<str>, Val<'a>)>;

impl<'a> Machine<'a> {
    pub(super) fn page_props(&self, path: &str) -> Run<(&'a str, Props<'a>)> {
        let element = self.page_element(path)?;
        Ok((element.tag, element.props.clone()))
    }

    /// The element at `path` and the elements around it, innermost first.
    #[expect(clippy::type_complexity, reason = "a path and its props, read once")]
    pub(super) fn page_chain(&self, path: &str) -> Run<Vec<(Rc<str>, Vec<(Rc<str>, Val<'a>)>)>> {
        let mut chain = Vec::new();
        for root in &self.tree.roots {
            if root.page.chain(path, &mut chain) {
                return Ok(chain
                    .into_iter()
                    .map(|element| (Rc::clone(&element.path), element.props.clone()))
                    .collect());
            }
        }
        unknown("element no longer on the page")
    }

    pub(super) fn page_chain_tags(&self, path: &str) -> Run<Vec<&'a str>> {
        let mut chain = Vec::new();
        for root in &self.tree.roots {
            if root.page.chain(path, &mut chain) {
                return Ok(chain.into_iter().map(|element| element.tag).collect());
            }
        }
        unknown("element no longer on the page")
    }

    /// Whether the browser may refuse to submit the form at `path`.
    pub(super) fn form_is_validated(&self, path: &str) -> Run<bool> {
        let form = self.page_element(path)?;
        Ok(form.descendants().iter().any(|control| {
            matches!(control.tag, "input" | "textarea" | "select")
                && ["required", "pattern", "min", "max", "minLength", "step"]
                    .iter()
                    .any(|name| prop(&control.props, name).is_some())
        }))
    }

    pub(super) fn input_value(&self, path: &str) -> Run<Val<'a>> {
        if let Some((held, value)) = &self.tree.event_value
            && held.as_ref() == path
            && !matches!(value, Val::Bool(_))
        {
            return Ok(value.clone());
        }
        let element = self.page_element(path)?;
        if !is_text_input(element.tag, &element.props)? {
            return unknown("value of this input");
        }
        match prop(&element.props, "value") {
            Some(value) => value.to_text().map(Val::Str),
            None => Ok(self.tree.typed.get(path).cloned().unwrap_or(text(""))),
        }
    }

    pub(super) fn checked(&self, path: &str) -> Run<bool> {
        if let Some((held, Val::Bool(value))) = &self.tree.event_value
            && held.as_ref() == path
        {
            return Ok(*value);
        }
        let element = self.page_element(path)?;
        let kind = element.attribute("type")?;
        if !matches!(kind.as_deref(), Some("checkbox" | "radio")) {
            return unknown("checked state of this element");
        }
        if let Some(value) = prop(&element.props, "checked") {
            return Ok(value.truthy());
        }
        match self.tree.typed.get(path) {
            Some(value) => Ok(value.truthy()),
            None => Ok(prop(&element.props, "defaultChecked").is_some_and(|value| value.truthy())),
        }
    }

    /// Run the handlers of `handler` from the element at `path` outwards.
    /// `true` when one of them prevented the browser's own action.
    pub(super) fn dispatch(
        &mut self,
        path: &Rc<str>,
        handler: &str,
        fields: Vec<(&str, Val<'a>)>,
    ) -> Run<bool> {
        let chain = self.page_chain(path)?;
        let mut listeners = Vec::new();
        for (element, props) in &chain {
            for (name, value) in props {
                if name.ends_with("Capture") {
                    return unknown("capture handler");
                }
                if name.as_ref() == handler && !value.is_nullish() {
                    listeners.push((Rc::clone(element), value.clone()));
                }
            }
        }
        let mut fields = fields;
        fields.push(("target", Val::Node(Rc::clone(path))));
        fields.push(("$prevented", Val::Bool(false)));
        fields.push(("$stopped", Val::Bool(false)));
        let event = object(fields, true);
        let Val::Obj(held) = &event else {
            return unknown("event");
        };
        let flag = |name: &str| matches!(held.get(name), Some(Val::Bool(true)));
        if self.in_act {
            return unknown("event inside act");
        }
        self.handling = true;
        for (element, listener) in listeners {
            held.set("currentTarget", Val::Node(element));
            self.call(&listener, vec![event.clone()])?;
            if flag("$stopped") {
                break;
            }
        }
        self.handling = false;
        Ok(flag("$prevented"))
    }

    /// `true` when the element, or a control around it, is disabled.
    fn click_is_blocked(&self, path: &Rc<str>) -> Run<bool> {
        let chain = self.page_chain(path)?;
        let disabled = |props: &[(Rc<str>, Val<'a>)]| {
            prop(props, "disabled").is_some_and(|value| value.truthy())
        };
        let Some(((_, target), outer)) = chain.split_first() else {
            return unknown("detached element");
        };
        if outer.iter().any(|(_, props)| disabled(props)) {
            return unknown("click inside a disabled element");
        }
        if disabled(target) {
            if outer
                .iter()
                .any(|(_, props)| prop(props, "onClick").is_some())
            {
                return unknown("click on a disabled element");
            }
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn click(&mut self, path: &Rc<str>) -> Run<()> {
        if self.click_is_blocked(path)? {
            return Ok(());
        }
        let (tag, props) = self.page_props(path)?;
        let chain_tags = self.page_chain_tags(path)?;
        if chain_tags
            .iter()
            .any(|tag| matches!(*tag, "label" | "summary" | "option"))
            && !matches!(tag, "input")
        {
            return unknown("click on a label");
        }
        let kind = match prop(&props, "type") {
            None => None,
            Some(value) => Some(value.to_text()?),
        };
        let toggles = tag == "input" && matches!(kind.as_deref(), Some("checkbox" | "radio"));
        if toggles {
            let held = self.checked(path)?;
            let next = kind.as_deref() == Some("radio") || !held;
            if prop(&props, "onClick").is_some() {
                return unknown("click handler on a checkbox");
            }
            self.dispatch(path, "onClick", Vec::new())?;
            if next == held {
                return self.settle();
            }
            if prop(&props, "checked").is_none() {
                if kind.as_deref() == Some("radio") {
                    return unknown("uncontrolled radio button");
                }
                self.tree.typed.insert(Rc::clone(path), Val::Bool(next));
            }
            return self.change(path, Val::Bool(next));
        }
        let prevented = self.dispatch(path, "onClick", Vec::new())?;
        let submits = !prevented
            && match tag {
                "button" => matches!(kind.as_deref(), None | Some("submit")),
                "input" => matches!(kind.as_deref(), Some("submit" | "image")),
                _ => false,
            };
        if !prevented && tag != "button" && chain_tags.contains(&"button") {
            return unknown("click inside a button");
        }
        self.settle()?;
        if submits {
            let form = self
                .page_chain(path)?
                .into_iter()
                .map(|(path, _)| path)
                .zip(chain_tags)
                .find(|(_, tag)| *tag == "form");
            if let Some((form, _)) = form {
                if self.form_is_validated(&form)? {
                    return unknown("form validation");
                }
                self.dispatch(&form, "onSubmit", Vec::new())?;
            }
        }
        self.settle()
    }

    /// Give an input a value and run its change handlers.
    pub(super) fn change(&mut self, path: &Rc<str>, value: Val<'a>) -> Run<()> {
        self.tree.event_value = Some((Rc::clone(path), value));
        self.dispatch(path, "onChange", Vec::new())?;
        self.tree.event_value = None;
        self.settle()
    }

    /// `fireEvent.change(input, { target: { value } })`.
    pub(super) fn change_value(&mut self, path: &Rc<str>, value: Val<'a>) -> Run<()> {
        let (tag, props) = self.page_props(path)?;
        if !is_text_input(tag, &props)? {
            return unknown("change of this input");
        }
        if self.input_value(path)?.strictly_equals(&value) {
            return Ok(());
        }
        if prop(&props, "value").is_none() {
            self.tree.typed.insert(Rc::clone(path), value.clone());
        }
        self.change(path, value)
    }

    /// `user.type(input, text)`: one key and one change for each character.
    pub(super) fn type_text(&mut self, path: &Rc<str>, typed: &str) -> Run<()> {
        if typed.contains(['{', '[']) || !typed.is_ascii() {
            return unknown("special keys");
        }
        self.click(path)?;
        for ch in typed.chars() {
            let (tag, props) = self.page_props(path)?;
            if !is_text_input(tag, &props)? || prop(&props, "disabled").is_some() {
                return unknown("typing into this input");
            }
            let key = text(ch.encode_utf8(&mut [0; 4]));
            if self.dispatch(path, "onKeyDown", vec![("key", key.clone())])? {
                return unknown("prevented key");
            }
            self.settle()?;
            let held = self.input_value(path)?.to_text()?;
            self.change_value(path, text(&format!("{held}{ch}")))?;
            self.dispatch(path, "onKeyUp", vec![("key", key)])?;
            self.settle()?;
        }
        Ok(())
    }

    pub(super) fn new_mock(&mut self, body: Option<Val<'a>>) -> Val<'a> {
        let mock = Val::Fun(Rc::new(Fun::Mock(Mock {
            calls: RefCell::new(Vec::new()),
            result: RefCell::new(None),
            body,
            shared: Cell::new(!self.in_test && !self.calls_cleared),
            in_render: Cell::new(false),
            outside: !self.in_test,
        })));
        self.made_mocks.push(mock.clone());
        mock
    }

    /// `vi.clearAllMocks()`: forgets calls and keeps results.
    pub(super) fn clear_calls(&mut self) {
        self.calls_cleared = true;
        for mock in &self.made_mocks {
            if let Val::Fun(function) = mock
                && let Fun::Mock(mock) = function.as_ref()
            {
                mock.calls.borrow_mut().clear();
                mock.shared.set(false);
            }
        }
    }
}
