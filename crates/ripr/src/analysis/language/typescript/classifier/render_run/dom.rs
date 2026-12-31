//! The rendered page: finding elements and reading them the way Testing
//! Library and jest-dom do.

use super::Machine;
use super::react::{PageChild, PageElement, prop};
use super::value::*;
use std::rc::Rc;

/// Text with outer spaces dropped and inner runs of spaces made one.
pub(super) fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl<'a> PageElement<'a> {
    pub(super) fn text_content(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            match child {
                PageChild::Text(text) => out.push_str(text),
                PageChild::Element(element) => out.push_str(&element.text_content()),
            }
        }
        out
    }

    /// The text a text query reads. A button made of `<input>` shows its value.
    fn queried_text(&self) -> Run<String> {
        if self.tag != "input" {
            return Ok(self.own_text());
        }
        match self.attribute("type")?.as_deref() {
            Some("submit" | "button" | "reset") => match prop(&self.props, "value") {
                Some(value) => value.to_text().map(|value| value.to_string()),
                None => Ok(String::new()),
            },
            _ => Ok(String::new()),
        }
    }

    pub(super) fn own_text(&self) -> String {
        self.children
            .iter()
            .filter_map(|child| match child {
                PageChild::Text(text) => Some(text.as_str()),
                PageChild::Element(_) => None,
            })
            .collect()
    }

    fn elements(&self) -> impl Iterator<Item = &PageElement<'a>> {
        self.children.iter().filter_map(|child| match child {
            PageChild::Element(element) => Some(element),
            PageChild::Text(_) => None,
        })
    }

    /// Every element below this one, in document order.
    pub(super) fn descendants(&self) -> Vec<&PageElement<'a>> {
        let mut out = Vec::new();
        for element in self.elements() {
            out.push(element);
            out.extend(element.descendants());
        }
        out
    }

    /// The chain from the element at `path` out to this one.
    pub(super) fn chain<'p>(&'p self, path: &str, out: &mut Vec<&'p PageElement<'a>>) -> bool {
        if self.path.as_ref() == path || self.elements().any(|element| element.chain(path, out)) {
            out.push(self);
            return true;
        }
        false
    }

    /// The value of a page attribute, spelled as the browser holds it.
    pub(super) fn attribute(&self, name: &str) -> Run<Option<Rc<str>>> {
        let key = match name {
            "class" => "className",
            "for" => "htmlFor",
            "value" | "checked" | "selected" | "style" => {
                return unknown("attribute kept by React");
            }
            "tabindex" => "tabIndex",
            "maxlength" => "maxLength",
            "minlength" => "minLength",
            "readonly" => "readOnly",
            "colspan" => "colSpan",
            "rowspan" => "rowSpan",
            "srcset" => "srcSet",
            "autocomplete" => "autoComplete",
            "datetime" => "dateTime",
            "children" | "key" | "ref" => return unknown("attribute name"),
            // A page attribute has no capital letters outside SVG.
            name if name.contains(|ch: char| ch.is_ascii_uppercase()) => {
                return unknown("attribute name");
            }
            name => name,
        };
        let Some(value) = prop(&self.props, key) else {
            // `stroke-width` is the prop `strokeWidth`, `accept-charset` is
            // `acceptCharset`; a prop spelled another way may be this one.
            let bare = |name: &str| name.replace(['-', ':'], "").to_ascii_lowercase();
            if self.props.iter().any(|(held, _)| bare(held) == bare(name)) {
                return unknown("attribute under another name");
            }
            return Ok(None);
        };
        // React leaves these out.
        let left_out = match (name, &value) {
            ("src" | "href", Val::Str(value)) => value.is_empty(),
            ("cols" | "rows" | "size" | "span", Val::Num(value)) => *value < 1.0,
            _ => false,
        };
        if left_out {
            return unknown("attribute React leaves out");
        }
        let spelled = name.starts_with("aria-") || name.starts_with("data-");
        match value {
            Val::Undefined | Val::Null => Ok(None),
            Val::Str(value) => Ok(Some(value)),
            Val::Num(_) => value.to_text().map(Some),
            Val::Bool(_) if spelled => value.to_text().map(Some),
            Val::Bool(value)
                if matches!(
                    name,
                    "disabled" | "hidden" | "readonly" | "required" | "open"
                ) =>
            {
                Ok(value.then(|| Rc::from("")))
            }
            _ => unknown("attribute value"),
        }
    }
}

