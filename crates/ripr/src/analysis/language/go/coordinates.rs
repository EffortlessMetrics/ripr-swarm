//! Validate the sites supplied by a future family producer against the actual
//! expression grammar. This layer chooses no probe family and emits no Probe.
use super::{owners, parser, role::GoFileRole, workspace::owner_project::Snapshot};
use crate::analysis::{
    cancellation,
    diff::ChangedFile,
    probes::{collision_ordinals, collision_rank_key, fingerprint_probe_id, sanitize_path},
    seams::{self, SeamSpan},
    stable_path_text,
};
use crate::domain::{ProbeFamily, ProbeId, SourceCurrentness, SymbolId};
use ripr_contract::cache_integrity::semantic_digest_for_bytes;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
};
use tree_sitter::{Query, QueryCursor, StreamingIterator};

const SCHEMA: &str = "go-coordinates/2:tree-sitter/0.27.1:go-grammar/0.25.0";

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Limit {
    UnavailableOwner,
    StaleSource,
    InvalidSpan,
    InvalidRole,
    Ambiguous,
    Parser(parser::Limit),
}

/// A request is untrusted until its entire range agrees with a parsed
/// expression (or the exact type label of a type-switch case) and exactly
/// one admitted production owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Site {
    pub(super) bytes: Range<usize>,
    pub(super) family: ProbeFamily,
    pub(super) role: String,
}

/// Exact identity is scoped to one side of one snapshot, including the owner
/// and parser generations. The project revision already covers build selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Key {
    schema: &'static str,
    owner_schema: &'static str,
    project_revision: String,
    source_digest: String,
    sites_digest: [u8; 32],
    pub(super) file: PathBuf,
    pub(super) side: SourceCurrentness,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Coordinate {
    pub(super) site: Site,
    pub(super) span: SeamSpan,
    pub(super) owner: SymbolId,
    pub(super) id: ProbeId,
    // Retain the full payload, since a shared eight-hex display ID alone
    // cannot establish equality between different observations.
    digest: [u8; 32],
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Index<'s> {
    pub(super) key: Key,
    pub(super) rows: Vec<Coordinate>,
    source: &'s str,
    starts: Vec<usize>,
}

fn cancelled() -> bool {
    cancellation::checkpoint_typed().is_err()
}

fn type_label(site: &Site) -> bool {
    site.family == ProbeFamily::MatchArm && site.role == "type_case"
}

/// Only a type-switch arm may request the direct type label of a case.
/// Query the grammar's expression supertype, not a list of identifier kinds.
/// A declaration name and an identifier use have the same leaf node kind.
fn expressions(
    source: &str,
    sites: &[Site],
) -> Result<BTreeMap<(usize, usize, bool), usize>, Limit> {
    let tree = parser::bounded_tree(source, cancelled).map_err(Limit::Parser)?;
    let root = tree.root_node();
    if root.has_error() {
        return Err(Limit::InvalidSpan);
    }
    let query = Query::new(
        &tree.language(),
        "(_expression) @site (type_case type: (_) @label)",
    )
    .map_err(|_| Limit::Parser(parser::Limit::ParserUnavailable))?;
    let mut wanted = sites
        .iter()
        .map(|s| ((s.bytes.start, s.bytes.end, type_label(s)), 0))
        .collect::<BTreeMap<_, _>>();
    let mut cursor = QueryCursor::new();
    let mut found = cursor.matches(&query, root, source.as_bytes());
    while let Some(matched) = found.next() {
        if cancelled() {
            return Err(Limit::Parser(parser::Limit::Cancelled));
        }
        for capture in matched.captures() {
            let node = capture.node;
            let label = query.capture_names().get(capture.index as usize) == Some(&"label");
            if let Some(line) = wanted.get_mut(&(node.start_byte(), node.end_byte(), label)) {
                if *line != 0 {
                    return Err(Limit::Ambiguous);
                }
                *line = node.start_position().row + 1;
            }
        }
    }
    if cursor.did_exceed_match_limit() {
        return Err(Limit::Parser(parser::Limit::Regions));
    }
    if wanted.values().any(|line| *line == 0) {
        return Err(Limit::InvalidSpan);
    }
    Ok(wanted)
}

