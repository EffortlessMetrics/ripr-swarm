//! Producer-owned value locations, separate from the stable four-field DTO.
use crate::domain::{self, Probe, ValueContext};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A [`domain::ValueFact`] plus the file it was read from. The file stays
/// producer-side: it is not serialized and is dropped by
/// [`LocatedValueFact::into_public`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocatedValueFact {
    /// The file the value was read from, or `None` when unknown. Skipped by
    /// serde: never serialized, and `None` after deserializing.
    #[serde(skip)]
    pub file: Option<PathBuf>,
    /// The test source line the value was read from.
    pub line: usize,
    /// Retained source or value-transfer provenance for the value.
    pub text: String,
    /// The value itself, such as `amount = 50`.
    pub value: String,
    /// Where in test source the value was found.
    pub context: ValueContext,
}
impl LocatedValueFact {
    /// Returns the public four-field fact, dropping the file.
    pub fn into_public(self) -> domain::ValueFact {
        domain::ValueFact {
            line: self.line,
            text: self.text,
            value: self.value,
            context: self.context,
        }
    }
}
// A legacy public DTO has no origin; conversion must never invent one.
impl From<domain::ValueFact> for LocatedValueFact {
    fn from(fact: domain::ValueFact) -> Self {
        let domain::ValueFact {
            line,
            text,
            value,
            context,
        } = fact;
        Self {
            file: None,
            line,
            text,
            value,
            context,
        }
    }
}
/// [`domain::ActivationEvidence`] whose observed values keep their files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocatedActivationEvidence {
    /// Source values related tests supply, with their files.
    pub observed_values: Vec<LocatedValueFact>,
    /// Discriminating values or checks no related test was seen to supply.
    pub missing_discriminators: Vec<domain::MissingDiscriminatorFact>,
}
impl LocatedActivationEvidence {
    /// Returns the public evidence, plus each observed value's file in the same
    /// order.
    pub fn into_public(self) -> (domain::ActivationEvidence, Vec<Option<PathBuf>>) {
        let files = self
            .observed_values
            .iter()
            .map(|v| v.file.clone())
            .collect();
        let mut observed_values: Vec<_> = self
            .observed_values
            .into_iter()
            .map(LocatedValueFact::into_public)
            .collect();
        // The map runs in place, so the list keeps the larger facts' whole
        // allocation. A finding keeps this list for the rest of the run, and a
        // large diff holds millions of values (#19968).
        observed_values.shrink_to_fit();
        (
            domain::ActivationEvidence {
                observed_values,
                missing_discriminators: self.missing_discriminators,
            },
            files,
        )
    }
}

