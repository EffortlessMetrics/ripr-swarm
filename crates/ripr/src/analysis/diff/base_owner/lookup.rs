//! Per-changed-file inputs for owner classification (#17226).
//!
//! A file here is one parsed patch and the exact indexed source it is
//! compared against. Even two patches of the same path can have different
//! removals. Keep the data with the probes for that patch, never in a
//! path-keyed cache. Workers share immutable green parses and syntax
//! pointers. Each lookup resolves its own thread-local syntax nodes.

use super::unraw;
use crate::analysis::diff::{ChangedFile, ChangedLine, reconstruct_old_lines_with_origins};
use crate::analysis::syntax::{parse_clean_source_file, ra::LineIndex};
use ra_ap_syntax::{
    AstNode, Parse, SourceFile, SyntaxNodePtr,
    ast::{self, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

// Count the work at the reconstruction and syntax walks, independently of
// scheduler load and of the parser's own per-thread cache.
#[cfg(test)]
thread_local! {
    pub(super) static RECONSTRUCTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static FUNCTIONS_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type Span = (usize, usize);

/// A function's full item span, including its outer attributes.
struct Location {
    span: Span,
    ptr: SyntaxNodePtr,
}

pub(super) struct Functions {
    parse: Parse<SourceFile>,
    by_name: BTreeMap<String, Vec<Location>>,
    // Old-side identity requires exactly one item in the mapped span,
    // even if the other item there has an entirely different name.
    by_span: BTreeMap<Span, Option<SyntaxNodePtr>>,
}

impl Functions {
    fn read(text: &str, lines: &LineIndex) -> Option<Self> {
        let parse = parse_clean_source_file(text)?;
        let mut by_name = BTreeMap::<String, Vec<Location>>::new();
        let mut by_span = BTreeMap::new();
        for function in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
        {
            #[cfg(test)]
            FUNCTIONS_VISITED.update(|n| n + 1);
            let ptr = SyntaxNodePtr::new(function.syntax());
            let range = ptr.text_range();
            let span = (lines.line(range.start()), lines.line(range.end()));
            by_span
                .entry(span)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(ptr));
            if let Some(name) = function.name() {
                by_name
                    .entry(unraw(name.text()).to_owned())
                    .or_default()
                    .push(Location { span, ptr });
            }
        }
        Some(Self {
            parse,
            by_name,
            by_span,
        })
    }

    fn resolve(&self, ptr: SyntaxNodePtr) -> Option<ast::Fn> {
        ast::Fn::cast(ptr.try_to_node(self.parse.tree().syntax())?)
    }

    /// Last in preorder, just as in the original descendant walk: a
    /// same-named nested function is the innermost owner.
    pub(super) fn enclosing(&self, name: &str, start: usize, end: usize) -> Option<ast::Fn> {
        let item = self
            .by_name
            .get(name)?
            .iter()
            .rfind(|item| item.span.0 <= start && end <= item.span.1)?;
        self.resolve(item.ptr)
    }

    pub(super) fn spanning(&self, span: Span) -> Option<ast::Fn> {
        self.resolve((*self.by_span.get(&span)?)?)
    }

    // Keep an unresolved pointer visible to callers. Dropping an unreadable
    // twin could incorrectly establish a unique owner.
    pub(super) fn named(&self, name: &str) -> impl Iterator<Item = Option<ast::Fn>> + '_ {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .map(|item| self.resolve(item.ptr))
    }
}

/// Candidate-side syntax is also used for checks with no base side.
pub(crate) struct OwnerSource<'a> {
    pub(super) text: &'a str,
    lines: OnceLock<LineIndex>,
    functions: OnceLock<Option<Functions>>,
}

impl<'a> OwnerSource<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            lines: OnceLock::new(),
            functions: OnceLock::new(),
        }
    }

    pub(crate) fn matches(&self, text: &str) -> bool {
        std::ptr::eq(self.text, text)
    }

    pub(super) fn lines(&self) -> &LineIndex {
        self.lines.get_or_init(|| LineIndex::new(self.text))
    }

    /// The same complete lines as `str::lines`, including its CRLF and
    /// final-newline behavior. Read only the candidate owner's bytes.
    pub(crate) fn owner_text(&self, start: usize, end: usize) -> Option<String> {
        let count = end.checked_sub(start)?.checked_add(1)?;
        if start == 0 {
            return None;
        }
        let offset = self.lines().line_start(start)?;
        let lines: Vec<_> = self.text.get(offset..)?.lines().take(count).collect();
        (lines.len() == count).then(|| lines.join("\n"))
    }

    pub(super) fn functions(&self) -> Option<&Functions> {
        self.functions
            .get_or_init(|| Functions::read(self.text, self.lines()))
            .as_ref()
    }
}

