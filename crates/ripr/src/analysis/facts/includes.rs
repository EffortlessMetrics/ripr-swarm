use super::{ResolvedIncludeParent, RustIncludeLimitation, RustIndex};
use crate::analysis::syntax::rust_include_directives;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const MAX_INCLUDE_EDGES: usize = 512;
const MAX_INCLUDE_DEPTH: usize = 32;
const MAX_INCLUDED_FILE_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn resolve_repository_local_includes(root: &Path, index: &mut RustIndex) {
    let mut limitations = Vec::new();
    let mut edges = Vec::new();
    let mut directive_count = 0;
    let mut edge_limit_exceeded = false;
    let canonical_root = std::fs::canonicalize(root).ok();

    let candidates: Vec<(&PathBuf, &str)> = index
        .files
        .iter()
        .filter(|(_, facts)| {
            !facts.used_lexical_fallback && might_contain_include_macro(&facts.source)
        })
        .map(|(parent, facts)| (parent, facts.source.as_ref()))
        .collect();
    // `memoize_many` returns one result per source in input order, so each
    // precomputed entry still matches the BTreeMap file order the serial loop
    // used (#9214).
    // The directive read is a pure function of the source text (the parent
    // path is unused), so the run memo serves files a diff check already
    // resolved in its admission core when the extended main index resolves
    // again; misses still parse on the rayon pool.
    let sources: Vec<&str> = candidates.iter().map(|(_, source)| *source).collect();
    let directives = crate::analysis::syntax::run_memo::memoize_many(
        crate::analysis::syntax::run_memo::Product::IncludeDirectives,
        &sources,
        |source| rust_include_directives(Path::new(""), source, MAX_INCLUDE_EDGES),
    );
    let precomputed: Vec<(PathBuf, Result<Vec<_>, String>)> = candidates
        .iter()
        .map(|(parent, _)| (*parent).clone())
        .zip(directives)
        .collect();

    'files: for (parent, directives) in precomputed {
        let directives = match directives {
            Ok(directives) => directives,
            Err(reason_code) => {
                limitations.push(limitation(&parent, 0, "include!", &reason_code));
                continue;
            }
        };
        for directive in directives {
            directive_count += 1;
            if !include_edge_count_within_limit(directive_count) {
                edge_limit_exceeded = true;
                break 'files;
            }
            if !directive.is_file_level {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_nested_module_context",
                ));
                continue;
            }
            let Some(literal) = directive.literal_path else {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_dynamic_expression",
                ));
                continue;
            };
            let Some(candidate) = repository_relative_target(&parent, &literal) else {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_path_outside_repository",
                ));
                continue;
            };
            let full = root.join(&candidate);
            let canonical_target = match std::fs::canonicalize(&full) {
                Ok(path) => path,
                Err(_) => {
                    limitations.push(limitation(
                        &parent,
                        directive.line,
                        &directive.expression,
                        "rust_include_target_missing",
                    ));
                    continue;
                }
            };
            if canonical_root
                .as_ref()
                .is_none_or(|root| !canonical_target.starts_with(root))
            {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_symlink_escape",
                ));
                continue;
            }
            let Some(target_facts) = index.files.get(&candidate) else {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_target_not_indexed",
                ));
                continue;
            };
            if !included_file_within_size_limit(&target_facts.source) {
                limitations.push(limitation(
                    &parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_file_too_large",
                ));
                continue;
            }
            edges.push((
                candidate,
                parent.clone(),
                directive.line,
                directive.expression,
                directive.requires_test,
            ));
        }
    }

    edges.sort();
    if edge_limit_exceeded {
        limitations.push(limitation(
            Path::new("."),
            0,
            "include!",
            "rust_include_edge_limit_exceeded",
        ));
        index.include_parents.clear();
        // A fresh build starts with no targets; an index extended in place
        // would otherwise keep the set an earlier pass found.
        index.include_targets.clear();
        sort_limitations(&mut limitations);
        index.include_limitations = limitations;
        return;
    }

    let mut parents_by_child: BTreeMap<PathBuf, Vec<(PathBuf, usize, String, bool)>> =
        BTreeMap::new();
    // Preserve physical include discovery independently of whether the
    // contextual role map can choose one parent. A conflict must fail closed
    // for role grants, but it must not erase the fragment's source directory
    // when resolving its own default modules.
    index.include_targets = edges.iter().map(|(child, ..)| child.clone()).collect();
    for (child, parent, line, expression, requires_test) in edges {
        parents_by_child
            .entry(child)
            .or_default()
            .push((parent, line, expression, requires_test));
    }

    let mut parents = BTreeMap::new();
    for (child, owners) in parents_by_child {
        let distinct = owners
            .iter()
            .map(|(parent, _, _, _)| parent)
            .collect::<BTreeSet<_>>();
        // Ambiguous ownership, or one parent whose include invocations
        // disagree on the cfg-test requirement (#3533): neither resolves to
        // one context, so the child keeps its standalone roles.
        let requirements = owners
            .iter()
            .map(|(_, _, _, requires_test)| *requires_test)
            .collect::<BTreeSet<_>>();
        if distinct.len() != 1 {
            for (parent, line, expression, _) in owners {
                limitations.push(limitation(
                    &parent,
                    line,
                    &expression,
                    "rust_include_ambiguous_parent",
                ));
            }
            continue;
        }
        if requirements.len() != 1 {
            for (parent, line, expression, _) in owners {
                limitations.push(limitation(
                    &parent,
                    line,
                    &expression,
                    "rust_include_conflicting_cfg_requirement",
                ));
            }
            continue;
        }
        if let Some((parent, _, _, requires_test)) = owners.into_iter().next() {
            parents.insert(
                child,
                ResolvedIncludeParent {
                    parent,
                    requires_test,
                },
            );
        }
    }

    let unsafe_children = cycle_or_depth_limited_children(&parents);
    for child in &unsafe_children {
        let parent = match parents.get(child) {
            Some(edge) => edge.parent.as_path(),
            None => Path::new("."),
        };
        limitations.push(limitation(
            parent,
            0,
            &format!("include!({})", child.display()),
            "rust_include_cycle_or_depth_limit",
        ));
    }
    parents.retain(|child, _| !unsafe_children.contains(child));

    index.include_parents = parents;
    sort_limitations(&mut limitations);
    index.include_limitations = limitations;
    rebase_function_identities(index);
}

