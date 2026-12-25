//! #21440: a test that passes on one version of a changed function and fails
//! on the other, found by running both.
//!
//! `assert_eq!(big(&[10, 20]), vec![20])` notices `x > 10` become `x >= 10`
//! in `xs.iter().copied().filter(|&x| x > 10).collect()`. The value readings
//! that credit a comparison read integers and texts, so a function over
//! lists, maps, `Option` or `Result` kept its good tests uncredited. The
//! question is smaller than those readings make it: one line of the function
//! changed, what it uses is in its own file, and the test gives it literals,
//! so [`machine`] runs the whole test against each version. A test that
//! builds a struct, calls the changed method and reads a field or a getter
//! (#21436) is run the same way.
//!
//! A test whose two outcomes differ notices the change. When every test that
//! reaches the function passes on both versions, none of them notices it, and
//! a credit that says otherwise is withheld. Anything the machine does not
//! read, a panic and an overflow included, gives neither answer.

use super::{
    FunctionContainer, FunctionSummary, OwnerPinSyntax, RustIndex, TestSummary,
    contains_as_whole_word, indexed_item_nesting, mask_comments_and_strings,
    owner_macro_binding_sites, plain_guard_owner, settled_free_call_reaches_owner,
    source_binds_type_name, source_declares_module_named, source_type_declaration_count,
    type_declared_in_workspace, workspace_declares_trait,
};
use crate::analysis::classify::drop_is_plain;
use crate::analysis::classify::related_tests::{
    assoc_entry_name::file_takes_type_from_workspace, type_is_hidden_in_test,
};
use crate::analysis::syntax::{parse_clean_source_file_memoized, source_declares_value_name};
use machine::{Failed, Function, Outcome, Used, run_test, versions_differ};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasModuleItem, HasName},
};
use scope::Scope;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

mod machine;
mod nearby;
mod scope;
#[cfg(test)]
mod tests;
mod value;

/// Longer functions and tests than this are left unread.
const MAX_TEXT_BYTES: usize = 4096;
/// More related tests than this are left unread.
const MAX_TESTS: usize = 16;

/// The standard types the machine reads by name.
const TYPES: &[&str] = &[
    "bool", "char", "str", "String", "Vec", "Option", "Result", "HashMap", "BTreeMap", "i8", "i16",
    "i32", "i64", "u8", "u16", "u32", "u64", "usize", "isize",
];

/// The standard values the machine reads by name.
const VALUES: &[&str] = &["Some", "None", "Ok", "Err"];

/// What running the related tests on both versions of the owner shows.
pub(in crate::analysis) enum TwoRuns {
    /// This test passes on one version and fails on the other.
    Separated(SeparatingTest),
    /// Every test that reaches the owner passes on both versions, and another
    /// input would tell them apart.
    AllAgree { test: String },
}

pub(in crate::analysis) struct SeparatingTest {
    pub owner: String,
    /// Whether the owner returns a value; otherwise it writes to `self`.
    pub returns: bool,
    pub test: String,
    pub file: PathBuf,
    pub line: usize,
    /// The assertion that fails on one of the versions.
    pub assertion: String,
}

/// The owner's one changed line, and whether its file has no other change.
pub(in crate::analysis) struct SoleChange<'a> {
    pub line: usize,
    pub old: &'a str,
    pub file_otherwise_unchanged: bool,
}

