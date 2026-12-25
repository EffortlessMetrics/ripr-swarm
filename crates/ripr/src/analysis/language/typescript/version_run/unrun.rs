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
    /// The class the owner is a method of.
    pub(in super::super) class: Option<String>,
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
        let mut never = NeverRun {
            calls: Vec::new(),
            globals: BTreeSet::new(),
        };
        for side in &subject.sides {
            starts_a_statement(path, side, allocator)?;
            let mut version = Version::read(
                path,
                &side.source,
                (&subject.name, subject.class.as_deref()),
                &side.line,
                allocator,
            )?;
            for file in &files {
                let test = test_scope::TestFile::read(file, version.imported, allocator)?;
                for observed in &file.observed {
                    test.outcome(observed, &mut version, allocator)?;
                }
                test.leaves_alone(&version.run.shared)?;
            }
            if version.run.reached || version.run.owner_calls.is_empty() || !version.keeps_shared()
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
        Some(never)
    })
    .ok()
    .flatten()
}

/// `Some` when the first code of the line opens a statement. Only then does
/// a run that never comes to the line leave the rest of the owner as it was:
/// a `case` label, a declaration other code can name or part of an
/// expression can matter without running.
fn starts_a_statement(path: &Path, side: &Side, allocator: &Allocator) -> Option<()> {
    let text = side
        .source
        .get(side.line.start as usize..side.line.end as usize)?;
    let indent = text.len() - text.trim_start().len();
    let mut finder = StatementAt {
        at: side.line.start + u32::try_from(indent).ok()?,
        found: false,
    };
    finder.visit_program(parsed(path, &side.source, allocator)?);
    finder.found.then_some(())
}

struct StatementAt {
    at: u32,
    found: bool,
}

impl<'a> Visit<'a> for StatementAt {
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        let hoisted = match statement {
            Statement::VariableDeclaration(declaration) => declaration.kind.is_var(),
            other => other.as_declaration().is_some(),
        };
        self.found |= statement.span().start == self.at && !hoisted;
        walk::walk_statement(self, statement);
    }
}
