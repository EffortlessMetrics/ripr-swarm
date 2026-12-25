//! Whether a module can reach mock's `patch` through a name an import binds
//! (#18337): `helpers.patch(...)` after `import helpers`, where `helpers`
//! re-exports `unittest.mock.patch`. No `mock` token appears in the module.
//!
//! Reads tokens. A name an import binds carries, and so does any name bound
//! from an expression that mentions a carrier. A read of `.patch` off a
//! carrier counts, except as an operand of an operator (`version.patch == 0`),
//! which cannot call or store it. A false match only keeps `patch` a writer.
//!
//! A module that arrives as a value (`def arm(m): m.patch("demo.LIMIT", 5)`)
//! is not followed. There the call itself says it is mock's.

use rustpython_parser::Tok;
use rustpython_parser::text_size::TextRange;
use std::collections::BTreeSet;

type Token<'a> = &'a (Tok, TextRange);

pub(super) fn patch_read_from_import(tokens: &[(Tok, TextRange)], source: &str) -> bool {
    let statements = statements(tokens);
    let imported: BTreeSet<&str> = statements
        .iter()
        .flat_map(|statement| imported_names(statement))
        .collect();
    if imported.is_empty() {
        return false;
    }
    let mut carriers = imported.clone();
    loop {
        let before = carriers.len();
        let mut function = None;
        for statement in &statements {
            carry(statement, &mut function, &mut carriers);
        }
        if carriers.len() == before {
            break;
        }
    }
    statements.iter().any(|statement| {
        (0..statement.len()).any(|index| match &statement[index].0 {
            Tok::Name { name } if name == "patch" => reads_patch(statement, index, &carriers),
            Tok::Name { name } if name == "getattr" => {
                getattr_reads_patch(statement, index, &imported, &carriers)
            }
            // `attrgetter("patch")(helpers)`, `methodcaller("patch", ...)` and
            // `helpers.__getattribute__("patch")` take the name as data.
            Tok::Name { name } => matches!(
                name.as_str(),
                "attrgetter" | "methodcaller" | "__getattribute__" | "getattr_static"
            ),
            Tok::String { value, kind, .. } if kind.is_any_fstring() => {
                let range = statement[index].1;
                let text = &source[usize::from(range.start())..usize::from(range.end())];
                let mentions = |name: &str| super::mentions_identifier(text, name);
                mentions("patch") && carriers.iter().any(|name| mentions(name)) && !value.is_empty()
            }
            Tok::String { value, .. } => is_dotted_patch_path(value),
            _ => false,
        })
    })
}

/// Whether the module calls `patch` off any receiver the way only mock's is
/// called: on a dotted target (`m.patch("demo.LIMIT", 5)`), or through
/// `m.patch.object(...)`, `m.patch.dict(...)` or `m.patch.multiple(...)`. A
/// client's `patch("/x")` or `patch("http://x")` is neither.
pub(super) fn patch_called_as_mock(tokens: &[(Tok, TextRange)]) -> bool {
    tokens.windows(3).enumerate().any(|(index, window)| {
        let [(Tok::Dot, _), (Tok::Name { name }, _), (next, _)] = window else {
            return false;
        };
        let rest = &tokens[index + 3..];
        name == "patch"
            && match next {
                Tok::Lpar => names_dotted_target(rest),
                Tok::Dot => matches!(
                    rest,
                    [(Tok::Name { name }, _), (Tok::Lpar, _), ..]
                        if matches!(name.as_str(), "object" | "dict" | "multiple")
                ),
                _ => false,
            }
    })
}

/// Whether call arguments open with a string that is a dotted name of two or
/// more parts, bare or as `target=`. Adjacent literals are one string.
fn names_dotted_target(arguments: &[(Tok, TextRange)]) -> bool {
    let arguments = match arguments {
        [(Tok::Name { name }, _), (Tok::Equal, _), rest @ ..] if name == "target" => rest,
        _ => arguments,
    };
    let target: String = arguments
        .iter()
        .map_while(|(token, _)| match token {
            Tok::String { value, .. } => Some(value.as_str()),
            _ => None,
        })
        .collect();
    target.contains('.') && target.split('.').all(is_identifier)
}

/// `helpers.patch` spelled whole in a string, as `pydoc.locate` takes it.
fn is_dotted_patch_path(value: &str) -> bool {
    let mut parts = value.split('.');
    parts.next().is_some_and(is_identifier)
        && value.split('.').all(is_identifier)
        && parts.any(|part| part == "patch")
}

