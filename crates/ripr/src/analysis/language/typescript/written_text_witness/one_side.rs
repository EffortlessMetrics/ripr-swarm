//! Text that only one side of the diff writes, on a line that was added or
//! deleted, or replaced in a larger edit (#21141).
//!
//! ```js
//! if (opts.httpOnly) {
//!   str += "; HttpOnly"; // added
//! }
//! ```
//!
//! No other literal of the new module holds `; HttpOnly`, so neither does an
//! unchanged line, and no removed line does. The old code never wrote it, and
//! in the new code only this line does: an expected value that holds it shows
//! that the line ran and what it wrote. A deleted line reads the same way on
//! the old module.
//!
//! The text must be written whenever the line runs. A line that also decides
//! something (`if (x) return "one";`, `a ? "one" : b`) is refused, because one
//! test shows only one way. So is text of which the other side quotes a word
//! (`attr("HttpOnly")`), since the edit may have only moved it, and every text
//! when the other side uses an imported name, which may have supplied it.

use super::*;
use crate::analysis::diff::ChangedFile;

/// Shorter words (`as`, `=`) say nothing about where a text comes from.
const MIN_WORD: usize = 3;

/// Every added and every removed line of the given files, in lower case.
#[derive(Debug, Default)]
pub(crate) struct ChangedText {
    added: SideText,
    removed: SideText,
}

/// The changed lines of one side.
#[derive(Clone, Debug, Default)]
pub(crate) struct SideText {
    lines: String,
    /// What the lines hold between quotes or backticks.
    quoted: String,
}

impl SideText {
    fn push(&mut self, line: &str) {
        let line = line.to_lowercase();
        // A whole `case "low":` row compares its text and writes none.
        let label = line.trim().starts_with("case ") && line.trim().ends_with(':');
        let mut open = None;
        for c in line.chars().filter(|_| !label) {
            match open {
                Some(quote) if quote == c => {
                    open = None;
                    self.quoted.push('\n');
                }
                Some(_) => self.quoted.push(c),
                None if matches!(c, '"' | '\'' | '`') => open = Some(c),
                None => {}
            }
        }
        self.quoted.push('\n');
        self.lines.push_str(&line);
        self.lines.push('\n');
    }

    /// Whether the side holds the text, or quotes a word of it.
    fn knows(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.lines.contains(&text)
            || text
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= MIN_WORD)
                .any(|word| self.quoted.contains(word))
    }

    /// Whether the side loads a module or uses a name in `imported`: another
    /// module may have written the text there.
    fn asks_another_module(&self, imported: &str) -> bool {
        let loads =
            |line: &str| line.trim_start().starts_with("import") || line.contains("require(");
        let imported: Vec<&str> = words(imported)
            .filter(|word| !SYNTAX_WORDS.contains(word))
            .collect();
        self.lines.lines().any(loads) || words(&self.lines).any(|word| imported.contains(&word))
    }
}

/// The words of an import row that name nothing.
const SYNTAX_WORDS: [&str; 7] = ["import", "type", "as", "const", "let", "var", "require"];

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .filter(|word| !word.is_empty())
}

/// What the module names on its import rows, in lower case like the changed
/// lines: everything before the module path.
fn imported_names(program: &oxc_ast::ast::Program<'_>, source: &str) -> String {
    let mut names = String::new();
    for statement in &program.body {
        let span = statement.span();
        let Some(text) = source.get(span.start as usize..span.end as usize) else {
            continue;
        };
        if matches!(statement, Statement::ImportDeclaration(_))
            || matches!(statement, Statement::VariableDeclaration(_)) && text.contains("require(")
        {
            let path = text.find(['"', '\'']).unwrap_or(text.len());
            names.push_str(&text[..path].to_lowercase().replace(" from ", " "));
            names.push(' ');
        }
    }
    names
}

