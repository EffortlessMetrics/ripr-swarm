//! Repository configuration loader for `ripr.toml`.
//!
//! The loader is intentionally small and repository-scoped. It walks from the
//! selected root toward the repository boundary for `ripr.toml`; it does not
//! read user-global config, environment variables, or hidden alternate config
//! paths. Command adapters decide precedence by applying explicit flags or LSP
//! initialization options after this file is loaded.

use crate::app::{CheckInput, Mode};
use crate::domain::language_availability::{
    ConfiguredIntent, LanguageAvailabilityInput, resolve_language_availability,
    unavailable_recovery,
};
use crate::domain::{LanguageId, OracleStrength};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

mod all_errors;
mod bare_word;
mod deprecation;
mod diagnostic;
mod inert_sections;
pub(crate) mod language_detection;
mod model;
#[cfg(test)]
mod override_tests;
mod overrides;
#[cfg(test)]
mod perl_executable_tests;
mod preview_excluded;
mod python;
#[cfg(test)]
mod schema_parity_tests;
mod suggest;
/// Near-miss spelling hints, shared with the hand-parsed policy manifests
/// (`.ripr/suppressions.toml`) so their typos read like `ripr.toml` ones.
pub(crate) use suggest::did_you_mean;
mod toolchain_file;
#[cfg(test)]
mod value_hint_tests;
pub(crate) mod verification_contract;
// The exclusion path authorities are pure predicates, needed by the
// diff-scope guard's admission counting in every feature lane (mirroring the
// always-compiled Python authorities), so the module compiles unconditionally.
// Only the detection surface below stays feature-gated: without
// `lang-typescript` no-config detection must never select the adapter.
use ripr_contract::config::typescript;

pub(crate) use diagnostic::ConfigDiagnostic;
#[cfg(test)]
use diagnostic::ConfigLocationStatus;
pub(crate) use diagnostic::ConfigValidationMachine;
/// `LanguagesConfig` is crate-visible beyond tests since #7386: the analysis
/// pipeline and check entry points thread the per-language config (including
/// `handwritten_files`) into diff-mode discovery, so production paths name the
/// type, not only output-layer unit tests.
pub(crate) use model::LanguagesConfig;
use model::{BunUbProfileConfig, FindingSeverityConfig, ProfilesConfig, SeamSeverityConfig};
pub use model::{
    CHECK_ARTIFACT_CONFIG_IDENTITY_VERSION, CheckInputExplicit, ConfigIdentityRole, ConfigSeverity,
    LspDiagnosticProfile, OraclePolicy, PerlConfig, RiprConfig, SeverityConfig, TestHarnessAdapter,
    TestHarnessKind, TestHarnessRegistration, TypescriptConfig,
};
pub(crate) use model::{
    HumanLegend, PERL_EXECUTABLE_OPT_IN_ENV, PythonLanguageConfig, RustLanguageConfig,
    TypescriptLanguageConfig, canonical_test_harnesses_identity, perl_executable_opt_in,
    test_harness_registration_canonical_identity,
};
use overrides::discover_workspace_crates;
pub(crate) use overrides::workspace_member_package_dirs;

#[cfg(feature = "lang-python")]
pub(crate) use preview_excluded::is_probable_fixture_or_data_path;
pub(crate) use preview_excluded::path_matches_preview_excluded_patterns;
pub(crate) use python::{
    NESTED_PYTHON_PACKAGE_MARKERS, PYTEST_CONFIG_FILE_NAMES, PYTHON_PROJECT_MARKERS,
    PYTHON_SOURCE_DIR_MARKERS, detect_python_project, is_declared_handwritten_python_path,
    is_detectable_excluded_python_path, is_detectable_generated_python_path,
    is_detectable_python_source_name, is_nested_python_detection_input,
    is_python_excluded_dir_everywhere, is_python_non_product_path, python_project_marker_name,
    python_source_dir_marker_name, root_contains_detectable_python,
    source_dir_contains_detectable_python,
};
#[cfg(test)]
pub(crate) use python::{PYTHON_EXCLUDED_DIRS, PYTHON_VENDOR_DIR};
#[cfg(feature = "lang-python")]
pub(crate) use python::{
    declared_python_handwritten_under, is_python_dir_pruned_from_repo_discovery,
};
pub(crate) use toolchain_file::{repository_toolchain_path_pin, toolchain_path_pin_refusal};
#[cfg(feature = "lang-typescript")]
pub(crate) use typescript::{
    JAVASCRIPT_LED_MANIFESTS, JAVASCRIPT_LED_SOURCE_DIRS, NestedDetectionInput,
    TYPESCRIPT_PROJECT_MARKERS, TYPESCRIPT_SOURCE_DIR_MARKERS, TYPESCRIPT_WORKSPACE_CONTAINERS,
    declared_typescript_handwritten_under, detect_javascript_led_root, detect_typescript_project,
    is_detectable_package_source_name, is_detectable_typescript_source_name,
    is_typescript_dir_pruned_from_discovery, is_typescript_tool_config_path,
    javascript_led_manifest_name, javascript_led_source_dir_marker_name,
    nested_typescript_detection_input, source_dir_contains_detectable_typescript,
    typescript_project_marker_name, typescript_source_dir_marker_name,
};
// Admission/exclusion predicates for the diff-scope guard and the adapters:
// real in every lane, like the Python authorities above, so an adapter's
// generated-name and excluded-directory refusals measure the same diff in a
// rust-only build as in a full build (#10730).
pub(crate) use typescript::{
    is_declared_handwritten_typescript_path, is_detectable_excluded_typescript_path,
    is_detectable_generated_typescript_path, is_typescript_excluded_dir_everywhere,
    is_typescript_non_product_path,
};

/// Without `lang-typescript` no-config detection never selects the adapter,
/// so these inert forms keep the shared call sites unconditional. Exclusion
/// predicates are NOT mirrored here: they are real in every lane (see above).
#[cfg(not(feature = "lang-typescript"))]
mod typescript_absent {
    use std::path::Path;

    pub(crate) const TYPESCRIPT_PROJECT_MARKERS: &[&str] = &[];
    pub(crate) const TYPESCRIPT_SOURCE_DIR_MARKERS: &[&str] = &[];
    pub(crate) const JAVASCRIPT_LED_MANIFESTS: &[&str] = &[];
    pub(crate) const JAVASCRIPT_LED_SOURCE_DIRS: &[&str] = &[];
    pub(crate) const TYPESCRIPT_WORKSPACE_CONTAINERS: &[&str] = &[];

    pub(crate) fn detect_typescript_project(_root: &Path) -> bool {
        false
    }

    pub(crate) fn detect_javascript_led_root(_root: &Path) -> bool {
        false
    }

    pub(crate) fn javascript_led_manifest_name(_name: &str) -> Option<&'static str> {
        None
    }

    pub(crate) fn javascript_led_source_dir_marker_name(_name: &str) -> Option<&'static str> {
        None
    }

    pub(crate) fn is_detectable_package_source_name(_name: &str) -> bool {
        false
    }

    pub(crate) fn typescript_project_marker_name(_name: &str) -> Option<&'static str> {
        None
    }

    pub(crate) fn typescript_source_dir_marker_name(_name: &str) -> Option<&'static str> {
        None
    }

    pub(crate) fn is_detectable_typescript_source_name(_name: &str) -> bool {
        false
    }

    pub(crate) fn source_dir_contains_detectable_typescript(_root: &Path, _marker: &str) -> bool {
        false
    }
}
#[cfg(not(feature = "lang-typescript"))]
pub(crate) use typescript_absent::{
    JAVASCRIPT_LED_MANIFESTS, JAVASCRIPT_LED_SOURCE_DIRS, TYPESCRIPT_PROJECT_MARKERS,
    TYPESCRIPT_SOURCE_DIR_MARKERS, TYPESCRIPT_WORKSPACE_CONTAINERS, detect_javascript_led_root,
    detect_typescript_project, is_detectable_package_source_name,
    is_detectable_typescript_source_name, javascript_led_manifest_name,
    javascript_led_source_dir_marker_name, source_dir_contains_detectable_typescript,
    typescript_project_marker_name, typescript_source_dir_marker_name,
};

pub(crate) const CONFIG_FILE_NAME: &str = "ripr.toml";

pub(crate) const DEFAULT_CONTEXT_RELATED_TESTS: usize = 5;
pub(crate) const DEFAULT_LSP_SEAM_DIAGNOSTICS: bool = true;
pub(crate) const DEFAULT_SUPPRESSIONS_PATH: &str = ".ripr/suppressions.toml";
const INIT_CONFIG_TEXT: &str = r#"# ripr.toml — generated by `ripr init`; every value below is a built-in
# default except [languages], which lists the languages `ripr init` detected
# in this repository (just "rust" when it found none). With no ripr.toml,
# ripr enables languages it detects from project markers (for example
# Python or TypeScript), so deleting this file is not identical in those
# projects. For Rust-only analysis, set `enabled = ["rust"]` below;
# edit only the settings you actually want to change. Validate edits
# with `ripr config validate`; `ripr doctor` reports the state.

[analysis]
# Default analysis mode when CLI flags or LSP initialization options do not
# set one explicitly. Valid: instant, draft, fast, deep, ready.
mode = "draft"
include_unchanged_tests = true
# Not set by default. For a repository whose trunk is not main or master,
# name the comparison base once instead of passing --base on every run; an
# explicit --base or --diff still wins, and a ref that does not resolve is
# refused. Example: base_ref = "develop"

[oracles]
# Probe-relative defaults for oracle shapes that are repo-policy-sensitive.
# Valid strengths: strong, medium, weak, smoke, none, unknown.
snapshot_strength = "medium"
mock_expectation_strength = "medium"
broad_error_strength = "weak"

[severity.findings]
# Valid severities: info, warning, note.
exposed = "info"
weakly_exposed = "warning"
reachable_unrevealed = "warning"
no_static_path = "warning"
infection_unknown = "warning"
propagation_unknown = "note"
static_unknown = "note"

[severity.seams]
# Valid severities: off, info, warning, note.
strongly_gripped = "off"
weakly_gripped = "warning"
ungripped = "warning"
reachable_unrevealed = "warning"
activation_unknown = "info"
propagation_unknown = "info"
observation_unknown = "info"
discrimination_unknown = "info"
opaque = "info"
intentional = "off"
suppressed = "off"

[lsp]
# Built-in defaults enable bounded saved-workspace seam diagnostics. LSP
# initializationOptions.seamDiagnostics still wins explicitly, and repo policy
# may disable this with seam_diagnostics = false.
seam_diagnostics = true
# Editor diagnostic projection: "actionable" (the default when unset) shows
# only findings with a bounded repair route; "full" keeps the audit/debug view.
# diagnostic_profile = "actionable"

[reports]
# Default for context packets and editor collect-context commands when no
# explicit --max-related-tests argument is supplied.
max_related_tests = 5

[suppressions]
# Repo-relative, slash-separated path. SARIF and most badge formats apply it.
path = ".ripr/suppressions.toml"

[languages]
# The languages ripr analyzes. `ripr init` fills this in from what it finds:
# `rust` when the repository has Rust, plus `typescript` and `python` when it
# has those projects. Add or remove entries to change what is analyzed. When
# this file is absent, Python or TypeScript project markers enable the
# matching preview analysis automatically; this list is authoritative when
# present. (A ripr built from source without its `lang-typescript` or
# `lang-python` feature cannot analyze that language.)
# ripr reads only ripr.toml; `[tool.ripr]` in pyproject.toml and a "ripr" key in
# package.json are ignored.
# Valid values: rust, typescript, javascript (alias for typescript), python, perl.
# (`perl` consumes externally-produced `ripr-perl-facts-v1` packets and does
# not parse Perl source directly. Pass --perl-facts <path> for an explicit
# packet, or configure a managed [perl].producer and make its exporter
# available. Without a packet or available exporter, Perl analysis is
# unavailable.)
enabled = ["rust"]
# Optional additive Rust generated-source globs. Built-in generated names and
# directories remain excluded unless declared in handwritten_files. A pattern without `/` matches any filename;
# patterns with `/` match the repository-relative path.
# `handwritten_files` lists exact paths, which exempt naming conventions only;
# patterns, headers and vendor markers win. Each entry must name an existing file,
# so replace the placeholder path, then uncomment its line together with the
# `[languages.rust]` header.
#
# [languages.rust]
# generated_file_patterns = ["*.gen.rs", "src/generated/**/*.rs"]
#
# handwritten_files = ["path/to/your_handwritten_file.rs"]

# Optional Python adapter settings (preview). Requires "python" in `enabled`.
# `handwritten_files` lists hand-written files to analyze even though they sit in
# an excluded directory such as `build/`. Each entry must name an existing file,
# so replace the placeholder path, then uncomment its line together with the
# `[languages.python]` header.
#
# [languages.python]
# excluded_file_patterns = ["build/**", "**/migrations/*.py"]
#
# handwritten_files = ["path/to/your_handwritten_module.py"]

# Optional Bun stable-byte UB advisory profile. Leave this commented unless the
# repository wants TypeScript-family preview evidence for Bun Rust/FFI seams.
# JavaScript test files are covered by the `typescript` adapter.
#
# [profiles.bun_ub]
# test_roots = [
#   "test/js/**/*.test.ts",
#   "test/js/**/*.test.js",
# ]
# bridge_hints = "ripr.bun.bridge.toml"

# Optional TypeScript adapter settings (preview). Requires
# "typescript" in the [languages] list above.
#
# [typescript]
# resolve_tsconfig_paths = true  # default; set false to leave tsconfig `paths` aliases unresolved

# Optional Perl adapter settings (fact-packet consumer, preview).
#
# [perl]
# producer = "perl-ripr-facts"  # canonical managed exporter; "perllsp"/"perl-lsp" are compatibility wrappers
# executable = "perl-ripr-facts"  # Exporter path; honored only when RIPR_ALLOW_REPO_PERL_EXECUTABLE=1
# timeout_ms = 30000       # Per-invocation timeout
# cache_dir = "target/ripr/perl-facts"  # Fact cache location
"#;