fn is_identifier(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with(|c: char| c.is_ascii_digit())
        && part
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_')
}

/// The logical statements. A compound statement's header ends at its suite
/// colon, so `if DEBUG: import helpers` gives two.
fn statements(tokens: &[(Tok, TextRange)]) -> Vec<Vec<Token<'_>>> {
    let mut statements = Vec::new();
    let mut current: Vec<Token<'_>> = Vec::new();
    let mut depth = 0usize;
    let mut lambdas = 0usize;
    for token in tokens {
        match &token.0 {
            Tok::Indent | Tok::Dedent => continue,
            Tok::Newline | Tok::Semi => {
                statements.push(std::mem::take(&mut current));
                depth = 0;
                lambdas = 0;
                continue;
            }
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Lambda if depth == 0 => lambdas += 1,
            Tok::Colon if depth == 0 && lambdas > 0 => lambdas -= 1,
            Tok::Colon
                if depth == 0 && current.first().is_some_and(|first| is_compound(&first.0)) =>
            {
                statements.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(token);
    }
    statements.push(current);
    statements.retain(|statement| !statement.is_empty());
    statements
}

fn is_compound(token: &Tok) -> bool {
    matches!(
        token,
        Tok::If
            | Tok::Elif
            | Tok::Else
            | Tok::For
            | Tok::While
            | Tok::With
            | Tok::Try
            | Tok::Except
            | Tok::Finally
            | Tok::Def
            | Tok::Class
            | Tok::Async
            | Tok::Match
            | Tok::Case
    )
}

/// The names an `import` statement binds: `a` for `import a.b`, `c` for
/// `import a.b as c` and `from a import b as c`.
fn imported_names<'a>(statement: &[Token<'a>]) -> Vec<&'a str> {
    let from = matches!(statement.first(), Some((Tok::From, _)));
    let Some(import) = statement
        .iter()
        .position(|token| matches!(token.0, Tok::Import))
        .filter(|position| from || *position == 0)
    else {
        return Vec::new();
    };
    statement[import + 1..]
        .split(|token| matches!(token.0, Tok::Comma))
        .filter_map(|part| {
            let mut names = part.iter().filter_map(|token| name_of(token));
            if part.iter().any(|token| matches!(token.0, Tok::As)) {
                names.next_back()
            } else {
                names.next()
            }
        })
        .collect()
}

fn name_of<'a>(token: &Token<'a>) -> Option<&'a str> {
    let token: Token<'a> = token;
    match &token.0 {
        Tok::Name { name } => Some(name),
        _ => None,
    }
}

fn mentions(tokens: &[Token<'_>], names: &BTreeSet<&str>) -> bool {
    tokens
        .iter()
        .filter_map(name_of)
        .any(|name| names.contains(name))
}

/// Add the names `statement` binds from an expression that mentions a
/// carrier. `function` is the last `def` seen: a `return` of a carrier makes
/// a call of it carry too.
fn carry<'a>(
    statement: &[Token<'a>],
    function: &mut Option<&'a str>,
    carriers: &mut BTreeSet<&'a str>,
) {
    let is_def = matches!(
        (statement.first(), statement.get(1)),
        (Some((Tok::Def, _)), _) | (Some((Tok::Async, _)), Some((Tok::Def, _)))
    );
    if is_def {
        *function = statement.iter().find_map(name_of);
    }
    if matches!(statement.first(), Some((Tok::Import | Tok::From, _)))
        || !mentions(statement, carriers)
    {
        return;
    }
    if statement
        .iter()
        .any(|token| matches!(token.0, Tok::Return | Tok::Yield))
    {
        carriers.extend(*function);
    }
    let mut depth = 0usize;
    let mut last_assignment = None;
    for (index, token) in statement.iter().enumerate() {
        match &token.0 {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Equal if depth == 0 => last_assignment = Some(index),
            // A default (`def arm(h=helpers)`, `h: Any = helpers`), a keyword
            // argument, or a walrus.
            Tok::Equal | Tok::ColonEqual => {
                let value = &statement[index + 1..];
                let end = value
                    .iter()
                    .position(|token| matches!(token.0, Tok::Comma))
                    .unwrap_or(value.len());
                if mentions(&value[..end], carriers) {
                    let start = statement[..index]
                        .iter()
                        .rposition(|token| matches!(token.0, Tok::Comma | Tok::Lpar))
                        .map_or(0, |position| position + 1);
                    carriers.extend(statement[start..index].iter().find_map(name_of));
                }
            }
            // `with helpers.open() as h`, `case helpers.Kind() as h`.
            Tok::As => carriers.extend(bound_names(&statement[index + 1..], |token| {
                matches!(token, Tok::Comma | Tok::Colon)
            })),
            // `for h in (helpers,)`, also inside a comprehension.
            Tok::For => {
                carriers.extend(bound_names(&statement[index + 1..], |token| {
                    matches!(token, Tok::In)
                }));
            }
            _ => {}
        }
    }
    if let Some(equal) = last_assignment
        && mentions(&statement[equal + 1..], carriers)
    {
        carriers.extend(bound_names(&statement[..equal], |_| false));
    }
}

/// The names in a binding target, up to `end`. `self.h` binds `h`.
fn bound_names<'a>(target: &[Token<'a>], end: impl Fn(&Tok) -> bool) -> Vec<&'a str> {
    let stop = target
        .iter()
        .position(|token| end(&token.0))
        .unwrap_or(target.len());
    (0..stop)
        .filter(|index| !matches!(target.get(index + 1), Some((Tok::Dot, _))))
        .filter_map(|index| name_of(&target[index]))
        .collect()
}

