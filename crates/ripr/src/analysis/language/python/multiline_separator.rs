//! Distinguish a comma in string data from Python syntax on the same line
//! (#21928). The shared separator reader deliberately skips multiline tokens.

use super::{BracketEvidence, PythonIdentityContext, source_facts::parse_module_result};
use crate::analysis::diff::{ChangedLine, SEPARATOR_MAX_LINES_BACK, differ_by_one_comma};
use rustpython_parser::{ast::Fold, text_size::TextRange};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Paired data edits reach the normal classifier. A docstring replacing the
/// old value can break the pairing, leaving a base-side record instead.
#[derive(Default)]
pub(super) struct DataCommas {
    pub(super) added: BTreeSet<usize>,
    pub(super) removed: BTreeSet<usize>,
}

/// Refine only single-comma pairs that touch a multiline string.
pub(super) fn refine(
    added: &[ChangedLine],
    counterparts: &mut BTreeMap<usize, &ChangedLine>,
    new: Option<&PythonIdentityContext<'_>>,
    old: Option<&PythonIdentityContext<'_>>,
    brackets: &BracketEvidence,
    separators: &mut BTreeSet<(usize, usize)>,
) -> DataCommas {
    let mut data = DataCommas::default();
    // Bound total statement text for the extra parses per file, even for
    // many edited fields in one long f-string. No proof means no suppression.
    let mut remaining = 1024 * 1024;
    for line in added {
        let Some(removed) = counterparts.get(&line.line) else {
            continue;
        };
        let may_be_separator = differ_by_one_comma(&removed.text, &line.text);
        let column = if may_be_separator {
            line.text
                .trim_end()
                .len()
                .min(removed.text.trim_end().len())
        } else {
            // A hash in string data can precede any punctuation, even a
            // second comma. These pairs can never qualify as separators.
            let Some(at) = hash_data_column(&line.text, &removed.text) else {
                continue;
            };
            at
        };
        let after = new.and_then(|c| site(c, line, column));
        let before = old.and_then(|c| site(c, removed, column));
        let sites = [after.as_ref(), before.as_ref()];
        if !sites.into_iter().flatten().any(|s| s.kind != Kind::Code) {
            continue;
        }
        let pair = (line.line, removed.line);
        if !may_be_separator {
            let (Some(a), Some(b)) = (&after, &before) else {
                continue;
            };
            if !a.may_be_data(&mut remaining) || !b.may_be_data(&mut remaining) {
                continue;
            }
        } else if let (Some(a), Some(b)) = (&after, &before)
            && a.kind != Kind::Text
            && b.kind != Kind::Text
            && a.compare_statement(
                brackets.wrapped_statements(),
                brackets.new_shared_statement(a.at),
                &mut remaining,
            ) == Some(Comparison::Unchanged)
            && b.compare_statement(
                brackets.old_wrapped_statements(),
                brackets.old_shared_statement(b.at),
                &mut remaining,
            ) == Some(Comparison::Unchanged)
        {
            separators.insert(pair);
            continue;
        }
        separators.remove(&pair);
        if after
            .as_ref()
            .is_some_and(|s| s.on_literal_row() && !brackets.new_standalone_string(s.at))
        {
            data.added.insert(line.line);
        }
        if before
            .as_ref()
            .is_some_and(|s| s.on_literal_row() && !brackets.old_standalone_string(s.at))
        {
            data.removed.insert(removed.line);
            // A verified new comment cannot carry the old literal,
            // even in a rewrite whose other rows do not lex alone.
            if after.as_ref().is_some_and(|s| s.kind == Kind::Code)
                && line.text.trim_start().starts_with('#')
            {
                counterparts.remove(&line.line);
            }
        }
    }
    data
}

/// The only difference must be the last non-space comma. Spaces inside
/// a literal are part of its value, including those after that comma.
fn hash_data_column(a: &str, b: &str) -> Option<usize> {
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    if !short.trim_start().starts_with('#') {
        return None;
    }
    let prefix = long.trim_end().strip_suffix(',')?;
    (short.strip_prefix(prefix)? == long.get(prefix.len() + 1..)?).then_some(prefix.len())
}

#[derive(PartialEq, Eq)]
enum Kind {
    Code,
    AfterClosingQuote { in_comment: bool },
    Text,
    Formatted { start: usize, end: usize },
}

struct Site<'a> {
    context: &'a PythonIdentityContext<'a>,
    line: usize,
    at: usize,
    kind: Kind,
}

