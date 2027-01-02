//! Names a dynamic namespace write can carry as data (#19072, #22161).
//!
//! `globals()["Stats"] = Other` and `patch("app.stats.Stats")` replace the
//! class a test imports without an assignment the walk can see, so a module
//! that names such a writer anywhere is read for the names it spells as data.
//! Where every writer spells its target outright, a string that only mentions
//! a name, such as an expected repr or an error message, writes nothing.

use crate::analysis::language::python::rustpython_substrate::lexer::lex;
use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, Tok};

use super::{DYNAMIC_NAMESPACE_WRITERS, mentions_identifier, writes_namespace_in_text};

/// Every name the source spells as a keyword argument or assignment target
/// (`update(Stats=...)`), and every word of its strings, less the words a
/// string only mentions ([`only_mentions`]) when every writer of the module
/// spells its target ([`writers_spell_their_targets`]). A string that is a
/// whole statement, such as a docstring, is data to no call: a docstring
/// naming the class says nothing about a write (#21329). A source the lexer
/// rejects names every identifier it contains.
pub(super) fn names_spelled_as_data(source: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for result in lex(source, Mode::Module) {
        match result {
            Ok(pair) => tokens.push(pair),
            Err(_) => return words(source).map(str::to_string).collect(),
        }
    }
    let token = |index: Option<usize>| {
        index
            .and_then(|index| tokens.get(index))
            .map(|(token, _)| token)
    };
    // The lexer drops comments and the line breaks inside brackets, so a
    // `Newline` always ends a statement.
    let whole_statement = |index: usize| {
        matches!(
            token(index.checked_sub(1)),
            None | Some(Tok::Newline | Tok::Indent | Tok::Dedent)
        ) && matches!(
            token(Some(index + 1)),
            None | Some(Tok::Newline | Tok::EndOfFile)
        )
    };
    let targets_spelled = writers_spell_their_targets(&tokens);
    let mut names = Vec::new();
    for (index, (current, _)) in tokens.iter().enumerate() {
        match current {
            Tok::String { .. } if whole_statement(index) => {}
            Tok::String { value, kind, .. }
                if targets_spelled && !kind.is_any_fstring() && undone_target(&tokens, index) =>
            {
                push_target_names(value, &mut names);
            }
            // An f-string can bind a name itself: `f"{(Stats := Other)}"`.
            Tok::String { value, kind, .. }
                if targets_spelled && !(kind.is_any_fstring() && value.contains(":=")) =>
            {
                push_written_names(value, &mut names);
            }
            Tok::String { value, .. } => names.extend(words(value).map(str::to_string)),
            Tok::Name { name } if matches!(token(Some(index + 1)), Some(Tok::Equal)) => {
                names.push(name.to_string());
            }
            _ => {}
        }
    }
    names
}

/// Whether every dynamic writer the module names is one of these calls, whose
/// target is a plain string literal, or a read of one loaded module:
///   * `setattr(x, "name", ..)`, `delattr(x, "name")`, also as a method
///     (`monkeypatch.setattr`), or with the dotted path first;
///   * `patch("path", ..)`, `patch(target="path", ..)`,
///     `patch.object(x, "name", ..)`;
///   * `sys.modules[key].attribute`.
///
/// Anything else (`globals()`, `exec`, `patch(target)` in a helper, an alias
/// of a writer, a writer named in a string without white space) can take a
/// name from any text of the module, cut or built in a way no rule here
/// follows. A writer's name cut out of prose
/// (`getattr(builtins, "x setattr".split()[1])`) is not seen.
fn writers_spell_their_targets(tokens: &[(Tok, TextRange)]) -> bool {
    let token = |index: usize| tokens.get(index).map(|(token, _)| token);
    let mut in_import = false;
    let mut line_start = true;
    for (index, (current, _)) in tokens.iter().enumerate() {
        match current {
            Tok::Newline | Tok::Semi => {
                in_import = false;
                line_start = true;
                continue;
            }
            Tok::Indent | Tok::Dedent => continue,
            Tok::Import | Tok::From if line_start => in_import = true,
            Tok::Name { name } if in_import => {
                let writer = DYNAMIC_NAMESPACE_WRITERS.contains(&name.as_str());
                if writer && matches!(token(index + 1), Some(Tok::As)) {
                    return false;
                }
                // `from sys import modules` hides later uses.
                if name == "modules" {
                    return false;
                }
            }
            Tok::Name { name } => {
                let spelled = match name.as_str() {
                    // `Version(patch=5)` and `v.patch == 5` name a field of
                    // that name: neither hands a function on.
                    "patch" if names_a_field(tokens, index) => true,
                    "setattr" | "delattr" => call_spells_target(tokens, index + 1, true),
                    "patch" => match (token(index + 1), token(index + 2)) {
                        (Some(Tok::Dot), Some(Tok::Name { name })) if name == "object" => {
                            call_spells_target(tokens, index + 3, true)
                        }
                        _ => call_spells_target(tokens, index + 1, false),
                    },
                    "modules" => module_attribute_read(tokens, index),
                    writer => !DYNAMIC_NAMESPACE_WRITERS.contains(&writer),
                };
                if !spelled {
                    return false;
                }
            }
            Tok::String { value, kind, .. } => {
                let names_writer = if kind.is_any_fstring() {
                    writes_namespace_in_text(value)
                } else {
                    !value.trim().contains(char::is_whitespace)
                        && DYNAMIC_NAMESPACE_WRITERS
                            .iter()
                            .any(|writer| mentions_identifier(value, writer))
                };
                if names_writer {
                    return false;
                }
            }
            _ => {}
        }
        line_start = false;
    }
    true
}

