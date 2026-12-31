//! Producer-owned non-code resource dependency edges (#5171).

use super::RustIndex;
use super::includes::repository_relative_target;
use crate::analysis::committed_source::{self, CommittedSourceRead};
use crate::analysis::stable_path_text;
use crate::analysis::syntax::ra::{
    EmbedFileScan, EmbedMacroShadows, RustEmbedResourceDirective, RustEmbedResourceMacro,
    rust_embed_file_scan,
};
use crate::analysis::workspace::package_root;
use crate::domain::{
    ResourceAccessKindV1, ResourceCompletenessClassV1, ResourceDependencyEdgeV1, ResourceKindV1,
    ResourcePresenceV1, SymbolId,
};
use sha2::{Digest, Sha256};
use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_RESOURCE_EDGES: usize = 4096;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ResourceDependencyFacts {
    pub(crate) edges: Vec<ResourceDependencyEdgeV1>,
    pub(crate) limitations: Vec<ResourceDependencyLimitation>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResourceDependencyLimitation {
    pub(crate) consumer_file: PathBuf,
    pub(crate) line: usize,
    pub(crate) expression: String,
    pub(crate) reason_code: String,
}

/// Collect resource dependency edges from an indexed Rust workspace snapshot.
pub(crate) fn collect_resource_dependency_edges(
    root: &Path,
    index: &RustIndex,
) -> ResourceDependencyFacts {
    let mut facts = ResourceDependencyFacts::default();
    let canonical_root = std::fs::canonicalize(root).ok();
    let mut edge_count = 0usize;
    let (scans, package_shadows) = scan_embed_files(index);
    let spans = ConsumerSpans::new(index);

    for (parent, file_facts) in &index.files {
        if file_facts.used_lexical_fallback {
            facts.limitations.push(limitation(
                parent,
                0,
                "resource_dependency",
                "rust_resource_lexical_fallback",
            ));
            continue;
        }
        let source = file_facts.source.as_ref();
        if !source.contains("include_str!") && !source.contains("include_bytes!") {
            continue;
        }
        let scope_shadows = package_shadows
            .get(&shadow_scope(parent))
            .copied()
            .unwrap_or_default();
        let Some(scan) = scans.get(parent) else {
            continue;
        };
        let directives = match scan.directives(scope_shadows) {
            Ok(directives) => directives,
            Err(reason_code) => {
                facts.limitations.push(limitation(
                    parent,
                    0,
                    "include_str!/include_bytes!",
                    &reason_code,
                ));
                continue;
            }
        };
        for directive in directives {
            if directive.shadowed {
                facts.limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_resource_macro_shadowed",
                ));
                continue;
            }
            edge_count += 1;
            if edge_count > MAX_RESOURCE_EDGES {
                facts.limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_resource_edge_limit_exceeded",
                ));
                facts.edges.clear();
                return facts;
            }
            let resource_kind = match directive.macro_kind {
                RustEmbedResourceMacro::IncludeStr | RustEmbedResourceMacro::IncludeBytes => {
                    ResourceKindV1::CompileTimeEmbedded
                }
            };
            let Some(ref literal) = directive.literal_path else {
                push_opaque_edge(
                    &spans,
                    &mut facts,
                    parent,
                    &directive,
                    ResourceKindV1::OpaqueOrDynamicResource,
                    "dynamic_or_non_literal_embed_argument",
                );
                continue;
            };
            let Some(candidate) = repository_relative_target(parent, literal) else {
                facts.limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_resource_path_outside_repository",
                ));
                push_opaque_edge(
                    &spans,
                    &mut facts,
                    parent,
                    &directive,
                    ResourceKindV1::OpaqueOrDynamicResource,
                    "path_outside_repository",
                );
                continue;
            };
            let full = root.join(&candidate);
            let canonical_target = match std::fs::canonicalize(&full) {
                Ok(path) => path,
                Err(_) => {
                    facts.limitations.push(limitation(
                        parent,
                        directive.line,
                        &directive.expression,
                        "rust_resource_target_missing",
                    ));
                    continue;
                }
            };
            if canonical_root
                .as_ref()
                .is_none_or(|root| !canonical_target.starts_with(root))
            {
                facts.limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_resource_symlink_escape",
                ));
                push_opaque_edge(
                    &spans,
                    &mut facts,
                    parent,
                    &directive,
                    ResourceKindV1::OpaqueOrDynamicResource,
                    "path_escapes_repository",
                );
                continue;
            }
            let content_identity = content_identity_for_path(root, index, &candidate);
            let consumer_id = spans.consumer_for_line(parent, directive.line);
            let semantic_digest = ResourceDependencyEdgeV1::mint_semantic_digest(
                resource_kind,
                &candidate,
                &consumer_id,
                ResourceAccessKindV1::ExactLiteralRepositoryPath,
                ResourceCompletenessClassV1::Exact,
            );
            facts.edges.push(ResourceDependencyEdgeV1 {
                edge_id: ResourceDependencyEdgeV1::mint_edge_id(&semantic_digest),
                semantic_digest,
                resource_kind,
                resource_path: candidate,
                content_identity,
                consumer_id,
                consumer_file: parent.clone(),
                consumer_line: directive.line,
                access_kind: ResourceAccessKindV1::ExactLiteralRepositoryPath,
                resolution_basis: match directive.macro_kind {
                    RustEmbedResourceMacro::IncludeStr => "include_str_literal".to_string(),
                    RustEmbedResourceMacro::IncludeBytes => "include_bytes_literal".to_string(),
                },
                base_presence: ResourcePresenceV1::Present,
                head_presence: ResourcePresenceV1::Present,
                completeness_class: ResourceCompletenessClassV1::Exact,
                first_unresolved_edge: None,
                limitations: Vec::new(),
                non_claims: vec![
                    "may_depend_only".to_string(),
                    "no_test_adequacy".to_string(),
                ],
            });
        }
    }

    facts.edges.sort_by(|left, right| {
        left.resource_path
            .cmp(&right.resource_path)
            .then(left.consumer_id.0.cmp(&right.consumer_id.0))
            .then(left.consumer_line.cmp(&right.consumer_line))
    });
    facts
}

