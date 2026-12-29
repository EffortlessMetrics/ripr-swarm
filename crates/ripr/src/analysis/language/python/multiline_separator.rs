//! Distinguish string data from comments and separators on the same line
//! (#21928). The shared separator reader deliberately skips multiline tokens.

use super::{BracketEvidence, PythonIdentityContext, source_facts::parse_module_result};
use crate::analysis::diff::{
    ChangedFile, ChangedLine, SEPARATOR_MAX_LINES_BACK, differ_by_one_comma,
};
use rustpython_parser::{ast::Fold, text_size::TextRange};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Only a potential separator can also look like a parameter, annotation
/// or bracket. Spelling edits need only the comment check.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LiteralEdit {
    Comma,
    HashText,
}

/// Keep literal changes on their own side, even if another line in the
/// run has code or a docstring replacement later breaks the pairing.
#[derive(Default)]
pub(super) struct LiteralEdits {
    pub(super) added: BTreeMap<usize, LiteralEdit>,
    pub(super) removed: BTreeMap<usize, LiteralEdit>,
}

pub(super) fn refine(
    changed: &ChangedFile,
    counterparts: &mut BTreeMap<usize, &ChangedLine>,
    new: Option<&PythonIdentityContext<'_>>,
    old: Option<&PythonIdentityContext<'_>>,
    brackets: &BracketEvidence,
    separators: &mut BTreeSet<(usize, usize)>,
) -> LiteralEdits {
    let mut data = LiteralEdits::default();
    // Bound total statement text for the extra parses per file, even for
    // many edited fields in one long f-string. No proof means no suppression.
    let mut remaining = 1024 * 1024;
    // Decide the existing separator cases first. A spelling edit in a
    // long f-string cannot take the allowance for a later separator.
    let mut spelling = Vec::new();
    let mut role_checks = Vec::new();
    // An offset identifies a token only within its own revision.
    let mut old_tails = BTreeMap::new();
    let mut new_tails = BTreeMap::new();
    let mut old_rows: BTreeMap<_, _> = changed
        .removed_lines
        .iter()
        .filter_map(|line| Some((line.line, hash_row(old?, line, &mut old_tails)?)))
        .collect();
    for line in &changed.added_lines {
        let removed = counterparts.get(&line.line).copied();
        let prior = removed.and_then(|r| old_rows.remove(&r.line));
        let may_be_separator = removed.is_some_and(|r| differ_by_one_comma(&r.text, &line.text));
        let column = removed.and_then(|r| {
            if may_be_separator {
                Some(line.text.trim_end().len().min(r.text.trim_end().len()))
            } else {
                hash_data_column(&line.text, &r.text)
            }
        });
        let (Some(removed), Some(column)) = (removed, column) else {
            let current = new.and_then(|ctx| hash_row(ctx, line, &mut new_tails));
            if current.is_some() || prior.is_some() {
                spelling.push((line, current, prior, None));
            }
            continue;
        };
        if let Some(prior) = prior
            && let Some(current) = new.and_then(|ctx| hash_row(ctx, line, &mut new_tails))
            && column <= prior.text.len().min(current.text.len())
            && (!current.before_fields || !prior.before_fields)
        {
            role_checks.push((current, prior, None, None));
        }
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
            data.added.insert(line.line, LiteralEdit::Comma);
        }
        if before
            .as_ref()
            .is_some_and(|s| s.on_literal_row() && !brackets.old_standalone_string(s.at))
        {
            data.removed.insert(removed.line, LiteralEdit::Comma);
            // A verified new comment cannot carry the old literal,
            // even in a rewrite whose other rows do not lex alone.
            if after.as_ref().is_some_and(|s| s.kind == Kind::Code)
                && line.text.trim_start().starts_with('#')
            {
                counterparts.remove(&line.line);
            }
        }
    }
    // A newly affordable comparison must never displace a later finding.
    // Reserve the original requests through the last role check. Only then
    // spend unused bytes on inconclusive rows, keeping each proven side.
    let mut budget = RowBudget {
        remaining,
        reserved: Some(remaining),
    };
    loop {
        let mut deferred = Vec::new();
        for (line, current, prior, known_old) in spelling {
            // Cache a completed check, including unavailable syntax. Only
            // a skipped comparison can benefit from the remaining bytes.
            let prior_changed = known_old.or_else(|| {
                let result = prior
                    .as_ref()
                    .filter(|row| !brackets.old_standalone_string(row.site.at))
                    .and_then(|row| row.compare(current.as_ref(), &mut budget));
                match result {
                    Some(Comparison::Limited) => None,
                    _ => Some(result == Some(Comparison::Changed)),
                }
            });
            let old_data = prior.as_ref().filter(|_| prior_changed == Some(true));
            // If the old spelling already proves a change, we need only the
            // current row's role. Do not spend the allowance twice on it.
            let comparison = current.as_ref().and_then(|row| {
                let other = if old_data.is_some() {
                    None
                } else {
                    prior.as_ref()
                };
                row.compare(other, &mut budget)
            });
            if comparison == Some(Comparison::Limited)
                || (current.is_none() && prior_changed.is_none())
            {
                if budget.reserved.is_some() {
                    deferred.push((line, current, prior, prior_changed));
                }
                continue;
            }
            if comparison == Some(Comparison::Changed)
                && current
                    .as_ref()
                    .is_some_and(|row| !brackets.new_standalone_string(row.site.at))
            {
                data.added.insert(line.line, LiteralEdit::HashText);
            }
            if let Some(row) = old_data {
                let comment = if current.is_some() {
                    match comparison {
                        Some(Comparison::Unchanged) => true,
                        Some(Comparison::Changed) => false,
                        // Old data alone cannot identify an unverified current hash.
                        Some(Comparison::Limited) | None => continue,
                    }
                } else if line.text.trim_start().starts_with('#') {
                    let Some(site) = new.and_then(|ctx| site(ctx, line, 0)) else {
                        continue;
                    };
                    site.kind == Kind::Code
                } else {
                    false
                };
                data.removed.insert(row.site.line, LiteralEdit::HashText);
                if comment {
                    counterparts.remove(&line.line);
                }
            } else if matches!(comparison, Some(Comparison::Unchanged) | None)
                && let (Some(current), Some(prior)) = (current, prior)
                && (!current.before_fields || !prior.before_fields)
            {
                // Equivalent spellings can switch roles. A hypothetical swap
                // may also fail to parse (e.g. an escape in a field comment).
                // Require evidence from both original tokens in either case.
                role_checks.push((current, prior, None, None));
            }
        }

        old_rows.retain(|&line, row| {
            if brackets.old_standalone_string(row.site.at) {
                return false;
            }
            match row.compare(None, &mut budget) {
                Some(Comparison::Limited) => return true,
                Some(Comparison::Changed) => {
                    data.removed.insert(line, LiteralEdit::HashText);
                }
                _ => {}
            }
            false
        });
        // Check roles last. Override a pairing only when both roles are
        // known and different. A separator after a quote never reaches here.
        role_checks.retain_mut(|(current, prior, after, before)| {
            let (added, removed) = (current.site.line, prior.site.line);
            if separators.contains(&(added, removed)) {
                return false;
            }
            let a = after.or_else(|| current.compare(None, &mut budget));
            let b = before.or_else(|| prior.compare(None, &mut budget));
            match (a, b) {
                (Some(Comparison::Unchanged), Some(Comparison::Changed)) => {
                    data.added.remove(&added);
                    if !brackets.old_standalone_string(prior.site.at) {
                        data.removed.entry(removed).or_insert(LiteralEdit::HashText);
                        counterparts.remove(&added);
                    }
                }
                (Some(Comparison::Changed), Some(Comparison::Unchanged)) => {
                    data.removed.remove(&removed);
                    if !brackets.new_standalone_string(current.site.at) {
                        data.added.entry(added).or_insert(LiteralEdit::HashText);
                    }
                }
                (Some(Comparison::Limited), Some(_)) | (Some(_), Some(Comparison::Limited)) => {
                    *after = a.filter(|x| *x != Comparison::Limited);
                    *before = b.filter(|x| *x != Comparison::Limited);
                    return true;
                }
                _ => {}
            }
            false
        });
        if budget.reserved.take().is_none()
            || (deferred.is_empty() && old_rows.is_empty() && role_checks.is_empty())
        {
            break;
        }
        spelling = deferred;
    }
    data
}

