//! Language routes for code that pilot's Rust seam scan does not rank.
//!
//! `ripr pilot` ranks Rust repo seams. A repository whose changed code is
//! TypeScript, JavaScript, Python or Perl produces no Rust seams, and without
//! this model the pilot reported "complete" with no recommendation, which read
//! as a clean result that pilot never computed (#3906).
//!
//! The decision is made once here, from the workspace's preview-language file
//! discovery and the effective language config; the pilot renderers only
//! display it. Wording is reused from its existing owners: the
//! `typescript_diff_first` guidance from the repo-exposure renderer and the
//! unavailable-adapter notice from [`LanguageId`].
//!
//! #5205: when Rust itself is disabled in `[languages] enabled`, pilot's
//! Rust-only scan ranks nothing. That exclusion is a scope fact, not a route
//! elsewhere, so it travels as `rust_excluded_file_count` and renders in all
//! three surfaces; `None` keeps default-scope output byte-identical.

use crate::agent::loop_commands::{bound_root_path, root_path_display, shell_arg};
use crate::domain::LanguageId;
use crate::output::repo_exposure::{PythonRepoExposureGuidance, TsFullRepoGuidance};
use std::path::{Path, PathBuf};

/// Languages pilot routes elsewhere, in stable display order.
const ROUTED_LANGUAGE_ORDER: &[LanguageId] = &[
    LanguageId::TypeScript,
    LanguageId::JavaScript,
    LanguageId::Python,
    LanguageId::Perl,
];

/// Remedy when Rust files exist but Rust is not enabled (#5205). Shared by
/// the terminal, Markdown, and JSON renderers so the three surfaces cannot
/// disagree. `ripr check` is deliberately not the remedy: it honors the same
/// config, so routing there would loop.
pub(crate) const RUST_EXCLUDED_GUIDANCE: &str =
    "add \"rust\" to [languages] enabled in ripr.toml and rerun pilot to rank Rust seams";

/// Whether the language routes change what the pilot's result means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PilotLanguageRoutesState {
    /// No TypeScript, JavaScript, Python or Perl files were found.
    NotDetected,
    /// Rust seams exist, so the pilot ranking stands. Other languages are
    /// supplementary scope disclosure: they do not replace the Rust repair
    /// route, but human output must not omit them or claim whole-repo coverage.
    Supplementary,
    /// Pilot's Rust seam scan produced no seams. An empty ranking says
    /// nothing about these languages, so the human output names each route.
    Required,
    /// No Rust seams and no routed language, but source in languages no ripr
    /// adapter reads (Go, Java, C, ...). The human output names them so the
    /// empty ranking reads as a non-claim, not a clean result.
    UnanalyzedOnly,
}

impl PilotLanguageRoutesState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            PilotLanguageRoutesState::NotDetected => "not_detected",
            PilotLanguageRoutesState::Supplementary => "supplementary",
            PilotLanguageRoutesState::Required => "required",
            PilotLanguageRoutesState::UnanalyzedOnly => "unanalyzed_only",
        }
    }
}

/// One language pilot did not rank, and where the user should go instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PilotLanguageRoute {
    pub(crate) language: LanguageId,
    pub(crate) file_count: usize,
    /// The adapter is compiled into this binary.
    pub(crate) available: bool,
    /// The adapter is compiled in and listed in the effective
    /// `[languages] enabled` config.
    pub(crate) enabled: bool,
    /// The diff-first `ripr check` command that analyzes this language, or
    /// `None` when this binary cannot analyze it.
    pub(crate) command: Option<String>,
    /// Stable category of the reused guidance, when one applies.
    pub(crate) guidance_category: Option<&'static str>,
    /// Reused guidance text: the `typescript_diff_first` repair route for
    /// TypeScript/JavaScript, the `python_diff_first` repair route for Python,
    /// or the unavailable-adapter notice.
    pub(crate) guidance: Option<String>,
    /// `ripr check` cannot run at this root (not a Git work tree, or a bare
    /// repository), so no check command is offered and `guidance` carries the
    /// route that works instead (#15297).
    pub(crate) blocked_by_work_tree: bool,
}

