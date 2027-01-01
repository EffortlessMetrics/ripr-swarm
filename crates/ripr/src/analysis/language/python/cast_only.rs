//! Edits that only add, drop or retype a `typing.cast` (#21934).
//!
//! `cast(T, value)` returns `value` as it is, so `return x + 1`,
//! `return cast(int, x + 1)` and `return cast("Decimal", x + 1)` behave the
//! same and no test can tell them apart. A changed statement is compared with
//! the one it replaced, token by token, with every such call read as its
//! value. The type is evaluated at run time, so it must be a string or name
//! types that the file binds outside an `if`; any other type keeps the edit.

use super::bool_oracle::count_bindings;
use super::source_facts::parse_module_result;
use super::static_limits::is_simple_python_identifier;
use crate::analysis::diff::ChangedLine;
use rustpython_parser::ast::{Mod, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Names of `typing` that a subscript may follow, and names it may not.
const TYPING_GENERICS: [&str; 31] = [
    "AsyncGenerator",
    "AsyncIterable",
    "AsyncIterator",
    "Awaitable",
    "Callable",
    "Collection",
    "Container",
    "Coroutine",
    "Counter",
    "DefaultDict",
    "Deque",
    "Dict",
    "FrozenSet",
    "Generator",
    "Iterable",
    "Iterator",
    "KeysView",
    "List",
    "Literal",
    "Mapping",
    "MutableMapping",
    "MutableSequence",
    "MutableSet",
    "Optional",
    "OrderedDict",
    "Sequence",
    "Set",
    "Tuple",
    "Type",
    "Union",
    "ValuesView",
];
const TYPING_PLAIN: [&str; 5] = ["Any", "Hashable", "SupportsFloat", "SupportsInt", "Sized"];
/// Builtin types that no subscript may follow.
const PLAIN_TYPES: [&str; 8] = [
    "bool", "bytes", "complex", "float", "int", "object", "range", "str",
];
const GENERIC_TYPES: [&str; 6] = ["dict", "frozenset", "list", "set", "tuple", "type"];

/// The lines of statements that run as the ones they replaced did.
#[derive(Default)]
pub(super) struct CastOnlyLines {
    pub(super) added: BTreeSet<usize>,
    /// Lines of the base version.
    pub(super) removed: BTreeSet<usize>,
}

/// `counterparts` pairs an added line with the removed line it replaces.
pub(super) fn cast_only_lines(
    path: &Path,
    (new_source, old_source): (&str, Option<&str>),
    (added, removed): (&[ChangedLine], &[ChangedLine]),
    counterparts: &BTreeMap<usize, &ChangedLine>,
) -> CastOnlyLines {
    let mut quiet = CastOnlyLines::default();
    let Some(old_source) = old_source else {
        return quiet;
    };
    if !new_source.contains("cast") && !old_source.contains("cast") {
        return quiet;
    }
    let (Some(new_statements), Some(old_statements)) =
        (statements(new_source), statements(old_source))
    else {
        return quiet;
    };
    let mut names: Option<(CastNames, CastNames)> = None;
    let numbers =
        |lines: &[ChangedLine]| -> BTreeSet<usize> { lines.iter().map(|line| line.line).collect() };
    let (added, removed) = (numbers(added), numbers(removed));
    for statement in &new_statements {
        let lines = statement.first..=statement.last;
        if added.range(lines.clone()).next().is_none() {
            continue;
        }
        let replaced = counterparts
            .range(lines.clone())
            .next()
            .map(|(_, removed)| removed.line);
        let old = replaced.and_then(|line| {
            old_statements
                .iter()
                .find(|old| (old.first..=old.last).contains(&line))
        });
        // Reading the file's names needs a parse, so only a statement that may
        // hold a cast asks for it.
        if !mentions_cast(&statement.tokens, new_source)
            && !old.is_some_and(|old| mentions_cast(&old.tokens, old_source))
        {
            continue;
        }
        if names.is_none() {
            names = CastNames::read(path, new_source).zip(CastNames::read(path, old_source));
        }
        let Some((new_names, old_names)) = &names else {
            return quiet;
        };
        let new_reading = new_names
            .reading(statement)
            .without_casts(&statement.tokens, true);
        let same = match old {
            Some(old) => {
                old.indent == statement.indent
                    && !old.spells(statement)
                    && old_names.reading(old).without_casts(&old.tokens, true) == new_reading
            }
            None => new_names
                .reading(statement)
                .discards_a_cast(statement, &added),
        };
        if same {
            quiet.added.extend(added.range(lines).copied());
            if let Some(old) = old {
                quiet
                    .removed
                    .extend(removed.range(old.first..=old.last).copied());
            }
        }
    }
    for old in &old_statements {
        let lines = old.first..=old.last;
        if removed.range(lines.clone()).next().is_none()
            || !mentions_cast(&old.tokens, old_source)
            || counterparts
                .values()
                .any(|paired| lines.contains(&paired.line))
        {
            continue;
        }
        if names.is_none() {
            names = CastNames::read(path, new_source).zip(CastNames::read(path, old_source));
        }
        if names
            .as_ref()
            .is_some_and(|(_, names)| names.reading(old).discards_a_cast(old, &removed))
        {
            quiet.removed.extend(lines);
        }
    }
    quiet
}

/// Whether the statement may call `typing.cast`, under its own name or, when
/// `source` imports it under another one, under any name.
fn mentions_cast(tokens: &[Token<'_>], source: &str) -> bool {
    source.contains("cast as ") || tokens.iter().any(|token| token.text == "cast")
}

struct Token<'s> {
    tok: Tok,
    text: &'s str,
}

/// One logical line: a simple statement, or the header of a compound one.
struct Statement<'s> {
    first: usize,
    last: usize,
    indent: &'s str,
    /// Outside every function: at the top level or in a class body.
    runs_at_import: bool,
    tokens: Vec<Token<'s>>,
}

