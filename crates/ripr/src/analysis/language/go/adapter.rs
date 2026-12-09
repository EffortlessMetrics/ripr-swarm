use super::{
    GoAdapter,
    parser::Limit,
    role::{self, FileDisposition, FileRoleFact, GoFileRole, RoleLimit, SourceInput},
    workspace,
};
use crate::analysis::{
    AnalysisOptions, cancellation,
    diff::ChangedFile,
    language::{
        LanguageAdapter, LanguageDiffResult, LanguageRepoResult, adapter::RepoFileAccounting,
    },
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::config::OraclePolicy;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const SYNTAX_ONLY: &str = "Go syntax was inspected. Behavioral analysis is unavailable.";

fn syntax_limitation(
    selected: usize,
    declarations: usize,
    label: &str,
) -> Result<Option<AnalysisLimitation>, String> {
    if selected == 0 && declarations == 0 {
        return Ok(None);
    }
    let detail = if declarations == 0 {
        SYNTAX_ONLY.to_owned()
    } else {
        let noun = if declarations == 1 {
            "declaration"
        } else {
            "declarations"
        };
        format!("{SYNTAX_ONLY} Identified {declarations} top-level Go testing {noun}.")
    };
    let row = limitation(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        &detail,
        label,
    )?;
    // A malformed file may contain intact declarations without any completely
    // selected file. The selected-file denominator must remain zero in that case.
    Ok(Some(if selected > 0 {
        row.with_affected_items(selected as u64)?
    } else {
        row
    }))
}

fn context_label(context: Option<&crate::config::GoBuildContext>) -> String {
    use sha2::{Digest, Sha256};
    let Some(context) = context else {
        return String::new();
    };
    let identity = context.identity();
    if identity.len() <= 160 {
        format!(" Build context {identity}.")
    } else {
        // Bound every detail, even for a configuration with 64 long tags.
        format!(
            " Build context {}/{} ({} tags, SHA-256 {:x}).",
            context.goos,
            context.goarch,
            context.tags.len(),
            Sha256::digest(identity.as_bytes())
        )
    }
}

fn limitation(
    kind: AnalysisLimitationKind,
    detail: &str,
    label: &str,
) -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        kind,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectFailure,
            "Review the Go source and any reported input limitations.",
        )?,
    )
    .with_detail(format!("{detail}{label}"))
}

fn file_limitation(
    path: &Path,
    fact: &FileRoleFact,
    label: &str,
) -> Result<AnalysisLimitation, String> {
    use AnalysisLimitationKind::{
        LanguageAdapterUnavailable, LanguageScopeUnsupported, ProducerFailure,
    };
    let (kind, detail) = match &fact.limitation {
        Some(RoleLimit::InvalidSyntax) => (
            LanguageScopeUnsupported,
            "Go source has incomplete or invalid syntax.".to_owned(),
        ),
        Some(RoleLimit::SourceUnavailable) => (
            ProducerFailure,
            "Go source was unavailable as complete UTF-8 workspace input.".to_owned(),
        ),
        Some(RoleLimit::SourceTruncated) => (
            LanguageScopeUnsupported,
            format!(
                "Go source exceeded the {} byte parser limit.",
                super::parser::MAX_BYTES
            ),
        ),
        Some(RoleLimit::Parser(Limit::ParserUnavailable)) => (
            LanguageAdapterUnavailable,
            "The Go parser was unavailable.".to_owned(),
        ),
        Some(RoleLimit::Build(selection)) => {
            (LanguageScopeUnsupported, selection.description().to_owned())
        }
        Some(limit) => (
            LanguageScopeUnsupported,
            format!("Go source could not be selected ({limit:?})."),
        ),
        None => (
            LanguageScopeUnsupported,
            format!("Go file role {:?} was excluded from analysis.", fact.role),
        ),
    };
    let mut row = limitation(kind, &detail, label)?.with_affected_items(1)?;
    // Preserve the count even when the path cannot appear in a portable receipt.
    row.path = path
        .to_str()
        .filter(|p| !p.contains('\\') || cfg!(windows))
        .and_then(|p| crate::analysis_outcome::normalize_portable_analysis_path(p).ok());
    Ok(row)
}

