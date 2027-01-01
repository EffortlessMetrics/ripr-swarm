//! The lines of a `def` header whose edit changes only type annotations
//! (#21212).
//!
//! `is_annotation_only_def_change` reads one header line against one header
//! line. A shorter annotation often lets a formatter join the header:
//!
//! ```python
//! -    def _write(
//! -        self, chunk: "bytes | bytearray"
//! -    ) -> None:
//! +    def _write(self, chunk: Byteish) -> None:
//! ```
//!
//! No old line pairs with the new one as a whole header there, so the header
//! was reported as a change no test notices. This reading compares the whole header
//! of the same function on both sides instead.
//!
//! It fails closed. The function's qualified name must be defined once in
//! each version of the file, both runtime signatures must be equal (names,
//! order, default sources, markers, async), and a decorator that is not known
//! to ignore annotations keeps the finding: `@app.get` or `@validate_call`
//! acts on an annotation at run time.

use super::annotation_reads::Readers;
use super::module_constants::ModuleBindingFacts;
use super::no_behavior::{DefSignatureSkeleton, signature_skeleton};
use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::{ExceptHandler, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;

/// One function's header: its runtime signature, its lines and their text.
struct Header {
    signature: DefSignatureSkeleton,
    lines: RangeInclusive<usize>,
    text: String,
    annotations_inert: bool,
    /// An observed key to the simple type name and its source line.
    observed: BTreeMap<String, (String, usize)>,
}

/// Both ranges remain structural for aligning adjacent body deletions. Only
/// the new line of a changed annotation a test actually reads gets a probe.
#[derive(Default)]
pub(super) struct HeaderLines {
    pub(super) new: Vec<RangeInclusive<usize>>,
    pub(super) old: Vec<RangeInclusive<usize>>,
    pub(super) readers: BTreeMap<usize, Vec<usize>>,
}

pub(super) fn annotation_only_header_lines(
    file: &Path,
    new_source: Option<&str>,
    old_source: Option<&str>,
    readers: Option<&Readers>,
) -> HeaderLines {
    let read = || {
        let new = headers(file, new_source?, readers)?;
        let mut old = headers(file, old_source?, readers)?;
        let mut lines = HeaderLines::default();
        for (name, new) in new {
            let (Some(new), Some(Some(old))) = (new, old.remove(&name)) else {
                continue;
            };
            if new.text != old.text
                && new.signature == old.signature
                && new.annotations_inert
                && old.annotations_inert
            {
                if let Some(keys) = readers.and_then(|all| all.get(&name)) {
                    for (key, tests) in keys {
                        if let Some((current, line)) = new.observed.get(key)
                            && let Some((prior, _)) = old.observed.get(key)
                            && current != prior
                        {
                            lines.readers.entry(*line).or_default().extend(tests);
                        }
                    }
                }
                lines.new.push(new.lines);
                lines.old.push(old.lines);
            }
        }
        Some(lines)
    };
    read().unwrap_or_default()
}

/// Every function header by qualified name; `None` for a name defined more
/// than once, because its definitions cannot be told apart across versions.
fn headers(
    file: &Path,
    source: &str,
    readers: Option<&Readers>,
) -> Option<BTreeMap<String, Option<Header>>> {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    let mut found = Headers {
        source,
        text: SourceText::new(source),
        by_name: BTreeMap::new(),
    };
    found.read(&module.body, "");
    if let Some(readers) = readers {
        found.observe(&module.body, readers);
    }
    Some(found.by_name)
}

struct Headers<'a> {
    source: &'a str,
    text: SourceText<'a>,
    by_name: BTreeMap<String, Option<Header>>,
}