impl Statement<'_> {
    fn spells(&self, other: &Self) -> bool {
        self.tokens
            .iter()
            .map(|token| token.text)
            .eq(other.tokens.iter().map(|token| token.text))
    }
}

fn statements(source: &str) -> Option<Vec<Statement<'_>>> {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |at: usize| line_starts.partition_point(|start| *start <= at);
    let mut found = Vec::new();
    let mut tokens: Vec<Token<'_>> = Vec::new();
    let mut span: Option<(usize, usize)> = None;
    // The indents of the functions around the statement.
    let mut functions: Vec<usize> = Vec::new();
    for result in lex(source, Mode::Module) {
        let (tok, range) = result.ok()?;
        match tok {
            Tok::Indent | Tok::Dedent => {}
            Tok::Newline | Tok::EndOfFile => {
                if let Some((start, end)) = span.take() {
                    let first = line_of(start);
                    let line_start = line_starts.get(first - 1).copied().unwrap_or_default();
                    let indent = source.get(line_start..start)?;
                    functions.retain(|function| *function < indent.len());
                    let runs_at_import = functions.is_empty();
                    if tokens
                        .iter()
                        .take(2)
                        .any(|token| matches!(token.tok, Tok::Def))
                    {
                        functions.push(indent.len());
                    }
                    found.push(Statement {
                        first,
                        last: line_of(end.saturating_sub(1)),
                        indent,
                        runs_at_import,
                        tokens: std::mem::take(&mut tokens),
                    });
                }
            }
            tok => {
                let (start, end) = (usize::from(range.start()), usize::from(range.end()));
                span = Some((span.map_or(start, |(first, _)| first), end));
                tokens.push(Token {
                    tok,
                    text: source.get(start..end)?,
                });
            }
        }
    }
    Some(found)
}

/// How one version of the file spells `typing.cast`, and the names it binds.
struct CastNames {
    /// `cast`, or its alias.
    direct: BTreeSet<String>,
    /// `typing`, or its alias, before `.cast`.
    modules: BTreeSet<String>,
    body: Vec<Stmt>,
}

