//! Run-time rewrites of a method from another module of its class's import
//! closure (#19982).
//!
//! The scan runs over every method owner of the changed files, so its cost is
//! bound to files, not to classes (#20335): each closure file is parsed and
//! read into [`ClosureFileFacts`] once per run, the file list of a closure is
//! built once per owner file, and each `(owner file, class)` pair is answered
//! from those facts. No parsed tree outlives the read of its file.

use super::super::super::PythonOwner;
use super::super::super::module_constants::visit_statements;
use super::super::super::module_parse::parse_module_shared;
use super::{
    MAX_RUNTIME_CLOSURE_FILES, all_entries, import_bases, is_dunder, module_candidates,
    writes_attribute,
};
use crate::domain::OwnerKind;
use rayon::prelude::*;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// An attribute written somewhere in a file: the attribute's name and every
/// name its object path spells (`pkg.P.at = ..` is `at` over `pkg`, `P`).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct AttributeWrite {
    attr: String,
    path: Vec<String>,
}

/// What the scan reads from one file of an import closure. None of it
/// depends on the class or the method asked about.
struct ClosureFileFacts {
    file: PathBuf,
    /// `(bound, alias)` for each plain `alias = bound`, `alias: T = bound`
    /// and `from m import bound as alias`, at any depth.
    alias_pairs: Vec<(String, String)>,
    writes: Vec<AttributeWrite>,
    /// Whether the text spells `setattr`.
    spells_setattr: bool,
    /// Names the file binds through an import or a plain alias assignment:
    /// each `from m import name`, the last segment of each `import a.b.name`
    /// and the right-hand name of each `x = name`.
    bound_names: BTreeSet<String>,
    /// Workspace files this file's imports name, in statement order.
    expansions: Vec<PathBuf>,
}

/// Facts per file for one run; `None` for a file that cannot be read or
/// parsed as a module.
type FactsMemo = BTreeMap<PathBuf, Option<Rc<ClosureFileFacts>>>;

#[cfg(test)]
thread_local! {
    static CLOSURE_FACT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Files read into closure facts on this thread.
#[cfg(test)]
pub(in crate::analysis::language::python) fn closure_fact_reads() -> usize {
    CLOSURE_FACT_READS.with(std::cell::Cell::get)
}

/// The names an attribute's object path spells: the name it starts at and
/// every attribute it passes through, subscripts looked through.
fn path_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Attribute(attribute) => {
            out.push(attribute.attr.to_string());
            path_names(attribute.value.as_ref(), out);
        }
        Expr::Subscript(subscript) => path_names(subscript.value.as_ref(), out),
        _ => {}
    }
}