impl ChangedText {
    pub(crate) fn of<'a>(changed_files: impl IntoIterator<Item = &'a ChangedFile>) -> Self {
        let mut text = Self::default();
        for changed in changed_files {
            for (side, lines) in [
                (&mut text.added, &changed.added_lines),
                (&mut text.removed, &changed.removed_lines),
            ] {
                for line in lines {
                    side.push(&line.text);
                }
            }
        }
        text
    }

    pub(crate) fn added(&self) -> &SideText {
        &self.added
    }

    pub(crate) fn removed(&self) -> &SideText {
        &self.removed
    }
}

/// A line the diff deleted, in the module as it was.
#[derive(Clone, Debug)]
pub(crate) struct DeletedLine {
    pub(crate) line: usize,
    pub(crate) source: std::sync::Arc<str>,
}

/// The index in `candidates` of the first test whose exact assertion expects
/// text that only `line` of `source` writes. `other_side` holds the changed
/// lines of the other version.
pub(in super::super) fn observer(
    owner: &TypeScriptOwner,
    (line, text): (usize, &str),
    source: &str,
    other_side: &SideText,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    // Reading the module costs a parse, so first look for a piece of the line
    // in some expected value.
    let expected = |piece: &str| {
        candidates.iter().any(|candidate| {
            candidate.test.assertions.iter().any(|assertion| {
                assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| expected.contains(piece))
            })
        })
    };
    if !text
        .split(['"', '\'', '`', '$', '{', '}'])
        .any(|piece| piece.trim().chars().count() >= MIN_TEXT && expected(piece))
    {
        return None;
    }
    written_texts(&owner.file, source, line, text, other_side)?
        .iter()
        .find_map(|text| shown_by(text, owner, candidates, alias_map, workspace_root))
}

/// The texts `line` writes whenever it runs and nothing else can supply.
pub(in super::super) fn written_texts(
    file: &Path,
    source: &str,
    line: usize,
    text: &str,
    other_side: &SideText,
) -> Option<Vec<String>> {
    let (start, current) = row(source, line)?;
    if current != text.trim() {
        return None;
    }
    let end = start + current.len();
    let other_side = other_side.clone();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        if other_side.asks_another_module(&imported_names(&parsed.program, source)) {
            return None;
        }
        let mut texts = Texts::default();
        texts.visit_program(&parsed.program);
        let mut choices = Choices {
            row: (start, end),
            on_row: false,
            spans: Vec::new(),
        };
        choices.visit_program(&parsed.program);
        if choices.on_row {
            return None;
        }
        let found: Vec<String> = texts
            .written
            .iter()
            .filter(|piece| {
                start <= piece.start as usize
                    && piece.end as usize <= end
                    && !choices
                        .spans
                        .iter()
                        .any(|choice| choice.start <= piece.start && piece.end <= choice.end)
            })
            .filter_map(|piece| {
                let text = source.get(piece.start as usize..piece.end as usize)?;
                (only_literal(&texts, source, text, *piece) && !other_side.knows(text))
                    .then(|| text.to_string())
            })
            .collect();
        (!found.is_empty()).then_some(found)
    })
    .ok()
    .flatten()
}

/// Where the module chooses between values, and whether the row starts a
/// statement that decides what runs.
struct Choices {
    row: (usize, usize),
    on_row: bool,
    spans: Vec<oxc_span::Span>,
}

impl<'a> Visit<'a> for Choices {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ConditionalExpression(choice) => self.spans.push(choice.span),
            AstKind::LogicalExpression(choice) => self.spans.push(choice.span),
            AstKind::IfStatement(_)
            | AstKind::SwitchStatement(_)
            | AstKind::SwitchCase(_)
            | AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::DoWhileStatement(_)
            | AstKind::Function(_)
            | AstKind::ArrowFunctionExpression(_) => {
                let start = kind.span().start as usize;
                self.on_row |= (self.row.0..self.row.1).contains(&start);
            }
            _ => {}
        }
    }
}