/// Whether a `ripr.toml` entry exists at `path`, without following links.
/// `Path::exists` and `Path::is_file` follow them, so a dangling or
/// self-referencing symlink read as "no config" and consumers silently used
/// built-in defaults. The entry is present; reading it reports the real failure.
pub(crate) fn config_entry_present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Whether the analyzed root has a `ripr.toml` directory entry. Presence uses
/// [`config_entry_present`]: a dangling link is present, not absent.
pub(crate) fn config_present_at_root(root: &Path) -> bool {
    config_entry_present(&root.join(CONFIG_FILE_NAME))
}

fn discover_config_path(root: &Path) -> Option<PathBuf> {
    let (entry, direct) = discover_config_entry(root)?;
    if direct {
        // A link that cannot be resolved keeps its own path so the read below
        // names it instead of the search moving on to an ancestor.
        return Some(std::fs::canonicalize(&entry).unwrap_or(entry));
    }
    Some(entry)
}

/// The `ripr.toml` directory entry discovery selects, before any link is
/// followed, and whether it sits directly in `root`.
fn discover_config_entry(root: &Path) -> Option<(PathBuf, bool)> {
    let direct = root.join(CONFIG_FILE_NAME);
    if config_entry_present(&direct) {
        return Some((direct, true));
    }

    let search_root = std::fs::canonicalize(root).ok()?;
    for ancestor in search_root.ancestors() {
        let path = ancestor.join(CONFIG_FILE_NAME);
        if config_entry_present(&path) {
            return Some((path, false));
        }
        if is_repository_boundary(ancestor) || is_unit_test_temp_root(ancestor) {
            break;
        }
    }
    None
}

/// The directories above `root` whose `ripr.toml` discovery reads or, had the
/// file been there, would read for `root`: nearest first, through the selected
/// one or the repository boundary. Empty when `root` has its own file.
pub(crate) fn enclosing_config_directories(root: &Path) -> Vec<PathBuf> {
    if config_present_at_root(root) {
        return Vec::new();
    }
    let Ok(search_root) = std::fs::canonicalize(root) else {
        return Vec::new();
    };
    let mut directories = Vec::new();
    for directory in search_root.ancestors() {
        if directory != search_root {
            directories.push(directory.to_path_buf());
            if config_present_at_root(directory) {
                break;
            }
        }
        if is_repository_boundary(directory) || is_unit_test_temp_root(directory) {
            break;
        }
    }
    directories
}

/// Unit tests stage their roots under the process temp dir, which
/// `.cargo/config.toml` places inside the checkout. The checkout's own
/// `ripr.toml` is this repository's policy, not a fixture's, so in unit tests
/// the temp dir bounds discovery the way the checkout's `.git` did before that
/// file existed (#16130). Integration tests run the real binary and keep the
/// product walk.
#[cfg(test)]
fn is_unit_test_temp_root(directory: &Path) -> bool {
    std::fs::canonicalize(std::env::temp_dir()).is_ok_and(|temp| temp == directory)
}

#[cfg(not(test))]
const fn is_unit_test_temp_root(_directory: &Path) -> bool {
    false
}

/// The one refusal for a `ripr.toml` link that leaves its repository
/// (#14310). It names neither the target path nor any of its content.
pub(crate) const CONFIG_LINK_LEAVES_REPOSITORY: &str = "it is a symbolic link that leads outside the repository, and ripr does not read configuration through such a link. Replace the link with a regular file, or point it at a file inside the repository";

/// Whether a `ripr.toml` entry is a symbolic link whose final target lies
/// outside the tree the entry was found in (#14310). `false` for a regular
/// file, a link that stays inside, and a link that cannot be resolved (the
/// read reports that one without any target content).
///
/// Git stores symbolic links, so a clone can deliver `ripr.toml` as a link to
/// any path on the machine that runs ripr. A TOML parse error quotes the
/// offending line, so reading such a target prints a line of a file the
/// repository never contained. The tree is the nearest enclosing directory
/// with a `.git` entry, or the link's own directory when there is none.
/// `canonicalize` resolves the whole chain, so a link to a link, or a link
/// through a linked directory, is judged by where it ends.
fn config_link_leaves_repository(entry: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(entry) else {
        return false;
    };
    if !metadata.file_type().is_symlink() {
        return false;
    }
    let Ok(target) = std::fs::canonicalize(entry) else {
        return false;
    };
    // A bare `ripr.toml` has an empty parent: the current directory.
    let parent = entry
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let Ok(directory) = std::fs::canonicalize(parent) else {
        // The entry's own directory cannot be established, so nothing shows
        // the target is inside it.
        return true;
    };
    let tree = directory
        .ancestors()
        .find(|ancestor| std::fs::symlink_metadata(ancestor.join(".git")).is_ok())
        .unwrap_or(&directory);
    !target.starts_with(tree)
}

/// Structural package workspace marker shared by CLI roots and TypeScript
/// package discovery. Arrays and objects (including Yarn's object form) mark
/// workspaces; scalars do not. This does not validate members, globs, or schemas.
pub(crate) fn package_json_declares_workspace(manifest: &serde_json::Value) -> bool {
    manifest
        .get("workspaces")
        .is_some_and(|workspaces| workspaces.is_array() || workspaces.is_object())
}

fn is_repository_boundary(directory: &Path) -> bool {
    // The directory entry bounds repository policy even when its target is
    // missing or cyclic. Following it would admit an enclosing repo's config.
    if std::fs::symlink_metadata(directory.join(".git")).is_ok() {
        return true;
    }

    let manifest = directory.join("Cargo.toml");
    let Ok(contents) = crate::bounded_input::read_metadata_toml(manifest) else {
        return false;
    };
    if !contents.contains("workspace") {
        return false;
    }
    let Ok(document) = toml::from_str::<toml::Value>(&contents) else {
        return false;
    };
    document.get("workspace").is_some_and(toml::Value::is_table)
}

/// Whether the loaded config explicitly selected languages, including when
/// a registered spelling supplied the canonical `languages.enabled` value.
pub(crate) fn languages_enabled_is_explicit(config: &RiprConfig) -> bool {
    config.languages_enabled_explicit
}

/// Advisory for a `ripr.toml` whose `[languages] enabled` list is empty, which
/// parses but turns every adapter off (#17363). The suggested list names the
/// languages detected at `root`, or `rust` when none is detected. A list
/// emptied only because this binary omits an adapter it names is not empty in
/// the file, so it gets no advisory.
pub(crate) fn empty_enabled_languages_advisory(config: &RiprConfig, root: &Path) -> Option<String> {
    let languages = config.languages();
    if !languages.enabled.is_empty() || !languages.uncompiled_configured.is_empty() {
        return None;
    }
    let detected = language_detection::detect_languages_with_outcome(root).languages;
    let mut suggested: Vec<LanguageId> = Vec::new();
    // Never suggest an entry this binary would refuse.
    let rust_found =
        detected.contains(&LanguageId::Rust) || crate::domain::enablement_tip_keeps_rust(root);
    if rust_found && LanguageId::Rust.is_available() {
        suggested.push(LanguageId::Rust);
    }
    for language in detected {
        // The `typescript` entry analyzes detected JavaScript; Perl is never
        // suggested, matching the doctor enablement tip.
        let entry = match language {
            LanguageId::JavaScript => LanguageId::TypeScript,
            other => other,
        };
        if entry.is_available() && entry != LanguageId::Perl && !suggested.contains(&entry) {
            suggested.push(entry);
        }
    }
    if suggested.is_empty() && LanguageId::Rust.is_available() {
        suggested.push(LanguageId::Rust);
    }
    if suggested.is_empty() {
        return Some(
            "`[languages] enabled` is empty in ripr.toml, so `ripr check` analyzes no file; list the languages to analyze or remove the `enabled` line to get the built-in detection"
                .to_string(),
        );
    }
    let names: Vec<&str> = suggested.iter().map(LanguageId::as_str).collect();
    let example = crate::domain::format_languages_enabled_toml(&names);
    Some(format!(
        "`[languages] enabled` is empty in ripr.toml, so `ripr check` analyzes no file; list the languages to analyze (for example `{example}`) or remove the `enabled` line to get the built-in detection"
    ))
}

/// For a missing `languages.enabled`, select an edit TOML accepts in the
/// exact configuration used for the check. A child header can leave its
/// parent implicit, while top-level dotted keys already define that parent.
pub(crate) enum MissingLanguageListEdit {
    AppendTable,
    PrependDottedKey,
    SetTableField,
}

pub(crate) fn missing_language_list_edit(config: &RiprConfig) -> MissingLanguageListEdit {
    let Some(text) = config.source_text() else {
        return MissingLanguageListEdit::AppendTable;
    };
    if toml::from_str::<toml::Table>(&format!("{text}\n[languages]\n")).is_ok() {
        MissingLanguageListEdit::AppendTable
    } else if toml::from_str::<toml::Table>(&format!("languages.enabled = []\n{text}")).is_ok() {
        MissingLanguageListEdit::PrependDottedKey
    } else {
        MissingLanguageListEdit::SetTableField
    }
}

pub(crate) fn load_for_root(root: &Path) -> Result<RiprConfig, String> {
    load_for_root_failure(root).map_err(|failure| failure.human_display(root, cfg!(windows)))
}

/// Load configuration for a root, retaining semantic validation diagnostics
/// when parse/validation fails (#2624).
pub(crate) fn load_for_root_failure(root: &Path) -> Result<RiprConfig, ConfigLoadFailure> {
    load_for_root_with_keys(root, deprecation::SHIPPED)
}

fn load_for_root_with_keys(
    root: &Path,
    keys: deprecation::Registry,
) -> Result<RiprConfig, ConfigLoadFailure> {
    let Some(path) = discover_config_path(root) else {
        return default_config_for_root(root);
    };
    // #14310: decided before the selected file is opened.
    if let Some((entry, _)) = discover_config_entry(root)
        && config_link_leaves_repository(&entry)
    {
        return Err(ConfigLoadFailure::Read(config_load_read_error_for_host(
            &entry,
            &CONFIG_LINK_LEAVES_REPOSITORY,
            cfg!(windows),
        )));
    }
    let text = crate::bounded_input::read_metadata_toml(&path).map_err(|err| {
        ConfigLoadFailure::Read(config_load_read_error_for_host(&path, &err, cfg!(windows)))
    })?;
    let uncompiled = match discover_config_entry(root) {
        Some((_, false)) => UncompiledLanguagePolicy::Omit,
        _ => UncompiledLanguagePolicy::Refuse,
    };
    let mut config =
        parse_config_diagnostic_with(&text, uncompiled, keys).map_err(|diagnostic| {
            ConfigLoadFailure::Parse {
                path: path.clone(),
                diagnostic,
            }
        })?;
    // Identity stays the discovered canonical path: symlink equality and
    // `source_path` consumers compare filesystem identity, not the display
    // spelling (#7652).
    if !config.languages_enabled_explicit {
        add_detected_preview_languages(&mut config, root, UnavailablePython::Skip)?;
    }
    config.source_path = Some(path.clone());
    config.source_text = Some(text);
    // Crate names belong to the workspace that owns ripr.toml, not the
    // selected member root that discovered it by walking ancestors.
    let crate_root = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(root);
    config
        .bind_workspace_crates(discover_workspace_crates(crate_root))
        .map_err(|err| {
            ConfigLoadFailure::Read(config_load_parse_error_for_host(&path, &err, cfg!(windows)))
        })?;
    config.anchor_overrides_at(root);
    config.verification_contract_decision = Some(
        verification_contract::compile_repository_verification_contract(
            verification_contract::VerificationContractCompileInput {
                repository_root: root,
                ripr_toml_path: config.source_path.as_deref(),
                ripr_toml_content_digest: loaded_config_identity(&config),
                config: &config,
            },
        ),
    );
    Ok(config)
}

/// Why [`load_for_root_failure`] refused a configuration.
pub(crate) enum ConfigLoadFailure {
    Read(String),
    /// Project detection found a language this binary was built without and
    /// there is no `ripr.toml`, so no configuration file is at fault (#20845).
    DetectedLanguageUnavailable {
        language: LanguageId,
        message: String,
    },
    Parse {
        path: PathBuf,
        diagnostic: Box<ConfigDiagnostic>,
    },
}

impl ConfigLoadFailure {
    pub(crate) fn human_display(&self, _root: &Path, windows: bool) -> String {
        match self {
            Self::Read(message) | Self::DetectedLanguageUnavailable { message, .. } => {
                message.clone()
            }
            Self::Parse { path, diagnostic } => {
                let path_display = config_load_error_path_for_host(path, windows);
                format!(
                    "{}\n{CONFIG_LOAD_PARSE_HINT}",
                    diagnostic.human_first_line(&path_display),
                )
            }
        }
    }

    pub(crate) fn semantic_validation(&self) -> Option<ConfigValidationMachine> {
        match self {
            Self::Read(_) | Self::DetectedLanguageUnavailable { .. } => None,
            Self::Parse { diagnostic, .. } => diagnostic.machine_validation(),
        }
    }

    pub(crate) fn human_summary_for_machine(&self) -> String {
        match self {
            Self::Read(message) | Self::DetectedLanguageUnavailable { message, .. } => {
                config_error_summary(message)
            }
            Self::Parse { path, diagnostic } => {
                let path_display = config_load_error_path_for_host(path, cfg!(windows));
                config_error_summary(&diagnostic.human_first_line(&path_display))
            }
        }
    }
}

/// User-facing config path for load errors (#7652). Discovery and
/// `source_path` keep the canonical form; only the diagnostic interpolates
/// through the shared renderer so a Windows drive-letter verbatim prefix
/// does not leak into stderr or the JSON refusal `message`.
fn config_load_error_path_for_host(path: &Path, windows: bool) -> String {
    crate::output::path::human_path_text(&path.to_string_lossy(), windows)
}

