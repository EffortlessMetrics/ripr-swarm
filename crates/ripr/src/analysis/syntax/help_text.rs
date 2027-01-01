//! Lines that hold only the help text of a command-line argument (#22540).

use super::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxToken, TextRange, TextSize, ast};

/// The clap methods that set a text of the help output.
const HELP_METHODS: [&str; 10] = [
    "about",
    "after_help",
    "after_long_help",
    "before_help",
    "before_long_help",
    "help",
    "long_about",
    "long_help",
    "override_help",
    "override_usage",
];

/// Whether `line` (1-based) holds nothing but text handed to one of
/// [`HELP_METHODS`], as `.help("..")` or a line inside its string, in a file
/// whose code names `clap`. Other builders have a `help` or an `about` too, and
/// their text is a value a test can compare.
pub(crate) fn line_is_help_text(source: &str, line: usize) -> bool {
    let Some(range) = line_range(source, line) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let mut texts = 0;
    let mut names_clap = false;
    let tokens = parse.tree().syntax().descendants_with_tokens();
    for token in tokens.filter_map(|element| element.into_token()) {
        names_clap |= token.kind() == SyntaxKind::IDENT && token.text() == "clap";
        let overlap = token.text_range().intersect(range);
        if overlap.is_none_or(TextRange::is_empty) || token.kind().is_trivia() {
            continue;
        }
        match token.kind() {
            SyntaxKind::STRING if is_help_argument(&token) => texts += 1,
            SyntaxKind::IDENT if HELP_METHODS.contains(&token.text()) => {}
            kind if kind.is_punct() => {}
            _ => return false,
        }
    }
    texts > 0 && names_clap
}

fn line_range(source: &str, line: usize) -> Option<TextRange> {
    let mut lines = source.split_inclusive('\n');
    let before: usize = lines
        .by_ref()
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let length = lines.next()?.len();
    let at = TextSize::try_from(before).ok()?;
    Some(TextRange::at(at, TextSize::try_from(length).ok()?))
}

/// `.help("..")`, also through `concat!("..", "..")`, and not
/// `.help(shorten(".."))`.
fn is_help_argument(text: &SyntaxToken) -> bool {
    let call = text.parent_ancestors().find(|node| {
        ast::CallExpr::can_cast(node.kind()) || ast::MethodCallExpr::can_cast(node.kind())
    });
    call.and_then(ast::MethodCallExpr::cast)
        .and_then(|call| {
            let name = ast::MethodCallExpr::name_ref(&call)?;
            Some(HELP_METHODS.contains(&name.text()))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
