//! Classified-seam cache body with each distinct related test written once.
//!
//! Full evidence repeats the same related-test records across many seams: on
//! regex, 10,000 seams carry 438,134 related-test entries but only 1,155
//! distinct records, and those repeats were 94% of a 429 MB cache file. The
//! body now stores a `related_tests` table of distinct records and gives each
//! seam the table indices of its tests, in its original order.
//!
//! Decoding hands every seam that names a row the table's one shared record,
//! so a warm run holds each distinct test once in memory as well (#5341).
//!
//! Records are deduplicated by their own serialized JSON, so a decoded seam's
//! related tests serialize exactly as the stored ones did. Field lists are
//! destructured exhaustively: a new `ClassifiedSeam` or `TestGripEvidence`
//! field fails to compile here until the cache body carries it.

use crate::analysis::new_test_target::NewTestTargetAdmission;
use crate::analysis::seam_classification::ClassifiedSeam;
use crate::analysis::seams::{RepoSeam, SeamGripClass, SeamId};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, TestGripEvidence};
use crate::{
    domain::{MissingDiscriminatorFact, StageEvidence, StaticLimitKind, ValueContext},
    value_origins::LocatedValueFact as ValueFact,
};
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    static ROW_KEY_SERIALIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEST_CLASSIFIED_REFERENCE_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static TEST_REFERENCE_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn with_test_classified_reference_limit<T>(limit: usize, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_CLASSIFIED_REFERENCE_LIMIT.with(|current| current.set(self.0));
        }
    }
    let previous = TEST_CLASSIFIED_REFERENCE_LIMIT.with(|current| current.replace(Some(limit)));
    let _reset = Reset(previous);
    f()
}

#[cfg(test)]
pub(super) fn take_test_reference_clones() -> usize {
    TEST_REFERENCE_CLONES.with(std::cell::Cell::take)
}

// Owner attribution is private cache metadata. Public evidence rows feed
// portable repair-card identities and retain their original representation.
#[derive(Serialize, Deserialize)]
struct CachedGrip<T> {
    #[serde(flatten)]
    row: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assertion_targets_non_function: Option<bool>,
}

impl<'a> From<&'a RelatedTestGrip> for CachedGrip<&'a RelatedTestGrip> {
    fn from(row: &'a RelatedTestGrip) -> Self {
        Self {
            row,
            assertion_targets_non_function: row.assertion_targets_non_function,
        }
    }
}

#[derive(Serialize)]
struct TableRef<'a> {
    related_tests: Vec<CachedGrip<&'a RelatedTestGrip>>,
    seams: Vec<SeamRef<'a>>,
}

#[derive(Serialize)]
struct SeamRef<'a> {
    seam: &'a RepoSeam,
    evidence: EvidenceRef<'a>,
    class: &'a SeamGripClass,
}

#[derive(Serialize)]
struct EvidenceRef<'a> {
    seam_id: &'a SeamId,
    related_tests: Vec<u32>,
    reach: &'a StageEvidence,
    activate: &'a StageEvidence,
    propagate: &'a StageEvidence,
    observe: &'a StageEvidence,
    discriminate: &'a StageEvidence,
    #[serde(serialize_with = "serialize_values")]
    observed_values: &'a [ValueFact],
    missing_discriminators: &'a [MissingDiscriminatorFact],
    statically_contradicted_related_tests: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    unresolved_reach_limit: Option<&'a StaticLimitKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_test_target: Option<&'a NewTestTargetAdmission>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    repair_target_spelled_function_names: &'a BTreeMap<PathBuf, BTreeSet<String>>,
}

#[derive(Deserialize)]
struct TableOwned {
    related_tests: Vec<CachedGrip<RelatedTestGrip>>,
    seams: Vec<SeamOwned>,
}

#[derive(Deserialize)]
struct SeamOwned {
    seam: RepoSeam,
    evidence: EvidenceOwned,
    class: SeamGripClass,
}