impl PilotLanguageRoute {
    pub(crate) fn language_status(&self) -> &'static str {
        if self.available {
            "preview"
        } else {
            "unavailable"
        }
    }

    pub(crate) fn route(&self) -> &'static str {
        if self.blocked_by_work_tree {
            "needs_git_work_tree"
        } else if self.available {
            "check_diff_first"
        } else {
            "unavailable_in_this_binary"
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PilotLanguageRoutes {
    pub(crate) state: PilotLanguageRoutesState,
    pub(crate) routes: Vec<PilotLanguageRoute>,
    /// Source files per language name that no ripr adapter reads.
    pub(crate) unanalyzed: Vec<(&'static str, usize)>,
    /// Rust files pilot did not analyze because Rust is not in the effective
    /// `[languages] enabled` set (#5205). `Some(count)` only when the
    /// exclusion changed the result meaning (files present but disabled);
    /// `None` renders nothing anywhere.
    pub(crate) rust_excluded_file_count: Option<usize>,
    /// Rust files a parse limit declined (#9308). Pilot read them lexically,
    /// so their seams are under-credited and the run is not a complete
    /// result. Empty renders nothing anywhere.
    pub(crate) declined_rust_files: Vec<crate::analysis::DeclinedRustFile>,
    /// Production Rust files whose source does not parse (#20773). No gap in
    /// them can be found, so the run is not a complete result.
    pub(crate) unparsed_rust_files: Vec<PathBuf>,
    /// The recovery for Rust files skipped only for their file name (#20773).
    /// `None` when every skip has a stronger signal, or none happened.
    pub(crate) naming_skip_recovery: Option<String>,
    rust_seams_present: bool,
    /// True only when `with_unanalyzed` was told the repository has no Rust
    /// source and pilot found no Rust seam. Default false keeps Rust wording.
    no_rust_source: bool,
    /// The Rust inventory ran and analyzed nothing (#20253), and why.
    rust_not_analyzed: Option<RustNotAnalyzed>,
}

/// Why the Rust inventory analyzed no production file and found no seam
/// (#20253). Rust files may exist: tests, a build script or a stray file
/// outside `src/` are discovered but never analyzed. Terminal, Markdown and
/// `ripr agent status` all take their wording from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RustNotAnalyzed {
    /// Rust files found at the root.
    pub(crate) rust_file_count: usize,
    /// Skipped generated or vendored Rust files that pilot would otherwise
    /// have ranked.
    pub(crate) generated_file_count: usize,
    /// The first three of them, `/`-separated and otherwise as found.
    pub(crate) generated_files: Vec<String>,
    /// Every one of them was skipped for its name alone, so a hand-written
    /// one can be listed in `handwritten_files`.
    pub(crate) skipped_by_name_only: bool,
}

/// A repository path on one line, with control characters spelled out.
fn visible_path(path: &str) -> String {
    crate::terminal_text::terminal_safe_inline(crate::terminal_text::prose_path_text(path))
}

impl RustNotAnalyzed {
    /// `None` when Rust is off or the inventory analyzed something.
    pub(crate) fn from_inventory(
        root: &Path,
        config: &crate::config::RiprConfig,
        analyzed_production_files: usize,
        classified_seams: usize,
        rust_file_count: usize,
        skipped_generated: &[PathBuf],
        skipped_by_name: &[PathBuf],
    ) -> Option<Self> {
        let rust_enabled = config.languages().enabled().contains(&LanguageId::Rust);
        if !rust_enabled || analyzed_production_files > 0 || classified_seams > 0 {
            return None;
        }
        // Only a file the seam inventory would have ranked explains the empty
        // ranking, so ask the inventory's own rule with the configured roles:
        // an opted-in test target is ranked too (#21095).
        let context = crate::analysis::layout_role_context(
            root,
            config,
            skipped_generated.iter().map(PathBuf::as_path),
        );
        let generated: Vec<&PathBuf> = skipped_generated
            .iter()
            .filter(|path| crate::analysis::seeds_repo_seams(path, &context))
            .collect();
        Some(Self {
            rust_file_count,
            generated_file_count: generated.len(),
            skipped_by_name_only: !generated.is_empty()
                && generated.iter().all(|path| skipped_by_name.contains(path)),
            generated_files: generated
                .iter()
                .take(3)
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect(),
        })
    }

    pub(crate) fn reason(&self) -> String {
        self.reason_with(visible_path)
    }

    /// The reason for Markdown: repository paths are code spans.
    pub(crate) fn markdown_reason(&self) -> String {
        self.reason_with(|path| crate::output::markdown::code_span(&visible_path(path)))
    }

    fn reason_with(&self, spell_path: impl Fn(&str) -> String) -> String {
        if self.generated_file_count > 0 {
            let more = self
                .generated_file_count
                .saturating_sub(self.generated_files.len());
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let listed = self
                .generated_files
                .iter()
                .map(|path| spell_path(path))
                .collect::<Vec<_>>()
                .join(", ");
            return format!(
                "pilot found no library or program source to analyze; Rust skipped as generated or vendored: {listed}{more}"
            );
        }
        let count = match self.rust_file_count {
            0 => return "pilot found no Rust file to analyze here".to_string(),
            1 => "the 1 Rust file".to_string(),
            count => format!("the {count} Rust files"),
        };
        format!(
            "pilot found no library or program source among {count} here (it ranks code under `src/` or a Cargo.toml target, not tests, examples, benches, build scripts or `xtask/`)"
        )
    }

    /// The reason as the verdict on an empty ranking.
    pub(crate) fn verdict(&self) -> String {
        format!("{}. This is not a clean result.", self.reason())
    }

    /// [`Self::verdict`] for Markdown.
    pub(crate) fn markdown_verdict(&self) -> String {
        format!("{}. This is not a clean result.", self.markdown_reason())
    }

    /// What to do about it: the closing line after [`Self::verdict`].
    pub(crate) fn next_step(&self) -> &'static str {
        if self.skipped_by_name_only {
            "Those files were skipped for their names alone. If they are hand-written, list their paths in `[languages.rust] handwritten_files` in ripr.toml, then rerun `ripr pilot`."
        } else {
            "If this is the wrong directory, pass `--root <dir>`."
        }
    }
}

