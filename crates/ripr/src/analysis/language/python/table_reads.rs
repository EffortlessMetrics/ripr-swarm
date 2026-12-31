//! Whether a source only reads a module-level table (#9619).
//!
//! A module constant bound to a dict literal is mutable in place:
//! `RATES["gold"] = 1`, `RATES.update(...)` or `alias = RATES; alias[k] = v`
//! change what a reader function returns without rebinding the name, so the
//! scalar rules (bound once, no attribute write) do not hold the table still.
//! A source is safe for the table `NAME` only when every mention of `NAME` is
//! one of:
//!
//! - an import or export of the name (`from .table import NAME`), unless it is
//!   renamed (`import ... as other` hides later uses behind another name);
//! - the receiver of a read, `NAME.get(...)`;
//! - the receiver of a subscript on a line that assigns, deletes, loops or
//!   binds nothing (`return NAME[key]`);
//! - the defining `NAME = {...}` statement, in the module that owns it.
//!
//! Anything else (a bare use, `NAME.update`, a store through a subscript, an
//! alias, a mention inside an f-string) is a possible write. The scan reads
//! tokens, so a lexing error marks every mentioned name unsafe.

use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use std::collections::BTreeSet;

/// One lex of a source, shared by the table scans and the foreign index's
/// import words so a file is lexed once (#10914). Indentation tokens are
/// dropped and kept only as each token's block depth.
pub(super) struct LexedSource {
    tokens: Vec<(Tok, usize, usize)>,
    depths: Vec<usize>,
    /// False when lexing stopped at an error; `tokens` holds what preceded it.
    complete: bool,
}

impl LexedSource {
    pub(super) fn new(source: &str) -> Self {
        let mut tokens = Vec::new();
        let mut depths = Vec::new();
        let mut depth = 0usize;
        if super::rustpython_substrate::rustpython_substrate_refusal(source).is_some() {
            return Self {
                tokens,
                depths,
                complete: false,
            };
        }
        #[cfg(test)]
        super::rustpython_substrate::record_substrate_lex_invocation();
        for token in lex(source, Mode::Module) {
            match token {
                Ok((Tok::Indent, _)) => depth += 1,
                Ok((Tok::Dedent, _)) => depth = depth.saturating_sub(1),
                Ok((tok, range)) => {
                    tokens.push((tok, usize::from(range.start()), usize::from(range.end())));
                    depths.push(depth);
                }
                Err(_) => {
                    return Self {
                        tokens,
                        depths,
                        complete: false,
                    };
                }
            }
        }
        Self {
            tokens,
            depths,
            complete: true,
        }
    }

    pub(super) fn complete(&self) -> bool {
        self.complete
    }

    pub(super) fn tokens(&self) -> &[(Tok, usize, usize)] {
        &self.tokens
    }
}

/// [`unsafe_table_uses`] in a file other than the table's own module. A name
/// the file itself binds to a dict literal at module scope, and never imports
/// or reads through another object, is the file's own table: nothing it does
/// there touches a same-named table elsewhere (#21439). A star import may
/// bring the other table in before the binding, so a file with one keeps
/// every use.
pub(super) fn unsafe_foreign_table_uses(
    source: &str,
    lexed: &LexedSource,
    watched: &dyn Fn(&str) -> bool,
) -> BTreeSet<String> {
    let mut unsafe_names = unsafe_table_uses_lexed(source, lexed, watched, None);
    if !unsafe_names.is_empty() {
        let own = own_table_names(source, lexed);
        unsafe_names.retain(|name| !own.contains(name));
    }
    unsafe_names
}

/// See [`unsafe_foreign_table_uses`].
fn own_table_names(source: &str, lexed: &LexedSource) -> BTreeSet<String> {
    let mut own = dict_literal_names_lexed(lexed);
    if !lexed.complete || own.is_empty() {
        return BTreeSet::new();
    }
    let mut import = false;
    let mut line_start = true;
    let mut previous_is_dot = false;
    for (tok, start, end) in &lexed.tokens {
        if line_start && !matches!(tok, Tok::Newline | Tok::Semi | Tok::Indent | Tok::Dedent) {
            line_start = false;
            import = matches!(tok, Tok::From | Tok::Import);
        }
        match tok {
            Tok::Newline | Tok::Semi | Tok::Colon => line_start = true,
            Tok::Star if import => return BTreeSet::new(),
            Tok::Name { name } if import || previous_is_dot => {
                own.remove(name.as_str());
            }
            // A name spelled as data can reach another module's attribute.
            Tok::String { .. } => {
                for word in all_mentioned(&source[*start..*end], &|_| true) {
                    own.remove(&word);
                }
            }
            _ => {}
        }
        previous_is_dot = matches!(tok, Tok::Dot);
    }
    own
}