impl Headers<'_> {
    /// Use the module we already parsed. Restrict reads to one unambiguous,
    /// undecorated module-level definition on each side of the change.
    fn observe(&mut self, body: &[Stmt], readers: &Readers) {
        let bindings = ModuleBindingFacts::of(self.source, body);
        if bindings.may_assign_attribute("__annotations__") {
            return;
        }
        for statement in body {
            let (name, args, returns) = match statement {
                Stmt::FunctionDef(f) if f.decorator_list.is_empty() => {
                    (&f.name, &f.args, &f.returns)
                }
                Stmt::AsyncFunctionDef(f) if f.decorator_list.is_empty() => {
                    (&f.name, &f.args, &f.returns)
                }
                _ => continue,
            };
            let Some(keys) = readers.get(name.as_str()) else {
                continue;
            };
            let Some(Some(header)) = self.by_name.get_mut(name.as_str()) else {
                continue;
            };
            if !bindings.bound_once(name.as_str()) {
                continue;
            }
            let mut record = |key: &str, annotation: Option<&Expr>| {
                if keys.contains_key(key)
                    && let Some(Expr::Name(value)) = annotation
                {
                    let line = self.text.line_for_offset(usize::from(value.range.start()));
                    if header.lines.contains(&line) {
                        header
                            .observed
                            .insert(key.to_owned(), (value.id.to_string(), line));
                    }
                }
            };
            for arg in args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
                .map(|arg| &arg.def)
                .chain(args.vararg.as_deref())
                .chain(args.kwarg.as_deref())
            {
                record(arg.arg.as_str(), arg.annotation.as_deref());
            }
            record("return", returns.as_deref());
        }
    }

    fn read(&mut self, body: &[Stmt], scope: &str) {
        for statement in body {
            match statement {
                Stmt::FunctionDef(f) => {
                    let name = format!("{scope}{}", f.name);
                    let start = usize::from(f.range().start());
                    let signature = signature_skeleton(self.source, false, &f.name, &f.args);
                    self.insert(&name, start, signature, &f.decorator_list, &f.body);
                    self.read(&f.body, &format!("{name}."));
                }
                Stmt::AsyncFunctionDef(f) => {
                    let name = format!("{scope}{}", f.name);
                    let start = usize::from(f.range().start());
                    let signature = signature_skeleton(self.source, true, &f.name, &f.args);
                    self.insert(&name, start, signature, &f.decorator_list, &f.body);
                    self.read(&f.body, &format!("{name}."));
                }
                Stmt::ClassDef(class) => {
                    self.read(&class.body, &format!("{scope}{}.", class.name));
                }
                Stmt::If(branch) => {
                    self.read(&branch.body, scope);
                    self.read(&branch.orelse, scope);
                }
                Stmt::Try(branch) => {
                    self.read(&branch.body, scope);
                    for handler in &branch.handlers {
                        let ExceptHandler::ExceptHandler(handler) = handler;
                        self.read(&handler.body, scope);
                    }
                    self.read(&branch.orelse, scope);
                    self.read(&branch.finalbody, scope);
                }
                _ => {}
            }
        }
    }

    fn insert(
        &mut self,
        name: &str,
        start: usize,
        signature: DefSignatureSkeleton,
        decorators: &[Expr],
        body: &[Stmt],
    ) {
        let header = self
            .header_lines(start, decorators, body)
            .map(|(lines, text)| Header {
                signature,
                lines,
                text,
                annotations_inert: decorators.iter().all(ignores_annotations),
                observed: BTreeMap::new(),
            });
        self.by_name
            .entry(name.to_string())
            .and_modify(|existing| *existing = None)
            .or_insert(header);
    }

    /// The lines from `def` to the one before the body, with their text. A
    /// body statement on the header's last line leaves that line out.
    fn header_lines(
        &self,
        start: usize,
        decorators: &[Expr],
        body: &[Stmt],
    ) -> Option<(RangeInclusive<usize>, String)> {
        // Whether a node starts at its decorators is the parser's choice, so
        // the `def` keyword is looked up after the last of them.
        let after_decorators = decorators
            .iter()
            .map(|decorator| usize::from(decorator.range().end()))
            .fold(start, usize::max);
        let first = self.text.line_for_offset(after_decorators);
        let body_line = self.text.line_for_offset(first_offset(body.first()?));
        let candidate = |line: &str| {
            let line = line.trim_start();
            line.starts_with("def ") || line.starts_with("async ")
        };
        let lines: Vec<&str> = self
            .source
            .lines()
            .skip(first.checked_sub(1)?)
            .take(body_line.checked_sub(first)?)
            .collect();
        let skipped = lines.iter().position(|line| candidate(line))?;
        // A comment between the header and the body belongs to the body.
        let kept = lines.iter().rposition(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with('#')
        })?;
        Some((
            first + skipped..=first + kept,
            lines.get(skipped..=kept)?.join("\n"),
        ))
    }
}

/// The offset where a statement begins, its decorators included.
fn first_offset(statement: &Stmt) -> usize {
    let decorators = match statement {
        Stmt::FunctionDef(f) => f.decorator_list.as_slice(),
        Stmt::AsyncFunctionDef(f) => f.decorator_list.as_slice(),
        Stmt::ClassDef(class) => class.decorator_list.as_slice(),
        _ => &[],
    };
    decorators
        .iter()
        .map(|decorator| usize::from(decorator.range().start()))
        .fold(usize::from(statement.range().start()), usize::min)
}

/// Whether a decorator is one that never reads the function's annotations.
fn ignores_annotations(decorator: &Expr) -> bool {
    let name = match decorator {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute)
            if matches!(
                &*attribute.value,
                Expr::Name(module)
                    if matches!(module.id.as_str(), "abc" | "typing" | "typing_extensions")
            ) =>
        {
            attribute.attr.as_str()
        }
        _ => return false,
    };
    matches!(
        name,
        "abstractmethod" | "classmethod" | "final" | "override" | "property" | "staticmethod"
    )
}

#[cfg(test)]
mod tests;