/// The include view the retained files of an index were composed against,
/// captured before the index grows (#12947).
///
/// Include resolution is recomputed over the whole index on every extension,
/// but state derived from the earlier view is not: function identities
/// already rebased onto a compilation unit (a rebase rewrites a `file::`
/// prefix once and cannot be undone), and composed roles, provenance and
/// module-edge claims of retained files that are only withdrawn in part when
/// the view moves. So an extension stands only when every retained file
/// keeps exactly its include parent and its include-target membership, and
/// when the edge limit is not hit (it clears every parent and keeps stale
/// targets, and the budget is shared, so an inert added directive can spend
/// it). Added files then bring only include edges and limitations of their
/// own, and reach the merged resolution unrebased, as in a fresh build. A
/// new limitation that withdraws a withheld file's module-tree claim is
/// refused by the caller's withheld-tests check.
pub(super) struct RetainedIncludeView {
    parents: BTreeMap<PathBuf, ResolvedIncludeParent>,
    targets: BTreeSet<PathBuf>,
}

impl RetainedIncludeView {
    pub(super) fn capture(index: &RustIndex) -> Self {
        Self {
            parents: index.include_parents.clone(),
            targets: index.include_targets.clone(),
        }
    }

    /// Whether `index`, re-resolved after the `added` files joined it,
    /// still shows every retained file the captured view.
    pub(super) fn preserved(&self, index: &RustIndex, added: &BTreeSet<&Path>) -> bool {
        let edge_limit = index
            .include_limitations
            .iter()
            .any(|limitation| limitation.reason_code == "rust_include_edge_limit_exceeded");
        // Before the merge every parent edge had a retained child and a
        // retained parent, so equal retained edges also keep each retained
        // file's whole parent chain, and its compilation unit, unchanged.
        let parents_kept = index
            .include_parents
            .iter()
            .filter(|(child, _)| !added.contains(child.as_path()))
            .eq(self.parents.iter());
        let targets_kept = index
            .include_targets
            .iter()
            .filter(|target| !added.contains(target.as_path()))
            .eq(self.targets.iter());
        !edge_limit && parents_kept && targets_kept
    }
}