impl PilotLanguageRoutes {
    /// Build the routes from preview-language file discovery
    /// (`analysis::workspace_preview_language_files`), whether pilot's Rust
    /// scan produced any seam, the effective enabled languages, and whether
    /// that enablement came from built-in defaults rather than `ripr.toml`.
    pub(crate) fn from_discovered(
        root: &Path,
        rust_seams_present: bool,
        enabled_languages: &[LanguageId],
        auto_defaulted: bool,
        discovered: &[(LanguageId, PathBuf)],
    ) -> Self {
        let mut routes = Vec::new();
        let python_paths: Vec<String> = discovered
            .iter()
            .filter(|(found, path)| pilot_route_language(*found, path) == LanguageId::Python)
            .filter_map(|(_, path)| {
                crate::output::nested_python_preview::relative_path_under_root(root, path)
            })
            .collect();
        for language in ROUTED_LANGUAGE_ORDER {
            // Discovery routes the whole TS/JS family to `TypeScript`; pilot
            // splits the JavaScript-family files back out so a JS-only
            // repository gets the documented `javascript` route (#4908).
            let file_count = discovered
                .iter()
                .filter(|(found, path)| pilot_route_language(*found, path) == *language)
                .count();
            if file_count == 0 {
                continue;
            }
            routes.push(route_for(
                root,
                *language,
                file_count,
                enabled_languages,
                auto_defaulted,
                if *language == LanguageId::Python {
                    Some(python_paths.as_slice())
                } else {
                    None
                },
            ));
        }
        let state = if routes.is_empty() {
            PilotLanguageRoutesState::NotDetected
        } else if rust_seams_present {
            PilotLanguageRoutesState::Supplementary
        } else {
            PilotLanguageRoutesState::Required
        };
        Self {
            state,
            routes,
            unanalyzed: Vec::new(),
            rust_excluded_file_count: None,
            declined_rust_files: Vec::new(),
            unparsed_rust_files: Vec::new(),
            naming_skip_recovery: None,
            rust_seams_present,
            no_rust_source: false,
            rust_not_analyzed: None,
        }
    }

