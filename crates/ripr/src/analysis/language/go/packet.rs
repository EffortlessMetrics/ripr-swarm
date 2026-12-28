//! The `ripr-go-facts-v1` packet the embedded Go program writes.

use serde::Deserialize;

pub(super) const SCHEMA: &str = "ripr-go-facts-v1";

#[derive(Debug, Deserialize)]
pub(super) struct Packet {
    pub(super) schema: String,
    pub(super) limits: Vec<Limit>,
    pub(super) changes: Vec<Change>,
    /// Files the module compiles in with `//go:embed`, relative to it.
    #[serde(default)]
    pub(super) embedded: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Limit {
    pub(super) file: String,
    /// The changed line, or 0 when the whole file is meant.
    #[serde(default)]
    pub(super) line: usize,
    pub(super) kind: String,
}

/// What the program established about one changed place.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Verdict {
    /// A test reports a failure when the old behavior is put back here.
    Observed,
    /// Tests notice the change, but none uses the exact limit of a comparison.
    BoundaryNotUsed,
    /// Tests reach the place, but old and new agree for every input they use.
    NoInputDiffers,
    /// Tests call the function, but none of their inputs gets to this place.
    NoInputReaches,
    /// Old and new differ for some test input, and no check would notice.
    NotObserved,
    /// No test in the module leads to the function.
    NoTestReaches,
    /// The program could not follow every test that leads here.
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum SiteKind {
    Condition,
    AddedCondition,
    Value,
    AddedStatement,
    Unmodelled,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Change {
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) package: String,
    pub(super) owner: String,
    pub(super) owner_kind: String,
    #[serde(default)]
    pub(super) exported: bool,
    pub(super) kind: SiteKind,
    pub(super) new: String,
    #[serde(default)]
    pub(super) old: String,
    pub(super) verdict: Verdict,
    #[serde(default)]
    pub(super) reason: String,
    pub(super) tests: Vec<TestObservation>,
    pub(super) nearest: Option<TestObservation>,
    pub(super) missing: Option<Missing>,
    #[serde(default)]
    pub(super) returns: Vec<String>,
    #[serde(default)]
    pub(super) value_type: String,
    #[serde(default)]
    pub(super) wording: bool,
    /// Test names already in use in the package, when the program lists them.
    #[serde(default)]
    pub(super) taken_test_names: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TestObservation {
    pub(super) test: String,
    #[serde(default)]
    pub(super) case: String,
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) package_dir: String,
    /// The test was followed into the changed place.
    #[serde(default)]
    pub(super) reaches: bool,
    pub(super) differs: bool,
    pub(super) observes: bool,
    #[serde(default)]
    pub(super) values: String,
    /// The test itself calls the changed function, not only through a helper.
    #[serde(default)]
    pub(super) direct: bool,
    /// The kind of check that fails with the old behavior.
    #[serde(default)]
    pub(super) check: String,
    /// Something the test runs may report a failure.
    #[serde(default)]
    pub(super) asserts: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Missing {
    pub(super) input: String,
    pub(super) effect: String,
}

pub(super) fn parse(bytes: &[u8]) -> Result<Packet, String> {
    let packet: Packet = serde_json::from_slice(bytes)
        .map_err(|error| format!("the Go facts packet could not be read: {error}; rerun, and report a repeat as a ripr bug with this message"))?;
    if packet.schema != SCHEMA {
        return Err(format!(
            "the Go facts packet has schema `{}`; expected `{SCHEMA}`; report this as a ripr bug",
            packet.schema
        ));
    }
    Ok(packet)
}
