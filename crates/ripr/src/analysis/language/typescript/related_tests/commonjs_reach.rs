//! CommonJS bindings on the cross-module caller chain (#20609).
//!
//! `ReExportIndex::cross_module_entries` follows an importer's binding to the
//! standing-in owner through the ES export facts. A CommonJS module records
//! no ES export, so a chain such as
//!
//! ```js
//! // lib/picomatch.js
//! const parse = require('./parse');
//! module.exports = (glob) => parse(glob);
//! ```
//!
//! ended at the `require`. This reader decides the same question from the
//! facts the direct relation already uses: a whole `require()` value is the
//! owner only when RIPR-SPEC-0243 rule 19 proved the function is the module's
//! whole export, and a named binding is the owner only when the module writes
//! that export name once and binds it to the same-named declaration.

use super::*;

impl ReExportIndex {
    /// The modules `import`, written in `importer`, resolves through when it
    /// binds `target` as a CommonJS export; `None` when it does not or when
    /// the binding cannot be decided. Reach only: a chain through it reads
    /// `static_unknown`, like every cross-module chain.
    pub(super) fn commonjs_binding_reaches(
        &self,
        importer: &Path,
        import: &TypeScriptImport,
        target: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<BTreeSet<String>> {
        let imported = import.imported.as_deref()?;
        let target_module = normalized_module_path(&target.file);
        // Two files behind one module path (`parse.js` beside `parse.ts`):
        // which one `require` loads is not decided here.
        if self.ambiguous_modules.contains(&target_module) {
            return None;
        }
        let whole = imported == "default";
        // `import * as x` / a whole `require()` of a module binds the export
        // object, which is callable only as a proved whole export.
        if import.namespace && !whole {
            return None;
        }
        let source_module =
            normalized_relative_import_module(importer, &import.source, alias_map, workspace_root)?;
        let visited: std::cell::RefCell<BTreeSet<String>> =
            std::cell::RefCell::new(BTreeSet::new());
        let record = |module: &str| {
            visited.borrow_mut().insert(module.to_string());
            false
        };
        let lands = if self.canonical_module(&source_module) == target_module {
            record(&target_module);
            self.commonjs_export_is(&target_module, imported, target)
        } else {
            let mut stack = Vec::new();
            match self.resolve_export(&source_module, imported, 0, &mut stack, &record) {
                ExportResolution::Found(module, name) => {
                    module == target_module && self.commonjs_export_is(&module, &name, target)
                }
                ExportResolution::NotFound | ExportResolution::Unknown => false,
            }
        };
        let visited = visited.into_inner();
        // `exports.default = require('./x')` records the export name
        // `default`; `require()` of that module is its export object, not the
        // forwarded value.
        let names_a_default_slot = whole
            && visited.iter().any(|module| {
                self.entries
                    .contains_key(&(module.clone(), "default".to_string()))
            });
        (lands && !names_a_default_slot).then_some(visited)
    }

    /// Whether the CommonJS export `name` of `module`, the target's own
    /// module, is `target`: `default` for the proved whole export, otherwise
    /// an export name the module writes once and does not bind to another
    /// value.
    fn commonjs_export_is(&self, module: &str, name: &str, target: &TypeScriptOwner) -> bool {
        if name == "default" {
            return target.commonjs_whole_function && target.commonjs_default_export;
        }
        name == target.name
            && import_of_owner_name_reaches_declaration(name, target)
            && self
                .commonjs_own_names
                .get(module)
                .is_some_and(|names| names.contains(name))
    }
}