/// Runs `tests`, the related tests that reach `owner`, on the owner as it is
/// and with its changed line put back.
pub(in crate::analysis) fn run_both_versions(
    owner: &FunctionSummary,
    change: &SoleChange<'_>,
    tests: &[&TestSummary],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<TwoRuns> {
    if tests.is_empty() || owner.body.len() > MAX_TEXT_BYTES || change.old.contains('\n') {
        return None;
    }
    let this = match &owner.item.container {
        FunctionContainer::Free => None,
        FunctionContainer::Inherent { self_ty } => Some(self_ty.as_str()),
        _ => return None,
    };
    let changed = change.line.checked_sub(owner.start_line)?;
    let mut lines: Vec<&str> = owner.body.lines().collect();
    let line = lines.get_mut(changed)?;
    // The file on disk is not the one the diff leads to.
    if line.trim() == change.old.trim() {
        return None;
    }
    *line = change.old;
    let old_text = lines.join("\n");
    // Nothing is parsed for an owner no test calls with a readable value.
    let new_function = function(&owner.body)?;
    let old_function = function(&old_text)?;
    let snapshot = index.source_syntax.get(index, &owner.file)?;
    // An item that changed too has another old version than the file shows.
    let scope = if change.file_otherwise_unchanged {
        Scope::new(snapshot.tree()?.items())
    } else {
        Scope::default()
    };
    let new = Function::read(&new_function, this, &scope)?;
    let old = Function::read(&old_function, this, &scope)?;
    if !new.same_signature(&old) {
        return None;
    }
    let versions = format!("{}\n{old_text}", owner.body);
    let mut agreeing = 0usize;
    let mut calls = Vec::new();
    for test in tests.iter().take(MAX_TESTS) {
        let Some((now, before)) = outcomes(test, &new, &old, &scope, index) else {
            continue;
        };
        let separating = match (now.failed, before.failed) {
            (None, None) => None,
            (Some(failed), None) | (None, Some(failed)) if failed.exact => Some(failed),
            // Noticed, but only by a check that many other values pass too.
            (Some(_), None) | (None, Some(_)) => continue,
            // A test that fails on both versions says nothing about them.
            (Some(_), Some(_)) => continue,
        };
        let names = Names {
            owner,
            versions: &versions,
            runs: [&now.used, &before.used],
            index,
            syntax,
        };
        if !names.owner_is_the_only_one(this.is_some())
            || !names.test_reaches_the_owner(test)
            || !names.are_standard(test)
        {
            continue;
        }
        match separating {
            Some(failed) => {
                return Some(TwoRuns::Separated(SeparatingTest {
                    owner: owner.name.clone(),
                    returns: new.returns(),
                    test: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    assertion: reported_text(test, failed),
                }));
            }
            None => {
                agreeing += 1;
                calls.extend(now.used.owner_calls);
            }
        }
    }
    (agreeing == tests.len() && versions_differ(&new, &old, &scope, &calls)).then(|| {
        TwoRuns::AllAgree {
            test: tests
                .first()
                .map(|test| test.name.clone())
                .unwrap_or_default(),
        }
    })
}

/// The one function `text` holds, when no attribute can remove part of it.
fn function(text: &str) -> Option<ast::Fn> {
    if text.len() > MAX_TEXT_BYTES || text.contains("#[") || text.contains("#!") {
        return None;
    }
    let parse = parse_clean_source_file_memoized(text)?;
    let mut items = parse.tree().syntax().children().filter_map(ast::Item::cast);
    match (items.next()?, items.next()) {
        (ast::Item::Fn(function), None) => Some(function),
        _ => None,
    }
}

/// How `test` ends on the new and on the old version.
fn outcomes(
    test: &TestSummary,
    new: &Function,
    old: &Function,
    scope: &Scope,
    index: &RustIndex,
) -> Option<(Outcome, Outcome)> {
    if test.generated.is_some() || test.attrs.iter().any(|attr| attr.trim() != "#[test]") {
        return None;
    }
    let function = function(&test.body)?;
    if function.name()?.text() != test.name.as_str()
        || function.ret_type().is_some()
        || function.async_token().is_some()
        || function.param_list()?.params().next().is_some()
    {
        return None;
    }
    let body = function.body()?;
    let beside = Scope::new(items_beside(test, index)?.into_iter());
    Some((
        run_test(&body, new, scope, &beside)?,
        run_test(&body, old, scope, &beside)?,
    ))
}

/// The items next to `test` in its file or module, when every build of the
/// tests has them there.
fn items_beside(test: &TestSummary, index: &RustIndex) -> Option<Vec<ast::Item>> {
    let snapshot = index.source_syntax.get(index, &test.file)?;
    let file = snapshot.tree()?;
    let mut found = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            let range = function.syntax().text_range();
            function
                .name()
                .is_some_and(|name| name.text() == test.name.as_str())
                && (snapshot.line(range.start())..=snapshot.line(range.end()))
                    .contains(&test.start_line)
        });
    let (Some(function), None) = (found.next(), found.next()) else {
        return None;
    };
    let always_built = |mut attributes: ast::AstChildren<ast::Attr>| {
        attributes.all(|attribute| {
            let text: String = attribute
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            text == "#[cfg(test)]"
                || attribute.simple_name().is_some_and(|name| {
                    matches!(name.as_str(), "allow" | "deny" | "doc" | "expect" | "warn")
                })
        })
    };
    if !always_built(file.attrs()) {
        return None;
    }
    let mut items = None;
    for around in function.syntax().ancestors().skip(1) {
        if let Some(module) = ast::Module::cast(around.clone()) {
            let list = module.item_list()?;
            if !always_built(module.attrs()) || !always_built(list.attrs()) {
                return None;
            }
            items.get_or_insert_with(|| list.items().collect());
        } else if !(ast::ItemList::can_cast(around.kind())
            || ast::SourceFile::can_cast(around.kind()))
        {
            return None;
        }
    }
    Some(items.unwrap_or_else(|| file.items().collect()))
}