/// What a reader can do about a `ripr.toml` that failed to load (#9033). The
/// error alone names the problem but not the way out; these trailing lines stay
/// after the first line, which JSON refusals and `doctor` evidence keep. Removal
/// is worded for discovery: another `ripr.toml` in a parent directory takes over
/// before the built-in defaults do.
macro_rules! config_removal_advice {
    () => {
        "removing it makes ripr use the next ripr.toml it finds in a parent directory, or the built-in defaults if there is none."
    };
}
const CONFIG_LOAD_PARSE_HINT: &str = concat!(
    "Fix the error above in ripr.toml and rerun; ",
    config_removal_advice!()
);
const CONFIG_LOAD_READ_HINT: &str = concat!(
    "Make that ripr.toml readable and rerun; ",
    config_removal_advice!()
);

/// The machine-safe spelling of the recovery step a working-tree `ripr.toml`
/// load failure names on stderr (#15260), recognized by the owner's own hint
/// constants rather than by message shape. A candidate-tree failure carries a
/// different recovery (editing the worktree file does not change that subject)
/// and returns `None`, as does any detail that is not a load failure.
pub(crate) fn working_tree_config_recovery(detail: &str) -> Option<&'static str> {
    if detail.contains(CONFIG_LOAD_PARSE_HINT) {
        Some("fix the error in ripr.toml and rerun")
    } else if detail.contains(CONFIG_LOAD_READ_HINT) {
        Some("make ripr.toml readable and rerun")
    } else {
        None
    }
}

fn config_load_parse_error_for_host(path: &Path, err: &str, windows: bool) -> String {
    format!(
        "{}: {}\n{CONFIG_LOAD_PARSE_HINT}",
        config_load_error_path_for_host(path, windows),
        err.trim_end()
    )
}

fn config_load_read_error_for_host(
    path: &Path,
    err: &impl std::fmt::Display,
    windows: bool,
) -> String {
    format!(
        "read {} failed: {err}\n{CONFIG_LOAD_READ_HINT}",
        config_load_error_path_for_host(path, windows)
    )
}

/// Whether config discovery would find a `ripr.toml` entry for this root
/// (directly, or in an ancestor up to the repository boundary). Consumers
/// that report the configuration posture need this when [`load_for_root`]
/// fails: a present-but-unloadable entry is detected-not-loaded, while a
/// failure with no config entry anywhere (for example the marker-based
/// language auto-enable refusing an unavailable language) leaves the file
/// posture at built-in defaults (#6825).
pub(crate) fn config_discovered_for_root(root: &Path) -> bool {
    discover_config_path(root).is_some()
}

/// When implicit `check` rebinds the analysis root, config discovery walks
/// only ancestors of *that* root. A `ripr.toml` that `doctor`/`pilot` would
/// load from the invocation directory is then skipped (#7468). Return the
/// closer *directory entry* and the file the rebound root actually loads
/// (`None` means built-in defaults). Same canonical file — including a
/// symlink to the loaded path — is not a skip. A member symlink to a
/// *different* file still names the member entry, not the target.
pub(crate) fn closer_config_skipped_by_analysis_root(
    invocation_root: &Path,
    analysis_root: &Path,
) -> Option<(PathBuf, Option<PathBuf>)> {
    let closer = discover_config_path(invocation_root)?;
    let loaded = discover_config_path(analysis_root);
    if loaded
        .as_deref()
        .is_some_and(|loaded| same_config_file(&closer, loaded))
    {
        return None;
    }
    Some((closer_entry_for_warning(invocation_root, closer), loaded))
}

/// Direct `ripr.toml` at the invocation directory is the skipped entry even
/// when [`discover_config_path`] canonicalized a resolvable symlink.
fn closer_entry_for_warning(invocation_root: &Path, discovered: PathBuf) -> PathBuf {
    let direct = invocation_root.join(CONFIG_FILE_NAME);
    if config_entry_present(&direct) {
        direct
    } else {
        discovered
    }
}

fn same_config_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn default_config_for_root(root: &Path) -> Result<RiprConfig, ConfigLoadFailure> {
    let mut config = RiprConfig::default();
    add_detected_preview_languages(&mut config, root, UnavailablePython::Refuse)?;
    Ok(config)
}

/// What project detection does with Python markers in a binary built
/// without `lang-python`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnavailablePython {
    /// No `ripr.toml`: refuse and name the missing feature.
    Refuse,
    /// A `ripr.toml` without a language list: keep the configured Rust run
    /// and leave Python out of the effective set, but record it in
    /// `uncompiled_configured` so the diff pipeline names changed Python
    /// files in a `language_adapter_unavailable` limitation (#17502).
    Skip,
}

/// Project detection for a configuration that does not list
/// `languages.enabled` itself: no `ripr.toml`, or one that only tunes other
/// settings. A file written to change one severity must not switch off the
/// Python or TypeScript analysis the same repository had with no file; only
/// an explicit `[languages] enabled` list replaces detection (RIPR-SPEC-0026).
fn add_detected_preview_languages(
    config: &mut RiprConfig,
    root: &Path,
    unavailable_python: UnavailablePython,
) -> Result<(), ConfigLoadFailure> {
    if detect_python_project(root) {
        if LanguageId::Python.is_available() {
            if !config.languages.enabled.contains(&LanguageId::Python) {
                config.languages.enabled.push(LanguageId::Python);
            }
        } else if unavailable_python == UnavailablePython::Skip {
            if !config
                .languages
                .uncompiled_configured
                .contains(&LanguageId::Python)
            {
                config
                    .languages
                    .uncompiled_configured
                    .push(LanguageId::Python);
            }
        } else {
            return Err(ConfigLoadFailure::DetectedLanguageUnavailable {
                language: LanguageId::Python,
                message: "Python project markers were detected, but this ripr binary was built without Cargo feature `lang-python`; use a Python-enabled ripr binary or set `[languages] enabled = [\"rust\"]` in `ripr.toml` to keep Python preview disabled"
                    .to_string(),
            });
        }
    }
    // Python packages in subfolders are read too: `libs/*` below a bare root
    // (#20828), and `py-polars/` or `sdk/python/` below a Rust or web root
    // (#22769). A diff that changes no Python file does not run the adapter,
    // so other changes there cost nothing more. A binary without
    // `lang-python` discloses the files as not analyzed instead of refusing.
    if LanguageId::Python.is_available()
        && !config.languages.enabled.contains(&LanguageId::Python)
        && language_detection::nested_python_turns_adapter_on(root)
    {
        config.languages.enabled.push(LanguageId::Python);
    }
    // Unlike Python, a binary built without `lang-typescript` stays silent:
    // `detect_typescript_project` is inert there, and a root `tsconfig.json`
    // alone is common in Rust repositories with a web frontend.
    if detect_typescript_project(root)
        && !config.languages.enabled.contains(&LanguageId::TypeScript)
    {
        config.languages.enabled.push(LanguageId::TypeScript);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn generated_init_config() -> &'static str {
    INIT_CONFIG_TEXT
}

/// Preview languages that `ripr init` enables next to Rust for `root`: the
/// ones marker-based no-config detection would have enabled, so writing the
/// file does not switch off analysis the user already had, plus TypeScript
/// source directly in a child directory that `ripr doctor` detects (see
/// [`init_child_dir_holds_typescript_source`]) and the nested Python packages
/// it detects (see [`init_detects_python`]). Python is listed only in
/// builds that can run it.
pub(crate) fn init_detected_preview_languages(root: &Path) -> Vec<LanguageId> {
    let mut detected = Vec::new();
    if init_detects_python(root) && LanguageId::Python.is_available() {
        detected.push(LanguageId::Python);
    }
    if detect_typescript_project(root)
        || init_child_dir_holds_typescript_source(root)
        || init_holds_manifestless_javascript_source(root)
    {
        detected.push(LanguageId::TypeScript);
    }
    detected
}

/// Python project markers at `root`, or Python packages below a root that
/// holds Rust, such as `packages/billing/pyproject.toml` with
/// `crates/core/Cargo.toml`. No-config detection turns Python on for the same
/// packages ([`language_detection::nested_python_turns_adapter_on`]), so
/// `["rust"]` alone would switch it off (#21031, #22769). A repository with no
/// Rust is read by [`init_census_preview_languages`] instead.
pub(crate) fn init_detects_python(root: &Path) -> bool {
    detect_python_project(root)
        || (crate::domain::enablement_tip_keeps_rust(root)
            && language_detection::nested_python_turns_adapter_on(root))
}

/// JavaScript source at the root or directly in an immediate child directory
/// of a root that is neither a Cargo nor a Python project (#17787), such as a
/// node:test tree with no `package.json`. `ripr doctor` detects that tree as
/// JavaScript and tells the user to enable it, so `init` writing `["rust"]`
/// there made the two disagree. Like [`init_child_dir_holds_typescript_source`]
/// it applies only to the file `init` writes, never to no-config detection,
/// and tooling configs (`eslint.config.js`) and generated names never count.
/// Beside a `Cargo.toml` or Python markers, stray scripts and static assets
/// keep the previous reading.
fn init_holds_manifestless_javascript_source(root: &Path) -> bool {
    if !LanguageId::TypeScript.is_available()
        || root.join("Cargo.toml").is_file()
        || detect_python_project(root)
    {
        return false;
    }
    let holds_source = |dir: &Path| {
        std::fs::read_dir(dir).is_ok_and(|files| {
            files.flatten().any(|file| {
                file.file_type().is_ok_and(|kind| kind.is_file())
                    && file
                        .file_name()
                        .to_str()
                        .is_some_and(is_detectable_package_source_name)
            })
        })
    };
    if holds_source(root) {
        return true;
    }
    let Ok(children) = std::fs::read_dir(root) else {
        return false;
    };
    children
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                !(name.starts_with('.')
                    || name == "docs"
                    || is_typescript_excluded_dir_everywhere(name))
            })
        })
        .any(|entry| holds_source(&entry.path()))
}

/// TypeScript source sitting directly in an immediate child directory of
/// `root`, such as `web/pricing.ts` (#13788). Marker-based no-config detection
/// does not read that layout, but `ripr doctor` does, so without this `init`
/// wrote a config that doctor then told the user to edit. It applies only to
/// the explicit, reviewable file `init` writes, never to no-config detection.
/// Source is required, so `package.json` or `tsconfig.json` alone never counts.
/// For this child-directory rule, hidden, excluded (`node_modules`, `dist`,
/// ...) and `docs` directories never count, and beside a `Cargo.toml` neither
/// do `test`/`tests` (host case rule), which hold Rust integration tests and
/// fixtures (#11418); `lib`/`__tests__` still count there (#17738). Marker detection above still reads `tests/` on its own.
fn init_child_dir_holds_typescript_source(root: &Path) -> bool {
    if !LanguageId::TypeScript.is_available() {
        return false;
    }
    let beside_cargo = root.join("Cargo.toml").is_file();
    let Ok(children) = std::fs::read_dir(root) else {
        return false;
    };
    children
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                // Host case rule, so `Test/` beside a Cargo.toml on a
                // case-insensitive host is excluded too.
                let rust_test_dir = beside_cargo
                    && javascript_led_source_dir_marker_name(name)
                        .is_some_and(|dir| matches!(dir, "test" | "tests"));
                !(name.starts_with('.')
                    || name == "docs"
                    || is_typescript_excluded_dir_everywhere(name)
                    || rust_test_dir)
            })
        })
        .any(|entry| {
            std::fs::read_dir(entry.path()).is_ok_and(|files| {
                files.flatten().any(|file| {
                    file.file_type().is_ok_and(|kind| kind.is_file())
                        && file
                            .file_name()
                            .to_str()
                            .is_some_and(is_detectable_typescript_source_name)
                })
            })
        })
}

/// [`generated_init_config`] with `[languages] enabled` set by
/// [`init_enabled_languages`]. Every other value stays the built-in
/// default.
pub(crate) fn generated_init_config_for_root(root: &Path) -> String {
    let enabled = init_enabled_languages(root);
    if enabled == [LanguageId::Rust] {
        return INIT_CONFIG_TEXT.to_string();
    }
    let enabled = enabled
        .iter()
        .map(|language| format!("\"{}\"", language.as_str()))
        .collect::<Vec<_>>();
    // Anchored to the line start so a mention of the setting in a comment is
    // never the occurrence that gets replaced.
    INIT_CONFIG_TEXT.replacen(
        "\nenabled = [\"rust\"]\n",
        &format!("\nenabled = [{}]\n", enabled.join(", ")),
        1,
    )
}

/// The `[languages] enabled` list `ripr init` writes for `root`: the detected
/// preview languages, with `rust` first only when Rust is detected (the same
/// authority the `ripr check` enable hint uses,
/// [`crate::domain::enablement_tip_keeps_rust`]). In a repository with no
/// Rust, the preview languages whose source is present are added to the
/// detected ones ([`init_census_preview_languages`]). An empty list keeps the
/// built-in `["rust"]`. Whatever a check with no config file analyzes stays in
/// the list, so writing the file switches nothing off (#22083).
pub(crate) fn init_enabled_languages(root: &Path) -> Vec<LanguageId> {
    let detected = init_detected_preview_languages(root);
    if crate::domain::enablement_tip_keeps_rust(root) {
        let mut enabled = vec![LanguageId::Rust];
        enabled.extend(detected);
        return enabled;
    }
    let present = init_census_preview_languages(root);
    let nested_python = LanguageId::Python.is_available()
        && language_detection::nested_python_turns_adapter_on(root);
    let mut enabled: Vec<LanguageId> = [LanguageId::Python, LanguageId::TypeScript]
        .into_iter()
        .filter(|language| {
            detected.contains(language)
                || present.contains(language)
                || (*language == LanguageId::Python && nested_python)
        })
        .collect();
    // A crate deeper than the shallow markers read (`services/x/core/`) is
    // still analyzed with no config file, so the list keeps it (#22083).
    if enabled.is_empty() || crate::analysis::workspace_has_rust_source(root) {
        enabled.insert(0, LanguageId::Rust);
    }
    enabled
}

/// Directory entries the [`init_census_preview_languages`] walk may visit.
const INIT_CENSUS_ENTRY_CAP: usize = 50_000;

