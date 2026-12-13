//! Heads are advisory metadata on the two accepted outcome snapshot shapes.

use serde_json::Value;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum ReportedHead {
    #[default]
    Absent,
    Commit(String),
    Unusable(String),
}

/// Follow a recognized field path. Missing keys carry no claim. A present
/// non-object parent or a non-SHA leaf makes that field malformed.
fn head_field<'a>(mut value: &'a Value, path: &[&str]) -> Result<Option<&'a str>, ()> {
    for key in path {
        let Some(child) = value.as_object().ok_or(())?.get(*key) else {
            return Ok(None);
        };
        value = child;
    }
    value
        .as_str()
        .map(str::trim)
        .filter(|head| crate::agent::artifact::is_full_sha(head))
        .map(Some)
        .ok_or(())
}

impl ReportedHead {
    pub(super) fn read(value: &Value) -> Self {
        let legacy = head_field(value, &["artifact", "repository", "head"]);
        let check = head_field(value, &["head", "commit"]);
        match (legacy, check) {
            (Ok(None), Ok(None)) => Self::Absent,
            (Ok(Some(head)), Ok(None)) | (Ok(None), Ok(Some(head))) => {
                Self::Commit(head.to_owned())
            }
            (Ok(Some(a)), Ok(Some(b))) if a.eq_ignore_ascii_case(b) => Self::Commit(a.to_owned()),
            (Ok(Some(a)), Ok(Some(b))) => Self::Unusable(format!(
                "conflicting repository heads (artifact.repository.head {a}, head.commit {b})"
            )),
            _ => {
                // Only validated hex strings can enter the disclosure.
                let describe = |field| match field {
                    Ok(Some(head)) => head,
                    Ok(None) => "absent",
                    Err(()) => "malformed",
                };
                Self::Unusable(format!(
                    "malformed repository head (artifact.repository.head {}, head.commit {})",
                    describe(legacy),
                    describe(check)
                ))
            }
        }
    }

    pub(super) fn commit(&self) -> Option<&str> {
        match self {
            Self::Commit(head) => Some(head),
            _ => None,
        }
    }

    fn description(&self) -> &str {
        match self {
            Self::Absent => "no head SHA",
            Self::Commit(head) | Self::Unusable(head) => head,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct OutcomeHeadIdentity {
    pub(super) before: ReportedHead,
    pub(super) after: ReportedHead,
}

impl OutcomeHeadIdentity {
    pub(super) fn head_match(&self) -> Option<bool> {
        Some(
            self.before
                .commit()?
                .eq_ignore_ascii_case(self.after.commit()?),
        )
    }

    pub(super) fn problem_disclosure(&self) -> Option<String> {
        if matches!(self.before, ReportedHead::Unusable(_))
            || matches!(self.after, ReportedHead::Unusable(_))
        {
            Some(format!(
                "Cannot compare repository heads (before: {}, after: {}).",
                self.before.description(),
                self.after.description()
            ))
        } else {
            None
        }
    }

    pub(super) fn disclosure(&self) -> String {
        if let Some(problem) = self.problem_disclosure() {
            return problem;
        }
        match (self.before.commit(), self.after.commit()) {
            (Some(before), Some(after)) if before.eq_ignore_ascii_case(after) => format!(
                "Both snapshots report repository head {before} (the same commit SHA). Repository identity is unverified and the working trees may differ."
            ),
            (Some(before), Some(after)) => format!(
                "The snapshots report different repository heads (before {before}, after {after}), so reported movement may include changes other than the one being measured."
            ),
            _ => "At least one snapshot does not carry a repository head, so this receipt cannot confirm the pair came from the same repository.".to_string(),
        }
    }
}
