//! Which classes of a file may descend from which (#21250).
//!
//! `Client` and `AsyncClient` may define one method name without either
//! overriding the other. The same-class caller relation withholds a method that
//! a subclass may override, so it needs to know that neither is a subclass of
//! the other. Classes are compared by the last segment of their name, and a base
//! that cannot be read leaves the class's ancestry unknown.

use super::module_constants::visit_statements;
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A class of a file, by the last segment of its name, and the names its bases
/// lead to.
pub(super) type Descendant = (String, Arc<Vec<String>>);

/// For each class name of the file (last segment), every name its bases lead to
/// through the file's own classes, or `None` when one of them cannot be read.
/// Classes that share a name share one entry.
pub(super) fn file_class_ancestors(module: &[Stmt]) -> BTreeMap<String, Option<Vec<String>>> {
    let mut file = FileClasses::default();
    visit_statements(module, &mut |statement| file.read(statement));
    file.bases
        .keys()
        .map(|name| (name.clone(), file.ancestors(name)))
        .collect()
}

/// The classes that descend from `class`, in name order.
pub(super) fn descendants_of(
    class: &str,
    ancestors: &BTreeMap<String, Option<Arc<Vec<String>>>>,
) -> Vec<Descendant> {
    ancestors
        .iter()
        .filter(|(name, _)| name.as_str() != class)
        .filter_map(|(name, above)| Some((name.clone(), above.clone()?)))
        .filter(|(_, above)| above.iter().any(|ancestor| ancestor == class))
        .collect()
}

#[derive(Default)]
struct FileClasses {
    /// Class name to the last segment of each base; `None` when one is unread.
    bases: BTreeMap<String, Option<BTreeSet<String>>>,
    /// Local names some import of the file binds.
    imported: BTreeSet<String>,
}

impl FileClasses {
    fn read(&mut self, statement: &Stmt) {
        match statement {
            Stmt::ClassDef(class) => {
                let read = class_bases(class);
                self.bases
                    .entry(class.name.to_string())
                    .and_modify(|known| match (known.as_mut(), &read) {
                        (Some(known), Some(read)) => known.extend(read.iter().cloned()),
                        _ => *known = None,
                    })
                    .or_insert(read);
            }
            Stmt::Import(import) => self.bind(&import.names),
            Stmt::ImportFrom(import) => self.bind(&import.names),
            _ => {}
        }
    }

    fn bind(&mut self, names: &[ast::Alias]) {
        self.imported.extend(names.iter().map(|alias| {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
            bound.split('.').next().unwrap_or(bound).to_string()
        }));
    }

    fn ancestors(&self, name: &str) -> Option<Vec<String>> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut pending = vec![name.to_string()];
        while let Some(next) = pending.pop() {
            for base in self.bases.get(&next)?.as_ref()? {
                // `pkg.Base` is kept as written: its root says where it is
                // from, and its last segment may still name a class here.
                let (root, last) = match base.split_once('.') {
                    Some((root, rest)) => (root, rest.rsplit('.').next().unwrap_or(rest)),
                    None => (base.as_str(), base.as_str()),
                };
                if self.bases.contains_key(last) {
                    if seen.insert(last.to_string()) {
                        pending.push(last.to_string());
                    }
                } else if self.imported.contains(root) || super::call_failure::builtin(root) {
                    // Another module built it before this one's classes
                    // existed, so it descends from none of them.
                    seen.insert(last.to_string());
                } else {
                    // `Base = Client`, a parameter: any class.
                    return None;
                }
            }
        }
        Some(seen.into_iter().collect())
    }
}

/// Each base as a dotted name: `Base`, `pkg.Base`, or `Generic` for
/// `Generic[T]`. A call or a starred base is not read.
fn class_bases(class: &ast::StmtClassDef) -> Option<BTreeSet<String>> {
    class
        .bases
        .iter()
        .map(|base| {
            super::oracles::plain_dotted_name(match base {
                Expr::Subscript(subscript) => &subscript.value,
                _ => base,
            })
        })
        .collect()
}