fn read_closure_facts<'a>(
    file: &Path,
    read_source: &impl Fn(&Path) -> Option<&'a str>,
) -> Option<ClosureFileFacts> {
    let source = read_source(file)?;
    let parsed = parse_module_shared(file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let body = &module.body;

    let mut alias_pairs: Vec<(String, String)> = Vec::new();
    let mut bound_names: BTreeSet<String> = BTreeSet::new();
    let mut expansions: Vec<PathBuf> = Vec::new();
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Assign(assign) => {
            if let Expr::Name(value) = assign.value.as_ref() {
                bound_names.insert(value.id.to_string());
                for target in &assign.targets {
                    if let Expr::Name(target) = target {
                        alias_pairs.push((value.id.to_string(), target.id.to_string()));
                    }
                }
            }
        }
        Stmt::AnnAssign(assign) => {
            if let Some(Expr::Name(value)) = assign.value.as_deref()
                && let Expr::Name(target) = assign.target.as_ref()
            {
                alias_pairs.push((value.id.to_string(), target.id.to_string()));
            }
        }
        Stmt::Import(import) => {
            for alias in &import.names {
                if let Some(last) = alias.name.rsplit('.').next() {
                    bound_names.insert(last.to_string());
                }
                expansions.extend(module_candidates(
                    &import_bases(file, 0),
                    alias.name.as_str(),
                    None,
                    read_source,
                ));
            }
        }
        Stmt::ImportFrom(import) => {
            let level = import
                .level
                .as_ref()
                .map(rustpython_parser::ast::Int::to_usize)
                .unwrap_or(0);
            let bases = import_bases(file, level);
            let module = import.module.as_deref().unwrap_or("");
            for alias in &import.names {
                bound_names.insert(alias.name.to_string());
                if let Some(asname) = &alias.asname {
                    alias_pairs.push((alias.name.to_string(), asname.to_string()));
                }
                if alias.name.as_str() == "*" {
                    for target in module_candidates(&bases, module, None, read_source) {
                        if let Some(target_source) = read_source(&target)
                            && let Ok(target_parsed) = parse_module_shared(&target, target_source)
                            && let Mod::Module(target_module) = target_parsed.as_ref()
                        {
                            let target_base = target
                                .parent()
                                .map(Path::to_path_buf)
                                .into_iter()
                                .collect::<Vec<_>>();
                            for entry in all_entries(&target_module.body) {
                                expansions.extend(module_candidates(
                                    &target_base,
                                    &entry,
                                    None,
                                    read_source,
                                ));
                            }
                        }
                        expansions.push(target);
                    }
                } else {
                    expansions.extend(module_candidates(&bases, module, None, read_source));
                    expansions.extend(module_candidates(
                        &bases,
                        module,
                        Some(alias.name.as_str()),
                        read_source,
                    ));
                }
            }
        }
        _ => {}
    });

    // `writes_attribute` asks its callback about every written attribute
    // until one is accepted; accepting none lists them all.
    let writes: RefCell<BTreeSet<AttributeWrite>> = RefCell::new(BTreeSet::new());
    writes_attribute(body, &|attribute| {
        let mut path = Vec::new();
        path_names(attribute.value.as_ref(), &mut path);
        writes.borrow_mut().insert(AttributeWrite {
            attr: attribute.attr.to_string(),
            path,
        });
        false
    });

    Some(ClosureFileFacts {
        file: file.to_path_buf(),
        alias_pairs,
        writes: writes.into_inner().into_iter().collect(),
        spells_setattr: source.contains("setattr"),
        bound_names,
        expansions,
    })
}

/// Reads the queued files `memo` does not hold yet, on the workers.
fn read_ahead<'a>(
    queued: &[PathBuf],
    memo: &mut FactsMemo,
    read_source: &(impl Fn(&Path) -> Option<&'a str> + Sync),
) {
    let missing: Vec<&PathBuf> = queued
        .iter()
        .filter(|file| !memo.contains_key(*file))
        .collect();
    let token = crate::analysis::cancellation::current_token();
    let read: Vec<Option<ClosureFileFacts>> = missing
        .par_iter()
        .map(|file| {
            crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                read_closure_facts(file, read_source)
            })
        })
        .collect();
    #[cfg(test)]
    CLOSURE_FACT_READS.with(|count| count.set(count.get() + read.iter().flatten().count()));
    memo.extend(
        missing
            .into_iter()
            .cloned()
            .zip(read.into_iter().map(|facts| facts.map(Rc::new))),
    );
}

/// The import closure of `owner_file`: the file itself, the package
/// `__init__.py` files above it, and every workspace file those files'
/// imports name, to any depth. A star import of a package follows the
/// entries of its `__all__` as submodules. At most
/// [`MAX_RUNTIME_CLOSURE_FILES`] queued files are followed.
fn closure_files<'a>(
    owner_file: &Path,
    memo: &mut FactsMemo,
    read_source: &(impl Fn(&Path) -> Option<&'a str> + Sync),
) -> Vec<Rc<ClosureFileFacts>> {
    let mut queue: Vec<PathBuf> = vec![owner_file.to_path_buf()];
    let mut queued: BTreeSet<PathBuf> = queue.iter().cloned().collect();
    for dir in owner_file.ancestors().skip(1) {
        let init = dir.join("__init__.py");
        if init != owner_file && read_source(&init).is_some() && queued.insert(init.clone()) {
            queue.push(init);
        }
    }
    let mut files: Vec<Rc<ClosureFileFacts>> = Vec::new();
    let mut index = 0;
    while index < MAX_RUNTIME_CLOSURE_FILES {
        let Some(file) = queue.get(index) else {
            break;
        };
        if !memo.contains_key(file) {
            // Every one of these is followed, whatever the files before it add.
            let followed = queue.len().min(MAX_RUNTIME_CLOSURE_FILES);
            read_ahead(&queue[index..followed], memo, read_source);
        }
        let facts = memo.get(file).cloned().flatten();
        index += 1;
        let Some(facts) = facts else {
            continue;
        };
        for candidate in &facts.expansions {
            if queued.insert(candidate.clone()) {
                queue.push(candidate.clone());
            }
        }
        files.push(facts);
    }
    files
}

