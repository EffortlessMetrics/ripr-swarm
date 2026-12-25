//! Admitted SCIP reference-to-definition bindings for relation consumers (#8116).

use super::admission::{AdmittedScipSnapshot, ScipAdmissionError, admit_scip_snapshot};
use super::generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole};
#[cfg(test)]
use prost::Message;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Read-only lookup built from one admitted SCIP index (#8116).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScipReferenceBindings {
    project_root_relative: String,
    /// Definition authority keyed by captured path, name and exact fn-token/body range.
    owner_definition_symbols: BTreeMap<(String, String, usize, usize), Vec<String>>,
    /// Reference occurrences keyed by `(path, line, start_character, end_character)`.
    reference_symbols: BTreeMap<(String, i32, i32, i32), Vec<String>>,
    position_encodings: BTreeMap<String, i32>,
}

impl ScipReferenceBindings {
    pub(crate) fn from_admitted_index<'a>(
        workspace_root: &Path,
        index_path: &Path,
        manifest_path: &Path,
        consumed: &crate::analysis::consumed_source::ConsumedRustSources,
        retained_sources: impl IntoIterator<Item = (&'a Path, &'a str)>,
    ) -> Result<Self, ScipAdmissionError> {
        Self::from_admitted_snapshot(
            admit_scip_snapshot(workspace_root, index_path, manifest_path)?,
            consumed,
            retained_sources,
        )
    }

    fn from_admitted_snapshot<'a>(
        snapshot: AdmittedScipSnapshot,
        consumed: &crate::analysis::consumed_source::ConsumedRustSources,
        retained_sources: impl IntoIterator<Item = (&'a Path, &'a str)>,
    ) -> Result<Self, ScipAdmissionError> {
        let retained_sources = retained_sources.into_iter().collect::<Vec<_>>();
        let (index, project_root_relative) =
            snapshot.into_index_for_consumed_sources(consumed, retained_sources.iter().copied())?;
        let mut bindings = Self::from_index(&project_root_relative, &index);
        let sources = retained_sources.into_iter().collect::<BTreeMap<_, _>>();
        for document in uniquely_keyed_documents(&index) {
            let relative = Path::new(&project_root_relative)
                .join(&document.relative_path)
                .components()
                .filter(|part| !matches!(part, std::path::Component::CurDir))
                .collect::<PathBuf>();
            let Some(source) = sources.get(relative.as_path()) else {
                continue;
            };
            let Some(parsed) = crate::analysis::syntax::parse_clean_source_file(source) else {
                continue;
            };
            let mut functions = BTreeMap::new();
            for function in parsed
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Fn::cast)
            {
                let (Some(name), Some(keyword)) = (function.name(), function.fn_token()) else {
                    continue;
                };
                let name_range = name.syntax().text_range();
                functions.insert(
                    (
                        u32::from(name_range.start()) as usize,
                        u32::from(name_range.end()) as usize,
                    ),
                    (
                        name.text().trim_start_matches("r#").to_string(),
                        u32::from(keyword.text_range().start()) as usize,
                        u32::from(function.syntax().text_range().end()) as usize,
                    ),
                );
            }
            // One line table per document: a per-occurrence scan from the
            // start of the source makes a definition-per-line file quadratic.
            let lines = SourceLines::new(source);
            for occurrence in document
                .occurrences
                .iter()
                .filter(|occurrence| is_definition(occurrence))
            {
                let Some(range) = lines.occurrence_range(occurrence, document.position_encoding)
                else {
                    continue;
                };
                let Some((name, start, end)) = functions.get(&range) else {
                    continue;
                };
                if simple_symbol_name(&occurrence.symbol).as_ref() != Some(name) {
                    continue;
                }
                bindings
                    .owner_definition_symbols
                    .entry((
                        normalize_relative_path(&document.relative_path),
                        name.clone(),
                        *start,
                        *end,
                    ))
                    .or_default()
                    .push(occurrence.symbol.clone());
            }
        }
        Ok(bindings)
    }

    fn from_index(project_root_relative: &str, index: &Index) -> Self {
        let owner_definition_symbols: BTreeMap<(String, String, usize, usize), Vec<String>> =
            BTreeMap::new();
        let mut reference_symbols: BTreeMap<(String, i32, i32, i32), Vec<String>> = BTreeMap::new();
        let mut position_encodings = BTreeMap::new();
        for document in uniquely_keyed_documents(index) {
            let relative_path = normalize_relative_path(&document.relative_path);
            position_encodings.insert(relative_path.clone(), document.position_encoding);
            for occurrence in &document.occurrences {
                if occurrence.symbol.is_empty() {
                    continue;
                }
                let Some((line, start)) = occurrence_start(occurrence) else {
                    continue;
                };
                if is_reference(occurrence) {
                    let end = match occurrence.range.as_slice() {
                        [_, _, end] => *end,
                        [_, _, end_line, end] if *end_line == line => *end,
                        _ => continue,
                    };
                    reference_symbols
                        .entry((relative_path.clone(), line, start, end))
                        .or_default()
                        .push(occurrence.symbol.clone());
                }
            }
        }
        Self {
            project_root_relative: project_root_relative.to_string(),
            owner_definition_symbols,
            reference_symbols,
            position_encodings,
        }
    }

    #[cfg(test)]
    fn from_index_for_call_span_tests(project_root_relative: &str, index: &Index) -> Self {
        let mut bindings = Self::from_index(project_root_relative, index);
        for document in uniquely_keyed_documents(index) {
            for occurrence in document
                .occurrences
                .iter()
                .filter(|occurrence| is_definition(occurrence))
            {
                if let Some(name) = simple_symbol_name(&occurrence.symbol) {
                    bindings
                        .owner_definition_symbols
                        .entry((normalize_relative_path(&document.relative_path), name, 0, 0))
                        .or_default()
                        .push(occurrence.symbol.clone());
                }
            }
        }
        bindings
    }

    /// Whether a bare call to `callee` in `test_file` at `call_line` resolves
    /// through admitted SCIP to the owner's definition symbol.
    #[expect(
        clippy::too_many_arguments,
        reason = "policy:8116-scip-owner-call-site: call-site tuple matches related-test admit inputs"
    )]
    pub(crate) fn call_resolves_to_owner(
        &self,
        workspace_root: &Path,
        test_file: &Path,
        call_line: usize,
        call_source_line: &str,
        callee: &str,
        owner_file: &Path,
        owner_name: &str,
        owner_range: std::ops::Range<usize>,
        same_line_same_name_calls: usize,
    ) -> bool {
        if same_line_same_name_calls != 1 {
            return false;
        }
        let Some(owner_symbol) =
            self.owner_definition_symbol(workspace_root, owner_file, owner_name, owner_range)
        else {
            return false;
        };
        let Some(test_path) = self.relative_path(workspace_root, test_file) else {
            return false;
        };
        let Some(line) = call_line
            .checked_sub(1)
            .and_then(|line| i32::try_from(line).ok())
        else {
            return false;
        };
        let Some((call_start, call_end)) = unique_callee_span(call_source_line, callee) else {
            return false;
        };
        let encoding = self
            .position_encodings
            .get(&test_path)
            .copied()
            .unwrap_or_default();
        // Bounded to this (path, line): the key order makes that one
        // contiguous range, so a lookup never walks unrelated references.
        let mut at_call = self
            .reference_symbols
            .range(
                (test_path.clone(), line, i32::MIN, i32::MIN)
                    ..=(test_path.clone(), line, i32::MAX, i32::MAX),
            )
            .filter(|((_, _, start, end), _)| {
                character_to_byte(call_source_line, *start, encoding) == Some(call_start)
                    && character_to_byte(call_source_line, *end, encoding) == Some(call_end)
            });
        matches!((at_call.next(), at_call.next()), (Some((_, symbols)), None)
            if symbols.len() == 1 && symbols[0] == owner_symbol)
    }

    fn owner_definition_symbol(
        &self,
        workspace_root: &Path,
        owner_file: &Path,
        owner_name: &str,
        owner_range: std::ops::Range<usize>,
    ) -> Option<String> {
        let path = self.relative_path(workspace_root, owner_file)?;
        let symbols = self.owner_definition_symbols.get(&(
            path,
            owner_name.trim_start_matches("r#").to_string(),
            owner_range.start,
            owner_range.end,
        ))?;
        match symbols.len() {
            1 => Some(symbols[0].clone()),
            _ => None,
        }
    }

    fn relative_path(&self, workspace_root: &Path, file: &Path) -> Option<String> {
        let workspace = workspace_root.canonicalize().ok()?;
        let project_root = workspace.join(&self.project_root_relative);
        let relative = if file.is_absolute() {
            // The canonical root can be spelled differently from the root the
            // caller joined this file to: Windows adds a `\\?\` prefix, and a
            // symlinked root resolves elsewhere. Compare both root spellings
            // and leave the file as it was captured.
            file.strip_prefix(&project_root)
                .map(Path::to_path_buf)
                .or_else(|_| {
                    let spelled = std::path::absolute(workspace_root)
                        .unwrap_or_else(|_| workspace_root.to_path_buf())
                        .join(&self.project_root_relative);
                    file.strip_prefix(spelled).map(Path::to_path_buf)
                })
                .ok()?
        } else {
            workspace
                .join(file)
                .strip_prefix(&project_root)
                .ok()?
                .to_path_buf()
        };
        // Binding keys belong to the captured snapshot. Resolving this file
        // again could redirect an old owner to another admitted document.
        // SCIP paths are UTF8; lossy projection cannot identify a raw path.
        let mut normalized = PathBuf::new();
        for component in relative.components() {
            match component {
                std::path::Component::Normal(part) => {
                    if part.to_str()?.contains('\\') {
                        return None;
                    }
                    normalized.push(part);
                }
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }
        Some(normalize_relative_path(normalized.to_str()?))
    }
}

