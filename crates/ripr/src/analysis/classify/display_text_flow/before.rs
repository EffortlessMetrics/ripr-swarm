//! Whether a type name in the test meant the same `Display` self type before the
//! diff (#22321).

use super::names::{Builds, Declared, Module, ModuleKey, Names, Namespace};
use super::raised::{
    DISPLAY, Raised, asking_module, called_function, implementing_type, plain_type,
    standard_from_str,
};
use crate::analysis::facts::TestSummary;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::ast::{self, AstNode};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::rc::Rc;

/// Names in the code before the diff.
pub(super) struct Before<'a> {
    pub(super) builds: Builds<'a>,
    /// The file of the changed `fmt`, and its lines there before.
    pub(super) file: &'a Path,
    pub(super) lines: RangeInclusive<usize>,
    /// What each path in a test module named before.
    meanings: BTreeMap<(ModuleKey, Vec<String>), Meaning>,
    /// Whether a name was read since this was cleared that gives the changed
    /// type now and gave another type before. A name that could not be read
    /// does not count.
    pub(super) met_other_type: bool,
}

/// What a name of the changed type gave before the diff.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Meaning {
    /// The same type, or nothing: then the test did not compile.
    Same,
    Other,
    Unread,
}

fn declares_same_type(left: &Declared, right: &Declared) -> bool {
    left == right
        || plain_type(left.clone())
            .zip(plain_type(right.clone()))
            .is_some_and(|(left, right)| left == right)
}

/// Whether the test module `here` called a function that the old code does not
/// have, or keeps private: the test then did not compile, as for a type name.
fn called_nothing(path: &[String], here: &Rc<Module>, old: &Names) -> bool {
    old.restart();
    old.path(here, path, Namespace::Function).is_none()
        && old.is_test_code(here)
        && old.found_nothing()
}

impl<'a> Before<'a> {
    pub(super) fn new(builds: Builds<'a>, file: &'a Path, lines: RangeInclusive<usize>) -> Self {
        Self {
            builds,
            file,
            lines,
            meanings: BTreeMap::new(),
            met_other_type: false,
        }
    }

    /// Whether `path` in the test module `here` was the self type of the
    /// changed `Display` `impl` before the diff too, or nothing.
    fn named_the_same(
        &mut self,
        path: &[String],
        here: &Module,
        names: &Rc<Names<'a>>,
        index: &'a RustIndex,
    ) -> bool {
        let key = (here.key(), path.to_vec());
        if let Some(meaning) = self.meanings.get(&key) {
            self.met_other_type |= *meaning == Meaning::Other;
            return *meaning == Meaning::Same;
        }
        let old = self.builds.like(index, names);
        old.restart();
        let read = || {
            let function = old.function_at(self.file, "fmt", self.lines.clone())?;
            let item = function.syntax().ancestors().find_map(ast::Impl::cast)?;
            let target = implementing_type(&item, self.file, DISPLAY, &old)?;
            let asking = old.module_like(here)?;
            old.restart();
            let named = old.type_named(&asking, path);
            Some(match named {
                Some(named) if named == target => Meaning::Same,
                Some(_) => Meaning::Other,
                None if old.is_test_code(&asking) && old.found_nothing() => Meaning::Same,
                None => Meaning::Unread,
            })
        };
        let meaning = read().unwrap_or(Meaning::Unread);
        self.meanings.insert(key, meaning);
        self.met_other_type |= meaning == Meaning::Other;
        meaning == Meaning::Same
    }

    /// Whether `path` as spelled from `test` named the same type before the diff.
    pub(super) fn agrees_on_path(
        &mut self,
        path: &[String],
        test: &TestSummary,
        names: &Rc<Names<'a>>,
        index: &'a RustIndex,
    ) -> bool {
        let Some(first) = path.first() else {
            return false;
        };
        let Some(here) = asking_module(test, first, names) else {
            return false;
        };
        self.named_the_same(path, &here, names, index)
    }

    /// Whether a call gave `target`, noting a call that gave another type.
    fn gave(&mut self, given: Option<Declared>, target: &Declared) -> bool {
        let same = given
            .as_ref()
            .is_some_and(|given| declares_same_type(given, target));
        self.met_other_type |= given.is_some() && !same;
        same
    }

    fn old_display_target(
        &mut self,
        names: &Rc<Names<'a>>,
        index: &'a RustIndex,
    ) -> Option<Declared> {
        let old = self.builds.like(index, names);
        old.restart();
        let function = old.function_at(self.file, "fmt", self.lines.clone())?;
        let item = function.syntax().ancestors().find_map(ast::Impl::cast)?;
        implementing_type(&item, self.file, DISPLAY, &old)
    }

    /// Whether a call that returns the changed type did so before the diff too,
    /// or did not compile.
    pub(super) fn call_returns_same_type(
        &mut self,
        path: &[String],
        test: &TestSummary,
        names: &Rc<Names<'a>>,
        index: &'a RustIndex,
        changed: &Declared,
    ) -> bool {
        let Some(here) = path
            .first()
            .and_then(|first| asking_module(test, first, names))
        else {
            return false;
        };
        let Some(runs) = called_function(path, &here, names, index) else {
            return false;
        };
        let Some(returned) = runs.returned(names) else {
            return false;
        };
        if !declares_same_type(&returned, changed) {
            return false;
        }
        let Some(old_target) = self.old_display_target(names, index) else {
            return false;
        };
        let old = self.builds.like(index, names);
        let Some(old_here) = old.module_like(&here) else {
            return false;
        };
        old.restart();
        let Some(old_runs) = called_function(path, &old_here, &old, index) else {
            return called_nothing(path, &old_here, &old);
        };
        let returned = old_runs.returned(&old);
        self.gave(returned, &old_target)
    }

    /// Whether an error-producing call reached the same error type before, or
    /// did not compile.
    pub(super) fn raised_reaches_same_error(
        &mut self,
        raised: &Raised,
        test: &TestSummary,
        display: &ast::Impl,
        file: &Path,
        names: &Rc<Names<'a>>,
        index: &'a RustIndex,
    ) -> bool {
        match raised {
            Raised::Parse(path) | Raised::Call(path) => {
                let Some(here) = path
                    .first()
                    .and_then(|first| asking_module(test, first, names))
                else {
                    return false;
                };
                let runs = match raised {
                    Raised::Parse(path) => names
                        .type_named(&here, path)
                        .and_then(plain_type)
                        .and_then(|target| standard_from_str(&target, names, index)),
                    Raised::Call(path) => called_function(path, &here, names, index),
                };
                let Some(runs) = runs else {
                    return false;
                };
                let Some(error) = implementing_type(display, file, DISPLAY, names) else {
                    return false;
                };
                if runs.error(names) != Some(error) {
                    return false;
                }
                let Some(old_target) = self.old_display_target(names, index) else {
                    return false;
                };
                let old = self.builds.like(index, names);
                let Some(old_here) = old.module_like(&here) else {
                    return false;
                };
                old.restart();
                let old_runs = match raised {
                    Raised::Parse(path) => old
                        .type_named(&old_here, path)
                        .and_then(plain_type)
                        .and_then(|target| standard_from_str(&target, &old, index)),
                    Raised::Call(path) => called_function(path, &old_here, &old, index),
                };
                let Some(old_runs) = old_runs else {
                    return matches!(raised, Raised::Call(path)
                        if called_nothing(path, &old_here, &old));
                };
                let error = old_runs.error(&old);
                self.gave(error, &old_target)
            }
        }
    }
}
