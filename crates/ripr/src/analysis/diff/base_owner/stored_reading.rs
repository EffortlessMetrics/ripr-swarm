//! One declaring file's reading kept between runs (#11613).
//!
//! What a file adds to [`ModuleDeclarations`] depends on its path and text
//! alone, so an unchanged file need not be parsed again. A reading is stored
//! only when it comes back from its stored form unchanged; anything else, an
//! unreadable file included, is read from source on every run.

use super::{MacroScope, ModuleDeclarations};
use crate::analysis::seam_cache::{
    RepoModuleReadingCache, StoredModuleReading, module_reading_key,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

impl ModuleDeclarations {
    /// [`Self::read_declaring_file`], served from `stored` when it holds the
    /// reading of the same path and text.
    pub(super) fn read_declaring_file_stored(
        stored: &RepoModuleReadingCache,
        file: &Path,
        source: &str,
    ) -> Self {
        let Some(key) = module_reading_key(file, source) else {
            return Self::read_declaring_file(file, source);
        };
        if let Some(entry) = stored.load(&key) {
            return Self::from_stored(entry);
        }
        let reading = Self::read_declaring_file(file, source);
        if let Some(entry) = reading.to_stored() {
            // Best effort: a failed write leaves the next run to parse.
            let _ = stored.store_new(&key, &entry);
        }
        reading
    }

    /// The stored form of a file's reading; `None` when it would lose
    /// something.
    fn to_stored(&self) -> Option<StoredModuleReading> {
        let entry = StoredModuleReading {
            gated: self.gated.clone(),
            gated_names: self.gated_names.clone(),
            gated_files: self.gated_files.clone(),
            declared: self.declared.clone(),
            modules: self.modules.clone(),
            macro_scopes: packages(&self.macro_scopes),
            retargeted: self.retargeted,
            unread_include: self.unread_include,
            sysroot_gated: self.sysroot_gated.clone(),
            sysroot_shadowed: self.sysroot_shadowed,
            retarget_targets: self
                .retarget_targets
                .iter()
                .map(|path| path.to_str().map(str::to_owned))
                .collect::<Option<_>>()?,
            retarget_names: self.retarget_names.clone(),
            retarget_opaque: self.retarget_opaque,
            concat_shadowed: packages(&self.concat_shadowed),
            bare_concat_include: packages(&self.bare_concat_include),
            qualified_concat_include: self.qualified_concat_include,
            binds_sysroot: self.binds_sysroot,
        };
        // Also refuses an unreadable file, and any field added to the reading
        // but not to its stored form.
        (Self::from_stored(entry.clone()) == *self).then_some(entry)
    }

    fn from_stored(entry: StoredModuleReading) -> Self {
        let StoredModuleReading {
            gated,
            gated_names,
            gated_files,
            declared,
            modules,
            macro_scopes,
            retargeted,
            unread_include,
            sysroot_gated,
            sysroot_shadowed,
            retarget_targets,
            retarget_names,
            retarget_opaque,
            concat_shadowed,
            bare_concat_include,
            qualified_concat_include,
            binds_sysroot,
        } = entry;
        Self {
            gated,
            gated_names,
            gated_files,
            declared,
            modules,
            macro_scopes: scopes(macro_scopes),
            retargeted,
            unread_include,
            sysroot_gated,
            sysroot_shadowed,
            retarget_targets: retarget_targets.into_iter().map(PathBuf::from).collect(),
            retarget_names,
            retarget_opaque,
            concat_shadowed: scopes(concat_shadowed),
            bare_concat_include: scopes(bare_concat_include),
            qualified_concat_include,
            binds_sysroot,
            ..Self::default()
        }
    }
}

fn packages(scopes: &BTreeSet<MacroScope>) -> BTreeSet<Option<String>> {
    scopes
        .iter()
        .map(|scope| match scope {
            MacroScope::Workspace => None,
            MacroScope::Package(package) => Some(package.clone()),
        })
        .collect()
}

fn scopes(packages: BTreeSet<Option<String>>) -> BTreeSet<MacroScope> {
    packages
        .into_iter()
        .map(|package| package.map_or(MacroScope::Workspace, MacroScope::Package))
        .collect()
}