struct RowBudget {
    // Bytes left for actual comparisons across both passes.
    remaining: usize,
    // Full-token allowance during the first pass only.
    reserved: Option<usize>,
}

impl RowBudget {
    fn charge(&mut self, full: usize, actual: usize) -> bool {
        if actual > self.remaining {
            return false;
        }
        if let Some(reserved) = &mut self.reserved {
            if full > *reserved {
                return false;
            }
            *reserved -= full;
        }
        self.remaining -= actual;
        true
    }
}

/// Only the part of a hash-leading row inside its original string. Code,
/// separators and a real comment after the closing quote are independent.
struct HashRow<'a> {
    site: Site<'a>,
    token: std::ops::Range<usize>,
    short_token: Option<(usize, &'a str)>,
    before_fields: bool,
    after_fields: bool,
    text: &'a str,
}

fn hash_row<'a>(
    ctx: &'a PythonIdentityContext<'a>,
    line: &ChangedLine,
    tails: &mut BTreeMap<usize, TextTail>,
) -> Option<HashRow<'a>> {
    if !line.text.trim_start().starts_with('#') {
        return None;
    }
    let site = site(ctx, line, 0)?;
    let &(open, stop, flags) = ctx.literal_at(site.at)?;
    let end = stop.checked_sub(if flags.triple_quoted { 3 } else { 1 })?;
    let text = ctx
        .source
        .get(site.at..end.min(site.at + line.text.len()))?;
    let before_fields = flags
        .formatted_prefix_end
        .is_none_or(|limit| site.at + text.len() <= limit);
    let mut short_token = None;
    let mut after_fields = false;
    if flags.triple_quoted && !before_fields {
        let body = ctx.source.get(open..end)?;
        let tail = tails.entry(open).or_insert_with(|| text_tail(body, end));
        after_fields = site.at >= tail.start;
        if site.at < tail.cut && tail.cut < end {
            short_token = Some((tail.cut, ctx.source.get(end..stop)?));
        }
    }
    Some(HashRow {
        site,
        token: open..stop,
        short_token,
        text,
        before_fields,
        after_fields,
    })
}