/// Preview languages whose source a Rust-free repository holds in a layout the
/// project markers miss (#20301), such as `mypkg/price.py` with no
/// `pyproject.toml`. The caller has already ruled out the shallow Rust markers.
///
/// Empty for a recognized Python project, and when the repository has Rust, so
/// a stray script beside a crate adds nothing. A `.rs` file anywhere
/// `workspace_has_rust_source` walks (including a vendored tree) keeps the
/// list the markers gave, which is `["rust"]` when they detected nothing.
///
/// These do not count: hidden, `docs`/`doc`, dependency (including
/// `fixtures`), virtualenv, cache and build-output directories; generated
/// files; TypeScript declarations (`.d.ts`); Python files under
/// `typing_tests`; and, for JavaScript and TypeScript only, tool config files
/// and files under the root `scripts/` directory.
fn init_census_preview_languages(root: &Path) -> Vec<LanguageId> {
    // A recognized Python project keeps the marker reading, so a build without
    // `lang-python` does not enable TypeScript for its static assets.
    if detect_python_project(root) {
        return Vec::new();
    }
    let mut python = false;
    let mut typescript = false;
    for (language, path) in
        crate::analysis::workspace_preview_language_files_bounded(root, INIT_CENSUS_ENTRY_CAP)
    {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let dirs = || {
            path.parent()
                .into_iter()
                .flat_map(Path::components)
                .filter_map(|component| component.as_os_str().to_str())
        };
        if dirs().any(|dir| matches!(dir, "docs" | "doc")) {
            continue;
        }
        match language {
            LanguageId::Python => {
                python |= is_detectable_python_source_name(name)
                    && !is_python_non_product_path(&path)
                    && !dirs().any(is_python_excluded_dir_everywhere);
            }
            LanguageId::TypeScript | LanguageId::JavaScript => {
                typescript |= is_detectable_package_source_name(name)
                    && !is_typescript_non_product_path(&path)
                    && !dirs().any(is_typescript_excluded_dir_everywhere);
            }
            LanguageId::Rust | LanguageId::Perl => {}
        }
    }
    let mut present = Vec::new();
    if python && LanguageId::Python.is_available() {
        present.push(LanguageId::Python);
    }
    if typescript && LanguageId::TypeScript.is_available() {
        present.push(LanguageId::TypeScript);
    }
    // Last, because this walk is only worth paying for when it can change the
    // answer: it sees Rust below the depth the shallow markers read.
    if !present.is_empty() && crate::analysis::workspace_has_rust_source(root) {
        present.clear();
    }
    present
}

pub(crate) fn config_fingerprint(source_text: &str) -> String {
    bytes_fingerprint(source_text.as_bytes())
}

/// [`config_fingerprint`] over raw bytes, for inputs that need not be UTF-8.
pub(crate) fn bytes_fingerprint(bytes: &[u8]) -> String {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("fnv1a64:{hash:016x}")
}

/// Canonical analysis-config identity for the check-artifact identity gate
/// (RIPR-SPEC-0140): the finding-affecting allowlist fields, canonically
/// serialized (field name, normalized value, defaults materialized), sorted,
/// and hashed. Render-only knobs are excluded by the allowlist and are
/// honored fresh at render time by the consuming command.
pub(crate) fn check_artifact_config_identity_hash(config: &RiprConfig) -> String {
    let mut pairs = config
        .check_artifact_identity_fields()
        .into_iter()
        .filter(|field| field.role == ConfigIdentityRole::FindingAffecting)
        // A config without oracle overlays keeps its pre-override identity so
        // adding the override model does not invalidate existing artifacts.
        .filter(|field| {
            !(field.name == "overrides.oracles" && field.value.as_deref() == Some("0\u{0}"))
        })
        .map(|field| format!("{}={}", field.name, field.value.clone().unwrap_or_default()))
        .collect::<Vec<_>>();
    pairs.sort();
    config_fingerprint(&pairs.join("\n"))
}

/// The config identity published in the diff-check outcome identity block
/// (#5988): the fingerprint of the `ripr.toml` text loaded for the run, read
/// with LF line endings ([`config_text_identity`]), so any change to the
/// loaded config — finding-affecting allowlist fields, but also the mode /
/// unchanged-test / enabled-language settings the check-artifact identity
/// records in separate fields — moves the identity block agents compare
/// (#6777 review: the finding-affecting allowlist alone let
/// finding-changing settings share one block). `Some` exactly when a
/// `ripr.toml` was actually loaded ([`RiprConfig::source_text`] is present);
/// a defaults-only run — no config file, or a bound Git-candidate subject
/// that must ignore the worktree config — keeps `null`.
pub(crate) fn loaded_config_identity(config: &RiprConfig) -> Option<String> {
    config.source_text().map(config_text_identity)
}

/// The fingerprint of a `ripr.toml` text with each CRLF read as LF. Git
/// checks one committed config out with either line ending
/// (`core.autocrlf`), and both parse to the same settings, so a Windows
/// checkout and a Linux run of that config share an identity.
pub(crate) fn config_text_identity(source_text: &str) -> String {
    config_fingerprint(&crate::analysis::source_text::lf_cow(
        std::borrow::Cow::Borrowed(source_text),
    ))
}

/// The exact `ripr.toml` fields the repo-exposure producer (the seam
/// inventory in `crates/ripr/src/analysis/seam_inventory.rs`) consumes
/// semantically. Verified against the producer: the seam walker is Rust-only
/// and reads the oracle-strength policy (via `rust_index::apply_oracle_policy`),
/// production-like / harness opt-ins, and `[languages.rust]
/// generated_file_patterns` (#4788). It does not read `languages.enabled`
/// or any typescript/perl field, so those SPEC-0140 finding-affecting
/// fields must NOT move the repo-exposure input identity (#2823 — two runs
/// differing only in an unconsumed setting stay comparable). Closed set:
/// when the producer starts consuming another config field, add it here in
/// the same PR; do not widen the filter to whole sections.
pub(crate) const REPO_EXPOSURE_CONSUMED_CONFIG_FIELDS: [&str; 8] = [
    "oracles.broad_error_strength",
    "oracles.mock_expectation_strength",
    "oracles.snapshot_strength",
    // Per-crate/path oracle overlays change classification evidence (#2671).
    "overrides.oracles",
    // The production-like opt-in changes which files are production
    // subjects in the repo seam inventory (#3283).
    "analysis.production_like_targets",
    // Harness registrations change which files are evidence subjects and
    // which functions are executable tests in the repo seam inventory
    // (#3532).
    "analysis.test_harnesses",
    // Generated-file patterns change which Rust files become seams and
    // which paths appear in `generated_rust_source_skipped` (#4788).
    "languages.rust.generated_file_patterns",
    "languages.rust.handwritten_files",
];

/// Canonical config identity for the repo-exposure artifact input identity
/// (#2823): exactly the producer-consumed fields
/// ([`REPO_EXPOSURE_CONSUMED_CONFIG_FIELDS`]), canonically serialized through
/// the same SPEC-0140 field enumerator (field name, normalized value,
/// defaults materialized), sorted, and hashed. This is deliberately narrower
/// than [`check_artifact_config_identity_hash`], which serves the diff-check
/// pipeline and legitimately includes typescript/perl inputs the seam
/// inventory never reads.
pub(crate) fn repo_exposure_config_identity_hash(config: &RiprConfig) -> String {
    // This producer is Rust-only regardless of the diff adapter selection.
    // Reuse the canonical field authority with its actual consumed language.
    let mut consumed = config.clone();
    consumed.languages.enabled = vec![LanguageId::Rust];
    let mut pairs = consumed
        .check_artifact_identity_fields()
        .into_iter()
        .filter(|field| {
            field.role == ConfigIdentityRole::FindingAffecting
                && REPO_EXPOSURE_CONSUMED_CONFIG_FIELDS.contains(&field.name)
                // Same rule as the diff-check hash: no oracle overlay, no pair.
                && !(field.name == "overrides.oracles"
                    && field.value.as_deref() == Some("0\u{0}"))
        })
        .map(|field| format!("{}={}", field.name, field.value.clone().unwrap_or_default()))
        .collect::<Vec<_>>();
    pairs.sort();
    config_fingerprint(&pairs.join("\n"))
}

pub(crate) fn apply_to_check_input(
    input: &mut CheckInput,
    config: &RiprConfig,
    explicit: CheckInputExplicit,
) {
    if !explicit.mode
        && let Some(mode) = config.analysis.mode()
    {
        input.mode = mode.clone();
    }
    if !explicit.include_unchanged_tests
        && let Some(include) = config.analysis.include_unchanged_tests()
    {
        input.include_unchanged_tests = include;
    }
}

/// The `analysis.base_ref` configured for `root` (#17771), the single input
/// the default-base resolver takes from `ripr.toml`. Reads only the
/// discovered file's text (no language detection). `Ok(None)` means there is
/// no `ripr.toml` or it sets no `base_ref`, so automatic resolution applies.
/// A discovered file that cannot be used (a link leaving the repository, an
/// unreadable or invalid file) is `Err` with the reason: the resolver refuses
/// instead of silently choosing a different base than the repository meant.
pub(crate) fn configured_base_ref(root: &Path) -> Result<Option<String>, String> {
    let Some(path) = discover_config_path(root) else {
        return Ok(None);
    };
    // Same refusal as the loader (#14310), decided before the file is opened.
    if let Some((entry, _)) = discover_config_entry(root)
        && config_link_leaves_repository(&entry)
    {
        return Err(config_base_unusable(&config_load_read_error_for_host(
            &entry,
            &CONFIG_LINK_LEAVES_REPOSITORY,
            cfg!(windows),
        )));
    }
    let text = crate::bounded_input::read_metadata_toml(&path).map_err(|err| {
        config_base_unusable(&config_load_read_error_for_host(&path, &err, cfg!(windows)))
    })?;
    let config =
        parse_config_diagnostic_with(&text, UncompiledLanguagePolicy::Omit, deprecation::SHIPPED)
            .map_err(|diagnostic| {
            // The parser message can embed the offending source line;
            // doctor serializes this refusal, so name only the location.
            let path = config_load_error_path_for_host(&path, cfg!(windows));
            config_base_unusable(&match &diagnostic.location {
                Some(location) => format!(
                    "{path}:{}:{}: invalid ripr.toml",
                    location.start.line, location.start.column
                ),
                None => format!("{path}: invalid ripr.toml"),
            })
        })?;
    Ok(config.analysis.base_ref().map(str::to_string))
}

fn config_base_unusable(reason: &str) -> String {
    format!(
        "could not resolve the default base because ripr.toml cannot be used (the analysis did not run): {reason}\nRun `ripr config validate` to see and fix the problem. `--base <ref>` sets only the comparison base."
    )
}

fn parse_config(text: &str) -> Result<RiprConfig, String> {
    parse_config_diagnostic(text).map_err(|diagnostic| diagnostic.message)
}

/// Preserve semantic source locations without changing the typed configuration
/// authority. Consumers can project this diagnostic into their own transports.
/// The diagnostic is boxed: it is deliberately rich (spans, expected values),
/// which would otherwise trip `clippy::result_large_err` on every parser hop.
pub(crate) fn parse_config_diagnostic(text: &str) -> Result<RiprConfig, Box<ConfigDiagnostic>> {
    parse_config_diagnostic_with(text, UncompiledLanguagePolicy::Refuse, deprecation::SHIPPED)
}

/// What `[languages].enabled` does with a language whose Cargo feature this
/// binary was built without.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UncompiledLanguagePolicy {
    /// Refuse the config and name the missing feature: the file sits in the
    /// analysis root, so it states what the user asked for there.
    Refuse,
    /// Leave the language out of the effective set and record it in
    /// `uncompiled_configured`. Only for a `ripr.toml` discovered in an
    /// ancestor (#16130): that file is repository policy written for the
    /// repository's full build. A reduced build that inherits it still
    /// analyzes Rust, and the diff pipeline names the language's changed
    /// files in a limitation, so the run does not read as complete.
    ///
    /// This policy covers only an explicit `[languages] enabled` list.
    /// `uncompiled_configured` is also filled for a list-less `ripr.toml` in
    /// a detected Python project on a binary without `lang-python` (#17502);
    /// project detection records that case through `UnavailablePython::Skip`.
    Omit,
}

fn parse_config_diagnostic_with(
    text: &str,
    uncompiled: UncompiledLanguagePolicy,
    keys: deprecation::Registry,
) -> Result<RiprConfig, Box<ConfigDiagnostic>> {
    // Every caller (worktree load, candidate-tree blob, editor transports) goes
    // through here, so the cap holds even when the text did not come from the
    // bounded file read (#11563).
    if text.len() as u64 > crate::bounded_input::MAX_METADATA_TOML_BYTES {
        return Err(Box::new(ConfigDiagnostic::structural(format!(
            "invalid ripr.toml: {} bytes exceeds the {} byte metadata limit ({} MiB); ripr parses repository metadata fully into memory, so trim the file",
            text.len(),
            crate::bounded_input::MAX_METADATA_TOML_BYTES,
            crate::bounded_input::MAX_METADATA_TOML_BYTES / (1024 * 1024)
        ))));
    }
    let (raw, mut warnings) = keys.deserialize(text)?;
    let sections = inert_sections::LanguageSections::of(&raw);
    let mut config = RiprConfig::from_raw(raw, text, uncompiled)?;
    if config.languages_enabled_explicit {
        let languages = &config.languages;
        let listed: Vec<LanguageId> = languages
            .enabled
            .iter()
            .chain(&languages.uncompiled_configured)
            .copied()
            .collect();
        warnings.extend(sections.warnings(&listed));
    }
    config.load_warnings = warnings;
    Ok(config)
}

fn raw_config_error(err: toml::de::Error) -> Box<ConfigDiagnostic> {
    // A valid key in the wrong table names its table (#4534). The hint is
    // built from the fixed KEY_HOME_TABLES allowlist, never from file text.
    // Display includes the source excerpt, whose comments or values can
    // themselves contain `unknown field ...`. Only inspect the reason.
    let hint = misplaced_key_hint(err.message())
        .or_else(|| did_you_mean_hint(err.message()))
        .or_else(|| value_shape_hint(err.message()))
        .unwrap_or_default();
    let rendered = plain_value_shape_reason(&err.to_string(), err.message());
    Box::new(ConfigDiagnostic::structural(format!(
        "invalid ripr.toml: {rendered}{hint}"
    )))
}