/// Look up the comma or insertion point in this side's verified source.
/// A comma following a closing quote is outside the half-open string token.
fn site<'a>(
    context: &'a PythonIdentityContext<'a>,
    line: &ChangedLine,
    column: usize,
) -> Option<Site<'a>> {
    let &(start, end) = context.lines.get(line.line.checked_sub(1)?)?;
    if context.source.get(start..end)? != line.text {
        return None;
    }
    let at = start + column;
    let token_at = |offset| {
        let index = context
            .literals
            .partition_point(|&(_, stop, _)| stop <= offset);
        context
            .literals
            .get(index)
            .filter(|&&(open, _, _)| open <= offset)
    };
    let kind = if let Some(&(open, stop, _)) = token_at(at) {
        if context
            .source
            .get(open..stop)?
            .trim_start_matches(['r', 'R'])
            .starts_with(['f', 'F'])
        {
            Kind::Formatted {
                start: open,
                end: stop,
            }
        } else {
            Kind::Text
        }
    } else if let Some(&(open, stop, _)) = token_at(start)
        && open < start
    {
        // Only a # outside the verified tokens can start a real
        // trailing comment, including at EOF without a newline.
        let in_comment = context
            .source
            .get(stop..at)?
            .match_indices('#')
            .any(|(i, _)| token_at(stop + i).is_none());
        Kind::AfterClosingQuote { in_comment }
    } else {
        Kind::Code
    };
    Some(Site {
        context,
        line: line.line,
        at,
        kind,
    })
}

/// None still denotes unavailable syntax, e.g. an unsupported field
/// comment. Running out of comparison budget says nothing about syntax.
#[derive(PartialEq, Eq)]
enum Comparison {
    Unchanged,
    Changed,
    Limited,
}

impl Site<'_> {
    // A formatted token can span an inline return or a call in a
    // standalone field. Compare that token, even when the statement
    // cannot be summarized. A real field comment leaves the tree intact.
    // A spent budget cannot prove that a hash inside a verified token
    // starts a comment. An earlier field may have used the allowance.
    fn may_be_data(&self, remaining: &mut usize) -> bool {
        match self.kind {
            Kind::Text => true,
            Kind::Formatted { start, end } => matches!(
                self.compare(start, end, remaining),
                Some(Comparison::Changed | Comparison::Limited)
            ),
            _ => false,
        }
    }

    // A comma outside closing quotes can change the expression even
    // when the row starts with string data that looks like a comment.
    fn on_literal_row(&self) -> bool {
        !matches!(
            self.kind,
            Kind::Code | Kind::AfterClosingQuote { in_comment: true }
        )
    }

    /// Toggle just this comma on each side independently. A debug field
    /// prints its source, so its tree changes even if the value does not.
    /// A comma after closing quotes can form a tuple.
    fn compare_statement(
        &self,
        statements: &[(usize, usize)],
        shared: Option<&std::ops::Range<usize>>,
        remaining: &mut usize,
    ) -> Option<Comparison> {
        if let Some(span) = shared {
            return self.compare(span.start, span.end, remaining);
        }
        let index = statements.partition_point(|&(_, last)| last < self.line);
        let &(first, last) = statements.get(index)?;
        let start = self.context.lines.get(first.checked_sub(1)?)?.0;
        let end = self.context.lines.get(last.checked_sub(1)?)?.1;
        self.compare(start, end, remaining)
    }

    fn compare(&self, start: usize, end: usize, remaining: &mut usize) -> Option<Comparison> {
        // Apply the same limits to a field, a shared line and a whole statement.
        let first = self.context.lines.partition_point(|&(at, _)| at <= start);
        let text = self.context.source.get(start..end)?;
        if self.line.checked_sub(first)? > SEPARATOR_MAX_LINES_BACK || text.len() > *remaining {
            return Some(Comparison::Limited);
        }
        *remaining -= text.len();
        let (prefix, tail) = text.split_at_checked(self.at.checked_sub(start)?)?;
        let toggled = match tail.strip_prefix(',') {
            Some(suffix) => format!("{prefix}{suffix}"),
            None => format!("{prefix},{tail}"),
        };
        let parse = |text: &str| {
            let path = Path::new("line.py");
            let text = text.trim_start();
            // A compound header ends at its colon. A dependent clause
            // also needs its parent. Supply identical inert context without
            // reindenting any byte of a multiline string.
            let module = parse_module_result(path, text)
                .or_else(|_| {
                    let keyword = text
                        .split(|c: char| c != '_' && !c.is_alphanumeric())
                        .next();
                    let (prefix, body) = match keyword {
                        Some("elif") => ("if False: pass\n", "    pass"),
                        Some("except") => ("try: pass\n", "    pass"),
                        Some("case") => ("match None:\n    ", "        pass"),
                        Some("match") => ("", "    case _: pass"),
                        _ => ("", "    pass"),
                    };
                    parse_module_result(path, &format!("{prefix}{text}\n{body}\n"))
                })
                .ok()?;
            WithoutPositions.fold_mod(module).ok()
        };
        Some(if parse(text)? == parse(&toggled)? {
            Comparison::Unchanged
        } else {
            Comparison::Changed
        })
    }
}

// Discard positions only on the comparison trees. The findings still use
// the original source, its byte spans and the physical diff coordinates.
struct WithoutPositions;

impl Fold<TextRange> for WithoutPositions {
    type TargetU = ();
    type Error = ();
    type UserContext = ();

    fn will_map_user(&mut self, _: &TextRange) {}

    fn map_user(&mut self, _: TextRange, _: ()) -> Result<(), ()> {
        Ok(())
    }
}