struct TextTail {
    start: usize,
    cut: usize,
}

/// After the final closing brace no row can start in a field. For a swap
/// on an earlier line, omit only a common suffix of complete plain rows.
/// Keep every quote, escape and the newline before the cut. Scan once per
/// affected token, even if many of its fields change.
fn text_tail(body: &str, end: usize) -> TextTail {
    let rest = body
        .rsplit_once('}')
        .filter(|(_, rest)| !rest.contains('{'))
        .map_or("", |(_, rest)| rest);
    let plain = rest
        .rsplit(['\\', '\'', '"', '\0'])
        .next()
        .and_then(|part| part.split_once('\n'))
        .map_or("", |(_, rows)| rows);
    TextTail {
        start: end - rest.len(),
        cut: end - plain.len(),
    }
}

impl HashRow<'_> {
    /// Swap just this row to compare spelling. With no comparison row,
    /// add a hash at the beginning instead. It leaves a field comment
    /// unchanged and changes printed text without unbalancing braces.
    fn compare(&self, prior: Option<&HashRow<'_>>, budget: &mut RowBudget) -> Option<Comparison> {
        let outside_fields = self.before_fields || (budget.reserved.is_none() && self.after_fields);
        let (cut, replacement) = if let Some(row) = prior {
            if self.text == row.text {
                return Some(Comparison::Unchanged);
            }
            if outside_fields
                && !self.text.contains('\\')
                && !row.text.contains('\\')
                && (self.site.kind == Kind::Text || !row.text.contains(['{', '}']))
            {
                return Some(Comparison::Changed);
            }
            (self.text.len(), row.text)
        } else if outside_fields {
            return Some(Comparison::Changed);
        } else {
            (0, "#")
        };
        let source = self.site.context.source;
        // A replacement containing a quote or escape can change
        // how the tail is read. Use the whole token for that comparison.
        let (end, close) = self
            .short_token
            .filter(|_| !replacement.contains(['\\', '\'', '"']))
            .unwrap_or((self.token.end, ""));
        let text = source.get(self.token.start..end)?;
        let growth = replacement.len().saturating_sub(cut);
        if !budget.charge(self.token.len() + growth, text.len() + close.len() + growth) {
            return Some(Comparison::Limited);
        }
        let start = self.site.at;
        let prefix = source.get(self.token.start..start)?;
        let suffix = source.get(start + cut..end)?;
        let short = (!close.is_empty()).then(|| format!("{text}{close}"));
        compare_trees(
            short.as_deref().unwrap_or(text),
            &format!("{prefix}{replacement}{suffix}{close}"),
        )
    }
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

/// Look up a byte or insertion point in this side's verified source.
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
    let kind = if let Some(&(open, stop, flags)) = context.literal_at(at) {
        if flags.formatted_prefix_end.is_some() {
            Kind::Formatted {
                start: open,
                end: stop,
            }
        } else {
            Kind::Text
        }
    } else if let Some(&(open, stop, _)) = context.literal_at(start)
        && open < start
    {
        // Only a # outside the verified tokens can start a real
        // trailing comment, including at EOF without a newline.
        let in_comment = context
            .source
            .get(stop..at)?
            .match_indices('#')
            .any(|(i, _)| context.literal_at(stop + i).is_none());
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
#[derive(Clone, Copy, PartialEq, Eq)]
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
        compare_trees(text, &toggled)
    }
}

fn compare_trees(text: &str, toggled: &str) -> Option<Comparison> {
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
    Some(if parse(text)? == parse(toggled)? {
        Comparison::Unchanged
    } else {
        Comparison::Changed
    })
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
