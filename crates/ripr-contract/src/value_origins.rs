//! Producer-owned value locations, separate from the stable four-field DTO.
use crate::domain::{self, Probe, ValueContext};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
        (
            domain::ActivationEvidence {
                observed_values: self
                    .observed_values
                    .into_iter()
                    .map(LocatedValueFact::into_public)
                    .collect(),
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
    files: Vec<Option<PathBuf>>,
}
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
            // The context is a closed enum; its serde name is its identity.
            field(
                serde_json::to_string(&value.context)
                    .unwrap_or_else(|_| format!("{:?}", value.context))
                    .as_bytes(),
            );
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
            files,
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
    fn files_for(&self, probe: &Probe, values: &[domain::ValueFact]) -> Option<&[Option<PathBuf>]> {
        let receipts = self.0.get(&probe.location)?;
        let digest = ValuesDigest::of(values);
        let mut matches = receipts.iter().filter(|r| {
            &r.probe == probe && r.values == digest && r.files.len() == values.len()
        });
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
            for file in receipt.files.iter_mut().flatten() {
                *file = rebase(file);
            }
            self.insert_receipt(receipt);
        }
    }
}

#[cfg(test)]
mod tests;