#[derive(Deserialize)]
struct EvidenceOwned {
    seam_id: SeamId,
    related_tests: Vec<u32>,
    reach: StageEvidence,
    activate: StageEvidence,
    propagate: StageEvidence,
    observe: StageEvidence,
    discriminate: StageEvidence,
    #[serde(deserialize_with = "deserialize_values")]
    observed_values: Vec<ValueFact>,
    missing_discriminators: Vec<MissingDiscriminatorFact>,
    /// No serde default: an entry written before the cache carried this count
    /// must miss rather than decode as a silent zero (#9110).
    statically_contradicted_related_tests: usize,
    #[serde(default)]
    unresolved_reach_limit: Option<StaticLimitKind>,
    #[serde(default)]
    new_test_target: Option<NewTestTargetAdmission>,
    #[serde(default)]
    repair_target_spelled_function_names: BTreeMap<PathBuf, BTreeSet<String>>,
}

/// A cached observed value. [`ValueFact::file`] is `serde(skip)` so check
/// JSON, MCP gap evidence and evidence digests never carry it, but the human
/// renderer prints it and `PartialEq` compares it, so a cache that dropped it
/// would make output and equality depend on cache temperature (#8948). The
/// cache body therefore carries it here, outside the public serde shape.
/// A UTF-8 path is stored as `file`. On Unix a path that is not UTF-8 is
/// stored as its exact bytes in `file_bytes` so a warm fact equals the fresh
/// one; elsewhere it falls back to lossy UTF-8 (documented residual), which
/// still never fails the whole cache write.
#[derive(Serialize)]
struct CachedValueRef<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_bytes: Option<Vec<u8>>,
    line: usize,
    text: &'a str,
    value: &'a str,
    context: &'a ValueContext,
}

#[derive(Deserialize)]
struct CachedValueOwned {
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    file_bytes: Option<Vec<u8>>,
    line: usize,
    text: String,
    value: String,
    context: ValueContext,
}

/// The `file` text: the path itself when UTF-8, lossy only where bytes cannot
/// carry it exactly.
fn cached_path_text(path: &Path) -> Option<String> {
    match path.to_str() {
        Some(text) => Some(text.to_owned()),
        None if cfg!(unix) => None,
        None => Some(path.to_string_lossy().into_owned()),
    }
}

#[cfg(unix)]
fn cached_path_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    path.to_str()
        .is_none()
        .then(|| path.as_os_str().as_bytes().to_vec())
}

#[cfg(not(unix))]
fn cached_path_bytes(_path: &Path) -> Option<Vec<u8>> {
    None
}

#[cfg(unix)]
fn cached_path(file: Option<String>, bytes: Option<Vec<u8>>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    match bytes {
        Some(bytes) => Some(PathBuf::from(std::ffi::OsString::from_vec(bytes))),
        None => file.map(PathBuf::from),
    }
}

#[cfg(not(unix))]
fn cached_path(file: Option<String>, _bytes: Option<Vec<u8>>) -> Option<PathBuf> {
    file.map(PathBuf::from)
}

fn serialize_values<S: Serializer>(values: &[ValueFact], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(values.iter().map(|fact| {
        // Exhaustive: a new `ValueFact` field fails to compile here until the
        // cache body carries it.
        let ValueFact {
            file,
            line,
            text,
            value,
            context,
        } = fact;
        CachedValueRef {
            file: file.as_ref().and_then(|path| cached_path_text(path)),
            file_bytes: file.as_ref().and_then(|path| cached_path_bytes(path)),
            line: *line,
            text,
            value,
            context,
        }
    }))
}

fn deserialize_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ValueFact>, D::Error> {
    let owned = Vec::<CachedValueOwned>::deserialize(deserializer)?;
    Ok(owned
        .into_iter()
        .map(|cached| {
            let CachedValueOwned {
                file,
                file_bytes,
                line,
                text,
                value,
                context,
            } = cached;
            ValueFact {
                file: cached_path(file, file_bytes),
                line,
                text,
                value,
                context,
            }
        })
        .collect())
}