/// The names two runs of one test used.
struct Names<'a> {
    owner: &'a FunctionSummary,
    /// The text of both versions of the owner.
    versions: &'a str,
    runs: [&'a Used; 2],
    index: &'a RustIndex,
    syntax: &'a OwnerPinSyntax,
}

impl Names<'_> {
    fn all(&self, names: impl Fn(&Used) -> &BTreeSet<String>) -> BTreeSet<&str> {
        self.runs
            .iter()
            .flat_map(|used| names(used).iter().map(String::as_str))
            .collect()
    }

    /// Whether the build always has the owner, and no second one.
    fn owner_is_the_only_one(&self, method: bool) -> bool {
        if !method {
            return plain_guard_owner(self.owner, self.index);
        }
        !self.syntax.file_cfg_gated(self.index, &self.owner.file)
            && indexed_item_nesting(
                self.index,
                &self.owner.file,
                &self.owner.name,
                self.owner.start_line,
                true,
            )
            .is_some_and(|nesting| !nesting.cfg_gated && nesting.modules.is_empty())
    }

    /// Whether the calls and the structs the test names are the owner's,
    /// and its assertions compare as written.
    fn test_reaches_the_owner(&self, test: &TestSummary) -> bool {
        let records = self.all(|used| &used.records);
        let Some(source) = self.index.files().get(&test.file) else {
            return false;
        };
        self.all(|used| &used.callees).iter().all(|callee| {
            let prefix = callee.rsplit_once("::").map(|(prefix, _)| prefix);
            settled_free_call_reaches_owner(test, self.owner, prefix, self.index, self.syntax)
        }) && records.iter().all(|record| {
            // One type of the name in the workspace, and the test's file
            // takes it from there.
            self.index
                .files()
                .values()
                .map(|facts| source_type_declaration_count(&facts.source, record))
                .sum::<usize>()
                == 1
                && !self.syntax.macro_may_declare(record, self.index)
                && file_takes_type_from_workspace(&source.source, record, self.index)
                && !type_is_hidden_in_test(test, self.owner, record, &source.source, self.index)
        }) && self.assertions_are_standard(test)
    }

    /// Whether `assert!`, `assert_eq!` and `assert_ne!` are the standard
    /// library's where the test uses them.
    fn assertions_are_standard(&self, test: &TestSummary) -> bool {
        let facts = self.index.files().get(&test.file);
        !self.syntax.file_cfg_gated(self.index, &test.file)
            && self
                .syntax
                .context_ambiguities(test, facts.as_ref(), test.start_line, self.index, None)
                .is_ok_and(|ambiguous| {
                    !["assert", "assert_eq", "assert_ne"]
                        .iter()
                        .any(|name| ambiguous.contains(*name))
                })
    }

    /// Whether `ty`, a type `function` is implemented for, is a type its file
    /// declares, without parameters, and none of the structs the runs used.
    fn is_another_type(&self, ty: &str, function: &FunctionSummary) -> bool {
        !self.all(|used| &used.records).contains(ty)
            && ty.chars().all(|c| c.is_alphanumeric() || c == '_')
            && self
                .index
                .files()
                .get(&function.file)
                .is_some_and(|facts| source_type_declaration_count(&facts.source, ty) > 0)
    }

    /// Whether the names of the standard library mean the standard library's
    /// where the owner and the test use them.
    fn are_standard(&self, test: &TestSummary) -> bool {
        // Code that runs where no call shows it.
        if !self
            .all(|used| &used.records)
            .iter()
            .all(|record| drop_is_plain(self.index, record))
        {
            return false;
        }
        let Some(owner_source) = self.index.files().get(&self.owner.file) else {
            return false;
        };
        // What else of the file ran is not told apart.
        let owner_text: &str = if self.runs.iter().any(|used| used.items) {
            &owner_source.source
        } else {
            self.versions
        };
        let Some(test_source) = self.index.files().get(&test.file) else {
            return false;
        };
        let test_text: &str = if self.runs.iter().any(|used| used.test_items) {
            &test_source.source
        } else {
            &test.body
        };
        let methods = self.all(|used| &used.methods);
        let record_methods = self.all(|used| &used.record_methods);
        names_are_standard(owner_text, &self.owner.file, self.index)
            && names_are_standard(test_text, &test.file, self.index)
            && !self.index.functions().iter().any(|function| {
                let name = function.name.as_str();
                match &function.item.container {
                    // A trait of the project can give a standard type, or a
                    // struct, a method that is chosen over the one that ran.
                    FunctionContainer::Trait { .. } | FunctionContainer::Unknown => {
                        methods.contains(name) || record_methods.contains(name)
                    }
                    FunctionContainer::TraitImpl { self_ty, .. } => {
                        record_methods.contains(name) && !self.is_another_type(self_ty, function)
                    }
                    _ => false,
                }
            })
    }
}