/// This run-local context records locations at projection time. A receipt binds
/// the complete probe and the ordered four-field vector, never a short ID or a
/// guessed line/token match. The vector is bound by its length and a SHA-256
/// digest over every field of every value in order rather than a second copy:
/// on ripr-swarm's own check the copies held about 100 MB of the peak heap
/// (#18035). Mutable public reports invalidate changed receipts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValueOrigins(std::collections::BTreeMap<domain::SourceLocation, Vec<OriginReceipt>>);
/// Files for one finding's observed values, bound to its complete probe and
/// ordered value list. Built by [`ValueOrigins::prepare`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginReceipt {
    probe: Probe,
    values: ValuesDigest,
    files: ValueFiles,
}
/// One file per observed value, each distinct path held once. A finding's
/// thousands of values come from a few test files, and a path per value held
/// about 1.7 GB on a 9,300-line diff (#19968). The one-path-per-value list is
/// built only for a receipt somebody reads in full. Paths are told apart by
/// their exact spelling: `Path` equality skips repeated separators, and a
/// value must read back the path it was recorded with.
#[derive(Clone, Debug)]
struct ValueFiles {
    paths: Vec<PathBuf>,
    /// Per value, its path's position in `paths`, or `None` when unknown.
    by_value: Vec<Option<NonZeroPosition>>,
    expanded: OnceLock<Vec<Option<PathBuf>>>,
}
/// A position in [`ValueFiles::paths`] plus one, so `Option` costs no space.
type NonZeroPosition = std::num::NonZeroU32;
impl ValueFiles {
    /// `None` when there are more distinct paths than a position can name.
    fn new(files: Vec<Option<PathBuf>>) -> Option<Self> {
        let mut positions = std::collections::HashMap::<OsString, NonZeroPosition>::new();
        let mut paths = Vec::new();
        let mut by_value = Vec::with_capacity(files.len());
        for file in files {
            let Some(file) = file else {
                by_value.push(None);
                continue;
            };
            let position = match positions.get(file.as_os_str()) {
                Some(position) => *position,
                None => {
                    paths.push(file.clone());
                    let position = NonZeroPosition::new(u32::try_from(paths.len()).ok()?)?;
                    positions.insert(file.into_os_string(), position);
                    position
                }
            };
            by_value.push(Some(position));
        }
        Some(Self {
            paths,
            by_value,
            expanded: OnceLock::new(),
        })
    }
    fn len(&self) -> usize {
        self.by_value.len()
    }
    /// Each value's file, in value order.
    fn iter(&self) -> impl Iterator<Item = Option<&Path>> {
        self.by_value.iter().map(|position| {
            position
                .and_then(|position| self.paths.get(position.get() as usize - 1))
                .map(PathBuf::as_path)
        })
    }
    fn as_slice(&self) -> &[Option<PathBuf>] {
        self.expanded.get_or_init(|| {
            self.iter()
                .map(|file| file.map(Path::to_path_buf))
                .collect()
        })
    }
    fn rebase(&mut self, rebase: impl Fn(&Path) -> PathBuf) {
        for path in &mut self.paths {
            *path = rebase(path);
        }
        self.expanded = OnceLock::new();
    }
}
/// Equal when every value names the same file: a rebase may map two paths to
/// one, and whether the list was read is no part of the value.
impl PartialEq for ValueFiles {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl Eq for ValueFiles {}
/// The identity of an ordered observed-value list: its length and a SHA-256
/// digest over each value's line, text, value and context, every field
/// length-prefixed so no two different lists frame the same bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ValuesDigest {
    len: usize,
    sha256: [u8; 32],
}
impl ValuesDigest {
    fn of(values: &[domain::ValueFact]) -> Self {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let mut field = |bytes: &[u8]| {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        for value in values {
            field(&(value.line as u64).to_le_bytes());
            field(value.text.as_bytes());
            field(value.value.as_bytes());
            // A unit-only enum; `as_str` is its distinct snake_case wire name.
            field(value.context.as_str().as_bytes());
        }
        Self {
            len: values.len(),
            sha256: hasher.finalize().into(),
        }
    }
}
impl ValueOrigins {
    /// Builds a receipt binding `finding`'s probe and observed values to
    /// `files`, one entry per observed value (`None` for an unknown file).
    /// Returns `None` when `files` is empty or its length differs from the
    /// observed values. Call it before acquiring any shared collector lock.
    pub fn prepare(
        finding: &domain::Finding,
        files: Vec<Option<PathBuf>>,
    ) -> Option<OriginReceipt> {
        if files.is_empty() || finding.activation.observed_values.len() != files.len() {
            return None;
        }
        Some(OriginReceipt {
            probe: finding.probe.clone(),
            values: ValuesDigest::of(&finding.activation.observed_values),
            files: ValueFiles::new(files)?,
        })
    }
    /// Adds `receipt`, keeping any receipts already recorded for the same
    /// location.
    pub fn insert_receipt(&mut self, receipt: OriginReceipt) {
        // Location is only a routing bucket. Full probe and ordered facts
        // remain the authority, including when several probes share a line.
        self.0
            .entry(receipt.probe.location.clone())
            .or_default()
            .push(receipt);
    }
    /// Runs [`ValueOrigins::prepare`] and inserts the receipt; does nothing when
    /// `files` is empty or does not hold exactly one entry per observed value.
    pub fn record(&mut self, finding: &domain::Finding, files: Vec<Option<PathBuf>>) {
        if let Some(receipt) = Self::prepare(finding, files) {
            self.insert_receipt(receipt);
        }
    }
    /// Appends every receipt from `other`. Receipts are never overwritten, so
    /// conflicting ones stay ambiguous.
    pub fn extend(&mut self, other: Self) {
        for (location, mut receipts) in other.0 {
            // Append, never overwrite: conflicting receipts remain ambiguous.
            self.0.entry(location).or_default().append(&mut receipts);
        }
    }
    /// Returns the files recorded for `finding`'s observed values, in order.
    /// Returns `None` when no receipt matches its full probe and value list, or
    /// when matching receipts disagree on the files.
    pub fn files(&self, finding: &domain::Finding) -> Option<&[Option<PathBuf>]> {
        self.files_for(&finding.probe, &finding.activation.observed_values)
    }
    /// The first `limit` entries of [`ValueOrigins::files`], under the same
    /// conditions. For a reader that shows only a few of a finding's values:
    /// it does not build the list with a path for every one of them.
    pub fn leading_files(
        &self,
        finding: &domain::Finding,
        limit: usize,
    ) -> Option<Vec<Option<&Path>>> {
        self.matching_files(&finding.probe, &finding.activation.observed_values)
            .map(|files| files.iter().take(limit).collect())
    }
    fn files_for(&self, probe: &Probe, values: &[domain::ValueFact]) -> Option<&[Option<PathBuf>]> {
        self.matching_files(probe, values).map(ValueFiles::as_slice)
    }
    /// The files of the one receipt that matches, or `None` when none does or
    /// when the matching receipts disagree.
    fn matching_files(&self, probe: &Probe, values: &[domain::ValueFact]) -> Option<&ValueFiles> {
        let receipts = self.0.get(&probe.location)?;
        let digest = ValuesDigest::of(values);
        let mut matches = receipts
            .iter()
            .filter(|r| &r.probe == probe && r.values == digest && r.files.len() == values.len());
        let first = matches.next()?;
        if matches.any(|other| other.files != first.files) {
            return None;
        }
        Some(&first.files)
    }
    /// Used only by producer-local contexts while finalizing a known probe.
    pub fn rebind_probe(&mut self, before: &Probe, after: &Probe) {
        let receipts = std::mem::take(&mut self.0).into_values().flatten();
        for mut receipt in receipts {
            if &receipt.probe == before {
                receipt.probe = after.clone();
            }
            self.insert_receipt(receipt);
        }
    }
    /// Rewrites every probe location file and value file through `rebase`.
    pub fn rebase(&mut self, rebase: impl Fn(&Path) -> PathBuf) {
        let receipts = std::mem::take(&mut self.0).into_values().flatten();
        for mut receipt in receipts {
            receipt.probe.location.file = rebase(&receipt.probe.location.file);
            receipt.files.rebase(&rebase);
            self.insert_receipt(receipt);
        }
    }
}

#[cfg(test)]
mod tests;