    /// Rebind the Python `ripr check --root` route to nested packages that
    /// contain changed files when the current change names Python paths
    /// (#13761). A route whose adapter is enabled keeps the root (#17537).
    pub(crate) fn with_python_check_routes_from_change(
        mut self,
        root: &Path,
        changed_relative_paths: &[String],
    ) -> Self {
        if changed_relative_paths.is_empty() {
            return self;
        }
        let check_root =
            crate::output::nested_python_preview::pilot_check_root(root, changed_relative_paths);
        for route in self.routes.iter_mut().filter(|route| {
            route.language == LanguageId::Python && !route.enabled && route.command.is_some()
        }) {
            route.command = Some(format!(
                "ripr check --root {}",
                shell_arg(&root_path_display(&bound_root_path(&check_root)))
            ));
        }
        self
    }

    /// Record source in languages no adapter reads
    /// (`analysis::workspace_unanalyzed_source_languages`). With no Rust seam
    /// and no routed language, they decide what the empty ranking means.
    /// A Rust crate with no seams yet is still a Rust repository, so
    /// `rust_source_present` keeps it out of the unanalyzed-only state.
    pub(crate) fn with_unanalyzed(
        mut self,
        unanalyzed: Vec<(&'static str, usize)>,
        rust_source_present: bool,
    ) -> Self {
        if self.state == PilotLanguageRoutesState::NotDetected
            && !self.rust_seams_present
            && !rust_source_present
            && !unanalyzed.is_empty()
        {
            self.state = PilotLanguageRoutesState::UnanalyzedOnly;
        }
        self.no_rust_source = !self.rust_seams_present && !rust_source_present;
        self.unanalyzed = unanalyzed;
        self
    }

    /// Record that the Rust inventory analyzed nothing (#20253).
    pub(crate) fn with_rust_not_analyzed(mut self, not_analyzed: Option<RustNotAnalyzed>) -> Self {
        self.rust_not_analyzed = not_analyzed;
        self
    }

    /// Why the Rust inventory analyzed nothing, when it did.
    pub(crate) fn rust_not_analyzed(&self) -> Option<&RustNotAnalyzed> {
        self.rust_not_analyzed.as_ref()
    }

    /// A root where `ripr check` refuses (not a Git work tree, or bare): drop
    /// every check command and name the route that works, so no next step
    /// points back into the refusal (#15297).
    pub(crate) fn with_check_blocker(mut self, root: &Path, blocker: CheckBlocker) -> Self {
        let text = blocker.route_text(root);
        for route in self
            .routes
            .iter_mut()
            .filter(|route| route.command.is_some())
        {
            route.command = None;
            route.guidance_category = None;
            route.guidance = Some(text.clone());
            route.blocked_by_work_tree = true;
        }
        self
    }

    /// The route text for a blocked root, when a check command was withheld.
    pub(crate) fn blocked_route_text(routes: &[PilotLanguageRoute]) -> Option<&str> {
        routes
            .iter()
            .find(|route| route.blocked_by_work_tree)
            .and_then(|route| route.guidance.as_deref())
    }

    /// The repository has no Rust source, so Rust-scan wording does not apply.
    pub(crate) fn no_rust_source(&self) -> bool {
        self.no_rust_source
    }

    /// Record Rust files excluded by `[languages] enabled` (#5205). Pass
    /// `Some(count)` only when Rust is disabled and Rust files exist; `None`
    /// (Rust enabled, or no Rust files) renders nothing anywhere.
    pub(crate) fn with_rust_exclusion(mut self, excluded_file_count: Option<usize>) -> Self {
        self.rust_excluded_file_count = excluded_file_count;
        self
    }

    /// Record Rust files a parse limit declined (#9308).
    pub(crate) fn with_declined_rust_files(
        mut self,
        declined: Vec<crate::analysis::DeclinedRustFile>,
    ) -> Self {
        self.declined_rust_files = declined;
        self
    }

    /// Record production Rust files that do not parse, and the recovery for
    /// files skipped only for their name (#20773).
    pub(crate) fn with_unchecked_rust_files(
        mut self,
        unparsed: Vec<PathBuf>,
        naming_skip_recovery: Option<String>,
    ) -> Self {
        self.unparsed_rust_files = unparsed;
        self.naming_skip_recovery = naming_skip_recovery;
        self
    }

    /// Rust files the human output must name: only when the exclusion
    /// emptied a ranking Rust files would otherwise fill.
    pub(crate) fn rust_exclusion(&self) -> Option<usize> {
        self.rust_excluded_file_count
    }

    /// The unanalyzed languages the human output must show: only when they
    /// are all pilot found.
    pub(crate) fn unanalyzed_only(&self) -> Option<&[(&'static str, usize)]> {
        (self.state == PilotLanguageRoutesState::UnanalyzedOnly)
            .then_some(self.unanalyzed.as_slice())
    }

    /// The routes the human output must show. Detection of unrouted source is
    /// a scope fact whether or not Rust seams also ranked: a mixed repository
    /// cannot present the Rust-only ranking as whole-repository coverage
    /// (#16344).
    pub(crate) fn disclosure(&self) -> Option<&[PilotLanguageRoute]> {
        (!self.routes.is_empty()).then_some(self.routes.as_slice())
    }

    /// The routes required when the Rust inventory has no seams. A nonempty
    /// inventory can still have no actionable ranking; the human next-step
    /// consumer then uses supplementary disclosure after existing repair and
    /// Rust recovery actions, without changing this inventory state.
    pub(crate) fn required(&self) -> Option<&[PilotLanguageRoute]> {
        (self.state == PilotLanguageRoutesState::Required).then_some(self.routes.as_slice())
    }

    /// First *enabled* language with a runnable `ripr check` route when the
    /// empty ranking would otherwise headline as "none" (#7665). Disabled
    /// adapters still get a command in the languages section, but `ripr check`
    /// does not analyze them until `[languages] enabled` includes them, so
    /// they must not headline as "analyze the … diff". Unavailable adapters
    /// have no command and stay on the none line.
    pub(crate) fn supported_headline_route(&self) -> Option<(&PilotLanguageRoute, &str)> {
        self.required()?.iter().find_map(|route| {
            route
                .enabled
                .then_some(route.command.as_deref())
                .flatten()
                .map(|command| (route, command))
        })
    }

    /// Distinct runnable route commands, in route order.
    pub(crate) fn commands(routes: &[PilotLanguageRoute]) -> Vec<&String> {
        let mut commands: Vec<&String> = Vec::new();
        for command in routes.iter().filter_map(|route| route.command.as_ref()) {
            if !commands.contains(&command) {
                commands.push(command);
            }
        }
        commands
    }
}

/// The pilot route a discovered file belongs to.
fn pilot_route_language(discovered: LanguageId, path: &Path) -> LanguageId {
    let javascript_family = discovered == LanguageId::TypeScript
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(crate::analysis::ts_js_source_kind)
            == Some(crate::analysis::TsJsSourceKind::JavaScript);
    if javascript_family {
        LanguageId::JavaScript
    } else {
        discovered
    }
}

fn route_for(
    root: &Path,
    language: LanguageId,
    file_count: usize,
    enabled_languages: &[LanguageId],
    auto_defaulted: bool,
    python_relative_paths: Option<&[String]>,
) -> PilotLanguageRoute {
    use crate::domain::language_availability::availability_report_for_detected_pilot;

    let report = availability_report_for_detected_pilot(
        language,
        file_count,
        Some(enabled_languages),
        auto_defaulted,
    );
    let available = report.compiled_available;
    if !available {
        return PilotLanguageRoute {
            language,
            file_count,
            available,
            enabled: false,
            command: None,
            guidance_category: None,
            // The notice names the build prerequisite exactly as the other
            // surfaces do; an explicit disable has no remediation, so none.
            guidance: if report.remediation.is_empty() {
                None
            } else {
                language.unavailable_adapter_notice()
            },
            blocked_by_work_tree: false,
        };
    }
    let enabled = report.effective_enabled;
    let remediation = (!report.remediation.is_empty()).then(|| report.remediation.join("; "));
    let (guidance_category, guidance) =
        if matches!(language, LanguageId::TypeScript | LanguageId::JavaScript) {
            (
                Some(TsFullRepoGuidance::CATEGORY),
                Some(with_enable_steps(
                    TsFullRepoGuidance::REPAIR_ROUTE,
                    remediation,
                )),
            )
        } else if language == LanguageId::Python {
            (
                Some(PythonRepoExposureGuidance::CATEGORY),
                Some(with_enable_steps(
                    PythonRepoExposureGuidance::REPAIR_ROUTE,
                    remediation,
                )),
            )
        } else {
            (None, remediation)
        };
    // With Python enabled here, a check at this root reads every package and
    // its tests, so only a root that does not analyze Python is narrowed.
    let check_root = if language == LanguageId::Python && !enabled {
        crate::output::nested_python_preview::pilot_check_root(
            root,
            python_relative_paths.unwrap_or(&[]),
        )
    } else {
        root.to_path_buf()
    };
    PilotLanguageRoute {
        language,
        file_count,
        available,
        enabled,
        // The route is pasted after the pilot report, often from another
        // directory, so it names the repository pilot analyzed (#4000).
        command: Some(format!(
            "ripr check --root {}",
            shell_arg(&root_path_display(&bound_root_path(&check_root)))
        )),
        guidance_category,
        guidance,
        blocked_by_work_tree: false,
    }
}

/// Why `ripr check` cannot run at the pilot root (#15297).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckBlocker {
    /// The root is not inside a Git work tree.
    NotWorkTree,
    /// The root is a bare repository: a repository with no checked-out source.
    BareRepository,
    /// `git` is not on `PATH`, so only a saved patch can be checked.
    GitMissing,
}

impl CheckBlocker {
    /// What stops `ripr check` at `root` now; `None` when nothing known does.
    pub(crate) fn probe(root: &Path) -> Option<Self> {
        use crate::output::doctor::{WorkTreeProbe, work_tree_probe};
        match work_tree_probe(root)? {
            WorkTreeProbe::Outside => Some(Self::NotWorkTree),
            WorkTreeProbe::Bare => Some(Self::BareRepository),
            WorkTreeProbe::GitMissing => Some(Self::GitMissing),
            WorkTreeProbe::Inside | WorkTreeProbe::Refused(_) => None,
        }
    }