/// Supply the complete site inventory for the established source side before
/// filtering by changed lines. A line hit alone cannot establish deletion,
/// movement or a semantic change. Repeated identical content receives the
/// same source-order ordinal regardless of discovery or hunk order.
pub(super) fn index<'s>(
    snapshot: &Snapshot,
    path: &Path,
    source: &'s str,
    side: SourceCurrentness,
    sites: &[Site],
) -> Result<Index<'s>, Limit> {
    if sites.len() > parser::MAX_REGIONS {
        return Err(Limit::Parser(parser::Limit::Regions));
    }
    let (path, file) = snapshot
        .files
        .get_key_value(path)
        .ok_or(Limit::UnavailableOwner)?;
    let Some(Ok(declarations)) = &file.owners else {
        return Err(Limit::UnavailableOwner);
    };
    if file.role.role != GoFileRole::Production || file.role.limitation.is_some() {
        return Err(Limit::UnavailableOwner);
    }
    if side == SourceCurrentness::UnresolvedSubject
        || snapshot.schema != owners::SCHEMA
        || source.len() > parser::MAX_BYTES
        || declarations.source_digest
            != semantic_digest_for_bytes(owners::SCHEMA, source.as_bytes())
    {
        return Err(Limit::StaleSource);
    }
    if sites.iter().any(|site| site.role.len() > 64) {
        return Err(Limit::InvalidRole);
    }
    let lines = expressions(source, sites)?;
    let starts = seams::build_line_starts(source);
    let mut sites = sites.to_vec();
    fn order(site: &Site) -> (usize, usize, &str, &str) {
        (
            site.bytes.start,
            site.bytes.end,
            site.family.as_str(),
            site.role.as_str(),
        )
    }
    sites.sort_by(|a, b| order(a).cmp(&order(b)));
    if sites.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Limit::Ambiguous);
    }
    let sanitized = sanitize_path(path);
    let portable = stable_path_text(path);
    let mut rows = Vec::new();
    let mut digest = Sha256::new();
    let mut budget = parser::MAX_BYTES;
    for site in sites {
        if cancelled() {
            return Err(Limit::Parser(parser::Limit::Cancelled));
        }
        let bytes = &site.bytes;
        let line = lines
            .get(&(bytes.start, bytes.end, type_label(&site)))
            .ok_or(Limit::InvalidSpan)?;
        let span =
            seams::byte_span_to_lines_with_starts(source, &starts, *line, bytes.start, bytes.end)
                .ok_or(Limit::InvalidSpan)?;
        let mut owners = declarations.rows.iter().filter(|owner| {
            owner.body.bytes.start <= bytes.start && bytes.end <= owner.body.bytes.end
        });
        let owner = SymbolId(owners.next().ok_or(Limit::UnavailableOwner)?.id.to_string());
        if owners.next().is_some() {
            return Err(Limit::Ambiguous);
        }
        if site.role.is_empty()
            || !site
                .role
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        {
            return Err(Limit::InvalidRole);
        }
        budget = budget
            .checked_sub(bytes.len() + owner.0.len() + portable.len() + site.role.len())
            .ok_or(Limit::Parser(parser::Limit::Regions))?;
        // Keep line movement out of the shared content ID (SPEC-0001).
        // Retain the unsanitized path as well: a/b.go and a_b.go can have
        // the same display prefix. Go literal bytes remain significant.
        let text = source.get(bytes.clone()).ok_or(Limit::InvalidSpan)?;
        let normalized = format!("go\0{portable}\0{}\0{}\0{text}", side.as_str(), site.role);
        let id = fingerprint_probe_id(
            "probe",
            &sanitized,
            site.family.as_str(),
            &owner.0,
            &normalized,
            1,
        );
        let rank = collision_rank_key(&id.0, &owner.0, &normalized);
        digest.update((bytes.start as u64).to_be_bytes());
        digest.update((bytes.end as u64).to_be_bytes());
        digest.update(rank);
        rows.push(Coordinate {
            site,
            span,
            owner,
            id,
            digest: rank,
        });
    }
    let ranks = rows
        .iter()
        .map(|row| (row.id.0.as_str(), row.digest))
        .collect::<Vec<_>>();
    let ordinals = collision_ordinals(&ranks);
    for (row, ordinal) in rows.iter_mut().zip(ordinals) {
        if ordinal > 1 {
            row.id.0.push_str(&format!(".{ordinal}"));
        }
    }
    Ok(Index {
        source,
        starts,
        rows,
        key: Key {
            schema: SCHEMA,
            owner_schema: snapshot.schema,
            source_digest: declarations.source_digest.clone(),
            project_revision: snapshot.project_revision.clone(),
            file: path.clone(),
            side,
            sites_digest: digest.finalize().into(),
        },
    })
}