/// The names of `watched` that `source` may mutate or alias. `defining_line`
/// is the 1-indexed line of the one `NAME = {...}` statement the owning module
/// is allowed to contain.
pub(super) fn unsafe_table_uses(
    source: &str,
    watched: &dyn Fn(&str) -> bool,
    defining_line: Option<usize>,
) -> BTreeSet<String> {
    unsafe_table_uses_lexed(source, &LexedSource::new(source), watched, defining_line)
}

/// [`unsafe_table_uses`] over an existing lex of `source`. The verdict for a
/// name reads only that name's own tokens, so the uses of a watched set are
/// the uses of every name filtered to that set.
pub(super) fn unsafe_table_uses_lexed(
    source: &str,
    lexed: &LexedSource,
    watched: &dyn Fn(&str) -> bool,
    defining_line: Option<usize>,
) -> BTreeSet<String> {
    unsafe_table_uses_with(source, lexed, watched, defining_line, false)
}

/// [`unsafe_table_uses`] for a table that functions may also iterate or test
/// membership in (`for row in NAME`, `x in NAME`, #16975): `in NAME` followed
/// by no attribute access is a read that cannot mutate or alias the table, and
/// `insert`, `append` and `extend` only add rows, so an existing row is still
/// the value a reader sees (an added row may shadow it, which keeps a reached
/// edit weak, never exposed).
pub(super) fn unsafe_table_uses_iterated(
    source: &str,
    watched: &dyn Fn(&str) -> bool,
    defining_line: Option<usize>,
) -> BTreeSet<String> {
    unsafe_table_uses_with(
        source,
        &LexedSource::new(source),
        watched,
        defining_line,
        true,
    )
}

fn unsafe_table_uses_with(
    source: &str,
    lexed: &LexedSource,
    watched: &dyn Fn(&str) -> bool,
    defining_line: Option<usize>,
    iteration_is_read: bool,
) -> BTreeSet<String> {
    if !lexed.complete {
        return all_mentioned(source, watched);
    }
    let tokens = &lexed.tokens;
    let mut unsafe_names = BTreeSet::new();
    let mut start = 0;
    while start < tokens.len() {
        let end = tokens[start..]
            .iter()
            .position(|(tok, _, _)| matches!(tok, Tok::Newline | Tok::Semi))
            .map_or(tokens.len(), |offset| start + offset);
        scan_line(
            source,
            &tokens[start..end],
            watched,
            defining_line,
            iteration_is_read,
            &mut unsafe_names,
        );
        start = end + 1;
    }
    unsafe_names
}

fn all_mentioned(source: &str, watched: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
    source
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty() && watched(word))
        .map(str::to_string)
        .collect()
}

fn scan_line(
    source: &str,
    line: &[(Tok, usize, usize)],
    watched: &dyn Fn(&str) -> bool,
    defining_line: Option<usize>,
    iteration_is_read: bool,
    unsafe_names: &mut BTreeSet<String>,
) {
    let imports = matches!(line.first(), Some((Tok::From | Tok::Import, _, _)));
    let assigns = line_binds(line);
    // Counted only for the rare watched name that opens a line, so a large
    // file is not rescanned from its start for every logical line.
    let line_number = |offset: usize| {
        source[..offset]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
            + 1
    };
    for (index, (tok, start, end)) in line.iter().enumerate() {
        if let Tok::String { kind, .. } = tok
            && kind.is_any_fstring()
        {
            // A formatted expression hides inside the string token, which
            // can span lines.
            for word in all_mentioned(&source[*start..*end], watched) {
                unsafe_names.insert(word);
            }
            continue;
        }
        let Tok::Name { name } = tok else { continue };
        if !watched(name) {
            continue;
        }
        let next = line.get(index + 1).map(|(tok, _, _)| tok);
        let safe = if imports {
            !matches!(next, Some(Tok::As))
        } else if (index == 0
            && defining_line.is_some_and(|defining| defining == line_number(line[0].1))
            && matches!(next, Some(Tok::Equal | Tok::Colon)))
            || (iteration_is_read
                && index > 0
                && matches!(line.get(index - 1), Some((Tok::In, _, _)))
                && !matches!(next, Some(Tok::Dot | Tok::Lsqb | Tok::Lpar | Tok::Equal)))
        {
            true
        } else if matches!(next, Some(Tok::Dot)) {
            matches!(
                (line.get(index + 2), line.get(index + 3)),
                (Some((Tok::Name { name: method }, _, _)), Some((Tok::Lpar, _, _)))
                    if method.as_str() == "get"
                        || (iteration_is_read
                            && matches!(method.as_str(), "insert" | "append" | "extend"))
            )
        } else if matches!(next, Some(Tok::Lsqb)) {
            // A method call on the subscripted value (`NAME[k].append(x)`)
            // can mutate it in place, so only a bare read is safe.
            !assigns && !subscript_is_called_on(&line[index + 1..])
        } else {
            false
        };
        if !safe {
            unsafe_names.insert(name.to_string());
        }
    }
}

