//! Which parametrize rows build an object of a project class (#23303).
//!
//! pytest reads marks from a `pytest.param(..)` row only. `pk.R(1)` in a row
//! gives an instance of `R`, which carries no mark, however many bases stand
//! between `R` and `object`. A class that may build something else (its own
//! `__new__`, a project metaclass or decorator) may carry the mark when its
//! module names the mark. Any other class, and a name this file does
//! not spell out, is left to the wider read.

use super::{Binding, Reader, joined, project_module, root_name};
use rustpython_parser::ast::{self, Expr, Ranged};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Bases, re-exports and imports followed for one class.
const MAX_STEPS: usize = 32;

/// Project modules opened for the rows of one test file.
const MAX_OPENED: usize = 64;

/// What a call in a row builds, from the best to the worst answer.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Built {
    /// An instance of the class.
    Object,
    /// Not read here.
    Unread,
    /// Perhaps a `pytest.param`.
    MayMark,
}

fn worst(built: impl Iterator<Item = Built>) -> Built {
    built.max().unwrap_or(Built::Object)
}

impl<'a> Reader<'a> {
    /// What calling `func` in a parametrize row builds.
    pub(super) fn built_by(&self, func: &Expr) -> Built {
        match root_name(func) {
            Some(name) if self.bindings.contains_key(name) => self.plain(func, 0),
            _ => Built::Unread,
        }
    }

    fn plain(&self, class: &Expr, steps: usize) -> Built {
        match class {
            Expr::Name(node) => self.plain_name(node.id.as_str(), None, steps),
            // `Base[int]`, `Generic[T]`
            Expr::Subscript(node) => self.plain(&node.value, steps + 1),
            Expr::Attribute(node) => match &*node.value {
                Expr::Name(root) => {
                    self.plain_name(root.id.as_str(), Some(node.attr.as_str()), steps)
                }
                _ => Built::Unread,
            },
            _ => Built::Unread,
        }
    }

    fn plain_name(&self, name: &str, member: Option<&str>, steps: usize) -> Built {
        if steps > MAX_STEPS {
            return Built::Unread;
        }
        let Some(bindings) = self.bindings.get(name) else {
            let builtin = member.is_none()
                && self.stars.is_empty()
                && super::super::call_failure::builtin(name);
            return if builtin {
                Built::Object
            } else {
                Built::Unread
            };
        };
        worst(bindings.iter().map(|binding| match binding {
            Binding::Class(class) if member.is_none() => self.plain_class(class, steps),
            Binding::Import {
                module,
                member: imported,
            } => self.plain_import(module, *imported, member, steps),
            _ => Built::Unread,
        }))
    }

    fn plain_class(&self, class: &ast::StmtClassDef, steps: usize) -> Built {
        let outside = |decorator: &Expr| {
            let decorator = match decorator {
                Expr::Call(call) => &call.func,
                other => other,
            };
            root_name(decorator).is_some_and(|name| self.comes_from_outside(name))
        };
        let own_making = !class.keywords.iter().all(|keyword| outside(&keyword.value))
            || self.source[class.range()].contains("__new__")
            || !class.decorator_list.iter().all(outside);
        if own_making {
            return if self.source.contains(self.keyword) {
                Built::MayMark
            } else {
                Built::Unread
            };
        }
        worst(class.bases.iter().map(|base| self.plain(base, steps + 1)))
    }

    /// Whether every binding of `name` is an import of an installed module
    /// other than pytest, such as `dataclass`.
    fn comes_from_outside(&self, name: &str) -> bool {
        self.bindings.get(name).is_some_and(|bindings| {
            bindings.iter().all(|binding| match binding {
                Binding::Import { module, .. } => self.is_outside(module),
                _ => false,
            })
        })
    }

    fn is_outside(&self, module: &str) -> bool {
        let top = module.split('.').next().unwrap_or_default();
        !matches!(top, "" | "pytest" | "_pytest")
            && project_module(self.root, self.file, module).is_none()
    }

    fn plain_import(
        &self,
        module: &str,
        imported: Option<&str>,
        member: Option<&str>,
        steps: usize,
    ) -> Built {
        if self.is_outside(module) {
            return Built::Object;
        }
        let (module, name) = match (imported, member) {
            (Some(name), None) => (module.to_owned(), name),
            // `from pk import types`, then `types.R`
            (Some(submodule), Some(name)) => (joined(module, submodule), name),
            // `import a.b` binds `a`, which this reader keeps as `a.b`.
            (None, Some(name)) if !module.contains('.') => (module.to_owned(), name),
            _ => return Built::Unread,
        };
        let Some(path) = project_module(self.root, self.file, &module) else {
            return Built::Unread;
        };
        let key = (path.clone(), name.to_owned());
        if let Some(known) = self.objects.borrow().get(&key) {
            return *known;
        }
        // A class that reaches itself is not followed twice.
        self.objects.borrow_mut().insert(key.clone(), Built::Unread);
        let plain = self.plain_in(path, name, steps + 1);
        self.objects.borrow_mut().insert(key, plain);
        plain
    }

    fn plain_in(&self, path: PathBuf, name: &str, steps: usize) -> Built {
        if self.objects.borrow().len() > MAX_OPENED {
            return Built::Unread;
        }
        let Ok(source) = crate::analysis::committed_source::read_text_at(&self.root.join(&path))
        else {
            return Built::Unread;
        };
        if !source.contains(name) {
            return Built::Unread;
        }
        let Ok(ast::Mod::Module(module)) =
            super::super::source_facts::parse_module_result(&path, &source)
        else {
            return Built::Unread;
        };
        let mut reader = Reader {
            root: self.root,
            file: &path,
            keyword: self.keyword,
            partial: self.partial,
            followed: self.followed,
            seen: self.seen,
            objects: self.objects,
            source: &source,
            bindings: BTreeMap::new(),
            stars: Vec::new(),
        };
        reader.bind(&module.body);
        if !reader.bindings.contains_key(name) {
            return Built::Unread;
        }
        reader.plain_name(name, None, steps)
    }
}