/// Whether adding a file with this decoded `source` to an already-indexed
/// workspace can re-parent function identities through an `include!`
/// directive. Only an invocation that can become an edge counts: a
/// parser-backed file-level `include!` with a literal path to a repository
/// file the index already held before the merge (`kept`; an added target
/// reaches the merged resolution unrebased). A mention in a comment or a string
/// never enters the producer the resolution pass reads, and a nested,
/// dynamic, out-of-repository or unindexed-target invocation only records a
/// limitation, so none of them re-parents anything (the same-run reuse used
/// to fall back to a full rebuild for every added file whose bytes merely
/// contained `include!`). A file the parser refuses, or one over the
/// directive budget, reports `true`: its directives are unknown, so the
/// caller fails closed to a fresh build. An inert directive can still spend
/// the shared edge budget; the extension checks that after the merge with [`RetainedIncludeView`]
/// (#12947), so this cheap pre-check only refuses what is sure to re-parent.
pub(super) fn added_file_may_rebase_includes(
    path: &Path,
    source: &str,
    kept: &BTreeSet<&Path>,
) -> bool {
    if !might_contain_include_macro(source) {
        return false;
    }
    let Ok(directives) = rust_include_directives(path, source, MAX_INCLUDE_EDGES) else {
        return true;
    };
    directives.len() > MAX_INCLUDE_EDGES
        || directives.iter().any(|directive| {
            directive.is_file_level
                && directive
                    .literal_path
                    .as_deref()
                    .and_then(|literal| repository_relative_target(path, literal))
                    .is_some_and(|target| kept.contains(target.as_path()))
        })
}

fn might_contain_include_macro(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut offset = 0;
    while let Some(relative) = source[offset..].find("include") {
        let start = offset + relative;
        let end = start + "include".len();
        let has_identifier_prefix = start > 0
            && ((bytes[start - 1].is_ascii_alphanumeric() || !bytes[start - 1].is_ascii())
                || bytes[start - 1] == b'_');
        let has_identifier_suffix = end < bytes.len()
            && ((bytes[end].is_ascii_alphanumeric() || !bytes[end].is_ascii())
                || bytes[end] == b'_');
        if !has_identifier_prefix && !has_identifier_suffix {
            let mut cursor = end;
            loop {
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| byte.is_ascii_whitespace())
                {
                    cursor += 1;
                }
                if bytes.get(cursor..cursor + 2) == Some(b"//") {
                    cursor += 2;
                    while bytes.get(cursor).is_some_and(|byte| *byte != b'\n') {
                        cursor += 1;
                    }
                    continue;
                }
                if bytes.get(cursor..cursor + 2) == Some(b"/*") {
                    cursor += 2;
                    let mut depth = 1usize;
                    while depth > 0 {
                        match bytes.get(cursor..cursor + 2) {
                            Some(b"/*") => {
                                depth += 1;
                                cursor += 2;
                            }
                            Some(b"*/") => {
                                depth -= 1;
                                cursor += 2;
                            }
                            Some(_) => cursor += 1,
                            None => break,
                        }
                    }
                    if depth == 0 {
                        continue;
                    }
                }
                break;
            }
            if bytes.get(cursor) == Some(&b'!') {
                return true;
            }
        }
        offset = end;
    }
    false
}

fn sort_limitations(limitations: &mut Vec<RustIncludeLimitation>) {
    limitations.sort_by(|left, right| {
        left.parent
            .cmp(&right.parent)
            .then(left.line.cmp(&right.line))
            .then(left.reason_code.cmp(&right.reason_code))
            .then(left.expression.cmp(&right.expression))
    });
    limitations.dedup();
}