/// Whether the subscript opening `rest[0]` is followed by an attribute access
/// or a call once its brackets close.
fn subscript_is_called_on(rest: &[(Tok, usize, usize)]) -> bool {
    let mut depth = 0usize;
    for (position, (tok, _, _)) in rest.iter().enumerate() {
        match tok {
            Tok::Lsqb => depth += 1,
            Tok::Rsqb => {
                depth = depth.saturating_sub(1);
                // `NAME[i][0].sort()` chains further subscripts before the call.
                if depth == 0 {
                    match rest.get(position + 1).map(|(tok, _, _)| tok) {
                        Some(Tok::Lsqb) => {}
                        next => return matches!(next, Some(Tok::Dot | Tok::Lpar)),
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether the logical line can bind or delete a target anywhere: an
/// assignment at the top level, an augmented assignment, a walrus, `del`, a
/// loop or comprehension, or a `with` target. Keyword arguments sit inside
/// brackets and do not count.
fn line_binds(line: &[(Tok, usize, usize)]) -> bool {
    let mut depth = 0usize;
    for (tok, _, _) in line {
        match tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Equal if depth == 0 => return true,
            Tok::PlusEqual
            | Tok::MinusEqual
            | Tok::StarEqual
            | Tok::SlashEqual
            | Tok::PercentEqual
            | Tok::AmperEqual
            | Tok::VbarEqual
            | Tok::CircumflexEqual
            | Tok::LeftShiftEqual
            | Tok::RightShiftEqual
            | Tok::DoubleStarEqual
            | Tok::DoubleSlashEqual
            | Tok::AtEqual
            | Tok::ColonEqual
            | Tok::Del
            | Tok::For
            | Tok::With => return true,
            _ => {}
        }
    }
    false
}

/// Names bound at module scope to a dict literal: `NAME = {` or
/// `NAME: annotation = {` at the start of a top-level logical line.
pub(super) fn dict_literal_names(source: &str) -> BTreeSet<String> {
    dict_literal_names_lexed(&LexedSource::new(source))
}

/// [`dict_literal_names`] over an existing lex. A lexing error ends the scan
/// at the tokens that preceded it.
pub(super) fn dict_literal_names_lexed(lexed: &LexedSource) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut line_start = true;
    let mut candidate: Option<String> = None;
    // Set by `=`, kept through opening parentheses: `NAME = ({...})` is the
    // same dict as `NAME = {...}`.
    let mut armed = false;
    for ((tok, _, _), depth) in lexed.tokens.iter().zip(&lexed.depths) {
        match tok {
            // A semicolon ends a simple statement as a newline does, including
            // after an explicit continuation that suppresses the Newline token.
            Tok::Newline | Tok::Semi => {
                line_start = true;
                candidate = None;
                armed = false;
                continue;
            }
            Tok::Name { name } if line_start && *depth == 0 => candidate = Some(name.to_string()),
            Tok::Equal => armed = true,
            Tok::Lpar if armed => {}
            Tok::Lbrace if armed => {
                if let Some(name) = candidate.take() {
                    names.insert(name);
                }
                armed = false;
            }
            _ => armed = false,
        }
        line_start = false;
    }
    names
}

#[cfg(test)]
#[path = "table_reads_tests.rs"]
mod tests;