/// The package a file's macros are visible in. Files outside a conventional
/// package layout form a scope of their own, so only same-file shadows apply.
fn shadow_scope(file: &Path) -> String {
    package_root(file).unwrap_or_else(|| format!("file:{}", stable_path_text(file)))
}

/// Parse each file that mentions an embed macro once, and union the shadows
/// they define or import per package. Module-scoped, `#[macro_use]` and
/// `use`-imported shadows all reduce to this: it fails closed, so a shadow in
/// any file of the package flags every unqualified call in that package.
/// Files the parser could not read still count, by textual mention. The scans
/// are returned so the directive pass reuses the same parse.
fn scan_embed_files(
    index: &RustIndex,
) -> (
    BTreeMap<&PathBuf, EmbedFileScan>,
    BTreeMap<String, EmbedMacroShadows>,
) {
    let mut scans = BTreeMap::new();
    let mut scopes: BTreeMap<String, EmbedMacroShadows> = BTreeMap::new();
    for (path, file_facts) in &index.files {
        let source = file_facts.source.as_ref();
        if !source.contains("include_str") && !source.contains("include_bytes") {
            continue;
        }
        // A pure read of the source text: one diff check finishes the
        // admission core and then the extended main index over the same
        // files, so the run memo serves the second scan.
        let scan = crate::analysis::syntax::run_memo::memoize(
            crate::analysis::syntax::run_memo::Product::EmbedFileScan,
            0,
            source,
            || rust_embed_file_scan(source, MAX_RESOURCE_EDGES),
        );
        scopes
            .entry(shadow_scope(path))
            .or_default()
            .merge(scan.shadows());
        scans.insert(path, scan);
    }
    (scans, scopes)
}

/// Attach producer-owned resource dependency facts to a finished parse tree.
pub(crate) fn attach_resource_dependencies(root: &Path, index: &mut RustIndex) {
    index.resource_dependencies = collect_resource_dependency_edges(root, index);
}

fn content_identity_for_path(root: &Path, index: &RustIndex, path: &Path) -> String {
    if let Some(facts) = index.files.get(path) {
        return format!("source:{}", source_digest(facts.source.as_ref()));
    }
    let digest = match committed_source::lookup(root, path) {
        CommittedSourceRead::Worktree => streamed_file_digest(&root.join(path)),
        CommittedSourceRead::Committed(bytes) => Ok(format!("sha256:{:x}", Sha256::digest(&bytes))),
        // A committed-history diff names a file `HEAD` does not hold.
        CommittedSourceRead::AbsentAtHead => return "source:missing".to_string(),
    };
    match digest {
        Ok(digest) => format!("bytes:{digest}"),
        Err(_) => "source:missing".to_string(),
    }
}