pub(super) fn serialize<S: Serializer>(
    seams: &[ClassifiedSeam],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut related_tests = Vec::new();
    let mut index_of: HashMap<Vec<u8>, u32> = HashMap::new();
    // Decoded table references share an Arc. Reuse their index before
    // serializing a key, so validation work follows distinct rows rather than
    // references times row size. Distinct Arcs still deduplicate by value.
    let mut index_by_row: HashMap<*const RelatedTestGrip, u32> = HashMap::new();
    let mut seam_refs = Vec::with_capacity(seams.len());
    for classified in seams {
        let seam_tests = &classified.evidence.related_tests;
        let mut indices = Vec::with_capacity(seam_tests.len());
        for test in seam_tests {
            let row = Arc::as_ptr(test);
            if let Some(&index) = index_by_row.get(&row) {
                indices.push(index);
                continue;
            }
            #[cfg(test)]
            ROW_KEY_SERIALIZATIONS.with(|count| count.set(count.get() + 1));
            let cached = CachedGrip::from(test.as_ref());
            let key = serde_json::to_vec(&cached).map_err(S::Error::custom)?;
            let next = u32::try_from(related_tests.len()).map_err(S::Error::custom)?;
            let index = *index_of.entry(key).or_insert_with(|| {
                related_tests.push(cached);
                next
            });
            index_by_row.insert(row, index);
            indices.push(index);
        }
        seam_refs.push(seam_ref(classified, indices));
    }
    TableRef {
        related_tests,
        seams: seam_refs,
    }
    .serialize(serializer)
}

fn seam_ref(classified: &ClassifiedSeam, related_tests: Vec<u32>) -> SeamRef<'_> {
    let ClassifiedSeam {
        seam,
        evidence,
        class,
    } = classified;
    let TestGripEvidence {
        seam_id,
        related_tests: _,
        reach,
        unresolved_reach_limit,
        activate,
        propagate,
        observe,
        discriminate,
        observed_values,
        missing_discriminators,
        statically_contradicted_related_tests,
        new_test_target,
        repair_target_spelled_function_names,
    } = evidence;
    SeamRef {
        seam,
        evidence: EvidenceRef {
            seam_id,
            related_tests,
            reach,
            activate,
            propagate,
            observe,
            discriminate,
            observed_values,
            missing_discriminators,
            statically_contradicted_related_tests: *statically_contradicted_related_tests,
            unresolved_reach_limit: unresolved_reach_limit.as_ref(),
            new_test_target: new_test_target.as_ref(),
            repair_target_spelled_function_names,
        },
        class,
    }
}

/// Pretty-printed size of a table body as seams are appended, for shard
/// planning (#5364).
///
/// The planner used to find each shard's end by re-encoding growing prefixes,
/// about a dozen full encodes of the payload. This sizer encodes each seam and
/// each newly tabled test once. It mirrors [`serialize`] under
/// `serde_json::to_writer_pretty` with the body nested two levels deep, as
/// in a cache envelope: both arrays sit at depth 2 and their items at depth
/// 3, so an item adds six bytes of indentation per line break to its
/// standalone pretty size. Callers confirm the result against a real encode.
#[derive(Default)]
pub(super) struct PrettyTableSizer {
    index_of: HashMap<Vec<u8>, u32>,
    tests: usize,
    test_bytes: usize,
    seams: usize,
    seam_bytes: usize,
}

/// A seam measured against a [`PrettyTableSizer`] but not yet added to it.
pub(super) struct MeasuredSeam {
    new_tests: Vec<Vec<u8>>,
    new_test_bytes: usize,
    seam_bytes: usize,
}

const PRETTY_ITEM_INDENT_PER_LINE: usize = 6;

