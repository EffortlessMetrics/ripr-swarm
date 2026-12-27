//! Names a dynamic namespace write can carry as data (#19072, #22161).
//!
//! `globals()["Stats"] = Other` and `patch("app.stats.Stats")` replace the
//! class a test imports without an assignment the walk can see, so a module
//! that names such a writer anywhere is read for every name it spells as data.
//! A write needs the name itself: an expected repr (`"Stats(total=1)"`), an
//! error message or a sentence only mentions it.

use rustpython_parser::lexer::lex;
use rustpython_parser::{Mode, Tok};

use super::mentions_identifier;

/// Callables that run text as code. The text can then replace a name wherever
/// it stands in the string (`exec("Stats = Other")`).
const TEXT_RUNNERS: [&str; 7] = [
    "exec",
    "eval",
    "Timer",
    "timeit",
    "runsource",
    "runcode",
    "FunctionType",
];

/// Spelled in a file that cuts a string into words (`"Stats Other".split()`,
/// `re.findall`), where one word of a list can become a written name.
/// `splitlines` cuts only at line breaks, which [`push_string_names`] always
/// does.
const TEXT_CUTTERS: [&str; 4] = ["split", "partition", "findall", "finditer"];

/// Every name the source spells as a keyword argument or assignment target
/// (`update(Stats=...)`), and every word of its strings that can be a written
/// name: see [`push_string_names`]. A string that is a whole statement, such
/// as a docstring, is data to no call: a docstring naming the class says
/// nothing about a write (#21329). A source the lexer rejects names every
/// identifier it contains.
pub(super) fn names_spelled_as_data(source: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for result in lex(source, Mode::Module) {
        match result {
            Ok((token, _)) => tokens.push(token),
            Err(_) => return words(source).map(str::to_string).collect(),
        }
    }
    // The lexer drops comments and the line breaks inside brackets, so a
    // `Newline` always ends a statement.
    let starts = |before: Option<&Tok>| {
        matches!(
            before,
            None | Some(Tok::Newline | Tok::Indent | Tok::Dedent)
        )
    };
    let whole_statement = |index: usize| {
        starts(index.checked_sub(1).and_then(|before| tokens.get(before)))
            && matches!(
                tokens.get(index + 1),
                None | Some(Tok::Newline | Tok::EndOfFile)
            )
    };
    let runs_text = TEXT_RUNNERS
        .into_iter()
        .any(|runner| mentions_identifier(source, runner));
    let cuts_text = TEXT_CUTTERS.into_iter().any(|cut| {
        source
            .match_indices(cut)
            .any(|(start, _)| !source[start..].starts_with("splitlines"))
    });
    let mut names = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::String { .. } if whole_statement(index) => {}
            Tok::String { value, .. } if runs_text => {
                names.extend(words(value).map(str::to_string));
            }
            Tok::String { value, kind, .. } => {
                push_string_names(value, cuts_text, &mut names);
                // An f-string's expressions run: `f"{scope.update(Stats=x)}"`.
                if kind.is_any_fstring() {
                    push_bound_names(value, &mut names);
                }
            }
            Tok::Name { name } if matches!(tokens.get(index + 1), Some(Tok::Equal)) => {
                names.push(name.to_string());
            }
            _ => {}
        }
    }
    names
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of one plain string that can be a name a write uses: those of a
/// name or path (`Stats`, `app.stats.Stats`, `app.stats:Stats`, `{}.Stats`,
/// `%s.Stats`) that is the whole string or is quoted inside it
/// (`'["Stats"]'`) or alone on a line of it, and, where the file cuts strings (`cuts_text`), those of a
/// string that is nothing but words and separators. In `"Stats(total=1)"` and
/// `"Stats is frozen"` no written name can be read off, so neither counts.
fn push_string_names(value: &str, cuts_text: bool, names: &mut Vec<String>) {
    let is_list = || {
        value
            .chars()
            .all(|c| is_word(c) || c.is_whitespace() || ".:,;|/-+&".contains(c))
    };
    if cuts_text && is_list() {
        names.extend(words(value).map(str::to_string));
        return;
    }
    // `value` is the source text between the quotes, so an inner quote can be
    // spelled `\"`; the part before it then ends in the backslash.
    // A line break is written as itself or as `\n`.
    for part in value
        .split(['"', '\'', '\n'])
        .flat_map(|part| part.split("\\n"))
    {
        let part = part.strip_suffix('\\').unwrap_or(part).trim();
        if part.chars().all(|c| is_word(c) || ".:{}%".contains(c)) {
            names.extend(words(part).map(str::to_string));
        }
    }
}

/// The words of an f-string that `=` or `:=` follows: the keywords and walrus
/// targets its expressions can bind.
fn push_bound_names(value: &str, names: &mut Vec<String>) {
    let mut before = value;
    while let Some(equals) = before.rfind('=') {
        before = &before[..equals];
        let target = before.strip_suffix(':').unwrap_or(before).trim_end();
        let start = target
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map(|(start, _)| start);
        if let Some(start) = start {
            names.push(target[start..].to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::names_spelled_as_data;

    fn names_class(source: &str) -> bool {
        names_spelled_as_data(source)
            .iter()
            .any(|name| name == "Stats")
    }

    #[test]
    fn a_string_that_can_be_a_written_name_names_the_class() {
        for source in [
            "f(\"Stats\")\n",
            "f(\" Stats \")\n",
            "f(\"app.stats.Stats\")\n",
            "f(\"app.stats.Stats.record\")\n",
            "f(\"app.stats:Stats\")\n",
            "f(\"{}.Stats\".format(mod))\n",
            "f(\"%s.Stats\" % mod)\n",
            "f('[\"Stats\", 1]')\n",
            "f(\"patch(\\\"m.Stats\\\")\")\n",
            "f(Stats=1)\n",
            "f(\"Other\\nStats\".splitlines())\n",
            "f(f\"{mod}.Stats\")\n",
            "f(f\"{globals()['Stats']}\")\n",
            "f(f\"{scope.update(Stats=Other)}\")\n",
            "f(f\"{(Stats := Other)}\")\n",
            "for name in \"Other Stats\".split():\n    f(name)\n",
            "for name in re.findall(p, \"Other, Stats\"):\n    f(name)\n",
            "exec(\"import x; Stats = x.Other\")\n",
            "Timer(\"global Stats; Stats = None\", globals=globals())\n",
            "x = \"Stats(\n",
        ] {
            assert!(names_class(source), "{source}");
        }
    }

    #[test]
    fn a_string_that_only_mentions_the_class_does_not() {
        for source in [
            "assert str(s) == \"Stats(total=10, read=None)\"\n",
            "assert repr(s) == \"<Stats []>\"\n",
            "assert repr(s).startswith(\"Stats(\")\n",
            "f(match=\"Stats is frozen\")\n",
            "f(\"Stats-After\")\n",
            "assert repr(s) == f\"<Stats({str(s)!r})>\"\n",
            "f(\"Stats is frozen\".splitlines())\n",
            "f(match=r\"Stats.record\\(\\) is deprecated\")\n",
            "x = \"a b\".split()\nf(match=\"Stats(1) is frozen\")\n",
            "\"\"\"Stats is built here.\"\"\"\n",
        ] {
            assert!(!names_class(source), "{source}");
        }
    }
}
