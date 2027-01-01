//! Whether a changed line runs at all when the assertions are evaluated
//! (#20873, #21125).

use super::*;
use oxc_ast_visit::{Visit, walk};

/// One version of the owner's file and the changed line in it.
pub(in super::super) struct Side {
    pub(in super::super) source: String,
    pub(in super::super) line: Range<u32>,
}

pub(in super::super) struct Subject {
    pub(in super::super) file: PathBuf,
    pub(in super::super) name: String,
    /// The base version, the edited one, or both.
    pub(in super::super) sides: Vec<Side>,
}

/// No assertion runs the changed line.
pub(in super::super) struct NeverRun {
    /// The arguments of the calls the assertions make, as written.
    pub(in super::super) calls: Vec<String>,
    /// Built-in globals the reading used; the caller checks that no test
    /// file replaces one.
    pub(in super::super) globals: BTreeSet<&'static str>,
}

/// `Some` when every assertion reads, one of them calls the owner, and none
/// runs the changed line on any side. An error the owner throws ends that
/// assertion's run, as it does in JavaScript.
pub(in super::super) fn line_never_runs(
    subject: Subject,
    files: Vec<ObservingFile>,
) -> Option<NeverRun> {
    let observed: usize = files.iter().map(|file| file.observed.len()).sum();
    if !(1..=MAX_ASSERTIONS).contains(&observed)
        || files.iter().any(|file| file.source.len() > MAX_SOURCE)
        || subject
            .sides
            .iter()
            .any(|side| side.source.len() > MAX_SOURCE)
    {
        return None;
    }
    let path = subject.file.clone();
    let first = subject.sides.first()?.source.clone();
    parse_on_worker(&path, &first, move |path, _, allocator| {
        // One budget for every assertion on every side.
        budget::start();
        let mut never = NeverRun {
            calls: Vec::new(),
            globals: BTreeSet::new(),
        };
        for side in &subject.sides {
            let mut version =
                Version::read(path, &side.source, &subject.name, &side.line, allocator)?;
            let Value::Func(owner) = &version.owner else {
                return None;
            };
            let body = owner.body.span;
            is_a_whole_statement(path, side, body, allocator)?;
            named_only_in_its_body(path, side, &subject.name, body, allocator)?;
            for file in &files {
                let test = test_scope::TestFile::read(file, &subject.name, allocator)?;
                let from = version.run.next_frame();
                for observed in &file.observed {
                    test.completes(observed, &mut version, allocator)?;
                }
                test.leaves_alone(&version.run, from)?;
            }
            // A returned function can run the line from a statement that is
            // not read here (`o.match.call(null, x)`).
            if version.run.reached
                || version.run.hands_out_code
                || version.run.owner_calls.is_empty()
                || !version.keeps_shared()
            {
                return None;
            }
            for call in &version.run.owner_calls {
                let written: Option<Vec<String>> = call.iter().map(Value::written).collect();
                let written = match written {
                    Some(written) => written.join(", "),
                    None => "..".to_string(),
                };
                let written = format!("{}({written})", subject.name);
                if !never.calls.contains(&written) {
                    never.calls.push(written);
                }
            }
            never.globals.extend(&version.run.globals);
        }
        budget::is_left().then_some(never)
    })
    .ok()
    .flatten()
}

/// `Some` when the line is one whole statement of a list inside the owner's
/// body: a function body, a block or a `case` clause. Only then does a run
/// that never comes to the line leave the rest of the owner as it was. A
/// header or parameter line runs without a statement of its own, and the body
/// of a brace-less `if`, `else` or loop hands that place to the next line
/// when it goes.
fn is_a_whole_statement(
    path: &Path,
    side: &Side,
    body: oxc_span::Span,
    allocator: &Allocator,
) -> Option<()> {
    let text = side
        .source
        .get(side.line.start as usize..side.line.end as usize)?;
    let indent = text.len() - text.trim_start().len();
    let mut finder = StatementAt {
        at: side.line.start + u32::try_from(indent).ok()?,
        end: None,
    };
    finder.visit_program(parsed(path, &side.source, allocator)?);
    let end = finder.end?;
    if finder.at <= body.start || end >= body.end || end > side.line.end {
        return None;
    }
    // Nothing but a comment may follow on the line.
    let rest = side
        .source
        .get(end as usize..side.line.end as usize)?
        .trim();
    let is_comment = rest.starts_with("//")
        || rest
            .strip_prefix("/*")
            .and_then(|rest| rest.strip_suffix("*/"))
            .is_some_and(|inside| !inside.contains("*/"));
    if !rest.is_empty() && !is_comment {
        return None;
    }
    // Without this line, one that starts like this would continue the line
    // above it.
    let mut after = side.source.get(side.line.end as usize..)?.trim_start();
    loop {
        after = if let Some(comment) = after.strip_prefix("//") {
            comment.split_once('\n').map_or("", |(_, next)| next)
        } else if let Some(comment) = after.strip_prefix("/*") {
            comment.split_once("*/").map_or("", |(_, next)| next)
        } else {
            break;
        }
        .trim_start();
    }
    (!after.starts_with(['(', '[', '`', '+', '-', '*', '/'])).then_some(())
}

/// `Some` when the owner's file names the owner only inside its body and in
/// export lists. Code of the module around it is not run here, so a call there
/// (`export const c = guard("c")`) could come to the line unseen.
fn named_only_in_its_body(
    path: &Path,
    side: &Side,
    name: &str,
    body: oxc_span::Span,
    allocator: &Allocator,
) -> Option<()> {
    let mut finder = NamedOutside {
        name,
        body,
        found: false,
    };
    finder.visit_program(parsed(path, &side.source, allocator)?);
    (!finder.found).then_some(())
}

struct NamedOutside<'n> {
    name: &'n str,
    body: oxc_span::Span,
    found: bool,
}

impl<'a> Visit<'a> for NamedOutside<'_> {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let inside = self.body.start <= name.span.start && name.span.end <= self.body.end;
        self.found |= name.name == self.name && !inside;
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if let Some(declaration) = &export.declaration {
            self.visit_declaration(declaration);
        }
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if !matches!(
            export.declaration,
            ExportDefaultDeclarationKind::Identifier(_)
        ) {
            walk::walk_export_default_declaration(self, export);
        }
    }
}

/// The end of the statement of a list that starts at `at`.
struct StatementAt {
    at: u32,
    end: Option<u32>,
}

impl StatementAt {
    fn look(&mut self, statements: &[Statement<'_>]) {
        for statement in statements {
            let hoisted = match statement {
                Statement::VariableDeclaration(declaration) => declaration.kind.is_var(),
                other => other.as_declaration().is_some(),
            };
            if statement.span().start == self.at && !hoisted {
                self.end = Some(statement.span().end);
            }
        }
    }
}

impl<'a> Visit<'a> for StatementAt {
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.look(&body.statements);
        walk::walk_function_body(self, body);
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.look(&block.body);
        walk::walk_block_statement(self, block);
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        self.look(&case.consequent);
        walk::walk_switch_case(self, case);
    }
}
