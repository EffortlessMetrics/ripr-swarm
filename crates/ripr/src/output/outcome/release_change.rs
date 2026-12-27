//! Says when the two compared snapshots come from different ripr releases.
//!
//! A new release can classify the same source differently, so a pair that
//! spans an upgrade shows movement no test change caused.

use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SnapshotRelease<'a> {
    /// `artifact.producer.version`. ripr 0.10 and `ripr pilot` record none.
    version: Option<&'a str>,
    /// The repo-exposure format number. Check output keeps one number across
    /// releases, so it carries no signal there.
    format: Option<&'a str>,
}

impl<'a> SnapshotRelease<'a> {
    fn read(value: &'a Value) -> Self {
        let text = |value: Option<&'a Value>| {
            value
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        Self {
            version: text(value.pointer("/artifact/producer/version")),
            format: value
                .get("seams")
                .and_then(|_| text(value.get("schema_version"))),
        }
    }

    fn describe(self) -> String {
        match (self.version, self.format) {
            (Some(version), Some(format)) => {
                format!("ripr {}, format {}", printable(version), printable(format))
            }
            (Some(version), None) => format!("ripr {}", printable(version)),
            (None, Some(format)) => format!("no ripr version, format {}", printable(format)),
            (None, None) => "no ripr version".to_string(),
        }
    }
}

/// Snapshot text reaches stderr, so only a short version-shaped value is
/// repeated. Anything else could pass for ripr's own output.
fn printable(value: &str) -> &str {
    let version_shaped = value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-'));
    if version_shaped {
        value
    } else {
        "(unreadable)"
    }
}

/// `None` unless the snapshots themselves show different releases: two
/// recorded versions that differ, or two repo-exposure format numbers that
/// differ. A version missing on one side alone is not a difference, because
/// `ripr pilot` never records one.
pub(super) fn release_change(before: &Value, after: &Value) -> Option<String> {
    let before = SnapshotRelease::read(before);
    let after = SnapshotRelease::read(after);
    let differ = |before: Option<&str>, after: Option<&str>| {
        before
            .zip(after)
            .is_some_and(|(before, after)| before != after)
    };
    (differ(before.version, after.version) || differ(before.format, after.format)).then(|| {
        format!(
            "The snapshots were written by different ripr releases (before: {}; after: {}), so movement here may come from the ripr change and not from a test change. Take both snapshots with the same ripr.",
            before.describe(),
            after.describe()
        )
    })
}
