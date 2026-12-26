//! Preserve the cause and recovery of a source read failure, including when
//! only an unchanged test was skipped.

use super::{CappedWorkspaceSources, SourceReadFailure};
use crate::analysis::language::python::normalized_path;
use crate::analysis::language::read_limit_disclosure::MAX_READ_LIMIT_SAMPLE_PATHS;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};

const ENCODING_RECOVERY: &str = "Check the affected Python files' source encodings, re-encode them as UTF-8, and update or remove their coding declarations before rerunning the analysis.";
const IO_RECOVERY: &str =
    "Check that the Python source paths are readable regular files, then re-run the analysis.";

impl CappedWorkspaceSources {
    pub(in crate::analysis::language::python) fn read_failure_limitations(
        &self,
        changed: &[String],
    ) -> Result<Vec<AnalysisLimitation>, String> {
        let mut limitations = Vec::new();
        let mut displayed_cookies = 0;
        let mut other_encodings = 0;
        let mut other_io = 0;
        for (file, error) in &self.io_failures {
            let path = normalized_path(file);
            let changed_file = changed.contains(&path);
            let (detail, recovery) = match error {
                SourceReadFailure::Encoding { declared, .. } => {
                    if !changed_file {
                        if declared.is_none() || displayed_cookies == MAX_READ_LIMIT_SAMPLE_PATHS {
                            other_encodings += 1;
                            continue;
                        }
                        displayed_cookies += 1;
                    }
                    (
                        format!("read failed: {}", error.detail()),
                        ENCODING_RECOVERY,
                    )
                }
                SourceReadFailure::Io(message) => {
                    if !changed_file {
                        other_io += 1;
                        continue;
                    }
                    (format!("read failed: {message}"), IO_RECOVERY)
                }
            };
            limitations.push(limitation(1, detail, recovery)?.with_path(path)?);
        }
        // The pipeline omits its generic count once an adapter discloses a
        // limitation. Keep all remaining failures visible with their own cause.
        if other_encodings > 0 {
            limitations.push(limitation(other_encodings, format!(
                "{other_encodings} unchanged Python source file(s) could not be decoded as UTF-8 and are excluded from the evidence."
            ), ENCODING_RECOVERY)?);
        }
        if other_io > 0 {
            limitations.push(limitation(other_io, format!(
                "{other_io} unchanged Python source file(s) could not be read and are excluded from the evidence."
            ), IO_RECOVERY)?);
        }
        Ok(limitations)
    }
}

fn limitation(count: u64, detail: String, recovery: &str) -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::AnalysisPipeline,
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, recovery)?,
    )
    .with_affected_items(count)?
    .with_detail(detail)
}