/// Byte offset and terminator-free text of every line of one retained
/// source, split exactly as [`str::lines`] splits it (`\n` and `\r\n` end a
/// line; a lone `\r` stays in its line's text).
struct SourceLines<'a> {
    lines: Vec<(usize, &'a str)>,
}

impl<'a> SourceLines<'a> {
    fn new(source: &'a str) -> Self {
        #[cfg(test)]
        SOURCE_LINE_TABLES_BUILT.with(|built| built.set(built.get() + 1));
        let mut offset = 0;
        let lines = source
            .split_inclusive('\n')
            .map(|raw| {
                let start = offset;
                offset += raw.len();
                let text = raw
                    .strip_suffix('\n')
                    .map_or(raw, |line| line.strip_suffix('\r').unwrap_or(line));
                (start, text)
            })
            .collect();
        Self { lines }
    }

    /// Convert one exact single-line encoded occurrence into retained raw bytes.
    fn occurrence_range(&self, occurrence: &Occurrence, encoding: i32) -> Option<(usize, usize)> {
        let (line, start) = occurrence_start(occurrence)?;
        let end = match occurrence.range.as_slice() {
            [_, _, end] => *end,
            [_, _, end_line, end] if *end_line == line => *end,
            _ => return None,
        };
        let (offset, text) = *self.lines.get(usize::try_from(line).ok()?)?;
        Some((
            offset.checked_add(character_to_byte(text, start, encoding)?)?,
            offset.checked_add(character_to_byte(text, end, encoding)?)?,
        ))
    }
}