/// Whether the call that opens at `open` has a plain string literal as its
/// whole first argument (`target=` spelled or not) or, with `second`, as its
/// whole second one. Adjacent literals are not joined, so they do not count:
/// each would be read alone.
fn call_spells_target(tokens: &[(Tok, TextRange)], open: usize, second: bool) -> bool {
    let token = |index: usize| tokens.get(index).map(|(token, _)| token);
    let literal = |index: usize| {
        matches!(token(index), Some(Tok::String { kind, .. }) if !kind.is_any_fstring())
            && matches!(token(index + 1), Some(Tok::Comma | Tok::Rpar))
    };
    if !matches!(token(open), Some(Tok::Lpar)) {
        return false;
    }
    let labelled = matches!(token(open + 1), Some(Tok::Name { name }) if name == "target")
        && matches!(token(open + 2), Some(Tok::Equal));
    if literal(if labelled { open + 3 } else { open + 1 }) {
        return true;
    }
    // `setattr(*pair, "x")` takes its target from `pair`.
    second
        && !matches!(token(open + 1), Some(Tok::Star | Tok::DoubleStar))
        && argument_end(tokens, open + 1)
            .is_some_and(|end| matches!(token(end), Some(Tok::Comma)) && literal(end + 1))
}

/// Whether the `patch` at `index` is the label of a keyword argument or an
/// attribute that is only compared.
fn names_a_field(tokens: &[(Tok, TextRange)], index: usize) -> bool {
    let before = index.checked_sub(1).and_then(|before| tokens.get(before));
    let after = tokens.get(index + 1);
    match (
        before.map(|(token, _)| token),
        after.map(|(token, _)| token),
    ) {
        (Some(Tok::Lpar | Tok::Comma), Some(Tok::Equal)) => true,
        (Some(Tok::Dot), Some(after)) => matches!(
            after,
            Tok::EqEqual
                | Tok::NotEqual
                | Tok::Less
                | Tok::LessEqual
                | Tok::Greater
                | Tok::GreaterEqual
        ),
        _ => false,
    }
}

/// Whether the `modules` at `index` is `sys.modules[key].attribute`, a read of
/// one module, or another object's `modules`.
fn module_attribute_read(tokens: &[(Tok, TextRange)], index: usize) -> bool {
    let token = |index: usize| tokens.get(index).map(|(token, _)| token);
    let of_sys = index >= 2
        && matches!(token(index - 1), Some(Tok::Dot))
        && matches!(token(index - 2), Some(Tok::Name { name }) if name == "sys");
    !of_sys
        || (matches!(token(index + 1), Some(Tok::Lsqb))
            && argument_end(tokens, index + 2).is_some_and(|end| {
                matches!(token(end), Some(Tok::Rsqb)) && matches!(token(end + 1), Some(Tok::Dot))
            }))
}