impl Index<'_> {
    /// Diff line numbers and text must agree with the supplied side. A
    /// removal's projected new-side coordinate cannot name old bytes.
    pub(super) fn changed(&self, changed: &ChangedFile) -> Result<Vec<&Coordinate>, Limit> {
        if changed.path != self.key.file {
            return Err(Limit::StaleSource);
        }
        let old = self.key.side.is_base_side();
        let lines = if old {
            &changed.removed_lines
        } else {
            &changed.added_lines
        };
        let mut selected = std::collections::BTreeSet::new();
        for line in lines {
            let i = line.line.checked_sub(1).ok_or(Limit::InvalidSpan)?;
            let start = *self.starts.get(i).ok_or(Limit::InvalidSpan)?;
            let end = self.starts.get(i + 1).copied().unwrap_or(self.source.len());
            let actual = self.source.get(start..end).and_then(|s| s.lines().next());
            if actual != Some(line.text.as_str()) || (!old && line.new_side_line != line.line) {
                return Err(Limit::StaleSource);
            }
            selected.insert(line.line);
        }
        Ok(self
            .rows
            .iter()
            .filter(|row| {
                let end = row.span.end_line - usize::from(row.span.end_column == 1);
                selected.range(row.span.start_line..=end).next().is_some()
            })
            .collect())
    }

    /// Changed bytes can intersect several expressions, including nested ones.
    pub(super) fn intersecting(
        &self,
        key: &Key,
        bytes: Range<usize>,
    ) -> Result<Vec<&Coordinate>, Limit> {
        if *key != self.key {
            return Err(Limit::StaleSource);
        }
        if bytes.is_empty() || self.source.get(bytes.clone()).is_none() {
            return Err(Limit::InvalidSpan);
        }
        Ok(self
            .rows
            .iter()
            .filter(|row| row.site.bytes.start < bytes.end && bytes.start < row.site.bytes.end)
            .collect())
    }

    /// A judged range requires one innermost containing expression (#5336).
    /// Equal spans remain ambiguous. Never fall back to a line or neighbor.
    pub(super) fn containing(
        &self,
        key: &Key,
        bytes: Range<usize>,
    ) -> Result<Option<&Coordinate>, Limit> {
        let mut contained = self.intersecting(key, bytes.clone())?;
        contained
            .retain(|row| row.site.bytes.start <= bytes.start && bytes.end <= row.site.bytes.end);
        let mut best = contained.iter().filter(|row| {
            !contained
                .iter()
                .any(|inner| row.span.strictly_encloses(&inner.span))
        });
        let selected = best.next().copied();
        if best.next().is_some() {
            return Err(Limit::Ambiguous);
        }
        Ok(selected)
    }
}

// Pin the private adapter's on-demand entry points while public Go dispatch
// remains dormant. These signatures never expose parser handles.
type Project =
    for<'s> fn(&Snapshot, &Path, &'s str, SourceCurrentness, &[Site]) -> Result<Index<'s>, Limit>;
type Changed<'s> = for<'i> fn(&'i Index<'s>, &ChangedFile) -> Result<Vec<&'i Coordinate>, Limit>;
type Containing<'s> =
    for<'i> fn(&'i Index<'s>, &Key, Range<usize>) -> Result<Option<&'i Coordinate>, Limit>;
const _: Project = index;
const _: Changed<'_> = Index::changed;
const _: Containing<'_> = Index::containing;

#[cfg(test)]
#[path = "coordinate_tests.rs"]
mod tests;