impl PrettyTableSizer {
    /// Bytes the body adds to an envelope whose body is the empty table
    /// (`{"related_tests": [], "seams": []}`).
    pub(super) fn bytes_over_empty(&self) -> usize {
        pretty_array_growth(self.tests, self.test_bytes)
            .saturating_add(pretty_array_growth(self.seams, self.seam_bytes))
    }

    /// [`Self::bytes_over_empty`] once `measured` is added.
    pub(super) fn bytes_over_empty_with(&self, measured: &MeasuredSeam) -> usize {
        pretty_array_growth(
            self.tests.saturating_add(measured.new_tests.len()),
            self.test_bytes.saturating_add(measured.new_test_bytes),
        )
        .saturating_add(pretty_array_growth(
            self.seams.saturating_add(1),
            self.seam_bytes.saturating_add(measured.seam_bytes),
        ))
    }

    pub(super) fn measure(&self, classified: &ClassifiedSeam) -> Result<MeasuredSeam, String> {
        let seam_tests = &classified.evidence.related_tests;
        let mut new_tests: Vec<Vec<u8>> = Vec::new();
        let mut pending: HashMap<Vec<u8>, usize> = HashMap::new();
        let mut new_test_bytes = 0usize;
        let mut indices = Vec::with_capacity(seam_tests.len());
        for test in seam_tests {
            let cached = CachedGrip::from(test.as_ref());
            let key = serde_json::to_vec(&cached).map_err(|err| err.to_string())?;
            let index = match self.index_of.get(&key) {
                Some(index) => *index,
                None => {
                    let offset = match pending.get(&key) {
                        Some(offset) => *offset,
                        None => {
                            new_test_bytes =
                                new_test_bytes.saturating_add(pretty_item_bytes(&cached)?);
                            let offset = new_tests.len();
                            pending.insert(key.clone(), offset);
                            new_tests.push(key);
                            offset
                        }
                    };
                    u32::try_from(self.tests.saturating_add(offset))
                        .map_err(|err| err.to_string())?
                }
            };
            indices.push(index);
        }
        let seam_bytes = pretty_item_bytes(&seam_ref(classified, indices))?;
        Ok(MeasuredSeam {
            new_tests,
            new_test_bytes,
            seam_bytes,
        })
    }

    pub(super) fn add(&mut self, measured: MeasuredSeam) -> Result<(), String> {
        for key in measured.new_tests {
            let index = u32::try_from(self.tests).map_err(|err| err.to_string())?;
            self.index_of.insert(key, index);
            self.tests = self.tests.saturating_add(1);
        }
        self.test_bytes = self.test_bytes.saturating_add(measured.new_test_bytes);
        self.seams = self.seams.saturating_add(1);
        self.seam_bytes = self.seam_bytes.saturating_add(measured.seam_bytes);
        Ok(())
    }
}

/// A pretty array at depth 2 is `[]` when empty, and otherwise `[`, then each
/// item on its own line after six spaces, joined by `,`, then a line holding
/// four spaces and `]`: items plus 8 bytes each plus 6.
fn pretty_array_growth(items: usize, item_bytes: usize) -> usize {
    if items == 0 {
        0
    } else {
        item_bytes
            .saturating_add(items.saturating_mul(8))
            .saturating_add(6)
            .saturating_sub(2)
    }
}