/// What a rejected value should have been, in TOML terms rather than the
/// deserializer's (`usize`, `a sequence`, `struct RawAnalysisConfig`), and how
/// to write it. Each entry is serde's fixed expectation, the plain wording
/// that replaces it in the reason, and the fixed next-step line.
struct ValueShape {
    plain: &'static str,
    next: &'static str,
}

// `reports.max_related_tests` is the only whole-number key, and its own
// validation refuses 0, so the wording gives the range the loader accepts
// rather than the deserializer's.
const WHOLE_NUMBER_SHAPE: ValueShape = ValueShape {
    plain: "a whole number of 1 or more",
    next: "write a whole number of 1 or more with no quotes, for example `5`",
};
const BOOLEAN_SHAPE: ValueShape = ValueShape {
    plain: "true or false",
    next: "write `true` or `false` with no quotes",
};
const STRING_SHAPE: ValueShape = ValueShape {
    plain: "a quoted string",
    next: "write the value in double quotes, for example `\"value\"`",
};
// The parser reports a list without saying what its entries are, so the line
// covers both spellings instead of guessing from the rejected value.
const LIST_SHAPE: ValueShape = ValueShape {
    plain: "a list",
    next: "write a list: values in square brackets, for example `[\"value\"]`, or for a list of tables one double-bracket header per entry, for example `[[overrides]]`",
};
const TABLE_SHAPE: ValueShape = ValueShape {
    plain: "a table",
    next: "write it as a table header on its own line, for example `[analysis]`, with its keys on the lines below",
};
const VALUE_SHAPES: &[&ValueShape] = &[
    &WHOLE_NUMBER_SHAPE,
    &BOOLEAN_SHAPE,
    &STRING_SHAPE,
    &LIST_SHAPE,
    &TABLE_SHAPE,
];

/// The shape serde wanted, read only from the end of its reason: the text
/// after the last `, expected ` is serde's own, while everything before it
/// can echo a value from the file.
fn expected_value_shape(error: &str) -> Option<(&str, &'static ValueShape)> {
    let (found, expected) = error.rsplit_once(", expected ")?;
    if !(found.starts_with("invalid type: ") || found.starts_with("invalid value: ")) {
        return None;
    }
    let shape = match expected {
        "usize" => &WHOLE_NUMBER_SHAPE,
        "a boolean" => &BOOLEAN_SHAPE,
        "a string" => &STRING_SHAPE,
        "a sequence" => &LIST_SHAPE,
        _ if is_serde_struct_name(expected) => &TABLE_SHAPE,
        _ => return None,
    };
    Some((expected, shape))
}