    /// The route that works at this root, in place of the refused check.
    pub(crate) fn route_text(self, root: &Path) -> String {
        let shown = shell_arg(&root_path_display(&bound_root_path(root)));
        match self {
            CheckBlocker::NotWorkTree => format!(
                "ripr check needs a Git work tree and this root is not one: run `git -C {shown} init` and commit the files there, or check a saved patch with `ripr check --root {shown} --diff PATH`"
            ),
            CheckBlocker::GitMissing => format!(
                "ripr check needs Git to read the change and Git was not found on PATH: install Git, or check a saved patch with `ripr check --root {shown} --diff PATH`"
            ),
            // #15297 review: the route names the bare repository's own path, so
            // it works from any directory and tells an empty repository apart.
            CheckBlocker::BareRepository => format!(
                "ripr check needs checked-out source and this root is a bare Git repository: {}, then pass `--root <path>`",
                crate::work_tree_route::bare_root_work_tree_route_or_plain(root)
            ),
        }
    }
}

/// Keep the stable diff-first repair route and append any enable steps, so a
/// disabled-but-available language names both (#2961).
fn with_enable_steps(route: &str, remediation: Option<String>) -> String {
    match remediation {
        Some(steps) => format!("{route} {steps}"),
        None => route.to_string(),
    }
}

#[cfg(test)]
mod tests;