/// Add to `names` every alias `pairs` binds to one of them, until no new
/// alias appears.
fn extend_with_aliases<'f>(pairs: &'f [(String, String)], names: &mut Vec<&'f str>) {
    loop {
        let before = names.len();
        for (bound, alias) in pairs {
            if names.contains(&bound.as_str()) && !names.contains(&alias.as_str()) {
                names.push(alias.as_str());
            }
        }
        if names.len() == before {
            return;
        }
    }
}

/// What the closure of one `(owner file, class)` pair writes on the class.
#[derive(Default)]
struct ClassRewrites {
    /// A dunder write on the class, or a `setattr` file that binds the class
    /// or an alias of it: every method of the class is blocked.
    any_method: bool,
    /// Attribute names written on the class or an alias of it.
    written: BTreeSet<String>,
}

fn class_rewrites(
    owner_file: &Path,
    class_name: &str,
    files: &[Rc<ClosureFileFacts>],
) -> ClassRewrites {
    // The class's spellings across the closure, each file read in closure
    // order with the spellings found so far.
    let mut aliases: Vec<&str> = vec![class_name];
    for facts in files {
        extend_with_aliases(&facts.alias_pairs, &mut aliases);
    }
    let mut rewrites = ClassRewrites::default();
    for facts in files.iter().filter(|facts| facts.file != owner_file) {
        let mut local_names = aliases.clone();
        extend_with_aliases(&facts.alias_pairs, &mut local_names);
        for write in &facts.writes {
            if !write
                .path
                .iter()
                .any(|name| local_names.contains(&name.as_str()))
            {
                continue;
            }
            if is_dunder(&write.attr) {
                rewrites.any_method = true;
            } else {
                rewrites.written.insert(write.attr.clone());
            }
        }
        if facts.spells_setattr
            && aliases
                .iter()
                .any(|alias| facts.bound_names.contains(*alias))
        {
            rewrites.any_method = true;
        }
        if rewrites.any_method {
            break;
        }
    }
    rewrites
}

/// Fill `repair_blocked_by_runtime_rewrite` for every method owner `in_scope`
/// admits whose class can be replaced from another module of its import closure under
/// a name that module does not spell as the method (#19982): a
/// `setattr(alias, chr(..), ..)` or table-driven write through a re-export
/// alias, or a direct method write in a submodule loaded only through
/// `__all__`. A writer word alone refuses nothing: the file must bind the
/// class or an alias of it, so a base model that only writes its own
/// instance attributes keeps the card. Only the repair-placement filter
/// reads this fact; classification is unchanged. A repair is placed for a
/// changed line's owner alone, so a run passes its changed files as the scope
/// and never follows the imports of the other files (#20592).
pub(in crate::analysis::language::python) fn mark_repair_blocked_by_runtime_rewrite<'a>(
    owners: &mut [PythonOwner],
    in_scope: impl Fn(&Path) -> bool,
    read_source: &(impl Fn(&Path) -> Option<&'a str> + Sync),
) {
    let mut memo: FactsMemo = BTreeMap::new();
    let mut closures: BTreeMap<PathBuf, Vec<Rc<ClosureFileFacts>>> = BTreeMap::new();
    let mut rewrites: BTreeMap<(PathBuf, String), ClassRewrites> = BTreeMap::new();
    for owner in owners.iter_mut() {
        if owner.class_path.is_empty()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            )
            || !in_scope(&owner.file)
        {
            continue;
        }
        let class_name = owner.class_path.rsplit('.').next().unwrap_or_default();
        if class_name.is_empty() {
            continue;
        }
        let key = (owner.file.clone(), class_name.to_string());
        if !rewrites.contains_key(&key) {
            if !closures.contains_key(&owner.file) {
                let files = closure_files(&owner.file, &mut memo, read_source);
                closures.insert(owner.file.clone(), files);
            }
            let files = closures.get(&owner.file).map_or(&[][..], Vec::as_slice);
            let found = class_rewrites(&owner.file, class_name, files);
            rewrites.insert(key.clone(), found);
        }
        if rewrites
            .get(&key)
            .is_some_and(|found| found.any_method || found.written.contains(&owner.name))
        {
            owner.class_facts.repair_blocked_by_runtime_rewrite = true;
        }
    }
}