pub(super) struct OldOwners {
    pub(super) text: String,
    pub(super) functions: Functions,
    // Only unchanged new lines have a counterpart. Zero is never a line.
    origins: BTreeMap<usize, usize>,
}

impl OldOwners {
    fn read(text: &str, changed: &ChangedFile) -> Option<Self> {
        #[cfg(test)]
        RECONSTRUCTIONS.update(|n| n + 1);
        let old = reconstruct_old_lines_with_origins(text, changed)?;
        let origins = old
            .iter()
            .enumerate()
            .filter_map(|(i, (origin, _))| origin.map(|line| (line, i + 1)))
            .collect();
        let text = old
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n");
        let functions = Functions::read(&text, &LineIndex::new(&text))?;
        Some(Self {
            text,
            functions,
            origins,
        })
    }

    pub(super) fn lines_of(&self, first: usize, last: usize) -> Option<Span> {
        Some((*self.origins.get(&first)?, *self.origins.get(&last)?))
    }
}

/// The sole authority for line pairing remains `ChangedFile`. Preserve
/// occurrence identity when two removed lines have identical text.
struct Replacements<'a> {
    added: Vec<&'a ChangedLine>,
    removed: Vec<&'a ChangedLine>,
    pairs: BTreeMap<usize, &'a ChangedLine>,
}

impl<'a> Replacements<'a> {
    fn read(file: &'a ChangedFile) -> Self {
        let sorted = |lines: &'a [ChangedLine]| {
            let mut lines: Vec<_> = lines.iter().collect();
            lines.sort_by_key(|line| line.new_side_line);
            lines
        };
        Self {
            added: sorted(&file.added_lines),
            removed: sorted(&file.removed_lines),
            pairs: file.replacement_counterparts(),
        }
    }

    fn sole(lines: &[&'a ChangedLine], start: usize, end: usize) -> Option<&'a ChangedLine> {
        let at = lines.partition_point(|line| line.new_side_line < start);
        let first = *lines.get(at)?;
        (first.new_side_line <= end
            && lines
                .get(at + 1)
                .is_none_or(|next| next.new_side_line > end))
        .then_some(first)
    }
}

pub(crate) struct OwnerChanges<'a> {
    pub(crate) file: &'a ChangedFile,
    pub(crate) current: Option<OwnerSource<'a>>,
    old: OnceLock<Option<OldOwners>>,
    added: OnceLock<BTreeSet<usize>>,
    replacements: Replacements<'a>,
}

impl<'a> OwnerChanges<'a> {
    pub(crate) fn new(file: &'a ChangedFile, source: Option<&'a str>) -> Self {
        Self {
            file,
            current: source.map(OwnerSource::new),
            old: OnceLock::new(),
            added: OnceLock::new(),
            replacements: Replacements::read(file),
        }
    }

    pub(super) fn old(&self) -> Option<&OldOwners> {
        self.old
            .get_or_init(|| OldOwners::read(self.current.as_ref()?.text, self.file))
            .as_ref()
    }

    pub(super) fn touches(&self, first: usize, last: usize) -> bool {
        self.added
            .get_or_init(|| self.file.added_lines.iter().map(|line| line.line).collect())
            .range(first..=last)
            .next()
            .is_some()
    }

    /// The only added and removed lines in this owner must be the exact
    /// pair selected by the diff for the requested new line (#14786).
    pub(crate) fn sole_replacement(
        &self,
        start: usize,
        end: usize,
        line: usize,
    ) -> Option<(&'a ChangedLine, &'a ChangedLine)> {
        if !(start..=end).contains(&line) {
            return None;
        }
        let edits = &self.replacements;
        let added = Replacements::sole(&edits.added, start, end)?;
        let removed = Replacements::sole(&edits.removed, start, end)?;
        (added.new_side_line == line && std::ptr::eq(*edits.pairs.get(&line)?, removed))
            .then_some((added, removed))
    }
}