impl CastNames {
    fn read(path: &Path, source: &str) -> Option<Self> {
        let Mod::Module(module) = parse_module_result(path, source).ok()? else {
            return None;
        };
        let typing = |name: &str| matches!(name, "typing" | "typing_extensions");
        let (mut direct, mut modules) = (BTreeSet::new(), BTreeSet::new());
        // An import under `if TYPE_CHECKING:` binds nothing at run time.
        module.body.iter().for_each(|stmt| match stmt {
            Stmt::ImportFrom(import)
                if import.level.is_none_or(|level| level.to_u32() == 0)
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|name| typing(name.as_str())) =>
            {
                for alias in &import.names {
                    if alias.name.as_str() == "cast" {
                        direct.insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                    }
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    if typing(alias.name.as_str()) {
                        modules.insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                    }
                }
            }
            _ => {}
        });
        let tokens: Vec<Tok> = lex(source, Mode::Module)
            .map(|result| result.map(|(tok, _)| tok))
            .collect::<Result<_, _>>()
            .ok()?;
        // `typing.cast = other`
        if tokens
            .windows(3)
            .any(|run| matches!(run, [Tok::Dot, Tok::Name { name }, Tok::Equal] if name == "cast"))
        {
            return None;
        }
        // Every mention but the import is a use, so no lambda parameter or
        // loop target holds the name either.
        let only_used = |name: &String, use_of_it: Tok| {
            let other_mentions = tokens
                .iter()
                .enumerate()
                .filter(|(at, tok)| {
                    matches!(tok, Tok::Name { name: found } if found == name)
                        && at.checked_sub(1).and_then(|before| tokens.get(before))
                            != Some(&Tok::Dot)
                        && tokens.get(at + 1) != Some(&use_of_it)
                })
                .count();
            other_mentions == 1 && count_bindings(&module.body, name) == 1
        };
        direct.retain(|name| only_used(name, Tok::Lpar));
        modules.retain(|name| only_used(name, Tok::Dot));
        Some(Self {
            direct,
            modules,
            body: module.body,
        })
    }

    fn reading(&self, statement: &Statement<'_>) -> Reading<'_> {
        Reading {
            names: self,
            runs_at_import: statement.runs_at_import,
        }
    }
}

/// Reads the casts of one statement.
struct Reading<'n> {
    names: &'n CastNames,
    runs_at_import: bool,
}