#[cfg(test)]
thread_local! {
    /// Line tables built on this thread; the per-document bound is a test subject.
    static SOURCE_LINE_TABLES_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Call facts deliberately deduplicate names on a source line. Re-establish
/// one actual callee token before joining the occurrence, including in macros.
fn unique_callee_span(source_line: &str, callee: &str) -> Option<(usize, usize)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(source_line);
    let mut calls = masked.match_indices(callee).filter_map(|(start, _)| {
        let end = start + callee.len();
        let before = masked[..start].chars().next_back();
        if before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            || !is_call_suffix(masked[end..].trim_start())
        {
            return None;
        }
        Some((start, end))
    });
    match (calls.next(), calls.next()) {
        (Some(span), None) => Some(span),
        _ => None,
    }
}

/// Whether the text after a callee name starts a call: an argument list, or
/// type arguments (`score::<u32>(3)`). A bare `score::<u32>` pointer counts
/// too, which can only make a line ambiguous and so withhold the binding.
fn is_call_suffix(suffix: &str) -> bool {
    suffix.starts_with('(')
        || suffix
            .strip_prefix("::")
            .is_some_and(|generics| generics.trim_start().starts_with('<'))
}

fn character_to_byte(line: &str, character: i32, encoding: i32) -> Option<usize> {
    let character = usize::try_from(character).ok()?;
    match PositionEncoding::try_from(encoding).ok()? {
        PositionEncoding::Utf8CodeUnitOffsetFromLineStart => {
            line.is_char_boundary(character).then_some(character)
        }
        PositionEncoding::Utf16CodeUnitOffsetFromLineStart
        | PositionEncoding::Utf32CodeUnitOffsetFromLineStart => {
            let mut units = 0;
            for (offset, ch) in line.char_indices() {
                if units == character {
                    return Some(offset);
                }
                units += if encoding == PositionEncoding::Utf16CodeUnitOffsetFromLineStart as i32 {
                    ch.len_utf16()
                } else {
                    1
                };
            }
            (units == character).then_some(line.len())
        }
        PositionEncoding::UnspecifiedPositionEncoding => None,
    }
}