enum Snapshot {
    Roles(BTreeMap<PathBuf, workspace::FileFacts>),
    Limited(AnalysisLimitation),
}

fn snapshot(
    options: &AnalysisOptions,
    context: Option<&crate::config::GoBuildContext>,
    label: &str,
) -> Result<Snapshot, String> {
    cancellation::checkpoint()?;
    if options.git_candidate.is_some() {
        return Ok(Snapshot::Limited(limitation(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            "Go worktree syntax cannot establish the requested immutable Git subject.",
            label,
        )?));
    }
    let observed = workspace::inspect(&options.root, context);
    cancellation::checkpoint()?;
    Ok(match observed {
        Ok(roles) => Snapshot::Roles(roles),
        Err(error) => Snapshot::Limited(limitation(
            AnalysisLimitationKind::ProducerFailure,
            &format!("Go workspace inputs could not be read or resolved: {error:?}."),
            label,
        )?),
    })
}

impl LanguageAdapter for GoAdapter<'_> {
    fn accepts_path(&self, path: &Path) -> bool {
        path.file_name()
            .is_some_and(|name| name.as_encoded_bytes().ends_with(b".go"))
    }

    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        _: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        cancellation::checkpoint()?;
        let paths: BTreeSet<_> = changed_files
            .iter()
            .map(|file| file.path.as_path())
            .filter(|p| self.accepts_path(p))
            .collect();
        let mut result = LanguageDiffResult {
            changed_files: paths.len(),
            ..Default::default()
        };
        if paths.is_empty() {
            return Ok(result);
        }
        let label = context_label(self.0);
        let roles = match snapshot(options, self.0, &label)? {
            Snapshot::Roles(roles) => roles,
            Snapshot::Limited(row) => {
                result.skipped_files = paths.len();
                result
                    .limitations
                    .push(row.with_affected_items(paths.len() as u64)?);
                return Ok(result);
            }
        };
        let mut registered = 0;
        for path in paths {
            cancellation::checkpoint()?;
            let unavailable;
            let fact = match roles.get(path) {
                Some(fact) => {
                    registered += fact.registered_count();
                    &fact.role
                }
                None => {
                    unavailable = role::classify(path, SourceInput::Unavailable, None, || false);
                    &unavailable
                }
            };
            if fact.disposition() != FileDisposition::Selected {
                result.skipped_files += 1;
                result
                    .limitations
                    .push(file_limitation(path, fact, &label)?);
            }
        }
        let selected = result.changed_files - result.skipped_files;
        result
            .limitations
            .extend(syntax_limitation(selected, registered, &label)?);
        Ok(result)
    }

    fn analyze_repo(
        &self,
        options: &AnalysisOptions,
        _: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        let mut result = LanguageRepoResult::default();
        let label = context_label(self.0);
        match snapshot(options, self.0, &label)? {
            Snapshot::Limited(row) => result.limitations.push(row),
            Snapshot::Roles(roles) => {
                let discovered = roles.len();
                let mut registered = 0;
                for (path, file) in roles {
                    registered += file.registered_count();
                    let fact = file.role;
                    cancellation::checkpoint()?;
                    if fact.disposition() != FileDisposition::Selected {
                        result.skipped_files += 1;
                        result
                            .limitations
                            .push(file_limitation(&path, &fact, &label)?);
                    } else if fact.role == GoFileRole::Production {
                        result.production_files += 1;
                    }
                }
                let selected = discovered - result.skipped_files;
                result.file_accounting = RepoFileAccounting {
                    discovered: Some(discovered),
                    selected: Some(selected),
                    skipped: Some(result.skipped_files),
                    omitted: Some(0),
                    first_cap_fired: None,
                };
                result
                    .limitations
                    .extend(syntax_limitation(selected, registered, &label)?);
            }
        }
        Ok(result)
    }
}