fn pretty_item_bytes<T: Serialize>(value: &T) -> Result<usize, String> {
    struct LineCounter {
        bytes: usize,
        newlines: usize,
    }
    impl std::io::Write for LineCounter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.bytes = self.bytes.saturating_add(buf.len());
            self.newlines = self
                .newlines
                .saturating_add(buf.iter().filter(|&&byte| byte == b'\n').count());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = LineCounter {
        bytes: 0,
        newlines: 0,
    };
    serde_json::to_writer_pretty(&mut counter, value).map_err(|err| err.to_string())?;
    Ok(counter
        .bytes
        .saturating_add(counter.newlines.saturating_mul(PRETTY_ITEM_INDENT_PER_LINE)))
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ClassifiedSeam>, D::Error> {
    expand_table(TableOwned::deserialize(deserializer)?)
}

/// Bound reconstructed Arc slots for each classified entry or shard. The
/// encoded file is read under a byte ceiling; its index vectors are decoded
/// before this check and are outside the Arc-slot bound.
pub(super) fn deserialize_classified<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ClassifiedSeam>, D::Error> {
    let table = TableOwned::deserialize(deserializer)?;
    let limit = classified_reference_limit();
    let mut total = 0usize;
    for seam in &table.seams {
        total = total
            .checked_add(seam.evidence.related_tests.len())
            .filter(|&count| count <= limit)
            .ok_or_else(|| {
                D::Error::custom(format!("related-test reference limit exceeded ({limit})"))
            })?;
    }
    expand_table(table)
}

fn classified_reference_limit_for_ceiling(byte_ceiling: usize) -> usize {
    // At least eight encoded bytes are used per index by the pretty-printed
    // classified-cache writer. This also bounds requested Arc slot bytes by
    // the configured encoded ceiling on platforms with wider pointers.
    byte_ceiling / std::mem::size_of::<Arc<RelatedTestGrip>>().max(8)
}

fn classified_reference_limit() -> usize {
    #[cfg(test)]
    if let Some(limit) = TEST_CLASSIFIED_REFERENCE_LIMIT.with(std::cell::Cell::get) {
        return limit;
    }
    let ceiling = super::classified_seam_cache_encoded_shard_ceiling_bytes()
        .unwrap_or(super::CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
    classified_reference_limit_for_ceiling(ceiling)
}

fn expand_table<E: serde::de::Error>(table: TableOwned) -> Result<Vec<ClassifiedSeam>, E> {
    let TableOwned {
        related_tests: table,
        seams,
    } = table;
    // Older affinity rows cannot distinguish function owners from module-level
    // assertion targets. Recompute only entries whose old rows lack that fact.
    let table = table
        .into_iter()
        .map(|cached| {
            let mut row = cached.row;
            if row.relation_reason == crate::domain::RelationReason::AssertionTargetAffinity
                && cached.assertion_targets_non_function.is_none()
            {
                return Err(E::custom(
                    "cached assertion-target relation lacks owner evidence",
                ));
            }
            row.assertion_targets_non_function = cached.assertion_targets_non_function;
            Ok(Arc::new(row))
        })
        .collect::<Result<Vec<_>, E>>()?;
    let mut classified = Vec::with_capacity(seams.len());
    for SeamOwned {
        seam,
        evidence,
        class,
    } in seams
    {
        let EvidenceOwned {
            seam_id,
            related_tests: indices,
            reach,
            activate,
            propagate,
            observe,
            discriminate,
            observed_values,
            missing_discriminators,
            statically_contradicted_related_tests,
            unresolved_reach_limit,
            new_test_target,
            repair_target_spelled_function_names,
        } = evidence;
        let mut related_tests = Vec::with_capacity(indices.len());
        for index in indices {
            let test = usize::try_from(index)
                .ok()
                .and_then(|index| table.get(index))
                .ok_or_else(|| {
                    E::custom(format!(
                        "related test index {index} outside a table of {}",
                        table.len()
                    ))
                })?;
            #[cfg(test)]
            TEST_REFERENCE_CLONES.with(|count| count.set(count.get().saturating_add(1)));
            related_tests.push(Arc::clone(test));
        }
        classified.push(ClassifiedSeam {
            seam,
            evidence: TestGripEvidence {
                seam_id,
                related_tests,
                reach,
                unresolved_reach_limit,
                activate,
                propagate,
                observe,
                discriminate,
                observed_values,
                missing_discriminators,
                statically_contradicted_related_tests,
                new_test_target,
                repair_target_spelled_function_names,
            },
            class,
        });
    }
    Ok(classified)
}

#[cfg(test)]
pub(super) mod tests;