/// Whether the `patch` at `index` is an attribute of an expression that
/// mentions a carrier, in a position that can call or store it.
fn reads_patch(statement: &[Token<'_>], index: usize, carriers: &BTreeSet<&str>) -> bool {
    if index == 0 || !matches!(statement[index - 1].0, Tok::Dot) {
        return false;
    }
    let start = receiver_start(statement, index - 1);
    if !mentions(&statement[start..index - 1], carriers) {
        return false;
    }
    match statement.get(index + 1).map(|token| &token.0) {
        Some(Tok::Lpar | Tok::Lsqb | Tok::Dot) => true,
        next => {
            !(next.is_some_and(is_operator)
                || start
                    .checked_sub(1)
                    .is_some_and(|previous| is_operator(&statement[previous].0)))
        }
    }
}

/// The first token of the attribute chain that ends before the dot at `dot`:
/// names, dots and whole bracket groups.
fn receiver_start(statement: &[Token<'_>], dot: usize) -> usize {
    let mut depth = 0usize;
    let mut start = dot;
    while let Some(previous) = start.checked_sub(1) {
        match &statement[previous].0 {
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth += 1,
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            Tok::Name { .. } | Tok::Dot | Tok::String { .. } => {}
            _ => break,
        }
        start = previous;
    }
    start
}

fn is_operator(token: &Tok) -> bool {
    matches!(
        token,
        Tok::EqEqual
            | Tok::NotEqual
            | Tok::Less
            | Tok::LessEqual
            | Tok::Greater
            | Tok::GreaterEqual
            | Tok::Plus
            | Tok::Minus
            | Tok::Star
            | Tok::Slash
            | Tok::DoubleSlash
            | Tok::Percent
    )
}

/// Whether the `getattr` at `index` can name `patch` on a carrier: the call
/// spells `patch` itself, or it reads an imported name's attribute by a name
/// the module may hold elsewhere (`getattr(helpers, name)`).
fn getattr_reads_patch(
    statement: &[Token<'_>],
    index: usize,
    imported: &BTreeSet<&str>,
    carriers: &BTreeSet<&str>,
) -> bool {
    let mut depth = 0usize;
    let mut end = index + 1;
    while let Some(token) = statement.get(end) {
        match &token.0 {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            _ => {}
        }
        end += 1;
        if depth == 0 {
            break;
        }
    }
    let call = &statement[index + 1..end];
    // `read = getattr` stores the function; what it reads is not followed.
    if call
        .first()
        .is_none_or(|token| !matches!(token.0, Tok::Lpar))
    {
        return true;
    }
    let spells_patch = call
        .iter()
        .any(|token| matches!(&token.0, Tok::String { value, .. } if value == "patch"));
    let (named, literal) = (
        call.get(1).and_then(name_of),
        call.iter()
            .skip_while(|token| !matches!(token.0, Tok::Comma))
            .nth(1)
            .is_some_and(|token| matches!(token.0, Tok::String { .. })),
    );
    (spells_patch && mentions(call, carriers))
        || (!literal && named.is_some_and(|name| imported.contains(name)))
}
