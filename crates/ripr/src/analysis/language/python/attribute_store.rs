//! Attribute stores in code that runs around a test (#20401).
//!
//! A `conftest.py` that does `sqlite3.connect = logging_connect` replaces
//! `sqlite3.connect` for every test below it, but it does not replace a
//! function that never calls it. This read records which attributes such code
//! stores, when it substitutes in no other way, so the `mocked_module` limit
//! can ask whether the owner can reach one of them
//! (`unrelated_patch::attribute_stores_miss_owner`).
//!
//! Only `Imported.attr = value` with one target is read. Every store is
//! blanked from the text and the caller's own substitution test runs on the
//! rest, so a form this read does not know keeps the limit.

use super::PythonImport;
use super::expr_full_name;
use super::module_constants::visit_statements;
use rustpython_parser::ast::{Expr, Ranged, Stmt};
use std::path::Path;

/// One `target = value` that replaces an attribute of an imported name.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AttributeStore {
    /// As the file writes it: `sqlite3.connect`.
    pub(super) target: String,
    pub(super) line: usize,
}

impl AttributeStore {
    /// `tests/conftest.py:8`, for a store in `file`.
    pub(super) fn site(&self, file: &Path) -> String {
        format!(
            "{}:{}",
            file.display().to_string().replace('\\', "/"),
            self.line
        )
    }
}

/// The attribute stores among `statements`, and `text` with their targets
/// blanked. `text` starts at the byte `base` of `source`.
pub(super) fn without_attribute_stores(
    source: &str,
    text: &str,
    base: usize,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> (Vec<AttributeStore>, String) {
    let mut stores = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    visit_statements(statements, &mut |stmt| {
        let Stmt::Assign(assign) = stmt else {
            return;
        };
        let [Expr::Attribute(attribute)] = assign.targets.as_slice() else {
            return;
        };
        let Some(target) = expr_full_name(&assign.targets[0]) else {
            return;
        };
        let root = target.split('.').next().unwrap_or_default();
        let start = usize::from(attribute.range().start());
        let end = usize::from(attribute.range().end());
        if !imports.iter().any(|import| import.alias == root) {
            return;
        }
        let (Some(from), Some(to), Some(before)) = (
            start.checked_sub(base),
            end.checked_sub(base),
            source.get(..start),
        ) else {
            return;
        };
        ranges.push((from, to));
        stores.push(AttributeStore {
            line: before.matches('\n').count() + 1,
            target,
        });
    });
    let rest = text
        .char_indices()
        .map(|(index, ch)| {
            let blank = ch != '\n'
                && ranges
                    .iter()
                    .any(|(from, to)| *from <= index && index < *to);
            if blank { ' ' } else { ch }
        })
        .collect();
    (stores, rest)
}