/// The failed assertion as the report spells it: as the test's facts do where
/// it is one of them.
fn reported_text(test: &TestSummary, failed: Failed) -> String {
    let line = failed
        .at
        .and_then(|at| test.body.get(..at))
        .map(|before| test.start_line + before.bytes().filter(|byte| *byte == b'\n').count());
    let mut here = test
        .assertions
        .iter()
        .filter(|assertion| Some(assertion.line) == line);
    match (here.next(), here.next()) {
        (Some(only), None) => only.text.clone(),
        _ => failed.text,
    }
}

/// Whether the types, values and macros of the standard library that `text`
/// may use mean the standard library's in `file`.
fn names_are_standard(text: &str, file: &Path, index: &RustIndex) -> bool {
    let Some(facts) = index.files().get(file) else {
        return false;
    };
    let source: &str = &facts.source;
    let masked = mask_comments_and_strings(text);
    let words: BTreeSet<&str> = masked
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    let used = |names: &'static [&'static str]| {
        names
            .iter()
            .copied()
            .filter(|name| words.contains(name))
            .collect::<Vec<&str>>()
    };
    used(TYPES).iter().all(|name| {
        !type_declared_in_workspace(name, index)
            && !workspace_declares_trait(index, name)
            && !source_declares_module_named(source, name)
            && if matches!(*name, "HashMap" | "BTreeMap") {
                imported_from_std(source, name)
            } else {
                !source_binds_type_name(source, name)
            }
    }) && used(VALUES)
        .iter()
        .all(|name| !source_declares_value_name(source, name))
        && globs_import_modules(source)
        && !owner_macro_binding_sites(index)
            .iter()
            .any(|site| words.contains(site.name.as_str()))
}

fn uses(source: &str) -> Vec<String> {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return vec!["*".to_string()];
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter_map(|item| item.use_tree())
        .map(|tree| {
            tree.syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// Whether `name` can only be the standard collection in `source`: each import
/// that holds it is one of `std::collections`, and no item declares it.
fn imported_from_std(source: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    let own = source_binds_type_name(source, name);
    let imports: Vec<String> = uses(source)
        .into_iter()
        .filter(|tree| contains_as_whole_word(tree, name))
        .collect();
    imports.iter().all(|tree| {
        tree.strip_prefix("std::collections::")
            .is_some_and(|rest| !rest.contains(" as ") && !rest.contains("::"))
    }) && if imports.is_empty() {
        // Spelled in full where it is used.
        !own && masked.contains(&format!("std::collections::{name}"))
    } else {
        !["struct", "enum", "union", "type", "trait"]
            .iter()
            .any(|keyword| contains_as_whole_word(&masked, &format!("{keyword} {name}")))
    }
}

/// Whether no glob import of `source` can bring in an enum's variants, which
/// may be named `Some` or `Ok`.
fn globs_import_modules(source: &str) -> bool {
    uses(source).iter().all(|tree| {
        tree.match_indices('*').all(|(at, _)| {
            tree[..at]
                .strip_suffix("::")
                .map(|path| path.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
                .and_then(|mut parts| parts.next())
                .is_some_and(|module| module.starts_with(|c: char| c.is_ascii_lowercase()))
        })
    })
}
