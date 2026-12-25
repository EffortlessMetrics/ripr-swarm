//! Text that only one side of the diff writes, on a line that was added or
//! deleted, or replaced in a larger edit (#NNNNN).
//!
//! ```js
//! if (opts.httpOnly) {
//!   str += "; HttpOnly"; // added
//! }
//! ```
//!
//! No other literal of the new module holds `; HttpOnly`, so neither does an
//! unchanged line, and no removed line does. The old code never wrote it, and
//! in the new code only this line does: an expected value that holds it shows
//! that the line ran and what it wrote. A deleted line reads the same way on
//! the old module.
//!
//! The text must be written whenever the line runs. A line that also decides
//! something (`if (x) return "one";`, `a ? "one" : b`) is refused, because one
//! test shows only one way. So is text that the other side spells in part
//! (`attr("HttpOnly")`), since the edit may have only moved it.

use super::*;
use crate::analysis::diff::ChangedFile;

/// Shorter words (`as`, `=`) say nothing about where a text comes from.
const MIN_WORD: usize = 3;

/// Every added and every removed line of the given files, in lower case.
#[derive(Debug, Default)]
pub(crate) struct ChangedText {
    added: String,
    removed: String,
}

impl ChangedText {
    pub(crate) fn of<'a>(changed_files: impl IntoIterator<Item = &'a ChangedFile>) -> Self {
        let mut text = Self::default();
        for changed in changed_files {
            for (side, lines) in [
                (&mut text.added, &changed.added_lines),
                (&mut text.removed, &changed.removed_lines),
            ] {
                for line in lines {
                    side.push_str(&line.text.to_lowercase());
                    side.push('\n');
                }
            }
        }
        text
    }

    pub(crate) fn added(&self) -> &str {
        &self.added
    }

    pub(crate) fn removed(&self) -> &str {
        &self.removed
    }
}

/// A line the diff deleted, in the module as it was.
#[derive(Clone, Debug)]
pub(crate) struct DeletedLine {
    pub(crate) line: usize,
    pub(crate) source: std::sync::Arc<str>,
}

/// The index in `candidates` of the first test whose exact assertion expects
/// text that only `line` of `source` writes. `other_side` holds the changed
/// lines of the other version.
pub(in super::super) fn observer(
    owner: &TypeScriptOwner,
    (line, text): (usize, &str),
    source: &str,
    other_side: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    // Reading the module costs a parse, so first look for a piece of the line
    // in some expected value.
    let expected = |piece: &str| {
        candidates.iter().any(|candidate| {
            candidate.test.assertions.iter().any(|assertion| {
                assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| expected.contains(piece))
            })
        })
    };
    if !text
        .split(['"', '\'', '`', '$', '{', '}'])
        .any(|piece| piece.trim().chars().count() >= MIN_TEXT && expected(piece))
    {
        return None;
    }
    written_texts(&owner.file, source, line, text, other_side)?
        .iter()
        .find_map(|text| shown_by(text, owner, candidates, alias_map, workspace_root))
}

/// The texts `line` writes whenever it runs and nothing else can supply.
pub(in super::super) fn written_texts(
    file: &Path,
    source: &str,
    line: usize,
    text: &str,
    other_side: &str,
) -> Option<Vec<String>> {
    let (start, current) = row(source, line)?;
    if current != text.trim() {
        return None;
    }
    let end = start + current.len();
    let other_side = other_side.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut texts = Texts::default();
        texts.visit_program(&parsed.program);
        let mut choices = Choices {
            row: (start, end),
            on_row: false,
            spans: Vec::new(),
        };
        choices.visit_program(&parsed.program);
        if choices.on_row {
            return None;
        }
        let found: Vec<String> = texts
            .written
            .iter()
            .filter(|piece| {
                start <= piece.start as usize
                    && piece.end as usize <= end
                    && !choices
                        .spans
                        .iter()
                        .any(|choice| choice.start <= piece.start && piece.end <= choice.end)
            })
            .filter_map(|piece| {
                let text = source.get(piece.start as usize..piece.end as usize)?;
                (only_literal(&texts, source, text, *piece) && unknown_to(&other_side, text))
                    .then(|| text.to_string())
            })
            .collect();
        (!found.is_empty()).then_some(found)
    })
    .ok()
    .flatten()
}

/// Neither the text nor any word of it stands on the other side.
fn unknown_to(other_side: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    !other_side.contains(&text)
        && text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.chars().count() >= MIN_WORD)
            .all(|word| !other_side.contains(word))
}

/// Where the module chooses between values, and whether the row starts a
/// statement that decides what runs.
struct Choices {
    row: (usize, usize),
    on_row: bool,
    spans: Vec<oxc_span::Span>,
}

impl<'a> Visit<'a> for Choices {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ConditionalExpression(choice) => self.spans.push(choice.span),
            AstKind::LogicalExpression(choice) => self.spans.push(choice.span),
            AstKind::IfStatement(_)
            | AstKind::SwitchStatement(_)
            | AstKind::SwitchCase(_)
            | AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::DoWhileStatement(_)
            | AstKind::Function(_)
            | AstKind::ArrowFunctionExpression(_) => {
                let start = kind.span().start as usize;
                self.on_row |= (self.row.0..self.row.1).contains(&start);
            }
            _ => {}
        }
    }
}
