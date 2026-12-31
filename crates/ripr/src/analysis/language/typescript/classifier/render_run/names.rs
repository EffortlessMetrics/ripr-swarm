//! What a screen reader is told: roles, labels and accessible names, and the
//! text patterns that queries match with (RIPR-SPEC-0471).

use super::dom::{answers, normalized};
use super::react::{PageChild, PageElement, prop};
use super::value::{Run, Val, unknown};
use std::rc::Rc;

/// The roles a query may ask for. For any other role the run stops, because
/// more elements have it than the table below knows.
const ROLES: &[&str] = &[
    "alert",
    "button",
    "checkbox",
    "combobox",
    "heading",
    "img",
    "link",
    "list",
    "listitem",
    "main",
    "menuitem",
    "navigation",
    "note",
    "option",
    "radio",
    "searchbox",
    "slider",
    "spinbutton",
    "status",
    "switch",
    "tab",
    "tabpanel",
    "textbox",
    "tooltip",
];
/// Elements that have none of `ROLES`.
const PLAIN: &[&str] = &[
    "abbr",
    "article",
    "aside",
    "b",
    "blockquote",
    "br",
    "caption",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "hr",
    "i",
    "label",
    "legend",
    "p",
    "pre",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
];

/// The roles whose name is the text inside.
const NAMED_BY_CONTENT: &[&str] = &[
    "button", "checkbox", "heading", "link", "menuitem", "option", "radio", "switch", "tab",
    "tooltip",
];
/// The elements besides `<input>` that a label can be for.
const OTHER_CONTROLS: &[&str] = &[
    "button", "meter", "output", "progress", "select", "textarea",
];

impl<'a> PageElement<'a> {
    /// Whether something here may hide an element from a screen reader or
    /// name it in a way that is not read.
    pub(super) fn may_be_hidden(&self) -> bool {
        ["hidden", "aria-hidden", "style", "inert", "aria-labelledby"]
            .iter()
            .any(|name| prop(&self.props, name).is_some())
            || matches!(self.tag, "details" | "dialog")
    }

    pub(super) fn has_role(&self, wanted: &str) -> Run<bool> {
        if !ROLES.contains(&wanted) {
            return unknown("role");
        }
        if let Some(role) = self.attribute("role")? {
            return Ok(role.split_whitespace().next() == Some(wanted));
        }
        let has = |name: &str| self.attribute(name).map(|value| value.is_some());
        let role = match self.tag {
            "button" => "button",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
            "a" if has("href")? => "link",
            "a" => "",
            "ul" | "ol" => "list",
            "li" => "listitem",
            "nav" => "navigation",
            "main" => "main",
            "output" => "status",
            "textarea" => "textbox",
            "option" => "option",
            "select" if !has("multiple")? && !has("size")? => "combobox",
            "img" if self.attribute("alt")?.as_deref() == Some("") => "",
            "img" => "img",
            "input" if has("list")? => return unknown("role of a list input"),
            "input" => match self.attribute("type")?.as_deref() {
                None | Some("text" | "email" | "tel" | "url") => "textbox",
                Some("search") => "searchbox",
                Some("number") => "spinbutton",
                Some("range") => "slider",
                Some("checkbox") => "checkbox",
                Some("radio") => "radio",
                Some("submit" | "button" | "reset") => "button",
                Some("password" | "hidden") => "",
                _ => return unknown("role of this input"),
            },
            tag if PLAIN.contains(&tag) => "",
            _ => return unknown("role of this element"),
        };
        Ok(role == wanted)
    }

    /// The accessible name, when plain text or one label decides it.
    pub(super) fn accessible_name(&self, page: &[&PageElement<'a>]) -> Run<String> {
        match self.attribute("aria-label")? {
            Some(label) if label.trim().is_empty() => return unknown("empty label"),
            Some(label) => return Ok(normalized(&label)),
            None => {}
        }
        if self.attribute("title")?.is_some() {
            return unknown("name from a title");
        }
        match self.tag {
            "input" | "textarea" | "select" => {
                let kind = self.attribute("type")?;
                if matches!(kind.as_deref(), Some("submit" | "button" | "reset")) {
                    return unknown("name of an input button");
                }
                let labels = self.labels(page)?;
                match labels.as_slice() {
                    [label] if !label.names_itself() => label.name_from_content(Some(self)),
                    _ => unknown("name of an input"),
                }
            }
            "img" => Ok(self
                .attribute("alt")?
                .map(|alt| normalized(&alt))
                .unwrap_or_default()),
            "button" | "a" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                // A label names a button before its own text does.
                if self.tag == "button" && !self.labels(page)?.is_empty() {
                    return unknown("name of a button with a label");
                }
                if let Some(role) = self.attribute("role")?
                    && !NAMED_BY_CONTENT.contains(&role.as_ref())
                {
                    return unknown("name of an element with this role");
                }
                self.name_from_content(None)
            }
            _ => unknown("name of this element"),
        }
    }

    fn names_itself(&self) -> bool {
        ["aria-label", "title", "role"]
            .iter()
            .any(|name| prop(&self.props, name).is_some())
    }