impl Reading<'_> {
    /// Whether the statement is one changed `cast(int, value)` whose result
    /// nothing takes.
    fn discards_a_cast(&self, statement: &Statement<'_>, changed: &BTreeSet<usize>) -> bool {
        statement.tokens.len() > 1
            && (statement.first..=statement.last).all(|line| changed.contains(&line))
            && matches!(
                self.without_casts(&statement.tokens, true).as_slice(),
                [name] if is_simple_python_identifier(name)
            )
    }

    /// The tokens as written, with each cast read as its value and without
    /// parentheses that group nothing. `whole` says that `tokens` is a
    /// complete expression or statement, not a part of a longer one.
    fn without_casts(&self, tokens: &[Token<'_>], whole: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let alone = |end: usize| {
                stands_alone(tokens.get(..at).unwrap_or_default(), tokens.get(end), whole)
            };
            if let Some(cast) = self.cast_at(tokens, at) {
                if alone(cast.end) {
                    out.extend(self.without_casts(cast.value, true));
                } else if is_postfix_chain(cast.value) {
                    out.extend(self.without_casts(cast.value, false));
                } else {
                    out.push("(".to_string());
                    out.extend(self.without_casts(cast.value, true));
                    out.push(")".to_string());
                }
                at = cast.end;
            } else if let Some((value, end)) = group_at(tokens, at)
                && alone(end)
            {
                out.extend(self.without_casts(value, true));
                at = end;
            } else {
                out.push(token.text.to_string());
                at += 1;
            }
        }
        out
    }

    fn cast_at<'t, 's>(&self, tokens: &'t [Token<'s>], at: usize) -> Option<Cast<'t, 's>> {
        let name = tokens.get(at)?;
        let after_dot = at
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .is_some_and(|before| matches!(before.tok, Tok::Dot));
        if after_dot || !matches!(name.tok, Tok::Name { .. }) {
            return None;
        }
        let open = if self.names.direct.contains(name.text) {
            at + 1
        } else if self.names.modules.contains(name.text)
            && matches!(tokens.get(at + 1)?.tok, Tok::Dot)
            && tokens.get(at + 2)?.text == "cast"
        {
            at + 3
        } else {
            return None;
        };
        if !matches!(tokens.get(open)?.tok, Tok::Lpar) {
            return None;
        }
        let close = open + matching_close(tokens.get(open..)?)?;
        let arguments = tokens.get(open + 1..close)?;
        let mut commas = top_level(arguments, |tok| matches!(tok, Tok::Comma));
        let first = commas.next()?;
        let second = commas.next();
        let last = second.unwrap_or(arguments.len());
        // At most a trailing comma may follow the value.
        if second.is_some_and(|comma| comma + 1 != arguments.len()) {
            return None;
        }
        let (kind, value) = (arguments.get(..first)?, arguments.get(first + 1..last)?);
        let plain = !value.is_empty()
            && top_level(value, |tok| matches!(tok, Tok::Equal))
                .next()
                .is_none()
            && !matches!(value.first()?.tok, Tok::Star | Tok::DoubleStar);
        (plain && self.is_inert_type(kind)).then_some(Cast {
            value,
            end: close + 1,
        })
    }

    /// Whether evaluating the type can neither fail nor run project code.
    fn is_inert_type(&self, kind: &[Token<'_>]) -> bool {
        if let [only] = kind
            && matches!(only.tok, Tok::String { .. })
        {
            return true;
        }
        let union = kind.iter().any(|token| matches!(token.tok, Tok::Vbar));
        let before = |at: usize| {
            at.checked_sub(1)
                .and_then(|before| kind.get(before))
                .map(|token| &token.tok)
        };
        let after = |at: usize| kind.get(at + 1).map(|token| &token.tok);
        let names_a_type = |at: usize, token: &Token<'_>| {
            let taken = match (before(at), after(at)) {
                // `typing.List`: any other module may lack the member.
                (Some(Tok::Dot), _) => {
                    return at
                        .checked_sub(2)
                        .and_then(|root| kind.get(root))
                        .is_some_and(|root| self.names.modules.contains(root.text))
                        && (TYPING_GENERICS.contains(&token.text)
                            || after(at) != Some(&Tok::Lsqb)
                                && TYPING_PLAIN.contains(&token.text));
                }
                (_, Some(Tok::Dot)) => return self.names.modules.contains(token.text),
                (_, Some(Tok::Lsqb)) => Taken::Subscripted,
                _ if union => Taken::Joined,
                _ => Taken::Alone,
            };
            self.binds(token.text, taken)
        };
        kind.iter()
            .any(|token| matches!(token.tok, Tok::Name { .. } | Tok::None))
            && kind.iter().enumerate().all(|(at, token)| match &token.tok {
                // `Literal["a", 1]` and `list["Late"]`, but not `"Late" | None`.
                Tok::String { .. } | Tok::Int { .. } => at > 1 && !union,
                Tok::None => after(at) != Some(&Tok::Lsqb),
                Tok::Name { .. } => names_a_type(at, token),
                Tok::Dot | Tok::Lsqb | Tok::Rsqb | Tok::Comma | Tok::Vbar | Tok::Ellipsis => true,
                _ => false,
            })
    }

    /// Whether `name` holds a type that can be used as `taken` says.
    fn binds(&self, name: &str, taken: Taken) -> bool {
        let bindings = count_bindings(&self.names.body, name);
        if PLAIN_TYPES.contains(&name) {
            return bindings == 0 && taken != Taken::Subscripted;
        }
        if GENERIC_TYPES.contains(&name) {
            return bindings == 0;
        }
        // Code that runs at import may run before a name below it is bound,
        // and a name bound only under `if TYPE_CHECKING:` is never there.
        !self.runs_at_import
            && bindings == 1
            && self.names.body.iter().any(|stmt| {
                count_bindings(std::slice::from_ref(stmt), name) == 1
                    && match stmt {
                        Stmt::ClassDef(class) => {
                            class.name.as_str() == name && taken != Taken::Subscripted
                        }
                        Stmt::ImportFrom(import) => {
                            taken != Taken::Subscripted || imports_a_generic(import, name)
                        }
                        Stmt::Import(_) | Stmt::Assign(_) => taken == Taken::Alone,
                        _ => false,
                    }
            })
    }
}