/// #14116: the repository-relative files an `include!` limitation pastes,
/// when the limitation is a literal path inside the repository: the
/// invocation sits in an inline module (`mod name { include!("literal"); }`),
/// or sits at file level and names a file the index does not hold. Every
/// such invocation on the limitation's line must name a literal path. The
/// limitation itself stands; this only names the files the paste reads,
/// which the index may or may not hold. `None` for every other limitation,
/// a dynamic expression or a path that leaves the repository.
pub(crate) fn literal_include_fragments(
    index: &RustIndex,
    limitation: &RustIncludeLimitation,
) -> Option<Vec<PathBuf>> {
    let file_level = match limitation.reason_code.as_str() {
        "rust_include_nested_module_context" => false,
        "rust_include_target_not_indexed" => true,
        _ => return None,
    };
    let parent = index.files.get(&limitation.parent)?;
    if parent.used_lexical_fallback {
        return None;
    }
    let directives =
        rust_include_directives(&limitation.parent, &parent.source, MAX_INCLUDE_EDGES).ok()?;
    let mut fragments = Vec::new();
    for directive in directives.iter().filter(|directive| {
        directive.is_file_level == file_level && directive.line == limitation.line
    }) {
        let literal = directive.literal_path.as_deref()?;
        fragments.push(repository_relative_target(&limitation.parent, literal)?);
    }
    (!fragments.is_empty()).then_some(fragments)
}

pub(crate) fn repository_relative_target(parent: &Path, literal: &Path) -> Option<PathBuf> {
    if literal.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    if let Some(parent_dir) = parent.parent() {
        normalized.push(parent_dir);
    }
    for component in literal.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!normalized.as_os_str().is_empty()).then_some(normalized)
}

fn included_file_within_size_limit(source: &str) -> bool {
    source.len() <= MAX_INCLUDED_FILE_BYTES
}

fn include_edge_count_within_limit(count: usize) -> bool {
    count <= MAX_INCLUDE_EDGES
}

fn cycle_or_depth_limited_children(
    parents: &BTreeMap<PathBuf, ResolvedIncludeParent>,
) -> BTreeSet<PathBuf> {
    let mut unsafe_children = BTreeSet::new();
    for child in parents.keys() {
        let mut seen = BTreeSet::new();
        let mut cursor = child;
        let mut cycle_detected = false;
        for _ in 0..=MAX_INCLUDE_DEPTH {
            if !seen.insert(cursor.clone()) {
                cycle_detected = true;
                break;
            }
            let Some(parent) = parents.get(cursor).map(|edge| &edge.parent) else {
                break;
            };
            cursor = parent;
        }
        if cycle_detected || seen.len() > MAX_INCLUDE_DEPTH {
            unsafe_children.extend(seen);
        }
    }
    unsafe_children
}

fn rebase_function_identities(index: &mut RustIndex) {
    let ids = index.live_function_ids();
    for id in ids {
        rebase_function_identity(&mut index.function_facts[id], &index.include_parents);
    }
}

fn rebase_function_identity(
    function: &mut super::FunctionFact,
    parents: &BTreeMap<PathBuf, ResolvedIncludeParent>,
) {
    let compilation_unit = compilation_unit_path_from_parents(parents, &function.file);
    if compilation_unit == function.file {
        return;
    }
    // Function identities are composed from the stable `/`-separated
    // path text (`stable_path_text`, #3469 family) while `file` keeps the
    // producing host's separators, so the prefix must be built from the
    // same stable form — on a backslash host the display form never
    // matches and the include rebase silently never fires (Windows-only
    // failure of `rust_include_compilation_unit`, #3631-adjacent).
    let source_prefix = format!("{}::", crate::analysis::stable_path_text(&function.file));
    if let Some(suffix) = function.id.0.strip_prefix(&source_prefix) {
        function.id.0 = format!(
            "{}::{suffix}",
            crate::analysis::stable_path_text(&compilation_unit)
        );
    }
}

pub(crate) fn compilation_unit_path_from_parents(
    parents: &BTreeMap<PathBuf, ResolvedIncludeParent>,
    file: &Path,
) -> PathBuf {
    let mut cursor = file.to_path_buf();
    for _ in 0..MAX_INCLUDE_DEPTH {
        let Some(parent) = parents.get(&cursor).map(|edge| edge.parent.clone()) else {
            break;
        };
        cursor = parent;
    }
    cursor
}

fn limitation(
    parent: &Path,
    line: usize,
    expression: &str,
    reason_code: &str,
) -> RustIncludeLimitation {
    RustIncludeLimitation {
        parent: parent.to_path_buf(),
        line,
        expression: expression.to_string(),
        reason_code: reason_code.to_string(),
    }
}

#[cfg(test)]
mod tests;