/// `struct RawAnalysisConfig`: an internal Rust type name, never file text.
fn is_serde_struct_name(expected: &str) -> bool {
    expected.strip_prefix("struct ").is_some_and(|name| {
        !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

/// The fixed next-step line for a value of the wrong TOML shape.
fn value_shape_hint(error: &str) -> Option<String> {
    let (_, shape) = expected_value_shape(error)?;
    Some(format!("\n{}", shape.next))
}

/// The parser's rendered error with the deserializer's expectation replaced
/// by its TOML wording. `rendered` ends in `reason`; anything else is left
/// exactly as the parser wrote it.
fn plain_value_shape_reason(rendered: &str, reason: &str) -> String {
    let rewritten = expected_value_shape(reason).and_then(|(expected, shape)| {
        let body = rendered.trim_end_matches('\n');
        let tail = &rendered[body.len()..];
        let head = body.strip_suffix(expected)?;
        Some(format!("{head}{}{tail}", shape.plain))
    });
    rewritten.unwrap_or_else(|| rendered.to_string())
}

/// Keys that belong to exactly one table, so a key found anywhere else was
/// put in the wrong table rather than misspelled (#4534). Keys shared by two
/// tables (the `[severity.findings]`/`[severity.seams]` classes) stay out:
/// naming one table would be a guess.
const KEY_HOME_TABLES: &[(&str, &str)] = &[
    ("mode", "analysis"),
    ("include_unchanged_tests", "analysis"),
    ("base_ref", "analysis"),
    ("production_like_targets", "analysis"),
    ("test_harnesses", "analysis"),
    ("snapshot_strength", "oracles"),
    ("mock_expectation_strength", "oracles"),
    ("broad_error_strength", "oracles"),
    ("seam_diagnostics", "lsp"),
    ("diagnostic_profile", "lsp"),
    ("max_related_tests", "reports"),
    ("enabled", "languages"),
    ("generated_file_patterns", "languages.rust"),
    ("resolve_tsconfig_paths", "typescript"),
    ("bun_ub", "profiles"),
    ("findings", "severity"),
    ("seams", "severity"),
];

/// The table an unknown-field key belongs in, when serde rejected a real key
/// that sits in the wrong table (for example a top-level `mode`).
fn misplaced_key_hint(error: &str) -> Option<String> {
    let key = unknown_field_key(error)?;
    let (key, table) = KEY_HOME_TABLES.iter().find(|(known, _)| *known == key)?;
    Some(format!("\n{}", misplaced_key_hint_line(key, table)))
}

/// Read a complete unknown-field reason, not a substring of a type error or
/// a prefix of a quoted key containing backticks. Serde's expected-field list
/// contains only the fixed raw-config field names, so the final delimiter
/// separates it from the full rejected key.
fn unknown_field_key(error: &str) -> Option<&str> {
    let rest = error.strip_prefix("unknown field `")?;
    let (key, _) = rest.rsplit_once("`, expected ")?;
    Some(key)
}

/// The nearest valid key in the same table, when the rejected key looks like
/// a typo of one. Built from the parser's expected-field list, so it never
/// echoes file text.
fn did_you_mean_hint(error: &str) -> Option<String> {
    let key = unknown_field_key(error)?;
    let candidates = suggest::expected_fields(error);
    let nearest = suggest::did_you_mean(key, &candidates)?;
    Some(format!("\n{}", suggest::suggestion_line(nearest)))
}

fn misplaced_key_hint_line(key: &str, table: &str) -> String {
    format!("`{key}` is a valid key, but it belongs under [{table}]")
}

/// A source-free summary of a config load error for surfaces that must not
/// carry the TOML parser's source excerpt (doctor JSON, editor
/// notifications; RIPR-SPEC-0007): the first line (path, parse location),
/// plus the misplaced-key hint (#4534) when present. A hint line is kept
/// only when it equals one built from the fixed key/table allowlist, so no
/// file content passes through.
pub(crate) fn config_error_summary(error: &str) -> String {
    // A file with several structural errors lists them all (#17935); a
    // summary stays the first one's single location.
    let error = error
        .split_once(all_errors::ERROR_SEPARATOR)
        .map_or(error, |(first, _)| first);
    let first = error.lines().next().unwrap_or(error).trim();
    let is_hint_line = |line: &str| {
        suggest::is_known_suggestion_line(line)
            || KEY_HOME_TABLES
                .iter()
                .any(|(key, table)| line == misplaced_key_hint_line(key, table))
            || VALUE_SHAPES.iter().any(|shape| line == shape.next)
            || line == bare_word::HINT
    };
    let hint = error
        .lines()
        .skip(1)
        .map(str::trim)
        .find(|line| is_hint_line(line));
    // #14441: the parser's reason ("unclosed table", the keys ripr accepts)
    // is what makes the line/column actionable for a machine reader; keep
    // it only in a source-free form.
    let reason = parser_message_line(error, is_hint_line).and_then(machine_safe_reason_line);
    let mut summary = first.to_string();
    for part in [reason.as_deref(), hint].into_iter().flatten() {
        summary.push_str("; ");
        summary.push_str(part);
    }
    summary
}

/// The parser's reason when it is exactly one line, or `None` (#14441).
///
/// toml's `Display` with a span is fixed: the location line, a gutter line,
/// one `N | <source line>` excerpt, the caret line, then the message. Only
/// lines after those four can be the message, and the excerpt itself never
/// reaches the reason. A decoded key or value may hold a raw newline, which
/// splits serde's `unknown field `<key>`, ...` message into several lines,
/// any of which a writer controls. So a reason is read only when the message
/// is a single line (allowlisted hint lines aside); a multi-line message
/// keeps the location alone. Without the location header (no span) there is
/// no fixed layout to rely on, so nothing is read.
fn parser_message_line(error: &str, is_hint_line: impl Fn(&str) -> bool) -> Option<&str> {
    // The header must END in ripr's own `invalid ripr.toml: TOML parse error
    // at line N, column M`, and whatever precedes it (a path, `candidate
    // tree ripr.toml: `) must hold no quote or backtick. A semantic diagnostic
    // echoes a user value inside backticks, so its value cannot pose as the
    // header (review of #14449).
    let mut lines = error.lines();
    let first = lines.next()?;
    let (prefix, position) = first.rsplit_once("invalid ripr.toml: TOML parse error at line ")?;
    if prefix.contains(['`', '"', '\'']) {
        return None;
    }
    let (line, column) = position.split_once(", column ")?;
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !(is_number(line) && is_number(column)) {
        return None;
    }
    // Then toml's fixed excerpt: a bare gutter, `N | <source>` for the same
    // line N, and a caret line.
    let gutter = lines.next()?.trim();
    let excerpt = lines.next()?;
    let caret = lines.next()?.trim();
    let caret_marks = caret.strip_prefix('|').map(str::trim_start);
    if gutter != "|"
        || !excerpt.starts_with(&format!("{line} | "))
        || !caret_marks.is_some_and(|marks| !marks.is_empty() && marks.bytes().all(|b| b == b'^'))
    {
        return None;
    }
    let mut message = lines
        .map(str::trim)
        // The loaders' recovery lines are ripr's own fixed text, appended
        // after the parser's message.
        .filter(|line| {
            !line.is_empty()
                && !is_hint_line(line)
                && *line != CONFIG_LOAD_PARSE_HINT
                && *line != CANDIDATE_CONFIG_PARSE_HINT
        });
    let only = message.next()?;
    message.next().is_none().then_some(only)
}

/// A TOML/serde reason line in a form that carries no file content, or
/// `None` (#14441). `unknown field `<key>`, expected ...` drops the key (it is
/// file content; the summary's line and column locate it) and keeps the
/// expected list, which names ripr's own schema fields. Grammar lines keep
/// their fixed wording only when every backticked token is punctuation.
fn machine_safe_reason_line(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix("unknown field `") {
        let (_, expected) = rest.split_once("`, expected ")?;
        let schema_tokens_only = expected.split(", ").all(|item| {
            let item = item.strip_prefix("one of ").unwrap_or(item);
            item.strip_prefix('`')
                .and_then(|token| token.strip_suffix('`'))
                .is_some_and(|token| {
                    !token.is_empty()
                        && token.bytes().all(|byte| {
                            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                        })
                })
        });
        return schema_tokens_only.then(|| format!("unknown key, expected {expected}"));
    }
    let grammar = line.strip_prefix("unclosed table, ").unwrap_or(line);
    let grammar = grammar.strip_prefix("unclosed array, ").unwrap_or(grammar);
    if grammar.starts_with("expected ") {
        let mut in_tick = false;
        let fixed_wording = grammar.chars().all(|ch| match ch {
            '`' => {
                in_tick = !in_tick;
                true
            }
            _ if in_tick => !ch.is_alphanumeric() && !ch.is_whitespace(),
            _ => ch.is_ascii_lowercase() || matches!(ch, ' ' | ','),
        });
        return (fixed_wording && !in_tick).then(|| line.to_string());
    }
    None
}

/// Human doctor lines for a config load error. Compact is the source-free
/// summary. Verbose adds remaining parser-reason lines (unknown field,
/// unclosed table, allowlisted misplaced-key hint) and never the TOML
/// source excerpt.
pub(crate) fn config_error_display_lines(error: &str, verbose: bool) -> Vec<String> {
    let summary = config_error_summary(error);
    let mut lines = vec![summary.clone()];
    if !verbose {
        return lines;
    }
    for line in error.lines().map(str::trim).filter(|line| !line.is_empty()) {
        // doctor prints its own `Fix:` line, so the loader's recovery line
        // would only repeat it (#9033).
        if is_toml_source_excerpt_line(line)
            || line == CONFIG_LOAD_PARSE_HINT
            || line == CONFIG_LOAD_READ_HINT
        {
            continue;
        }
        if summary.contains(line) || lines.iter().any(|existing| existing.contains(line)) {
            continue;
        }
        lines.push(line.to_string());
    }
    lines
}

fn is_toml_source_excerpt_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed == "|" || trimmed.starts_with('|') || line.contains(" | ")
}

#[cfg(test)]
pub(crate) fn tests_only_parse(text: &str) -> Result<RiprConfig, String> {
    parse_config(text)
}

impl RiprConfig {
    fn from_raw(
        raw: RawConfig,
        text: &str,
        uncompiled: UncompiledLanguagePolicy,
    ) -> Result<Self, Box<ConfigDiagnostic>> {
        let mut config = RiprConfig::default();
        if let Some(analysis) = raw.analysis {
            if let Some(mode) = analysis.mode {
                config.analysis.mode =
                    Some(parse_mode_value(mode.get_ref()).map_err(|message| {
                        ConfigDiagnostic::at_value(message, "analysis.mode", mode.span(), text)
                    })?);
            }
            config.analysis.include_unchanged_tests = analysis.include_unchanged_tests;
            if let Some(base_ref) = analysis.base_ref {
                // #17771: grammar only; whether the ref exists is decided by
                // the default-base resolver, which names this key then.
                // The message never echoes the value.
                if let Err(message) = validate_base_ref_value(base_ref.get_ref()) {
                    let mut diagnostic = ConfigDiagnostic::at_value(
                        message,
                        "analysis.base_ref",
                        base_ref.span(),
                        text,
                    );
                    // Machine-readable diagnostics (`doctor --json`) must not
                    // carry the rejected value either; field and location stay.
                    diagnostic.invalid_value = None;
                    return Err(Box::new(diagnostic));
                }
                config.analysis.base_ref = Some(base_ref.into_inner());
            }
            if let Some(targets) = analysis.production_like_targets {
                let mut parsed = std::collections::BTreeSet::new();
                for target in targets {
                    parsed.insert(parse_relative_path(
                        "analysis.production_like_targets",
                        &target,
                    )?);
                }
                config.analysis.production_like_targets = parsed;
            }
            if let Some(registrations) = analysis.test_harnesses {
                config.analysis.test_harnesses = parse_test_harness_registrations(registrations)?;
            }
        }
        if let Some(oracles) = raw.oracles {
            if let Some(strength) = oracles.snapshot_strength {
                // The key-named message (#4534) rides in `message`; the
                // diagnostic additionally carries the span and expected values.
                config.oracles.snapshot_strength =
                    parse_oracle_strength("oracles.snapshot_strength", strength.get_ref())
                        .map_err(|message| {
                            ConfigDiagnostic::at_value(
                                message,
                                "oracles.snapshot_strength",
                                strength.span(),
                                text,
                            )
                        })?;
            }
            if let Some(strength) = oracles.mock_expectation_strength {
                config.oracles.mock_expectation_strength =
                    parse_oracle_strength("oracles.mock_expectation_strength", strength.get_ref())
                        .map_err(|message| {
                            ConfigDiagnostic::at_value(
                                message,
                                "oracles.mock_expectation_strength",
                                strength.span(),
                                text,
                            )
                        })?;
            }
            if let Some(strength) = oracles.broad_error_strength {
                config.oracles.broad_error_strength =
                    parse_oracle_strength("oracles.broad_error_strength", strength.get_ref())
                        .map_err(|message| {
                            ConfigDiagnostic::at_value(
                                message,
                                "oracles.broad_error_strength",
                                strength.span(),
                                text,
                            )
                        })?;
            }
        }
        if let Some(severity) = raw.severity {
            config.severity = merge_severity(config.severity, severity, text)?;
        }
        if let Some(lsp) = raw.lsp {
            if let Some(seam_diagnostics) = lsp.seam_diagnostics {
                config.lsp.seam_diagnostics = Some(seam_diagnostics);
            }
            if let Some(profile) = lsp.diagnostic_profile {
                config.lsp.diagnostic_profile = Some(
                    LspDiagnosticProfile::parse(profile.get_ref()).map_err(|err| {
                        ConfigDiagnostic::at_value(
                            format!(
                                "{err} in [lsp]{}",
                                near_value_hint(profile.get_ref(), &["actionable", "full"])
                            ),
                            "lsp.diagnostic_profile",
                            profile.span(),
                            text,
                        )
                    })?,
                );
            }
        }
        if let Some(reports) = raw.reports
            && let Some(max) = reports.max_related_tests
        {
            // #7353: zero silently empties `related_tests` in every context
            // packet; fail closed like the neighboring keys instead of
            // accepting a value whose only effect is invisible evidence
            // loss. The explicit `--max-related-tests 0` render cap keeps
            // its own deliberate per-invocation contract (#4318).
            if max == 0 {
                return Err("reports.max_related_tests must be at least 1; remove the key for the default (5)".to_string().into());
            }
            config.reports.max_related_tests = max;
        }
        if let Some(suppressions) = raw.suppressions
            && let Some(path) = suppressions.path
        {
            config.suppressions.path = parse_relative_path("suppressions.path", &path)?;
            config.suppressions_path_explicit = true;
        }
        if let Some(languages) = raw.languages {
            if let Some(enabled) = languages.enabled {
                config.languages_enabled_explicit = true;
                (
                    config.languages.enabled,
                    config.languages.uncompiled_configured,
                ) = parse_languages_enabled(&enabled, uncompiled)?;
            }
            if let Some(rust) = languages.rust {
                if let Some(patterns) = rust.generated_file_patterns {
                    config.languages.rust.generated_file_patterns =
                        parse_generated_file_patterns(&patterns)?;
                }
                if let Some(paths) = rust.handwritten_files {
                    config.languages.rust.handwritten_files = parse_handwritten_files(
                        &paths,
                        "languages.rust.handwritten_files",
                        "a Rust `.rs` file",
                        |extension| extension == "rs",
                    )?;
                }
            }
            if let Some(python) = languages.python {
                if let Some(paths) = python.handwritten_files {
                    config.languages.python.handwritten_files = parse_handwritten_files(
                        &paths,
                        "languages.python.handwritten_files",
                        "a Python `.py` file",
                        |extension| extension == "py",
                    )?;
                }
                if let Some(patterns) = python.excluded_file_patterns {
                    config.languages.python.excluded_file_patterns = parse_path_glob_patterns(
                        "languages.python.excluded_file_patterns",
                        &patterns,
                    )?;
                }
            }
            if let Some(typescript) = languages.typescript {
                if let Some(paths) = typescript.handwritten_files {
                    config.languages.typescript.handwritten_files = parse_handwritten_files(
                        &paths,
                        "languages.typescript.handwritten_files",
                        "a TypeScript/JavaScript source file (`.ts`, `.tsx`, `.js`, `.jsx`, `.mts`, `.cts`, `.mjs` or `.cjs`)",
                        crate::analysis::is_ts_js_source_extension,
                    )?;
                }
                if let Some(patterns) = typescript.excluded_file_patterns {
                    config.languages.typescript.excluded_file_patterns = parse_path_glob_patterns(
                        "languages.typescript.excluded_file_patterns",
                        &patterns,
                    )?;
                }
            }
        }
        if let Some(profiles) = raw.profiles {
            config.profiles = parse_profiles(profiles)?;
        }
        if let Some(ts) = raw.typescript {
            config.typescript = TypescriptConfig {
                resolve_tsconfig_paths: ts.resolve_tsconfig_paths.unwrap_or(true),
            };
        }
        if let Some(perl) = raw.perl {
            // #7353: zero used to be silently coerced back to the default
            // by the accessor, so a user meaning "no timeout" got an
            // undocumented 30 s limit; fail closed at parse like the other
            // keys.
            if perl.timeout_ms == Some(0) {
                return Err("perl.timeout_ms must be at least 1 millisecond; remove the key for the default (30000)".to_string().into());
            }
            // #7669: `[perl].producer` is a closed managed-mode selector.
            // Reuse `is_managed_perl_producer` so a typo cannot pass
            // `ripr config validate` and then silently skip managed mode.
            let producer = match perl.producer {
                Some(value) => {
                    let name = value.get_ref();
                    if !crate::app::is_managed_perl_producer(name) {
                        return Err(Box::new(ConfigDiagnostic::at_value(
                            format!(
                                "perl.producer `{name}` is not supported; expected perl-ripr-facts, perllsp, or perl-lsp{}",
                                near_value_hint(name, &["perl-ripr-facts", "perllsp", "perl-lsp"])
                            ),
                            "perl.producer",
                            value.span(),
                            text,
                        )));
                    }
                    Some(name.clone())
                }
                None => None,
            };
            if let Some(executable) = &perl.executable {
                if executable.contains('\0') {
                    return Err("perl.executable must not contain NUL characters; set it to the exporter's path, or remove the key to use the default exporter"
                        .to_string()
                        .into());
                }
                if executable.is_empty() {
                    return Err("perl.executable must not be empty; remove the key to use the default exporter".to_string().into());
                }
            }
            config.perl = PerlConfig {
                producer,
                executable: perl.executable.map(PathBuf::from),
                timeout_ms: perl.timeout_ms.unwrap_or(30_000),
                // Repository config: ripr creates, writes and renames files
                // here, so it must not name a directory outside the checkout.
                cache_dir: perl
                    .cache_dir
                    .map(|path| parse_relative_path("perl.cache_dir", &path))
                    .transpose()?,
            };
        }
        if let Some(overrides) = raw.overrides {
            config.overrides = parse_overrides(overrides, text)?;
            overrides::sync_compiled_overlays(&mut config);
        }
        Ok(config)
    }
}

fn parse_languages_enabled(
    values: &[String],
    uncompiled: UncompiledLanguagePolicy,
) -> Result<(Vec<LanguageId>, Vec<LanguageId>), String> {
    if values.iter().any(|value| value == "javascript")
        && values.iter().any(|value| value == "typescript")
    {
        return Err(
            "languages.enabled lists `javascript` together with `typescript`; `javascript` is an alias for `typescript`, so list only one of them"
                .to_string(),
        );
    }
    let mut parsed = Vec::with_capacity(values.len());
    let mut omitted = Vec::new();
    for value in values {
        let language = match value.as_str() {
            "rust" => LanguageId::Rust,
            "typescript" => LanguageId::TypeScript,
            // JavaScript is analyzed by the TypeScript adapter and is
            // emitted as its own language label in output, so naming it
            // here enables that same adapter instead of failing.
            "javascript" => LanguageId::TypeScript,
            "python" => LanguageId::Python,
            "perl" => LanguageId::Perl,
            other => {
                return Err(format!(
                    "languages.enabled lists unknown language `{other}`; valid values are rust, typescript, javascript (alias for typescript), python, perl (Perl consumes externally-produced fact packets; use --perl-facts <path> or a configured managed [perl].producer){}",
                    suggest::language_abbreviation(other)
                        .map(|name| format!(" ({})", suggest::suggestion_line(name)))
                        .unwrap_or_else(|| near_value_hint(
                            other,
                            &["rust", "typescript", "javascript", "python", "perl"]
                        ))
                ));
            }
        };
        if parsed.contains(&language) || omitted.contains(&language) {
            return Err(format!(
                "languages.enabled lists `{value}` more than once; remove the duplicate"
            ));
        }
        let report = resolve_language_availability(&LanguageAvailabilityInput {
            configured: ConfiguredIntent::Enabled,
            ..LanguageAvailabilityInput::for_language(language)
        });
        if let Some(recovery) = unavailable_recovery(&report) {
            if uncompiled == UncompiledLanguagePolicy::Omit {
                omitted.push(language);
                continue;
            }
            return Err(format!(
                "languages.enabled lists `{value}`, but this ripr binary was built without Cargo feature `{}`; {recovery}",
                report.compile_feature,
            ));
        }
        parsed.push(language);
    }
    Ok((parsed, omitted))
}

fn parse_generated_file_patterns(values: &[String]) -> Result<Vec<String>, String> {
    parse_path_glob_patterns("languages.rust.generated_file_patterns", values)
}

fn parse_path_glob_patterns(field: &str, values: &[String]) -> Result<Vec<String>, String> {
    let mut parsed = Vec::with_capacity(values.len());
    // Set membership keeps duplicate detection linear: a hostile `ripr.toml`
    // may list tens of thousands of entries (#11560).
    let mut seen = std::collections::HashSet::with_capacity(values.len());
    for value in values {
        if value.chars().any(char::is_control) {
            return Err(format!(
                "{field} must not contain control characters; remove them from the entry"
            ));
        }
        let trimmed = value.trim();
        // Before the shared path parser, which normalizes `.` to an empty
        // path and would answer with its generic path example instead.
        if trimmed == "." {
            return Err(format!(
                "{field} must identify a file pattern, not `.`; name the generated files, for example `src/generated/**`"
            ));
        }
        parse_relative_path(field, trimmed)?;
        if !seen.insert(trimmed) {
            return Err(format!(
                "{field} lists `{trimmed}` more than once; remove the duplicate"
            ));
        }
        parsed.push(trimmed.to_string());
    }
    Ok(parsed)
}

fn parse_handwritten_files(
    values: &[String],
    field: &str,
    extension_desc: &str,
    extension_ok: impl Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    let mut parsed = Vec::with_capacity(values.len());
    let mut seen = std::collections::HashSet::with_capacity(values.len());
    for value in values {
        if value.chars().any(char::is_control) {
            return Err(format!(
                "{field} must not contain control characters; remove them from the entry"
            ));
        }
        if value.contains(['*', '?', '[', ']']) {
            return Err(format!(
                "{field} must contain exact file paths, not glob patterns; name each file by its repository-relative path"
            ));
        }
        let path = parse_relative_path(field, value)?;
        if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_none_or(|extension| !extension_ok(extension))
        {
            return Err(format!(
                "{field} must identify {extension_desc}; remove `{value}` or name a file with that extension"
            ));
        }
        let normalized = path.to_string_lossy().replace('\\', "/");
        if !seen.insert(normalized.clone()) {
            return Err(format!(
                "{field} lists `{normalized}` more than once; remove the duplicate"
            ));
        }
        parsed.push(normalized);
    }
    parsed.sort_unstable();
    Ok(parsed)
}

fn parse_overrides(
    raw: Vec<RawOverride>,
    text: &str,
) -> Result<Vec<overrides::ConfigOverride>, Box<ConfigDiagnostic>> {
    let mut parsed = Vec::with_capacity(raw.len());
    for (index, row) in raw.into_iter().enumerate() {
        let selector = match (row.crate_name, row.path) {
            (Some(name), None) => {
                overrides::OverrideSelector::Crate(overrides::parse_crate_selector(&name)?)
            }
            (None, Some(path)) => {
                overrides::OverrideSelector::Path(overrides::parse_path_selector(&path)?)
            }
            (Some(_), Some(_)) => {
                return Err(format!(
                    "[[overrides]] entry {} must set exactly one of crate or path, not both; remove one of them, or split the entry in two",
                    index + 1
                )
                .into());
            }
            (None, None) => {
                return Err(format!(
                    "[[overrides]] entry {} must set crate (Cargo package name) or path (repository-relative glob); add one of them to the entry",
                    index + 1
                )
                .into());
            }
        };
        let severity = row
            .severity
            .map(|raw_severity| parse_partial_severity(raw_severity, text, index))
            .transpose()?;
        let oracles = row
            .oracles
            .map(|raw_oracles| parse_partial_oracles(raw_oracles, text, index))
            .transpose()?;
        if severity
            .as_ref()
            .is_none_or(overrides::PartialSeverityConfig::is_empty)
            && oracles
                .as_ref()
                .is_none_or(overrides::PartialOraclePolicy::is_empty)
        {
            return Err(format!(
                "[[overrides]] entry {} must override severity or oracles; set at least one severity or oracles value in the entry, for example `severity.findings.weakly_exposed = \"info\"`, or remove the entry",
                index + 1
            )
            .into());
        }
        parsed.push(overrides::ConfigOverride {
            selector,
            severity,
            oracles,
            resolved_path_glob: None,
            nested_package_dirs: Vec::new(),
            anchor_roots: Vec::new(),
        });
    }
    Ok(parsed)
}

fn parse_partial_severity(
    raw: RawSeverityConfig,
    text: &str,
    index: usize,
) -> Result<overrides::PartialSeverityConfig, Box<ConfigDiagnostic>> {
    let prefix = format!("overrides[{index}].severity");
    let mut partial = overrides::PartialSeverityConfig::default();
    if let Some(findings) = raw.findings {
        // `exposed` is positive evidence, not debt, so it alone may be turned
        // off (#17602); the other finding classes keep refusing `off`.
        partial.findings.exposed = optional_severity(
            findings.exposed,
            &format!("{prefix}.findings.exposed"),
            true,
            text,
        )?;
        partial.findings.weakly_exposed = optional_severity(
            findings.weakly_exposed,
            &format!("{prefix}.findings.weakly_exposed"),
            false,
            text,
        )?;
        partial.findings.reachable_unrevealed = optional_severity(
            findings.reachable_unrevealed,
            &format!("{prefix}.findings.reachable_unrevealed"),
            false,
            text,
        )?;
        partial.findings.no_static_path = optional_severity(
            findings.no_static_path,
            &format!("{prefix}.findings.no_static_path"),
            false,
            text,
        )?;
        partial.findings.infection_unknown = optional_severity(
            findings.infection_unknown,
            &format!("{prefix}.findings.infection_unknown"),
            false,
            text,
        )?;
        partial.findings.propagation_unknown = optional_severity(
            findings.propagation_unknown,
            &format!("{prefix}.findings.propagation_unknown"),
            false,
            text,
        )?;
        partial.findings.static_unknown = optional_severity(
            findings.static_unknown,
            &format!("{prefix}.findings.static_unknown"),
            false,
            text,
        )?;
    }
    if let Some(seams) = raw.seams {
        partial.seams.strongly_gripped = optional_severity(
            seams.strongly_gripped,
            &format!("{prefix}.seams.strongly_gripped"),
            true,
            text,
        )?;
        partial.seams.weakly_gripped = optional_severity(
            seams.weakly_gripped,
            &format!("{prefix}.seams.weakly_gripped"),
            true,
            text,
        )?;
        partial.seams.ungripped = optional_severity(
            seams.ungripped,
            &format!("{prefix}.seams.ungripped"),
            true,
            text,
        )?;
        partial.seams.reachable_unrevealed = optional_severity(
            seams.reachable_unrevealed,
            &format!("{prefix}.seams.reachable_unrevealed"),
            true,
            text,
        )?;
        partial.seams.activation_unknown = optional_severity(
            seams.activation_unknown,
            &format!("{prefix}.seams.activation_unknown"),
            true,
            text,
        )?;
        partial.seams.propagation_unknown = optional_severity(
            seams.propagation_unknown,
            &format!("{prefix}.seams.propagation_unknown"),
            true,
            text,
        )?;
        partial.seams.observation_unknown = optional_severity(
            seams.observation_unknown,
            &format!("{prefix}.seams.observation_unknown"),
            true,
            text,
        )?;
        partial.seams.discrimination_unknown = optional_severity(
            seams.discrimination_unknown,
            &format!("{prefix}.seams.discrimination_unknown"),
            true,
            text,
        )?;
        partial.seams.opaque =
            optional_severity(seams.opaque, &format!("{prefix}.seams.opaque"), true, text)?;
        partial.seams.intentional = optional_severity(
            seams.intentional,
            &format!("{prefix}.seams.intentional"),
            true,
            text,
        )?;
        partial.seams.suppressed = optional_severity(
            seams.suppressed,
            &format!("{prefix}.seams.suppressed"),
            true,
            text,
        )?;
    }
    Ok(partial)
}

fn parse_partial_oracles(
    raw: RawOraclePolicy,
    text: &str,
    index: usize,
) -> Result<overrides::PartialOraclePolicy, Box<ConfigDiagnostic>> {
    let prefix = format!("overrides[{index}].oracles");
    Ok(overrides::PartialOraclePolicy {
        snapshot_strength: optional_oracle_strength(
            raw.snapshot_strength,
            &format!("{prefix}.snapshot_strength"),
            text,
        )?,
        mock_expectation_strength: optional_oracle_strength(
            raw.mock_expectation_strength,
            &format!("{prefix}.mock_expectation_strength"),
            text,
        )?,
        broad_error_strength: optional_oracle_strength(
            raw.broad_error_strength,
            &format!("{prefix}.broad_error_strength"),
            text,
        )?,
    })
}

fn optional_severity(
    raw: Option<toml::Spanned<String>>,
    field: &str,
    allow_off: bool,
    text: &str,
) -> Result<Option<ConfigSeverity>, Box<ConfigDiagnostic>> {
    raw.map(|value| {
        parse_severity(field, value.get_ref(), allow_off).map_err(|message| {
            Box::new(ConfigDiagnostic::at_value(
                message,
                field,
                value.span(),
                text,
            ))
        })
    })
    .transpose()
}

fn optional_oracle_strength(
    raw: Option<toml::Spanned<String>>,
    field: &str,
    text: &str,
) -> Result<Option<OracleStrength>, Box<ConfigDiagnostic>> {
    raw.map(|value| {
        parse_oracle_strength(field, value.get_ref()).map_err(|message| {
            Box::new(ConfigDiagnostic::at_value(
                message,
                field,
                value.span(),
                text,
            ))
        })
    })
    .transpose()
}

fn parse_profiles(raw: RawProfilesConfig) -> Result<ProfilesConfig, String> {
    Ok(ProfilesConfig {
        bun_ub: raw.bun_ub.map(parse_bun_ub_profile).transpose()?,
    })
}

fn parse_bun_ub_profile(raw: RawBunUbProfileConfig) -> Result<BunUbProfileConfig, String> {
    let test_roots = raw
        .test_roots
        .ok_or_else(|| "profiles.bun_ub.test_roots is required".to_string())?;
    if test_roots.is_empty() {
        return Err("profiles.bun_ub.test_roots must list at least one test root; add the glob for your Bun tests, for example `test/**/*.ts`".to_string());
    }
    let mut parsed_roots = Vec::with_capacity(test_roots.len());
    let mut seen = std::collections::HashSet::with_capacity(test_roots.len());
    for root in test_roots {
        let trimmed = root.trim();
        parse_relative_path("profiles.bun_ub.test_roots", trimmed)?;
        if !seen.insert(trimmed.to_string()) {
            return Err(format!(
                "profiles.bun_ub.test_roots lists `{trimmed}` more than once; remove the duplicate"
            ));
        }
        parsed_roots.push(trimmed.to_string());
    }
    let bridge_hints = raw
        .bridge_hints
        .ok_or_else(|| "profiles.bun_ub.bridge_hints is required".to_string())
        .and_then(|path| parse_relative_path("profiles.bun_ub.bridge_hints", &path))?;
    Ok(BunUbProfileConfig {
        test_roots: parsed_roots,
        bridge_hints,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    analysis: Option<RawAnalysisConfig>,
    oracles: Option<RawOraclePolicy>,
    severity: Option<RawSeverityConfig>,
    lsp: Option<RawLspConfig>,
    reports: Option<RawReportsConfig>,
    suppressions: Option<RawSuppressionsConfig>,
    languages: Option<RawLanguagesConfig>,
    profiles: Option<RawProfilesConfig>,
    typescript: Option<RawTypescriptConfig>,
    perl: Option<RawPerlConfig>,
    overrides: Option<Vec<RawOverride>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawOverride {
    #[serde(rename = "crate")]
    crate_name: Option<String>,
    path: Option<String>,
    severity: Option<RawSeverityConfig>,
    oracles: Option<RawOraclePolicy>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawTypescriptConfig {
    resolve_tsconfig_paths: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawLanguagesConfig {
    enabled: Option<Vec<String>>,
    rust: Option<RawRustLanguageConfig>,
    python: Option<RawPythonLanguageConfig>,
    typescript: Option<RawTypescriptLanguageConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawRustLanguageConfig {
    generated_file_patterns: Option<Vec<String>>,
    handwritten_files: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawPythonLanguageConfig {
    handwritten_files: Option<Vec<String>>,
    excluded_file_patterns: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawTypescriptLanguageConfig {
    handwritten_files: Option<Vec<String>>,
    excluded_file_patterns: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawPerlConfig {
    producer: Option<toml::Spanned<String>>,
    executable: Option<String>,
    timeout_ms: Option<u64>,
    cache_dir: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawProfilesConfig {
    bun_ub: Option<RawBunUbProfileConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawBunUbProfileConfig {
    test_roots: Option<Vec<String>>,
    bridge_hints: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawAnalysisConfig {
    mode: Option<toml::Spanned<String>>,
    include_unchanged_tests: Option<bool>,
    base_ref: Option<toml::Spanned<String>>,
    production_like_targets: Option<Vec<String>>,
    test_harnesses: Option<Vec<RawTestHarnessRegistration>>,
}

/// Raw `[analysis.test_harnesses]` entry (#3532). Every field is exact:
/// unknown values, root escapes, and kind/adapter mismatches fail closed
/// at parse time with named errors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawTestHarnessRegistration {
    registration_id: Option<String>,
    target: Option<String>,
    kind: Option<String>,
    adapter: Option<String>,
    marker: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawOraclePolicy {
    snapshot_strength: Option<toml::Spanned<String>>,
    mock_expectation_strength: Option<toml::Spanned<String>>,
    broad_error_strength: Option<toml::Spanned<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawLspConfig {
    seam_diagnostics: Option<bool>,
    diagnostic_profile: Option<toml::Spanned<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawReportsConfig {
    max_related_tests: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawSuppressionsConfig {
    path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawSeverityConfig {
    findings: Option<RawFindingSeverityConfig>,
    seams: Option<RawSeamSeverityConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawFindingSeverityConfig {
    exposed: Option<toml::Spanned<String>>,
    weakly_exposed: Option<toml::Spanned<String>>,
    reachable_unrevealed: Option<toml::Spanned<String>>,
    no_static_path: Option<toml::Spanned<String>>,
    infection_unknown: Option<toml::Spanned<String>>,
    propagation_unknown: Option<toml::Spanned<String>>,
    static_unknown: Option<toml::Spanned<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawSeamSeverityConfig {
    strongly_gripped: Option<toml::Spanned<String>>,
    weakly_gripped: Option<toml::Spanned<String>>,
    ungripped: Option<toml::Spanned<String>>,
    reachable_unrevealed: Option<toml::Spanned<String>>,
    activation_unknown: Option<toml::Spanned<String>>,
    propagation_unknown: Option<toml::Spanned<String>>,
    observation_unknown: Option<toml::Spanned<String>>,
    discrimination_unknown: Option<toml::Spanned<String>>,
    opaque: Option<toml::Spanned<String>>,
    intentional: Option<toml::Spanned<String>>,
    suppressed: Option<toml::Spanned<String>>,
}

fn merge_severity(
    mut current: SeverityConfig,
    raw: RawSeverityConfig,
    text: &str,
) -> Result<SeverityConfig, Box<ConfigDiagnostic>> {
    if let Some(findings) = raw.findings {
        merge_finding_severity(&mut current.findings, findings, text)?;
    }
    if let Some(seams) = raw.seams {
        merge_seam_severity(&mut current.seams, seams, text)?;
    }
    Ok(current)
}

fn merge_finding_severity(
    current: &mut FindingSeverityConfig,
    raw: RawFindingSeverityConfig,
    text: &str,
) -> Result<(), Box<ConfigDiagnostic>> {
    assign_severity(
        &mut current.exposed,
        raw.exposed,
        "severity.findings.exposed",
        // Positive evidence, not debt: `off` keeps exposed findings out of
        // SARIF, GitHub annotations and editor diagnostics (#17602).
        true,
        text,
    )?;
    assign_severity(
        &mut current.weakly_exposed,
        raw.weakly_exposed,
        "severity.findings.weakly_exposed",
        false,
        text,
    )?;
    assign_severity(
        &mut current.reachable_unrevealed,
        raw.reachable_unrevealed,
        "severity.findings.reachable_unrevealed",
        false,
        text,
    )?;
    assign_severity(
        &mut current.no_static_path,
        raw.no_static_path,
        "severity.findings.no_static_path",
        false,
        text,
    )?;
    assign_severity(
        &mut current.infection_unknown,
        raw.infection_unknown,
        "severity.findings.infection_unknown",
        false,
        text,
    )?;
    assign_severity(
        &mut current.propagation_unknown,
        raw.propagation_unknown,
        "severity.findings.propagation_unknown",
        false,
        text,
    )?;
    assign_severity(
        &mut current.static_unknown,
        raw.static_unknown,
        "severity.findings.static_unknown",
        false,
        text,
    )?;
    Ok(())
}

fn merge_seam_severity(
    current: &mut SeamSeverityConfig,
    raw: RawSeamSeverityConfig,
    text: &str,
) -> Result<(), Box<ConfigDiagnostic>> {
    assign_severity(
        &mut current.strongly_gripped,
        raw.strongly_gripped,
        "severity.seams.strongly_gripped",
        true,
        text,
    )?;
    assign_severity(
        &mut current.weakly_gripped,
        raw.weakly_gripped,
        "severity.seams.weakly_gripped",
        true,
        text,
    )?;
    assign_severity(
        &mut current.ungripped,
        raw.ungripped,
        "severity.seams.ungripped",
        true,
        text,
    )?;
    assign_severity(
        &mut current.reachable_unrevealed,
        raw.reachable_unrevealed,
        "severity.seams.reachable_unrevealed",
        true,
        text,
    )?;
    assign_severity(
        &mut current.activation_unknown,
        raw.activation_unknown,
        "severity.seams.activation_unknown",
        true,
        text,
    )?;
    assign_severity(
        &mut current.propagation_unknown,
        raw.propagation_unknown,
        "severity.seams.propagation_unknown",
        true,
        text,
    )?;
    assign_severity(
        &mut current.observation_unknown,
        raw.observation_unknown,
        "severity.seams.observation_unknown",
        true,
        text,
    )?;
    assign_severity(
        &mut current.discrimination_unknown,
        raw.discrimination_unknown,
        "severity.seams.discrimination_unknown",
        true,
        text,
    )?;
    assign_severity(
        &mut current.opaque,
        raw.opaque,
        "severity.seams.opaque",
        true,
        text,
    )?;
    assign_severity(
        &mut current.intentional,
        raw.intentional,
        "severity.seams.intentional",
        true,
        text,
    )?;
    assign_severity(
        &mut current.suppressed,
        raw.suppressed,
        "severity.seams.suppressed",
        true,
        text,
    )?;
    Ok(())
}

fn assign_severity(
    target: &mut ConfigSeverity,
    raw: Option<toml::Spanned<String>>,
    field: &str,
    allow_off: bool,
    text: &str,
) -> Result<(), Box<ConfigDiagnostic>> {
    if let Some(value) = raw {
        *target = parse_severity(field, value.get_ref(), allow_off)
            .map_err(|message| ConfigDiagnostic::at_value(message, field, value.span(), text))?;
    }
    Ok(())
}

/// ` (did you mean `x`?)` when a rejected closed-set value is one of the
/// accepted spellings in another case, padded with whitespace, or a small
/// typo of one; empty otherwise. Values are case-sensitive, so `Draft` fails
/// the load, and without this the error lists every accepted value but does
/// not say which one was meant. The hint is built from the fixed accepted
/// names, never from file text.
///
/// A value that differs from an accepted one only in its word separator
/// (`perl_lsp`, `perl lsp`) names that one before edit distance is consulted.
/// `perl_lsp` is one edit from both `perllsp` and `perl-lsp`, and the distance
/// tie would otherwise go to whichever is listed first.
fn near_value_hint(value: &str, accepted: &[&'static str]) -> String {
    suggest::near_value(value, accepted)
        .map(|nearest| format!(" ({})", suggest::suggestion_line(nearest)))
        .unwrap_or_default()
}

/// Unicode format characters (the common category Cf ones: bidi overrides, zero-width joiners,
/// BOM) are invisible in a terminal and can disguise a ref's real spelling.
fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}'
        | '\u{08E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}' | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

/// Grammar of `analysis.base_ref` (#17771): one non-empty Git revision
/// spelling with no whitespace or control characters, and not an option-like
/// leading `-` (no revision starts with one). The reason never echoes the
/// configured value.
fn validate_base_ref_value(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(
            "analysis.base_ref must not be empty; name a branch such as \"develop\" or remove the key"
                .to_string(),
        );
    }
    if value.starts_with('-') {
        return Err(
            "analysis.base_ref must not start with `-`, which no Git revision does; name a branch such as \"develop\""
                .to_string(),
        );
    }
    if value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || is_format_char(c))
    {
        return Err(
            "analysis.base_ref must not contain whitespace, control or invisible format characters; name one Git ref such as \"develop\""
                .to_string(),
        );
    }
    Ok(())
}

fn parse_mode_value(value: &str) -> Result<Mode, String> {
    match value {
        "instant" => Ok(Mode::Instant),
        "draft" => Ok(Mode::Draft),
        "fast" => Ok(Mode::Fast),
        "deep" => Ok(Mode::Deep),
        "ready" => Ok(Mode::Ready),
        _ => Err(format!(
            "analysis.mode `{value}` is not supported; expected instant, draft, fast, deep, or ready{}",
            near_value_hint(value, &["instant", "draft", "fast", "deep", "ready"])
        )),
    }
}

fn parse_oracle_strength(field: &str, value: &str) -> Result<OracleStrength, String> {
    match value {
        "strong" => Ok(OracleStrength::Strong),
        "medium" => Ok(OracleStrength::Medium),
        "weak" => Ok(OracleStrength::Weak),
        "smoke" => Ok(OracleStrength::Smoke),
        "none" => Ok(OracleStrength::None),
        "unknown" => Ok(OracleStrength::Unknown),
        _ => Err(format!(
            "{field} `{value}` is not supported; expected strong, medium, weak, smoke, none, or unknown{}",
            near_value_hint(
                value,
                &["strong", "medium", "weak", "smoke", "none", "unknown"]
            )
        )),
    }
}

fn parse_severity(field: &str, value: &str, allow_off: bool) -> Result<ConfigSeverity, String> {
    match value {
        "info" => Ok(ConfigSeverity::Info),
        "warning" => Ok(ConfigSeverity::Warning),
        "note" => Ok(ConfigSeverity::Note),
        "off" if allow_off => Ok(ConfigSeverity::Off),
        "off" => Err(format!(
            "{field} cannot be `off`; use suppressions for accepted debt"
        )),
        _ => Err(format!(
            "{field} `{value}` is not supported; expected {}{}",
            if allow_off {
                "info, warning, note, or off"
            } else {
                "info, warning, or note"
            },
            near_value_hint(
                value,
                if allow_off {
                    &["info", "warning", "note", "off"]
                } else {
                    &["info", "warning", "note"]
                }
            )
        )),
    }
}

fn parse_relative_path(field: &str, value: &str) -> Result<PathBuf, String> {
    // TOML permits escaped NULs, but filesystem paths cannot contain them.
    // Reject them here instead of validating a path that later looks absent
    // (Path::exists) or fails to open. Do not echo the control byte.
    if value.contains('\0') {
        return Err(format!(
            "{field} must not contain NUL characters; remove the escaped NUL from the path"
        ));
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{field} must not be empty; give a repository-relative path"
        ));
    }
    if trimmed.contains('\\') {
        return Err(format!(
            "{field} `{value}` uses backslashes; use `/` separators"
        ));
    }
    if trimmed.contains(':') {
        return Err(format!(
            "{field} `{value}` uses a drive or scheme prefix; use a repository-relative path"
        ));
    }
    // `.` segments are normalized away rather than rejected: shared path
    // settings legitimately carry `./` prefixes, and canonical target
    // identity needs `./tests/a.rs` and `tests/a.rs` to be one path.
    // Normalization stays on the `/`-separated string form so the stored
    // path keeps its workspace-relative display on every host.
    if trimmed.starts_with('/') {
        return Err(format!(
            "{field} `{value}` uses a leading `/`; use a repository-relative path"
        ));
    }
    let normalized = trimmed
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("/");
    if normalized.is_empty() {
        return Err(format!(
            "{field} `{value}` must name a path; give a repository-relative path such as `src/lib.rs`"
        ));
    }
    let path = PathBuf::from(&normalized);
    if path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(format!(
            "{field} `{value}` must stay within the repository; remove the `..` segments and use a repository-relative path"
        ));
    }
    Ok(path)
}

/// Parse and validate `[analysis.test_harnesses]` entries (#3532).
///
/// Fail-closed rules, each with a named error:
/// - every field is required (missing fields fail, not default);
/// - `target` must be a repository-relative path ([`parse_relative_path`]);
/// - `kind` and `adapter` must be known values (unknown versions fail
///   closed) and must match each other;
/// - `marker` must be an exact identifier path — no wildcards, globs,
///   prefixes, or attribute arguments;
/// - duplicate `registration_id`s or two registrations claiming the same
///   `target` are non-clean and named.
fn parse_test_harness_registrations(
    registrations: Vec<RawTestHarnessRegistration>,
) -> Result<Vec<TestHarnessRegistration>, String> {
    let mut parsed = Vec::with_capacity(registrations.len());
    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_targets = std::collections::BTreeSet::new();
    for (index, raw) in registrations.into_iter().enumerate() {
        let position = format!("analysis.test_harnesses[{index}]");
        let registration_id = required_text(&position, "registration_id", raw.registration_id)?;
        if !seen_ids.insert(registration_id.clone()) {
            return Err(format!(
                "{position}: registration_id `{registration_id}` is registered twice; conflicting registrations fail closed"
            ));
        }
        let target = parse_relative_path(
            &format!("{position}.target"),
            &required_text(&position, "target", raw.target)?,
        )?;
        if !seen_targets.insert(normalize_identity_path(&target)) {
            return Err(format!(
                "{position}: target `{}` is claimed by two registrations; conflicting registrations fail closed",
                target.to_string_lossy().replace('\\', "/")
            ));
        }
        let kind = TestHarnessKind::parse(&required_text(&position, "kind", raw.kind)?)?;
        let adapter =
            TestHarnessAdapter::parse(&required_text(&position, "adapter", raw.adapter)?)?;
        if !adapter.supports_kind(kind) {
            return Err(format!(
                "{position}: adapter `{}` does not support kind `{}`; the mismatch fails closed. Use adapter `{}` with kind `{}`, or `{}` with kind `{}`",
                adapter.as_str(),
                kind.as_str(),
                TestHarnessAdapter::LibtestMimicV1.as_str(),
                TestHarnessKind::CustomHarnessTarget.as_str(),
                TestHarnessAdapter::ExactAttributeV1.as_str(),
                TestHarnessKind::RegisteredAttribute.as_str()
            ));
        }
        let marker = required_text(&position, "marker", raw.marker)?;
        if !marker_path_is_exact(&marker) {
            return Err(format!(
                "{position}: marker `{marker}` must be an exact identifier path (e.g. `libtest_mimic`, `myco::contract_test`) without wildcards, prefixes, or arguments"
            ));
        }
        parsed.push(TestHarnessRegistration {
            registration_id,
            target,
            kind,
            adapter,
            marker,
        });
    }
    Ok(parsed)
}

fn required_text(position: &str, field: &str, value: Option<String>) -> Result<String, String> {
    match value {
        Some(text) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Some(_) => Err(format!(
            "{position}.{field} must not be empty; set it to a value, or remove the registration"
        )),
        None => Err(format!("{position}.{field} is required")),
    }
}

fn normalize_identity_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Exact marker paths only: `::`-separated Rust identifiers, no
/// wildcards, globs, whitespace, or attribute arguments. A lookalike
/// marker (`myco::contract_test*`, `myco::contract_test(`) never parses.
fn marker_path_is_exact(marker: &str) -> bool {
    !marker.is_empty()
        && marker.split("::").all(|segment| {
            let mut characters = segment.chars();
            matches!(characters.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
                && characters.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
        })
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "Tests assert an expected config diagnostic via `.expect_err(\"why\")`; the closure-style helper makes the expected failure mode part of the assertion message."
)]
mod tests;

/// Typed `config_for_candidate` failure (#6956): a stalled
/// candidate-tree config read stays a timeout so the refusal names
/// `git_invocation_timeout`, never `config_invalid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidateConfigError {
    Timeout {
        operation: String,
        timeout_ms: u128,
        spawned: bool,
    },
    Other(String),
}

impl std::fmt::Display for CandidateConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout {
                operation,
                timeout_ms,
                spawned,
            } => crate::core_error::CoreError::git_invocation_timeout(
                operation.clone(),
                *timeout_ms,
                *spawned,
            )
            .fmt(formatter),
            Self::Other(message) => formatter.write_str(message),
        }
    }
}

const CANDIDATE_CONFIG_PARSE_HINT: &str = concat!(
    "Fix the error above in the candidate's ripr.toml, or remove that file ",
    "to use the built-in defaults; create a new candidate tree and rerun ",
    "with its --candidate-tree value. Editing only the working-tree file ",
    "does not change this candidate."
);

/// The config a bound immutable-subject run uses (#3279 R4): the
/// candidate tree's own `ripr.toml` when the tree carries one, else the
/// default config. The worktree file (already loaded as `worktree`)
/// contributes nothing — `source_path`/`source_text` are cleared so the
/// recorded identity cannot claim the worktree file as its source.
///
/// The config read honors the run's effective git deadline (#6956), so
/// `--git-timeout`/`RIPR_GIT_TIMEOUT` (and `0` for no deadline) reach it
/// like every other git wait, and the timeout repair guidance stays
/// effective.
pub(crate) fn config_for_candidate(
    subject: &crate::domain::GitCandidateSubject,
    worktree: &RiprConfig,
    git_timeout: Option<std::time::Duration>,
) -> Result<RiprConfig, CandidateConfigError> {
    use crate::domain::GitCandidateSubjectError;
    let bytes =
        crate::analysis::git_candidate_execution::candidate_config_bytes(subject, git_timeout)
            .map_err(|error| match error {
                GitCandidateSubjectError::ExecutionTimedOut {
                    operation,
                    timeout_ms,
                    spawned,
                } => CandidateConfigError::Timeout {
                    operation,
                    timeout_ms,
                    spawned,
                },
                other => CandidateConfigError::Other(other.to_string()),
            })?;
    let Some(text) = bytes else {
        // Pure default: no worktree fact may enter a subject run
        // (#3279 review B1 — the worktree's enabled-languages list is
        // mutable state, and toggling it flipped subject completeness).
        // Binary capability is already inside the default config.
        let _ = worktree;
        return Ok(RiprConfig::default());
    };
    let mut config = parse_config(&text).map_err(|err| {
        CandidateConfigError::Other(format!(
            "candidate tree ripr.toml: {}\n{CANDIDATE_CONFIG_PARSE_HINT}",
            err.trim_end()
        ))
    })?;
    config.source_path = None;
    config.source_text = Some(text);
    if config.has_crate_override_selectors() {
        let manifests = crate::analysis::git_candidate_execution::candidate_cargo_toml_manifests(
            subject,
            git_timeout,
        )
        .map_err(|error| match error {
            GitCandidateSubjectError::ExecutionTimedOut {
                operation,
                timeout_ms,
                spawned,
            } => CandidateConfigError::Timeout {
                operation,
                timeout_ms,
                spawned,
            },
            other => CandidateConfigError::Other(other.to_string()),
        })?;
        config
            .bind_workspace_crates(overrides::crates_from_listed_manifests(&manifests))
            .map_err(|err| {
                CandidateConfigError::Other(format!(
                    "candidate tree ripr.toml: {}\n{CANDIDATE_CONFIG_PARSE_HINT}",
                    err.trim_end()
                ))
            })?;
    }
    Ok(config)
}