/// How a type expression uses a name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taken {
    Alone,
    /// One side of `|`.
    Joined,
    Subscripted,
}

/// Whether the import binds `name` to a generic type of the standard library.
fn imports_a_generic(import: &rustpython_parser::ast::StmtImportFrom, name: &str) -> bool {
    import.module.as_ref().is_some_and(|module| {
        matches!(
            module.as_str(),
            "typing" | "typing_extensions" | "collections" | "collections.abc"
        )
    }) && import.names.iter().any(|alias| {
        alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
            && TYPING_GENERICS.contains(&alias.name.as_str())
    })
}

struct Cast<'t, 's> {
    value: &'t [Token<'s>],
    /// The index after the closing parenthesis.
    end: usize,
}

/// The index of the bracket that closes the one `tokens` starts with.
fn matching_close(tokens: &[Token<'_>]) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn top_level<'t>(
    tokens: &'t [Token<'_>],
    wanted: impl Fn(&Tok) -> bool + 't,
) -> impl Iterator<Item = usize> + 't {
    let mut depth = 0usize;
    tokens.iter().enumerate().filter_map(move |(at, token)| {
        match token.tok {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            _ => {}
        }
        (depth == 0 && wanted(&token.tok)).then_some(at)
    })
}

/// Whether the value is one name, string or bracketed group with calls,
/// subscripts and attributes on it, which binds tighter than any operator.
fn is_postfix_chain(value: &[Token<'_>]) -> bool {
    if let [_] = value {
        return true;
    }
    let bracket = |at: usize| {
        value
            .get(at..)
            .and_then(matching_close)
            .map(|length| at + length + 1)
    };
    let mut at = match value.first().map(|token| &token.tok) {
        Some(Tok::Name { .. } | Tok::String { .. } | Tok::None | Tok::True | Tok::False) => 1,
        Some(Tok::Lpar | Tok::Lsqb | Tok::Lbrace) => match bracket(0) {
            Some(end) => end,
            None => return false,
        },
        _ => return false,
    };
    while let Some(token) = value.get(at) {
        at = match token.tok {
            Tok::Dot => at + 2,
            Tok::Lpar | Tok::Lsqb => match bracket(at) {
                Some(end) => end,
                None => return false,
            },
            _ => return false,
        };
    }
    true
}

/// The one expression in parentheses that opens at `at`, and the index after
/// them. A comma makes the parentheses a tuple or an argument list.
fn group_at<'t, 's>(tokens: &'t [Token<'s>], at: usize) -> Option<(&'t [Token<'s>], usize)> {
    if !matches!(tokens.get(at)?.tok, Tok::Lpar) {
        return None;
    }
    let close = at + matching_close(tokens.get(at..)?)?;
    let value = tokens.get(at + 1..close)?;
    let comma = top_level(value, |tok| matches!(tok, Tok::Comma)).next();
    (!value.is_empty() && comma.is_none()).then_some((value, close + 1))
}

/// Whether any expression can stand between `before` and `after` without
/// parentheses. With nothing on a side, `whole` says whether the text ends
/// there.
fn stands_alone(before: &[Token<'_>], after: Option<&Token<'_>>, whole: bool) -> bool {
    let header = matches!(
        before,
        [Token {
            tok: Tok::If | Tok::Elif | Tok::While,
            ..
        }]
    );
    let opened = before.last().map_or(whole, |token| {
        matches!(
            token.tok,
            Tok::Return | Tok::Equal | Tok::Lpar | Tok::Lsqb | Tok::Lbrace | Tok::Comma
        )
    });
    match after.map(|token| &token.tok) {
        None => opened && whole,
        Some(Tok::Rpar | Tok::Rsqb | Tok::Rbrace | Tok::Comma) => opened,
        Some(Tok::Colon) => header,
        _ => false,
    }
}
