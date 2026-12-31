//! `format!("{} a", n)` and `format!("{n} a")` print the same (#23424).
//!
//! Clippy's `uninlined_format_args` moves plain names into the text. The form
//! names each placeholder's argument in its place. An argument that is no
//! plain name stays a number, because `{0} {0}` runs it once.

use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, ast};

/// The standard macros that take a format string, with the number of arguments
/// before it.
const FORMAT_MACROS: &[(&str, usize)] = &[
    ("eprint", 0),
    ("eprintln", 0),
    ("format", 0),
    ("format_args", 0),
    ("panic", 0),
    ("print", 0),
    ("println", 0),
    ("todo", 0),
    ("unimplemented", 0),
    ("unreachable", 0),
    ("write", 1),
    ("writeln", 1),
];

/// One form for the ways to pass the arguments of `call`; `None` when it is
/// another macro, or its text names an argument in a way that is not read.
pub(super) fn form(call: &ast::MacroCall) -> Option<String> {
    let path = call.path()?;
    let name = path.as_single_name_ref()?.text().to_string();
    let before = FORMAT_MACROS
        .iter()
        .find_map(|(macro_name, before)| (*macro_name == name).then_some(*before))?;
    let arguments = arguments(&call.token_tree()?);
    let (lead, rest) = arguments.split_at_checked(before)?;
    let (text, rest) = rest.split_first()?;
    let [text] = text.as_slice() else {
        return None;
    };
    if !text.starts_with('"') {
        return None;
    }
    let mut positional = Vec::new();
    let mut named = Vec::new();
    for argument in rest {
        match argument.as_slice() {
            [name, equals, value @ ..] if equals == "=" && is_name(name) => {
                named.push((name.as_str(), value.join(" ")));
            }
            _ if !named.is_empty() => return None,
            _ => positional.push(argument.join(" ")),
        }
    }
    let mut values = Vec::new();
    let mut used = vec![false; positional.len()];
    let mut next = 0;
    let mut out = String::new();
    let mut left = text.as_str();
    while let Some(at) = left.find(['{', '}']) {
        out.push_str(&left[..at]);
        let brace = &left[at..];
        if brace.starts_with("{{") || brace.starts_with("}}") {
            out.push_str(&brace[..2]);
            left = &brace[2..];
            continue;
        }
        let (inside, after) = brace.strip_prefix('{')?.split_once('}')?;
        let (argument, spec) = inside.split_once(':').unwrap_or((inside, ""));
        // A width or a precision taken from an argument.
        if spec.contains(['$', '*', '{', '\\']) {
            return None;
        }
        let argument = argument.trim();
        let position = if argument.is_empty() {
            next += 1;
            Some(next - 1)
        } else {
            argument.parse::<usize>().ok()
        };
        let value = match position {
            Some(position) => {
                *used.get_mut(position)? = true;
                positional.get(position)?.clone()
            }
            None if is_name(argument) => named
                .iter()
                .find(|(name, _)| *name == argument)
                .map_or_else(|| argument.to_string(), |(_, value)| value.clone()),
            None => return None,
        };
        out.push('{');
        if is_name(&value) {
            out.push_str(&value);
        } else {
            let key = position.map_or_else(|| argument.to_string(), |at| at.to_string());
            let at = values
                .iter()
                .position(|(known, _)| *known == key)
                .unwrap_or_else(|| {
                    values.push((key, value));
                    values.len() - 1
                });
            out.push_str(&at.to_string());
        }
        out.push(':');
        out.push_str(spec);
        out.push('}');
        left = after;
    }
    out.push_str(left);
    // The compiler refuses an argument the text does not use, so an unused one
    // means the text was not read right.
    if used.contains(&false) {
        return None;
    }
    let mut form = format!("{name}!(");
    for argument in lead {
        form.push_str(&argument.join(" "));
        form.push_str(", ");
    }
    form.push_str(&out);
    for (_, value) in &values {
        form.push_str(", ");
        form.push_str(value);
    }
    form.push(')');
    Some(form)
}

/// The words of each argument, split at the outer commas.
fn arguments(tree: &ast::TokenTree) -> Vec<Vec<String>> {
    let mut arguments = vec![Vec::new()];
    let last = tree.syntax().last_token();
    let first = tree.syntax().first_token();
    for element in tree.syntax().children_with_tokens() {
        match element {
            NodeOrToken::Token(token) => {
                if token.kind().is_trivia()
                    || Some(&token) == first.as_ref()
                    || Some(&token) == last.as_ref()
                {
                    continue;
                }
                if token.kind() == SyntaxKind::COMMA {
                    arguments.push(Vec::new());
                } else if let Some(words) = arguments.last_mut() {
                    words.push(token.text().to_string());
                }
            }
            NodeOrToken::Node(node) => {
                let words = node
                    .descendants_with_tokens()
                    .filter_map(NodeOrToken::into_token)
                    .filter(|token| !token.kind().is_trivia())
                    .map(|token| token.text().to_string());
                if let Some(argument) = arguments.last_mut() {
                    argument.extend(words);
                }
            }
        }
    }
    if arguments.last().is_some_and(Vec::is_empty) {
        arguments.pop();
    }
    arguments
}

fn is_name(text: &str) -> bool {
    let mut letters = text.chars();
    letters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && letters.all(|letter| letter == '_' || letter.is_alphanumeric())
}