fn normalize_relative_path(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// The documents that own their binding key. Admission compares raw spellings,
/// so `test.rs` and `./test.rs` can both be admitted. Their ranges may use
/// different position encodings, and neither can be preferred, so documents
/// that share a key supply no authority.
fn uniquely_keyed_documents(index: &Index) -> impl Iterator<Item = &Document> {
    let mut seen = BTreeSet::new();
    let shared = index
        .documents
        .iter()
        .map(|document| normalize_relative_path(&document.relative_path))
        .filter(|key| !seen.insert(key.clone()))
        .collect::<BTreeSet<_>>();
    index
        .documents
        .iter()
        .filter(move |document| !shared.contains(&normalize_relative_path(&document.relative_path)))
}

fn occurrence_start(occurrence: &Occurrence) -> Option<(i32, i32)> {
    match occurrence.range.len() {
        3 => Some((occurrence.range[0], occurrence.range[1])),
        4 => Some((occurrence.range[0], occurrence.range[1])),
        _ => None,
    }
}

fn is_definition(occurrence: &Occurrence) -> bool {
    occurrence.symbol_roles & (SymbolRole::Definition as i32) != 0
}

fn is_reference(occurrence: &Occurrence) -> bool {
    let roles = occurrence.symbol_roles;
    roles & (SymbolRole::Definition as i32) == 0
        && (roles == 0 || roles & (SymbolRole::ReadAccess as i32) != 0)
}

fn simple_symbol_name(symbol: &str) -> Option<String> {
    let descriptor = symbol.split(' ').next_back()?.trim_end_matches('#');
    let scoped = descriptor
        .rsplit('/')
        .next()
        .unwrap_or(descriptor)
        .rsplit('#')
        .next()
        .unwrap_or(descriptor);
    let name = scoped
        .strip_suffix("().")
        .or_else(|| scoped.strip_suffix("()"))
        .or_else(|| scoped.strip_suffix('.'))
        .unwrap_or(scoped);
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

#[cfg(test)]
mod tests;