/// SHA-256 of a regular file, streamed so an `include_bytes!` target is
/// never buffered whole. Anything else is refused before `open`: a FIFO
/// named by `include_str!` blocked `ripr check` forever (#18168).
fn streamed_file_digest(path: &Path) -> std::io::Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file",
        ));
    }
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn source_digest(source: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(source.as_bytes()))
}

/// Function spans grouped by file, built on first use so the live function
/// list is walked once per pass instead of once per embed directive.
type FileSpans<'a> = BTreeMap<&'a Path, Vec<(usize, usize, &'a SymbolId)>>;

struct ConsumerSpans<'a> {
    index: &'a RustIndex,
    by_file: OnceCell<FileSpans<'a>>,
    /// Table builds, pinned by a ratchet test (one per pass, not per directive).
    builds: Cell<usize>,
}

impl<'a> ConsumerSpans<'a> {
    fn new(index: &'a RustIndex) -> Self {
        Self {
            index,
            by_file: OnceCell::new(),
            builds: Cell::new(0),
        }
    }

    /// Innermost function containing `line`; among equal starts the later
    /// live function wins. Falls back to a file-scope symbol.
    fn consumer_for_line(&self, file: &Path, line: usize) -> SymbolId {
        let by_file = self.by_file.get_or_init(|| {
            self.builds.set(self.builds.get() + 1);
            let mut grouped = FileSpans::new();
            for id in self.index.live_function_ids() {
                let function = &self.index.function_facts[id];
                grouped.entry(function.file.as_path()).or_default().push((
                    function.start_line,
                    function.end_line,
                    &function.id,
                ));
            }
            grouped
        });
        let mut best: Option<(usize, &SymbolId)> = None;
        for &(start, end, id) in by_file.get(file).map(Vec::as_slice).unwrap_or_default() {
            if line >= start && line <= end && best.is_none_or(|(s, _)| start >= s) {
                best = Some((start, id));
            }
        }
        best.map(|(_, id)| id.clone())
            .unwrap_or_else(|| SymbolId(format!("{}::file_scope", stable_path_text(file))))
    }
}

fn push_opaque_edge(
    spans: &ConsumerSpans<'_>,
    facts: &mut ResourceDependencyFacts,
    parent: &Path,
    directive: &RustEmbedResourceDirective,
    resource_kind: ResourceKindV1,
    reason: &str,
) {
    let placeholder = PathBuf::from(format!(
        "opaque/{}:{}",
        stable_path_text(parent),
        directive.line
    ));
    let consumer_id = spans.consumer_for_line(parent, directive.line);
    let semantic_digest = ResourceDependencyEdgeV1::mint_semantic_digest(
        resource_kind,
        &placeholder,
        &consumer_id,
        ResourceAccessKindV1::DynamicOrUnresolved,
        ResourceCompletenessClassV1::Opaque,
    );
    facts.edges.push(ResourceDependencyEdgeV1 {
        edge_id: ResourceDependencyEdgeV1::mint_edge_id(&semantic_digest),
        semantic_digest,
        resource_kind,
        resource_path: placeholder,
        content_identity: "content:unresolved".to_string(),
        consumer_id,
        consumer_file: parent.to_path_buf(),
        consumer_line: directive.line,
        access_kind: ResourceAccessKindV1::DynamicOrUnresolved,
        resolution_basis: reason.to_string(),
        base_presence: ResourcePresenceV1::Unknown,
        head_presence: ResourcePresenceV1::Unknown,
        completeness_class: ResourceCompletenessClassV1::Opaque,
        first_unresolved_edge: Some(reason.to_string()),
        limitations: vec![reason.to_string()],
        non_claims: vec!["may_depend_only".to_string(), "widen_fallback".to_string()],
    });
}

fn limitation(
    consumer_file: &Path,
    line: usize,
    expression: &str,
    reason_code: &str,
) -> ResourceDependencyLimitation {
    ResourceDependencyLimitation {
        consumer_file: consumer_file.to_path_buf(),
        line,
        expression: expression.to_string(),
        reason_code: reason_code.to_string(),
    }
}

#[cfg(test)]
mod tests;
