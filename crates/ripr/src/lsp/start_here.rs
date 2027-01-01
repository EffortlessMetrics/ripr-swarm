//! The one finding an editor should point at first (#21212).
//!
//! The choice belongs to `output::human::lead_finding`, which also picks
//! `Start here` for `ripr check`, so the two surfaces cannot name different
//! changes for the same findings. This module only projects it.

use std::path::Path;

use crate::analysis_outcome::AnalysisOutcome;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding};

/// Where the committed snapshot's first finding is. It names a place to look,
/// not a confirmed gap: `class` keeps the static verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StartHere {
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) class: &'static str,
}

impl StartHere {
    /// `None` when no finding is current on the candidate side, or when the
    /// first one already reads as noticed by a test.
    pub(super) fn select(
        root: &Path,
        findings: &[Finding],
        config: &RiprConfig,
        outcome: Option<&AnalysisOutcome>,
    ) -> Option<Self> {
        let candidates = findings.iter().collect::<Vec<_>>();
        let lead = crate::output::human::lead_finding(&candidates, root, config, outcome)?;
        (lead.class != ExposureClass::Exposed).then(|| Self {
            file: crate::analysis::finding_location_text_bare(root, &lead.probe.location.file),
            line: lead.probe.location.line,
            class: lead.class.as_str(),
        })
    }

    pub(super) fn status_payload(&self) -> serde_json::Value {
        serde_json::json!({
            "file": self.file,
            "line": self.line,
            "class": self.class,
        })
    }
}