/// The index of the comma or closing bracket that ends the argument starting
/// at `start`.
fn argument_end(tokens: &[(Tok, TextRange)], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(start) {
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Comma | Tok::Rpar | Tok::Rsqb | Tok::Rbrace if depth == 0 => return Some(index),
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Whether the string at `index` is the target of a patch that is undone when
/// its test ends: `with patch("a.b")`, `@patch("a.b")`, `mocker.patch("a.b")`
/// or `monkeypatch.setattr("a.b", x)`. One that is started, or kept under a
/// name, may outlive its test.
fn undone_target(tokens: &[(Tok, TextRange)], index: usize) -> bool {
    let token = |index: Option<usize>| {
        index
            .and_then(|index| tokens.get(index))
            .map(|(token, _)| token)
    };
    let labelled = matches!(token(index.checked_sub(1)), Some(Tok::Equal))
        && matches!(token(index.checked_sub(2)), Some(Tok::Name { name }) if name == "target");
    let Some(open) = index.checked_sub(if labelled { 3 } else { 1 }) else {
        return false;
    };
    let Some(Tok::Name { name: callee }) = token(open.checked_sub(1)) else {
        return false;
    };
    if !matches!(token(Some(open)), Some(Tok::Lpar))
        || !matches!(callee.as_str(), "patch" | "setattr" | "delattr")
    {
        return false;
    }
    let mut start = open - 1;
    while start >= 2
        && matches!(token(Some(start - 1)), Some(Tok::Dot))
        && matches!(token(Some(start - 2)), Some(Tok::Name { .. }))
    {
        start -= 2;
    }
    if matches!(token(Some(start)), Some(Tok::Name { name })
        if start < open - 1 && matches!(name.as_str(), "mocker" | "monkeypatch"))
    {
        return true;
    }
    let ends = (open + 1..tokens.len())
        .scan(0_usize, |depth, at| {
            match &tokens[at].0 {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => *depth += 1,
                Tok::Rpar if *depth == 0 => return Some(Some(at)),
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => *depth = depth.saturating_sub(1),
                _ => {}
            }
            Some(None)
        })
        .flatten()
        .next();
    callee == "patch"
        && matches!(token(start.checked_sub(1)), Some(Tok::With | Tok::At))
        && ends.is_some_and(|end| !matches!(token(Some(end + 1)), Some(Tok::Dot)))
}

/// `patch("app.stats.Stats.record")` replaces `record` on `Stats`, not
/// `Stats` (#23545). A special method of the class changes what the class
/// builds, so that target keeps every word.
fn push_target_names(value: &str, names: &mut Vec<String>) {
    match value.rsplit_once('.') {
        Some((_, last))
            if !last.starts_with("__")
                && value
                    .split('.')
                    .all(|part| !part.is_empty() && part.chars().all(is_word)) =>
        {
            names.push(last.to_string());
        }
        _ => push_written_names(value, names),
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of `value` whose dotted run is not only a mention.
fn push_written_names(value: &str, names: &mut Vec<String>) {
    // `value` is the source text between the quotes: a line break can be
    // written `\n`.
    let value = value.replace("\\n", "\n");
    let mut rest = value.as_str();
    while let Some(start) = rest.find(|c: char| is_word(c) || c == '.') {
        let run_at = value.len() - rest.len() + start;
        let run = &value[run_at..];
        let end = run
            .find(|c: char| !(is_word(c) || c == '.'))
            .unwrap_or(run.len());
        let (run, after) = run.split_at(end);
        if !only_mentions(&value[..run_at], after) {
            names.extend(words(run).map(str::to_string));
        }
        rest = after;
    }
}

/// Whether the text around a dotted run of words shows that the string only
/// mentions the name: the run is called (`Stats(total=1)`,
/// `Stats.record\(\)`), opens a rendered object (`<Stats []>`), is hyphenated
/// to another word (`Stats-After`), or stands beside an all-lower-case word
/// on its line (`Stats is frozen`).
fn only_mentions(before: &str, after: &str) -> bool {
    let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
    if after.trim_start_matches('\\').starts_with('(')
        || (before.ends_with('<') && !after.starts_with('>'))
        || after
            .strip_prefix('-')
            .is_some_and(|joined| letter(joined.chars().next()))
        || before
            .strip_suffix('-')
            .is_some_and(|joined| letter(joined.chars().next_back()))
    {
        return true;
    }
    let lower = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase());
    let blank = [' ', '\t'];
    let next = after.trim_start_matches(blank);
    let previous = before.trim_end_matches(blank);
    (next.len() < after.len() && lower(next.split(|c| !is_word(c)).next().unwrap_or_default()))
        || (previous.len() < before.len()
            && lower(previous.rsplit(|c| !is_word(c)).next().unwrap_or_default()))
}

#[cfg(test)]
mod tests;