/// Whether `text` answers a query for `wanted`: a string, number or pattern.
pub(super) fn answers(wanted: &Val<'_>, text: &str) -> Run<bool> {
    match wanted {
        Val::Str(wanted) => Ok(wanted.as_ref() == text),
        Val::Num(_) => Ok(wanted.to_text()?.as_ref() == text),
        Val::Regex(pattern) => Ok(pattern.matches(text)),
        _ => unknown("text matcher"),
    }
}

impl<'a> Machine<'a> {
    pub(super) fn page_element(&self, path: &str) -> Run<&PageElement<'a>> {
        self.page_elements()
            .find(|element| element.path.as_ref() == path)
            .map_or(unknown("element not on the page"), Ok)
    }

    fn page_elements(&self) -> impl Iterator<Item = &PageElement<'a>> {
        self.tree
            .roots
            .iter()
            .map(|root| &root.page)
            .flat_map(|root| std::iter::once(root).chain(root.descendants()))
    }

    /// Whether anything on the page may hide an element.
    fn hides_elements(&self) -> bool {
        self.page_elements().any(PageElement::may_be_hidden)
    }

    /// The elements a Testing Library query finds under `within`, or on the
    /// whole page, in document order.
    fn found(&self, within: Option<&str>, by: &str, arguments: &[Val<'a>]) -> Run<Vec<Rc<str>>> {
        let Some(wanted) = arguments.first() else {
            return unknown("query without an argument");
        };
        let page: Vec<&PageElement<'a>> = self.tree.roots.iter().map(|root| &root.page).collect();
        let roots = match within {
            Some(path) => vec![self.page_element(path)?],
            None => page.clone(),
        };
        let name = match arguments.get(1) {
            None => None,
            Some(Val::Obj(options)) if by == "Role" => match options.fields.borrow().as_slice() {
                [(field, value)] if field.as_ref() == "name" => Some(value.clone()),
                _ => return unknown("query options"),
            },
            Some(_) => return unknown("query options"),
        };
        let mut found = Vec::new();
        for root in roots {
            // Only a text query can find the element it starts from.
            let itself = (by == "Text").then_some(root);
            if matches!(by, "Role" | "LabelText") && self.hides_elements() {
                return unknown("elements that may be hidden");
            }
            for element in itself.into_iter().chain(root.descendants()) {
                let answered = match by {
                    "Text" => {
                        !matches!(element.tag, "script" | "style")
                            && answers(wanted, &normalized(&element.queried_text()?))?
                    }
                    "TestId" => match element.attribute("data-testid")? {
                        Some(id) => answers(wanted, &normalized(&id))?,
                        None => false,
                    },
                    "PlaceholderText" | "AltText" | "Title" => {
                        let attribute = match by {
                            "PlaceholderText" => "placeholder",
                            "AltText" => "alt",
                            _ => "title",
                        };
                        match element.attribute(attribute)? {
                            Some(held) => answers(wanted, &normalized(&held))?,
                            None => false,
                        }
                    }
                    "Role" => {
                        let Val::Str(role) = wanted else {
                            return unknown("role matcher");
                        };
                        element.has_role(role)?
                            && match &name {
                                Some(name) => answers(name, &element.accessible_name(&page)?)?,
                                None => true,
                            }
                    }
                    "LabelText" => element.is_labelled(&page, wanted)?,
                    _ => return unknown("query"),
                };
                if answered {
                    found.push(Rc::clone(&element.path));
                }
            }
        }
        Ok(found)
    }

    /// `getByText`, `queryAllByTestId`, ... under `within` or the whole page.
    pub(super) fn query(
        &self,
        within: Option<&str>,
        name: &str,
        arguments: &[Val<'a>],
    ) -> Run<Val<'a>> {
        let (all, single) = match name.split_once("AllBy") {
            Some((verb, by)) => (Some((verb, by)), None),
            None => (None, name.split_once("By")),
        };
        let Some((verb, by)) = all.or(single) else {
            return unknown("query name");
        };
        if !matches!(verb, "get" | "query" | "find") {
            return unknown("query name");
        }
        let found = self.found(within, by, arguments)?;
        let must_find = verb != "query";
        if all.is_some() {
            if found.is_empty() && must_find {
                return Err(Stop::Thrown);
            }
            return Ok(list(found.into_iter().map(Val::Node).collect()));
        }
        match found.as_slice() {
            [one] => Ok(Val::Node(Rc::clone(one))),
            [] if !must_find => Ok(Val::Null),
            _ => Err(Stop::Thrown),
        }
    }

    /// `querySelector(All)` for one tag, class, id or attribute.
    pub(super) fn select(&self, within: &str, selector: &str) -> Run<Vec<Rc<str>>> {
        let word = |text: &str| {
            !text.is_empty()
                && text
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        };
        let mut found = Vec::new();
        for element in self.page_element(within)?.descendants() {
            let answered = if let Some(class) = selector.strip_prefix('.').filter(|name| word(name))
            {
                element
                    .attribute("class")?
                    .is_some_and(|held| held.split_whitespace().any(|name| name == class))
            } else if let Some(id) = selector.strip_prefix('#').filter(|name| word(name)) {
                element.attribute("id")?.as_deref() == Some(id)
            } else if word(selector) {
                element.tag == selector
            } else {
                return unknown("selector");
            };
            if answered {
                found.push(Rc::clone(&element.path));
            }
        }
        Ok(found)
    }

    /// One matcher of `expect(value)`: `Err(Stop::Thrown)` when it fails.
    pub(super) fn matcher(
        &mut self,
        value: &Val<'a>,
        negated: bool,
        name: &str,
        arguments: &[Val<'a>],
    ) -> Run<Val<'a>> {
        let holds = self.matcher_holds(value, name, arguments)?;
        self.asserted = true;
        if holds == negated {
            return Err(Stop::Thrown);
        }
        Ok(Val::Undefined)
    }

    fn matcher_holds(&self, value: &Val<'a>, name: &str, arguments: &[Val<'a>]) -> Run<bool> {
        let first = arguments.first();
        let node = || match value {
            Val::Node(path) => self.page_element(path),
            _ => unknown("page matcher on another value"),
        };
        let number = |value: Option<&Val<'a>>| match value {
            Some(Val::Num(number)) => Ok(*number),
            _ => unknown("count"),
        };
        Ok(match (name, first) {
            ("toBe", Some(expected)) => value.same(expected),
            ("toEqual", Some(expected)) => value.deep_equals(expected, false)?,
            ("toStrictEqual", Some(expected)) => value.deep_equals(expected, true)?,
            ("toBeNull", None) => matches!(value, Val::Null),
            ("toBeUndefined", None) => matches!(value, Val::Undefined),
            ("toBeDefined", None) => !matches!(value, Val::Undefined),
            ("toBeTruthy", None) => value.truthy(),
            ("toBeFalsy", None) => !value.truthy(),
            (
                "toBeGreaterThan"
                | "toBeGreaterThanOrEqual"
                | "toBeLessThan"
                | "toBeLessThanOrEqual",
                expected,
            ) => {
                let (held, limit) = (number(Some(value))?, number(expected)?);
                match name {
                    "toBeGreaterThan" => held > limit,
                    "toBeGreaterThanOrEqual" => held >= limit,
                    "toBeLessThan" => held < limit,
                    _ => held <= limit,
                }
            }
            ("toHaveLength", expected) => {
                let length = match value {
                    Val::Arr(values) => values.borrow().len(),
                    Val::Str(held) => held.encode_utf16().count(),
                    _ => return unknown("length"),
                };
                same_number(length as f64, number(expected)?)
            }
            ("toContain", Some(expected)) => match (value, expected) {
                (Val::Str(held), Val::Str(part)) => held.contains(part.as_ref()),
                (Val::Arr(values), _) => values
                    .borrow()
                    .iter()
                    .any(|held| held.strictly_equals(expected)),
                _ => return unknown("containment"),
            },
            ("toHaveBeenCalled" | "toHaveBeenCalledTimes" | "toHaveBeenCalledWith", _) => {
                let Val::Fun(function) = value else {
                    return unknown("call matcher on another value");
                };
                let Fun::Mock(mock) = function.as_ref() else {
                    return unknown("call matcher on another function");
                };
                if mock.shared.get() {
                    return unknown("mock shared between tests");
                }
                let calls = mock.calls.borrow();
                match name {
                    "toHaveBeenCalled" => !calls.is_empty(),
                    "toHaveBeenCalledTimes" if mock.in_render.get() => {
                        return unknown("number of renders");
                    }
                    "toHaveBeenCalledTimes" => same_number(calls.len() as f64, number(first)?),
                    _ => {
                        let wanted = list(arguments.to_vec());
                        let mut found = false;
                        for call in calls.iter() {
                            found |= list(call.clone()).deep_equals(&wanted, false)?;
                        }
                        found
                    }
                }
            }
            ("toBeInTheDocument", None) => match value {
                Val::Null => false,
                Val::Node(path) => self.page_element(path).is_ok(),
                _ => return unknown("page matcher on another value"),
            },
            ("toHaveTextContent", Some(expected)) if arguments.len() == 1 => {
                let held = normalized(&node()?.text_content());
                match expected {
                    Val::Str(part) if !part.is_empty() => held.contains(part.as_ref()),
                    Val::Num(_) => held.contains(expected.to_text()?.as_ref()),
                    Val::Regex(pattern) => pattern.matches(&held),
                    _ => return unknown("text matcher"),
                }
            }
            ("toHaveAttribute", Some(Val::Str(attribute))) => {
                let held = node()?.attribute(attribute)?;
                match arguments.get(1) {
                    None => held.is_some(),
                    Some(Val::Str(expected)) => held.as_deref() == Some(expected.as_ref()),
                    _ => return unknown("attribute matcher"),
                }
            }
            ("toHaveClass", Some(Val::Str(classes))) if arguments.len() == 1 => {
                let held = node()?.attribute("class")?.unwrap_or_else(|| Rc::from(""));
                let has = |name: &str| held.split_whitespace().any(|held| held == name);
                !classes.trim().is_empty() && classes.split_whitespace().all(has)
            }
            ("toBeVisible", None) => {
                node()?;
                if self.hides_elements() {
                    return unknown("elements that may be hidden");
                }
                true
            }
            ("toBeDisabled" | "toBeEnabled", None) => {
                let node = node()?;
                let off = |element: &PageElement<'a>| {
                    prop(&element.props, "disabled").is_some_and(|value| value.truthy())
                };
                if !matches!(node.tag, "button" | "input" | "select" | "textarea")
                    || self.page_elements().any(|outer| {
                        off(outer) && outer.descendants().iter().any(|own| own.path == node.path)
                    })
                {
                    return unknown("disabled state");
                }
                off(node) == (name == "toBeDisabled")
            }
            ("toBeChecked", None) => match value {
                Val::Node(path) => self.checked(path)?,
                _ => return unknown("page matcher on another value"),
            },
            ("toHaveValue", Some(expected)) => match value {
                Val::Node(path) => self.input_value(path)?.strictly_equals(expected),
                _ => return unknown("page matcher on another value"),
            },
            _ => return unknown("matcher"),
        })
    }
}
