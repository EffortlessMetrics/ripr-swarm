//! Rebind a prepared occurrence after an edit, using one bounded observation.
//! The result upload never supplies the test to look up.
use super::{
    Declarations, FileFacts, FileResult, FocusedTestCommand, GoCommandLimit, GoCommandRequest,
    GoTestFocus, GoTestRetrieval, Kind, Tree, from_facts, native_platform, workspace,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(crate) struct FocusedEdit {
    pub(crate) current: FocusedTestCommand,
    pub(crate) module: String,
    pub(crate) package: String,
    pub(crate) source_package: String,
}

pub(crate) fn focused_edit(
    root: &Path,
    prepared: GoCommandRequest<'_>,
    before_command_id: &str,
    edited: &str,
) -> Result<FocusedEdit, GoCommandLimit> {
    let platform = native_platform(prepared.context).ok_or(GoCommandLimit::TargetRunner)?;
    let root = root.canonicalize().map_err(|e| {
        GoCommandLimit::Selection(crate::analysis::go_package::selection::SelectionError::Io(
            e.kind(),
        ))
    })?;
    let mut files = workspace::read_files(&root).map_err(GoCommandLimit::Selection)?;
    if files.get(prepared.file).map(Vec::as_slice) != Some(edited.as_bytes()) {
        return Err(GoCommandLimit::StaleSource);
    }
    // Replacing just this file must reproduce the issued command. Its identity
    // covers all selected project inputs, including other files and go.work.
    let current_bytes = files
        .insert(prepared.file.to_owned(), prepared.observed.to_vec())
        .ok_or(GoCommandLimit::StaleSource)?;
    let inspect = |files: &BTreeMap<String, Vec<u8>>| {
        workspace::inspect_snapshot(files, Some(prepared.context))
            .map_err(GoCommandLimit::Selection)
    };
    let original = inspect(&files)?;
    let before = from_facts(
        &root,
        &files,
        GoCommandRequest { ..prepared },
        platform,
        &original,
    )?;
    if before.command.command_id != before_command_id {
        return Err(GoCommandLimit::StaleSource);
    }
    if before.retrieval != GoTestRetrieval::Exact {
        return Err(GoCommandLimit::UnknownSubject);
    }
    let file = prepared.file;
    let prior = declarations(&original, file)?;
    files.insert(file.to_owned(), current_bytes);
    let facts = inspect(&files)?;
    let now = declarations(&facts, file)?;
    let focus = locate(now, &before.components)?;
    let current = from_facts(
        &root,
        &files,
        GoCommandRequest {
            observed: edited.as_bytes(),
            focus,
            ..prepared
        },
        platform,
        &facts,
    )?;
    if current.retrieval != GoTestRetrieval::Exact
        || current.components != before.components
        || prior.role != now.role
        || prior.package != now.package
        || prior.module != now.module
        || prior.directory != now.directory
    {
        return Err(GoCommandLimit::UnknownSubject);
    }
    let old_body = own_body(prior, before.requested, prepared.observed)?;
    let new_body = own_body(now, focus, edited.as_bytes())?;
    if old_body.children != new_body.children {
        return Err(GoCommandLimit::UnknownSubject);
    }
    if old_body.body == new_body.body {
        return Err(GoCommandLimit::StaleSource);
    }
    Ok(FocusedEdit {
        current,
        module: now.module.clone(),
        package: now
            .directory
            .as_ref()
            .map_or_else(|| now.module.clone(), |d| format!("{}/{d}", now.module)),
        source_package: now.package.clone(),
    })
}

fn declarations<'a>(
    facts: &'a BTreeMap<PathBuf, FileFacts>,
    file: &str,
) -> Result<&'a Declarations, GoCommandLimit> {
    // Go emits the same Package/Test key for internal and external tests.
    // An unresolved sibling can hide a second declaration of the same name.
    let file = Path::new(file);
    for (path, candidate) in facts {
        if path.parent() != file.parent()
            || !matches!(
                candidate.role.role,
                super::GoFileRole::SamePackageTest | super::GoFileRole::ExternalTest
            )
        {
            continue;
        }
        let Some(Ok(FileResult::Discovered(rows))) = &candidate.declarations else {
            return Err(GoCommandLimit::UnknownSubject);
        };
        if !rows.damaged.is_empty() || !rows.unresolved_bindings.is_empty() {
            return Err(GoCommandLimit::UnknownSubject);
        }
    }
    let Some(Ok(FileResult::Discovered(d))) = facts.get(file).and_then(|f| f.declarations.as_ref())
    else {
        return Err(GoCommandLimit::UnknownSubject);
    };
    Ok(d)
}

