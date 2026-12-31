//! Drop the leading indentation of every published source line (#14198).
//!
//! On 31 December 2026 the published `ripr` crate was within 0.2% of its
//! upload budget, and its source still grew by about 370 KB a day. Leading
//! spaces are about 5.6% of the gzip-compressed source, and a build never
//! reads them: Rust treats any run of whitespace between two tokens alike,
//! so a line break with no spaces after it separates tokens as well as an
//! indented one does.
//!
//! Only whitespace tokens are edited, so text inside a string, raw string,
//! character or comment token (a multi-line string literal, a `/* .. */`
//! block, a doc comment's own lines) is never touched. Every line break is
//! kept, so line numbers in the published source equal the repository's;
//! column numbers in a panic location of the published crate are those of
//! the unindented line. The repository checkout keeps its indentation.
//!
//! This is the bridge the support-crate split replaces; see #14198.

use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind};

/// `source` with every whitespace run that holds a line break cut down to its
/// line breaks, and how many lines lost their indentation. Source that does
/// not parse, before or after the edit, is an error rather than a guess.
pub(super) fn drop_indentation(source: &str) -> Result<(String, usize), String> {
    let parsed = SourceFile::parse(source, Edition::Edition2024);
    if let Some(error) = parsed.errors().first() {
        return Err(format!(
            "does not parse, so its indentation is not dropped: {error}"
        ));
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut lines = 0;
    for token in parsed
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::WHITESPACE)
    {
        let text = token.text();
        if !text.contains('\n') {
            continue;
        }
        let kept: String = text
            .chars()
            .filter(|ch| matches!(ch, '\n' | '\r'))
            .collect();
        if kept.len() == text.len() {
            continue;
        }
        lines += text
            .split('\n')
            .skip(1)
            .filter(|line| !line.trim_end_matches('\r').is_empty())
            .count();
        let range = token.text_range();
        edits.push((range.start().into(), range.end().into(), kept));
    }
    if edits.is_empty() {
        return Ok((source.to_string(), 0));
    }
    let mut text = source.to_string();
    for (start, end, replacement) in edits.iter().rev() {
        text.replace_range(*start..*end, replacement);
    }
    let reparsed = SourceFile::parse(&text, Edition::Edition2024);
    if let Some(error) = reparsed.errors().first() {
        return Err(format!(
            "no longer parses after its indentation was dropped: {error}"
        ));
    }
    if text.matches('\n').count() != source.matches('\n').count() {
        return Err("dropping its indentation changed its line count".to_string());
    }
    Ok((text, lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dropped(source: &str) -> String {
        drop_indentation(source)
            .map(|(text, _)| text)
            .unwrap_or_else(|e| e)
    }

    #[test]
    fn indentation_goes_and_line_breaks_stay() {
        let source = "fn f() {\n    let a = 1;\n\n        a\n}\n";
        assert_eq!(dropped(source), "fn f() {\nlet a = 1;\n\na\n}\n");
        assert_eq!(drop_indentation(source).map(|(_, n)| n), Ok(2));
    }

    #[test]
    fn text_inside_literals_and_comments_is_kept() {
        let source = concat!(
            "const S: &str = \"a\n    b\";\n",
            "const R: &str = r#\"x\n    y\"#;\n",
            "/* one\n    two */\n",
            "fn g() {\n    /// doc\n    let _ = 1;\n}\n",
        );
        let text = dropped(source);
        assert!(text.contains("\"a\n    b\""), "{text}");
        assert!(text.contains("r#\"x\n    y\"#"), "{text}");
        assert!(text.contains("/* one\n    two */"), "{text}");
        assert!(text.contains("\n/// doc\n"), "{text}");
    }

    #[test]
    fn a_line_break_still_separates_tokens() {
        let source = "fn h() -> u8 {\n    let x\n        = 1;\n    x\n}\n";
        assert_eq!(dropped(source), "fn h() -> u8 {\nlet x\n= 1;\nx\n}\n");
    }

    #[test]
    fn spacing_within_a_line_and_crlf_are_kept() {
        assert_eq!(
            dropped("fn a() {\r\n    b(1,  2);\r\n}\r\n"),
            "fn a() {\r\nb(1,  2);\r\n}\r\n"
        );
    }

    #[test]
    fn the_edit_is_idempotent() {
        let once = dropped("mod m {\n    fn f() {\n        g();\n    }\n}\n");
        assert_eq!(drop_indentation(&once), Ok((once.clone(), 0)));
    }

    #[test]
    fn source_that_does_not_parse_is_refused() {
        assert!(drop_indentation("fn (").is_err_and(|e| e.contains("does not parse")));
    }
}