    /// The name that plain text inside gives, leaving out the form control the
    /// text is for. Nested elements may add spaces or names of their own.
    fn name_from_content(&self, control: Option<&PageElement<'a>>) -> Run<String> {
        let is_control = |one: &PageElement<'a>| control.is_some_and(|it| it.path == one.path);
        let mut inner = self.descendants();
        // The control between two texts separates them.
        let has_text = |children: &[PageChild<'a>]| {
            let mut children = children.iter();
            children.any(|child| matches!(child, PageChild::Text(text) if !text.trim().is_empty()))
        };
        let splits = |one: &PageElement<'a>| {
            let mut parts = one
                .children
                .split(|child| matches!(child, PageChild::Element(it) if is_control(it)));
            parts.next().is_some_and(has_text) && parts.next().is_some_and(has_text)
        };
        let split = splits(self) || inner.iter().any(|one| splits(one));
        inner.retain(|one| !is_control(one));
        let empty = inner.iter().all(|inner| inner.children.is_empty());
        let wrapped = inner.len() == 1 && self.own_text().is_empty();
        let inline = inner.iter().all(|inner| {
            matches!(inner.tag, "span" | "strong" | "em" | "b" | "i") && !inner.names_itself()
        });
        if split || !inline || !(empty || wrapped) {
            return unknown("name from nested elements");
        }
        Ok(normalized(&self.text_content()))
    }

    /// Each `<label>` for this form control. A label that names one element and
    /// holds another control may lead a query to either, so that is not read.
    fn labels<'p>(&self, page: &[&'p PageElement<'a>]) -> Run<Vec<&'p PageElement<'a>>> {
        let id = self.attribute("id")?;
        let mut found = Vec::new();
        for label in page.iter().flat_map(|root| root.descendants()) {
            if label.tag != "label" {
                continue;
            }
            let named = label.attribute("for")?;
            let inner = label.descendants();
            let controls: Vec<_> = inner
                .iter()
                .filter(|inner| {
                    let tag = inner.tag;
                    tag == "input" || OTHER_CONTROLS.contains(&tag)
                })
                .collect();
            if named.is_some() {
                for control in &controls {
                    if controls.len() > 1 || control.attribute("id")? != named {
                        return unknown("control inside a label for another");
                    }
                }
            }
            let is_for = match named {
                Some(_) => named == id,
                None => controls.iter().any(|inner| inner.path == self.path),
            };
            if !is_for {
                continue;
            }
            if controls.len() > 1 || controls.iter().any(|inner| inner.tag != "input") {
                return unknown("control inside a label");
            }
            found.push(label);
        }
        if !found.is_empty() && id.is_some() {
            let mut same = 0;
            for element in page.iter().flat_map(|root| root.descendants()) {
                same += usize::from(element.attribute("id")? == id);
            }
            if same > 1 {
                return unknown("id used twice");
            }
        }
        Ok(found)
    }

    /// `getByLabelText` for one element; its label may be anywhere on the `page`.
    pub(super) fn is_labelled(&self, page: &[&PageElement<'a>], wanted: &Val<'a>) -> Run<bool> {
        if let Some(label) = self.attribute("aria-label")?
            && answers(wanted, &normalized(&label))?
        {
            return Ok(true);
        }
        let labels = self.labels(page)?;
        let hidden = self.tag == "input" && self.attribute("type")?.as_deref() == Some("hidden");
        if labels.is_empty() || hidden {
            return Ok(false);
        }
        if labels.len() > 1 || !matches!(self.tag, "input" | "textarea" | "select" | "button") {
            return unknown("label");
        }
        let text: String = labels.iter().map(|label| label.text_content()).collect();
        answers(wanted, &normalized(&text))
    }
}

/// A regular expression that is only literal text, with optional anchors.
pub(super) struct TextPattern {
    text: String,
    from_start: bool,
    to_end: bool,
    ignore_case: bool,
}

impl TextPattern {
    pub(super) fn read(pattern: &str, flags: &str) -> Run<Rc<Self>> {
        let ignore_case = match flags {
            "" => false,
            "i" => true,
            _ => return unknown("regular expression flags"),
        };
        let (from_start, rest) = match pattern.strip_prefix('^') {
            Some(rest) => (true, rest),
            None => (false, pattern),
        };
        let mut text = String::new();
        let mut to_end = false;
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some(escaped) if escaped.is_ascii_punctuation() => text.push(escaped),
                    _ => return unknown("regular expression syntax"),
                },
                '$' if chars.as_str().is_empty() => to_end = true,
                ch if ch.is_ascii_alphanumeric() || " -_,:;!%&'\"#@/=<>~".contains(ch) => {
                    text.push(ch);
                }
                _ => return unknown("regular expression syntax"),
            }
        }
        if text.is_empty() {
            return unknown("regular expression syntax");
        }
        if ignore_case {
            text.make_ascii_lowercase();
        }
        Ok(Rc::new(Self {
            text,
            from_start,
            to_end,
            ignore_case,
        }))
    }

    pub(super) fn matches(&self, held: &str) -> bool {
        let held = if self.ignore_case {
            held.to_ascii_lowercase()
        } else {
            held.to_string()
        };
        match (self.from_start, self.to_end) {
            (true, true) => held == self.text,
            (true, false) => held.starts_with(&self.text),
            (false, true) => held.ends_with(&self.text),
            (false, false) => held.contains(&self.text),
        }
    }
}