// Offsets can move. Only follow exact registered components, including each
// ancestor. The command owner rechecks duplicate names across package variants.
fn locate(decls: &Declarations, components: &[String]) -> Result<GoTestFocus, GoCommandLimit> {
    let (top, children) = components
        .split_first()
        .ok_or(GoCommandLimit::UnknownSubject)?;
    let test = decls
        .rows
        .iter()
        .find(|row| row.kind == Kind::Test && &row.name == top)
        .ok_or(GoCommandLimit::UnknownSubject)?
        .declaration
        .start;
    if children.is_empty() {
        return Ok(GoTestFocus::Test(test));
    }
    let Some(Tree::Registered { rows, .. }) = decls.subtests.get(&test) else {
        return Err(GoCommandLimit::UnknownSubject);
    };
    let mut parent = None;
    for child in children {
        let index = rows
            .iter()
            .position(|row| row.parent == parent && row.component.as_ref() == Ok(child))
            .ok_or(GoCommandLimit::UnknownSubject)?;
        parent = Some(index);
    }
    let row = parent
        .and_then(|i| rows.get(i))
        .ok_or(GoCommandLimit::UnknownSubject)?;
    Ok(GoTestFocus::Subtest {
        test,
        call: row.call.start,
    })
}

struct TestBody<'a> {
    body: &'a [u8],
    children: Vec<&'a [u8]>,
}

// A new, removed or edited child needs its own evidence. A run of the parent
// alone says nothing about whether that registration was reached.
fn own_body<'a>(
    file: &Declarations,
    focus: GoTestFocus,
    source: &'a [u8],
) -> Result<TestBody<'a>, GoCommandLimit> {
    let (test, call) = match focus {
        GoTestFocus::Test(test) => (test, None),
        GoTestFocus::Subtest { test, call } => (test, Some(call)),
        GoTestFocus::Package => return Err(GoCommandLimit::UnknownSubject),
    };
    let (rows, opaque) = match file.subtests.get(&test) {
        Some(Tree::Registered { rows, opaque }) => (rows.as_slice(), Some(opaque)),
        Some(Tree::Limited(_)) => return Err(GoCommandLimit::UnknownSubject),
        None => (&[][..], None),
    };
    let (parent, span) = if let Some(call) = call {
        let (index, row) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.call.start == call)
            .ok_or(GoCommandLimit::UnknownSubject)?;
        (Some(index), &row.callback)
    } else {
        let row = file
            .rows
            .iter()
            .find(|row| row.declaration.start == test)
            .ok_or(GoCommandLimit::UnknownSubject)?;
        (None, &row.body)
    };
    if opaque.is_some_and(|parents| parents.contains(&parent)) {
        return Err(GoCommandLimit::UnknownSubject);
    }
    let children = rows
        .iter()
        .filter(|row| row.parent == parent)
        .map(|row| {
            source
                .get(row.call.clone())
                .ok_or(GoCommandLimit::UnknownSubject)
        })
        .collect::<Result<_, _>>()?;
    Ok(TestBody {
        body: source
            .get(span.clone())
            .ok_or(GoCommandLimit::UnknownSubject)?,
        children,
    })
}
