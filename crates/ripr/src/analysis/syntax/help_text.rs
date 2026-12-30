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
/// [`HELP_METHODS`], as `.help("..")` or a line inside its string.
pub(crate) fn line_is_help_text(source: &str, line: usize) -> bool {
    let Some(range) = line_range(source, line) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let mut texts = 0;
    let tokens = parse.tree().syntax().descendants_with_tokens();
    for token in tokens.filter_map(|element| element.into_token()) {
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
    texts > 0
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
            Some(HELP_METHODS.contains(&&*name.text()))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::line_is_help_text;

    #[test]
    fn only_a_line_of_nothing_but_help_text_is_help_text() {
        let source = r#"fn augment(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("exec")
            .help("Execute a command")
            .long_help(
                "Execute a command.\n\
                 '{}': path"
            )
            .value_name("cmd")
            .help(shorten("long"))
            .help("a").num_args(1),
    )
}
fn text(out: &mut String) -> String {
    out.push_str(
        "one
         two");
    format!("a
        help {out}")
}
"#;
        let help: Vec<usize> = (0..=source.lines().count() + 1)
            .filter(|line| line_is_help_text(source, *line))
            .collect();
        assert_eq!(help, [4, 6, 7]);
        assert!(!line_is_help_text("fn broken( {", 1));
    }
}
