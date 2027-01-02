//! Language identity and adapter status vocabulary.
//!
//! See `docs/specs/RIPR-SPEC-0026-language-adapter-contract.md`.
//!
//! These are pure-data enums shared between the analysis adapter layer and
//! the output renderers that emit additive optional language metadata fields.

use std::path::Path;

/// Program prefix of a generated pytest verify command.
///
/// `python -m pytest` rather than bare `pytest`: `-m` puts the working
/// directory on `sys.path`, so a flat-layout package at the repository root
/// imports without a `pythonpath` setting, where bare `pytest` fails
/// collection with `ModuleNotFoundError`. The interpreter is spelled `python`,
/// like the unittest route's `python -m unittest`: inside a virtual
/// environment, where pytest is normally installed, `python` names the
/// environment's interpreter on Linux, macOS and Windows alike, while
/// `python3` is absent from Windows virtual environments. This is the
/// fallback when no project virtual environment is found; on POSIX the Python
/// producer substitutes a project `.venv/bin/python` or `venv/bin/python`
/// (see [`PYTEST_VERIFY_INTERPRETERS`], #13801).
pub const PYTEST_VERIFY_PROGRAM: &str = "python -m pytest";

/// Whether a verify command runs pytest.
///
/// Accepts the generated `python -m pytest ...` form and the bare
/// `pytest ...` form earlier artifacts and recorded evals carry, so a
/// consumer reading either keeps its pytest-specific behavior.
pub fn is_pytest_verify_command(command: &str) -> bool {
    pytest_verify_interpreter(command).is_some()
        || command
            .strip_prefix("pytest")
            .is_some_and(|rest| rest.starts_with(' '))
}

/// Interpreters a generated pytest verify command may name (#13801): PATH
/// `python`, or the root-relative POSIX interpreter of a project virtualenv
/// that the Python producer found statically at the selected root.
pub const PYTEST_VERIFY_INTERPRETERS: [&str; 3] = ["python", ".venv/bin/python", "venv/bin/python"];

/// The interpreter of a generated `<interpreter> -m pytest <selector>`
/// command, when it is one of [`PYTEST_VERIFY_INTERPRETERS`].
pub fn pytest_verify_interpreter(command: &str) -> Option<&'static str> {
    PYTEST_VERIFY_INTERPRETERS.into_iter().find(|interpreter| {
        command
            .strip_prefix(interpreter)
            .and_then(|rest| rest.strip_prefix(" -m pytest "))
            .is_some_and(|selector| !selector.trim().is_empty())
    })
}

/// The set of source languages an adapter can report.
///
/// `Rust` is the reference language. `TypeScript`, `JavaScript`, `Python`,
/// and `Perl` are preview surfaces added in later work items.
/// JavaScript is implemented by the TypeScript-family adapter and remains
/// separately labeled in output. Adding a new variant here is a deliberate
/// contract change and must update RIPR-SPEC-0026.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageId {
    /// Rust, the reference language.
    Rust,
    /// TypeScript, analyzed by the TypeScript-family adapter.
    TypeScript,
    /// JavaScript, analyzed by the TypeScript-family adapter and labeled
    /// separately in output.
    JavaScript,
    /// Python, a preview adapter.
    Python,
    /// Perl, a preview adapter.
    Perl,
}

/// Language identities reserved for preview consumers outside the analyzer registry.
/// A preview token cannot be used as the language of a finding.
#[cfg(feature = "go-identity-preview")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PreviewLanguageId {
    /// Reserved Go identity, serialized as the lowercase token `go`.
    Go,
}

#[cfg(feature = "go-identity-preview")]
impl serde::Serialize for PreviewLanguageId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Go => serializer.serialize_str("go"),
        }
    }
}

#[cfg(feature = "go-identity-preview")]
impl<'de> serde::Deserialize<'de> for PreviewLanguageId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PreviewToken;

        impl serde::de::Visitor<'_> for PreviewToken {
            type Value = PreviewLanguageId;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("the string \"go\"")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                match value {
                    "go" => Ok(PreviewLanguageId::Go),
                    other => Err(E::unknown_variant(other, &["go"])),
                }
            }
        }

        deserializer.deserialize_str(PreviewToken)
    }
}

#[cfg(feature = "go-identity-preview")]
impl PreviewLanguageId {
    /// Human-facing name of the reserved language.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Go => "Go",
        }
    }
}

impl LanguageId {
    /// Every language id, in declaration order.
    pub const ALL: [LanguageId; 5] = [
        LanguageId::Rust,
        LanguageId::TypeScript,
        LanguageId::JavaScript,
        LanguageId::Python,
        LanguageId::Perl,
    ];

    /// Human-facing language name for prose (`TypeScript`, `JavaScript`),
    /// distinct from the lowercase wire string returned by [`Self::as_str`].
    pub fn display_name(self) -> &'static str {
        match self {
            LanguageId::Rust => "Rust",
            LanguageId::TypeScript => "TypeScript",
            LanguageId::JavaScript => "JavaScript",
            LanguageId::Python => "Python",
            LanguageId::Perl => "Perl",
        }
    }

    /// Display name for a wire string, or `None` for an unknown language.
    pub fn display_name_for_wire(wire: &str) -> Option<&'static str> {
        Self::ALL
            .into_iter()
            .find(|language| language.as_str() == wire)
            .map(Self::display_name)
    }

    /// Stable wire string used when this id is serialized into the additive
    /// optional `language` output field.
    pub fn as_str(&self) -> &'static str {
        match self {
            LanguageId::Rust => "rust",
            LanguageId::TypeScript => "typescript",
            LanguageId::JavaScript => "javascript",
            LanguageId::Python => "python",
            LanguageId::Perl => "perl",
        }
    }

    /// Inverse of [`LanguageId::as_str`] for the stable wire string.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "rust" => Some(LanguageId::Rust),
            "typescript" => Some(LanguageId::TypeScript),
            "javascript" => Some(LanguageId::JavaScript),
            "python" => Some(LanguageId::Python),
            "perl" => Some(LanguageId::Perl),
            _ => None,
        }
    }

    /// Whether this crate's `lang-*` Cargo feature for this language is
    /// enabled; JavaScript shares `lang-typescript`. `ripr` forwards its
    /// adapter features here, so inside `ripr` this matches whether the adapter
    /// is compiled. In a standalone `ripr-contract` build the features are
    /// markers only: its defaults enable Rust, TypeScript and Python without
    /// any adapter.
    pub fn is_available(self) -> bool {
        match self {
            LanguageId::Rust => cfg!(feature = "lang-rust"),
            LanguageId::TypeScript => cfg!(feature = "lang-typescript"),
            LanguageId::JavaScript => cfg!(feature = "lang-typescript"),
            LanguageId::Python => cfg!(feature = "lang-python"),
            LanguageId::Perl => cfg!(feature = "lang-perl"),
        }
    }

    /// The Cargo feature that compiles this language's adapter.
    pub fn required_feature(self) -> &'static str {
        match self {
            LanguageId::Rust => "lang-rust",
            LanguageId::TypeScript => "lang-typescript",
            LanguageId::JavaScript => "lang-typescript",
            LanguageId::Python => "lang-python",
            LanguageId::Perl => "lang-perl",
        }
    }

    /// What a user needs before this language can be analyzed when its
    /// adapter is not compiled into this ripr binary.
    ///
    /// Single text owner for every surface that reports an unavailable
    /// adapter (the check note, JSON/diff-report `why`, the typed outcome
    /// recovery, the pipeline run reason, the `languages.enabled` config
    /// error, doctor, and pilot's unavailable notice, which delegates here).
    /// Perl names both prerequisites because enabling
    /// `perl` in `ripr.toml` is not enough on its own: the adapter only
    /// consumes packets from an external fact exporter, and the canonical
    /// exporter is not yet published. Bounded well under the 512-character
    /// analysis-outcome detail limit.
    pub fn unavailable_adapter_recovery(self) -> String {
        match self {
            LanguageId::Perl => format!(
                "Perl analysis is not available from this ripr binary. It needs both a ripr build with Cargo feature `lang-perl` (`cargo install ripr --features lang-perl`) and a compatible Perl fact exporter (`{PERL_FACT_EXPORTER}`), which is not yet published; no released ripr setup analyzes Perl yet, and adding `perl` to ripr.toml [languages] alone does not enable it"
            ),
            // The TypeScript adapter analyzes the whole TS/JS family, and a
            // JavaScript-only diff is disclosed under it (#4555).
            LanguageId::TypeScript => format!(
                "rebuild ripr with Cargo feature `{}` to analyze TypeScript and JavaScript files",
                LanguageId::TypeScript.required_feature()
            ),
            other => format!(
                "rebuild ripr with Cargo feature `{}` to analyze {} files",
                other.required_feature(),
                other.as_str()
            ),
        }
    }

    /// Plain notice for a language whose adapter is not compiled into this
    /// binary, or `None` when it is.
    ///
    /// Routes a user onward (currently `ripr pilot`) by restating the
    /// [`LanguageId::unavailable_adapter_recovery`] wording, so every surface
    /// names the same prerequisites.
    pub fn unavailable_adapter_notice(self) -> Option<String> {
        if self.is_available() {
            return None;
        }
        let recovery = self.unavailable_adapter_recovery();
        if recovery.ends_with('.') {
            Some(recovery)
        } else {
            Some(format!("{recovery}."))
        }
    }

    /// Extra prerequisite that enabling this language in `ripr.toml` does not
    /// satisfy on its own, for builds where the adapter IS compiled in.
    ///
    /// Perl consumes externally produced fact packets, so enabling it still
    /// needs a packet (`--perl-facts`) or a compatible managed exporter.
    /// Other preview languages have no such prerequisite.
    pub fn enable_prerequisite(self) -> Option<String> {
        match self {
            LanguageId::Perl => Some(format!(
                "Perl also needs a fact packet: {}",
                perl_fact_packet_guidance()
            )),
            _ => None,
        }
    }
}

/// Canonical name of the external Perl fact exporter that managed producer
/// mode invokes (`<exporter> ripr-facts --schema ...`). It is not yet
/// published, so no surface may present Perl analysis as installable.
pub const PERL_FACT_EXPORTER: &str = "perl-ripr-facts";

/// How to supply a Perl fact packet, shared by the enable prerequisite and
/// the adapter's `unavailable` reason so the two cannot diverge.
pub fn perl_fact_packet_guidance() -> String {
    format!(
        "pass --perl-facts <packet.json>, or configure [perl].producer with a compatible Perl fact exporter (`{PERL_FACT_EXPORTER}`, not yet published)"
    )
}

/// Shallow Rust markers used only to decide whether an enablement tip should
/// name `rust` (#7648). Matches doctor's `detect_languages` Rust arm:
/// `Cargo.toml` at the root, or a `.rs` file at the root, `src/`, or one
/// child directory. This is not adapter routing and does not change which
/// files analysis admits.
pub fn rust_markers_at(root: &Path) -> bool {
    root.join("Cargo.toml").exists() || shallow_has_extension(root, "rs")
}

/// A `Cargo.toml` one or two directories below `root` (`backend/Cargo.toml`,
/// `crates/core/Cargo.toml`), not counting hidden, `target`, `node_modules` or
/// `vendor` trees. Mixed-language repos whose root has no Rust marker still
/// carry Rust sources `ripr check` analyzes when this holds (#7648, #21849).
pub fn enablement_tip_nested_cargo(root: &Path) -> bool {
    searchable_child_dirs(root).iter().any(|child| {
        child.join("Cargo.toml").is_file()
            || searchable_child_dirs(child)
                .iter()
                .any(|grandchild| grandchild.join("Cargo.toml").is_file())
    })
}

/// Whether an enablement tip's `[languages] enabled` list must name `rust`:
/// the root has Rust markers ([`rust_markers_at`]), or a Cargo manifest sits
/// below it (`backend/Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml`, #21979),
/// at most eight directories down. The second form is the mixed-language
/// repository whose root holds no Rust marker but whose Rust files `ripr
/// check` analyzes all the same; following a list without `rust` switches
/// that analysis off. Hidden directories and `target`, `node_modules` and
/// `vendor` trees are not searched, nor, past the second level, directories
/// that hold sample projects (`tests`, `fixtures`, `examples`). Presence-only,
/// and not adapter routing.
pub fn enablement_tip_keeps_rust(root: &Path) -> bool {
    if rust_markers_at(root) {
        return true;
    }
    // Level by level, so the usual shallow crate ends the walk early.
    let mut level = vec![root.to_path_buf()];
    let mut visited = 0usize;
    for depth in 1..=NESTED_CRATE_MAX_DEPTH {
        let children: Vec<_> = level
            .iter()
            .flat_map(|dir| searchable_child_dirs(dir))
            // Past the second level, a sample project is not the repository's own.
            .filter(|child| depth <= 2 || !is_in_samples(root, child))
            .collect();
        if children
            .iter()
            .any(|child| child.join("Cargo.toml").is_file())
        {
            return true;
        }
        visited += children.len();
        if children.is_empty() || (depth >= 2 && visited > NESTED_CRATE_MAX_DIRS) {
            return false;
        }
        level = children;
    }
    false
}

/// How far below the root a crate still counts, and how many directories the
/// search may see before it stops going deeper: doctor's own limits for its
/// nested `Cargo.toml` check are of the same order.
const NESTED_CRATE_MAX_DEPTH: usize = 8;
const NESTED_CRATE_MAX_DIRS: usize = 5_000;

fn is_in_samples(root: &Path, dir: &Path) -> bool {
    let samples = [
        "tests", "test", "testdata", "fixtures", "examples", "samples",
    ];
    dir.strip_prefix(root).is_ok_and(|below| {
        below
            .iter()
            .any(|name| samples.iter().any(|sample| name == *sample))
    })
}

fn searchable_child_dirs(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                !name.starts_with('.') && !["target", "node_modules", "vendor"].contains(&name)
            })
        })
        .map(|entry| entry.path())
        .collect()
}

/// Same shallow scan doctor uses for language markers: `root`, `root/src/`,
/// and one level of child directories. Fail-closed on `read_dir` errors.
fn shallow_has_extension(root: &Path, extension: &str) -> bool {
    let src = root.join("src");
    let dirs_to_scan: [&Path; 2] = [root, &src];
    for dir in dirs_to_scan {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some(extension) {
                    return true;
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let child = entry.path();
            if child.is_dir() {
                let sub_entries = std::fs::read_dir(&child).into_iter().flatten().flatten();
                for sub in sub_entries {
                    let path = sub.path();
                    if path.extension().and_then(|e| e.to_str()) == Some(extension) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Languages to name in a copy-paste `[languages] enabled = [...]` tip.
///
/// Keep every already-enabled language except `rust` when `keep_rust` is
/// false, then append each language the tip is asking the user to add.
/// Following the tip must not disable another preview adapter, and a
/// TypeScript-only repo must not be told to enable Rust (#7648). Callers pass
/// `keep_rust` true when Rust markers are present or when `rust` was enabled
/// explicitly rather than by default (#15304).
pub fn enablement_tip_languages(
    enabled: &[LanguageId],
    keep_rust: bool,
    to_add: impl IntoIterator<Item = LanguageId>,
) -> Vec<LanguageId> {
    let mut target: Vec<LanguageId> = enabled
        .iter()
        .copied()
        .filter(|id| *id != LanguageId::Rust || keep_rust)
        .collect();
    for id in to_add {
        if !target.contains(&id) {
            target.push(id);
        }
    }
    target
}

/// The `enabled = [...]` line doctor and check human tips share so the two
/// surfaces cannot drift (#7648).
pub fn format_languages_enabled_toml(languages: &[&str]) -> String {
    let quoted = languages
        .iter()
        .map(|language| format!("\"{language}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!("enabled = [{quoted}]")
}

/// Whether an adapter is the reference (`Stable`) implementation for a
/// language or a `Preview` adapter.
///
/// Only Rust is permitted to claim `Stable` under the current capability
/// vocabulary. TypeScript and Python adapters land as `Preview` per
/// RIPR-SPEC-0026. The wire field is omitted entirely for Rust per the
/// spec; preview adapters set `Preview`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageStatus {
    /// The reference implementation. Only Rust uses it.
    Stable,
    /// A preview adapter.
    Preview,
}

impl LanguageStatus {
    /// Stable wire string used when this status is serialized into the
    /// additive optional `language_status` output field.
    pub fn as_str(&self) -> &'static str {
        match self {
            LanguageStatus::Stable => "stable",
            LanguageStatus::Preview => "preview",
        }
    }
}

/// Stable owner vocabulary for syntax-first language adapters.
///
/// These labels are additive optional finding metadata per RIPR-SPEC-0026.
/// They let preview adapters identify the syntactic owner that received a
/// changed line without forcing downstream consumers to parse evidence text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    /// A free function declaration. The TypeScript adapter also uses it for a
    /// function expression bound to a name.
    Function,
    /// A method on a class. In Python, a function defined in a class body with
    /// no decorator whose name ends in `classmethod` or `staticmethod`.
    Method,
    /// A class-level method in the adapter's syntactic classification: a
    /// `static` method in TypeScript, or, in Python, a method with a decorator
    /// whose name ends in `classmethod` or `staticmethod`.
    ClassMethod,
    /// An arrow function owner, named by its binding or, for an anonymous
    /// default export, by the synthetic name `default`.
    ArrowFunction,
    /// A function or arrow function in a `.tsx` or `.jsx` file whose name
    /// starts with an uppercase letter and whose body looks like it returns
    /// JSX.
    Component,
    /// A module-level TypeScript binding whose initializer is not a function
    /// or arrow function expression, such as a `const` value or a call result.
    /// Despite the name, the bound value is not known to be a function.
    ModuleFunction,
}

impl OwnerKind {
    /// Stable wire string used when this kind is serialized into the
    /// additive optional `owner_kind` output field.
    pub fn as_str(&self) -> &'static str {
        match self {
            OwnerKind::Function => "function",
            OwnerKind::Method => "method",
            OwnerKind::ClassMethod => "class_method",
            OwnerKind::ArrowFunction => "arrow_function",
            OwnerKind::Component => "component",
            OwnerKind::ModuleFunction => "module_function",
        }
    }
}

/// Stable static limitation categories for syntax-first preview evidence.
///
/// These labels are additive optional finding metadata per RIPR-SPEC-0026.
/// They give downstream consumers a typed discriminator for display and
/// reporting without parsing human evidence text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaticLimitKind {
    /// A call goes through a dynamic shape, such as `getattr(...)` or a
    /// registry lookup, so syntax alone cannot resolve which behavior runs.
    DynamicDispatch,
    /// Metaprogramming, such as runtime-created behavior, that the adapter does
    /// not infer.
    Metaprogramming,
    /// A cross-module relationship, such as a dynamic import or a call into an
    /// imported module, cannot be resolved because the adapter does not build
    /// an import graph.
    MissingImportGraph,
    /// A decorator, route registration or framework wrapper stands between the
    /// tests and the changed code, or a changed registration is not observed
    /// by any related test, so reach or observation could not be established.
    /// It does not show that the changed code was reached. A control on the
    /// test itself is [`Self::TestActivationUnresolved`].
    DecoratorIndirection,
    /// A related test mocks, reloads, rebinds or substitutes a module or
    /// fixture, so which object the test reads is not resolved. The mocked
    /// target need not be the changed code's module.
    MockedModule,
    /// A helper call whose body is not analyzed, such as a custom assertion
    /// helper, so what it checks is unknown.
    OpaqueCustomAssertionHelper,
    /// A related test is property-based, so its inputs come from a generator.
    PropertyBasedTest,
    /// A related pytest test takes values from a fixture, and static analysis
    /// cannot tell what the fixture supplies.
    UnresolvedPytestFixture,
    /// The changed code or a related test's oracle uses a shape the adapter
    /// does not model, such as a Python `approx` tolerance band or a `caplog`
    /// read, or the source could not be parsed.
    UnsupportedSyntax,
    /// The changed Rust seam owner is FFI/binding-exposed; whether an
    /// external-language (e.g. TypeScript) test oracle discriminates this
    /// behavior is not statically known — verify the external oracle rather
    /// than adding a Rust test.
    CrossLanguageOracleVisibilityUnresolved,
    /// A test appears to call public API that may transitively reach the
    /// changed owner through a `pub -> pub(crate)` helper chain or similar
    /// internal call graph, but ripr's lexical call facts cannot fully resolve
    /// the path (macro invocations, generics, trait dispatch, or a helper
    /// chain longer than the five-hop witness walk). The classification
    /// stays `no_static_path` -- this label is a named limitation, not a
    /// coverage claim. See RIPR-SPEC-0114.
    RustTransitiveReachUnresolved,
    /// An integration test appears to call a crate public API, or a test helper
    /// that calls that public API, and a bounded same-repo lexical path may lead
    /// toward the changed owner. The classification stays `no_static_path`;
    /// this label names the unresolved integration/public-API edge, not a
    /// coverage claim. See RIPR-SPEC-0118.
    RustIntegrationPublicApiPathUnresolved,
    /// A trait-impl method may run through operator, formatting, or generic
    /// call syntax without naming the method. Repo-seam reach stays unresolved;
    /// this label names the dispatch limit, not positive reach credit (#5492).
    RustTraitDispatchUnresolved,
    /// A Rust test reaches an entry point whose path toward the changed owner
    /// stops at a same-repo macro invocation that ripr does not expand. The
    /// macro definition lexically mentions the changed owner, but the
    /// classification stays `no_static_path`; this label names the unresolved
    /// macro edge, not a coverage claim. See RIPR-SPEC-0117.
    RustMacroReachUnresolved,
    /// A Rust test directly invokes a same-repo macro whose definition
    /// lexically mentions the changed owner. ripr does not expand the macro,
    /// so the classification stays `no_static_path`; this label names the
    /// unresolved test-macro edge, not a coverage claim. See RIPR-SPEC-0119.
    RustMacroWrappedTestCallUnresolved,
    /// A Rust test reaches the changed owner, but the only assertion-like
    /// observer ripr can see is a custom macro that it does not classify as an
    /// oracle. The classification stays reachable-but-undiscriminated; this
    /// label names the unresolved assertion macro, not a coverage claim.
    RustMacroWrappedAssertionUnresolved,
    /// A changed Rust let binding uses a bounded value-producing operation,
    /// but the syntax-first analyzer cannot carry that value into the
    /// same-owner equality predicate. Classification remains `static_unknown`;
    /// this is a named limitation, not a coverage or repair claim.
    RustValuePropagationUnresolved,
    /// A plain owner-parameter field selects a changed tail match, but the
    /// analyzer cannot establish its invocation value or whether an assertion
    /// observes that invocation's return. Metadata only: classification and all proof legs remain.
    RustFieldMatchSelectorUnresolved,
    /// An integration test invokes a Cargo-built binary, but ripr does not
    /// yet map that binary target back to the changed owner. The
    /// classification stays `no_static_path`; this is a named limitation,
    /// not a subprocess reach or receipt claim.
    RustSubprocessBinaryReachUnresolved,
    /// A wrapper error conversion (`callee(..).map_err(..)`) whose
    /// error-variant identity lives in the converted callee, not in the
    /// changed line. Whether the wrapper faithfully carries the callee's
    /// error variant through the boxed conversion (`Into`/`From` through
    /// `Box<dyn Error>`) is not statically established, so the seam stays
    /// below `exposed` even when witnesses pin exact variants via downcast.
    /// This label names the unresolved conversion binding, not a coverage
    /// claim. See #3700.
    WrapperErrorBindingUnresolved,
    /// A Python test constructs or calls into the owner's class, and a
    /// bounded same-class `self.` / `cls.` path may reach the changed
    /// method, but the preview adapter does not relate that path. The
    /// classification stays `no_static_path`; this label names the
    /// unresolved method-to-method edge, not a coverage claim. See
    /// RIPR-SPEC-0201 / #4765.
    PythonTransitiveReachUnresolved,
    /// Every related `assert_eq!` ripr refused was refused for a limit of its
    /// own reading (an unparsed or unplaced file, an unidentified test, a
    /// feature `cfg`, a binding that only may rebind the macro), so the
    /// `reachable_unrevealed` gap is withheld and the class is
    /// `static_unknown`. See RIPR-SPEC-0240.
    RustAssertionContextUnresolved,
    /// A changed `log::` record is checked by a related test that installs a
    /// capturing logger before calling the owner and asserts on the captured
    /// store, but ripr does not resolve the logger or the format template
    /// against the asserted value. The gap is withheld and the class is
    /// `static_unknown`. See RIPR-SPEC-0231 / #7133.
    RustLogCaptureUnresolved,
    /// A related test calls a changed `&mut self` method that returns nothing
    /// and then compares the same object with an exact assertion, but ripr
    /// does not follow the change through the object. The gap is withheld and
    /// the class is `static_unknown`. See RIPR-SPEC-0240 / #22603.
    RustReceiverStateUnresolved,
    /// A related `#[should_panic]` test with no assertion calls the owner,
    /// and the owner can panic at or after the changed line, but ripr does
    /// not resolve whether the changed code decides the panic the test
    /// expects. The gap is withheld and the class is `static_unknown`. See
    /// RIPR-SPEC-0240.
    RustPanicOutcomeUnresolved,
    /// A related test that calls the owner directly pins its result with
    /// `debug_assert_eq!(owner(..), expected)`. That runs under the default
    /// `cargo test` profile but is compiled out under `--release`, so ripr
    /// neither credits nor denies the discriminator. The gap is withheld and
    /// the class is `static_unknown`. See RIPR-SPEC-0240 / #8051.
    RustDebugAssertionProfileUnresolved,
    /// A related Rust test has a source line holding as many distinct callees
    /// as the per-line call-fact budget keeps (256), so additional callees
    /// may have been omitted. Any negative or uniqueness claim over that
    /// test's calls (no assertion, no helper, one owner call) is not
    /// established. The gap is withheld; exactly at the budget is treated as
    /// possibly truncated, not as proof that a call was dropped. See #8600.
    RustCallFactBudget,
    /// A related test checks the changed code through a test-framework idiom
    /// ripr does not evaluate: an environment-activated branch asserted after
    /// `set_var`/`remove_var`, a mockall `returning` closure that reads its
    /// arguments, an expect-test `assert_debug_eq` literal, or an insta
    /// snapshot of a field no redaction names. The gap is withheld and the
    /// class is `static_unknown`. See RIPR-SPEC-0240.
    RustFrameworkOracleUnresolved,
    /// A related direct-call test pins the owner's whole result with an exact
    /// `assert_eq!`, but the changed code sits in a closure the call runs, a
    /// statement acting on the returned value, or the `else` exit of a
    /// `let ... else`: a shape the owner-return pin does not read. The gap is
    /// withheld and the class is `static_unknown`. See RIPR-SPEC-0240 / #9440.
    RustPinnedShapeUnresolved,
    /// A Rust test names the type of a trait impl whose method the language
    /// calls without spelling it (an operator, `Drop`, an iterator, `Deref`,
    /// `Index`, `PartialOrd`) or calls a same-named method on a receiver ripr
    /// does not type (`dyn Trait`, a second impl). ripr does not follow that
    /// call to the changed method. The gap is withheld and the class is
    /// `static_unknown`. See RIPR-SPEC-0240 / #9441.
    RustImplicitCallUnresolved,
    /// A Rust test reaches the changed code without writing a call to the
    /// owner that ripr can place: the owner is passed as a function value
    /// (`.map(owner)`, an untyped `let f = owner;` binding; a typed `fn` pointer
    /// binding is left to the typed function-pointer reading), is generated by an item
    /// macro ripr does not expand, or is called as the only argument of an
    /// executor helper (`block_on(owner(..))`), or the owner is a trait-impl
    /// method reached only through a blanket impl entry (#6732). Whether the test's assertion
    /// observes the changed behavior is not established, so the gap is
    /// withheld and the class is `static_unknown`. See RIPR-SPEC-0240.
    RustIndirectOwnerCallUnresolved,
    /// The changed match arm's selector is fed to its owner by a bounded `for`
    /// loop inside an `Iterator::next`, and a related test collects the
    /// iterator and compares the whole collection. ripr reads the loop's
    /// selector domain but does not prove the loop runs for the test's input
    /// or that the arm's value reaches the compared items. The gap is
    /// withheld and the class is `static_unknown`. See RIPR-SPEC-0240 / #5503.
    RustCallerLoopSelectorUnresolved,
    /// A Rust proof harness (`#[kani::proof]`, `#[kani::proof_for_contract]`)
    /// calls the changed owner and no test reaches it. ripr does not evaluate
    /// proofs: the harness is neither a test nor oracle evidence, so the
    /// class stays `no_static_path`. This label names the unevaluated proof,
    /// not a coverage claim. See RIPR-SPEC-0367.
    ProofHarnessNotEvaluated,
    /// A Rust test calls an inherent method of the changed owner through a
    /// standard assertion, and the call resolves if the assertion macro is the
    /// standard one, but ripr cannot verify the macro binding because
    /// target-root placement is unavailable (an unresolved `include!` or
    /// `#[path]` somewhere in the workspace). The receiver was never shown to
    /// mismatch. The gap is withheld and the class is `static_unknown`. See
    /// RIPR-SPEC-0352.
    RustInherentReceiverUnestablished,
    /// TypeScript workspace discovery stopped at its candidate-source cap
    /// (`RIPR_TS_MAX_WORKSPACE_FILES`) or its 5x total-entry backstop before
    /// the walk covered the workspace, so the test universe is incomplete. A finding that would say no test
    /// reaches the change is withheld and the class is `static_unknown`: the
    /// missing test may be one the walk never read. See RIPR-SPEC-0240.
    TypescriptWorkspaceDiscoveryTruncated,
    /// Workspace source reads refused one or more files under the per-file
    /// or aggregate byte cap. Those files may contain tests or a call path
    /// to the change, so a finding that would claim `no_static_path` is
    /// withheld as `static_unknown`. See RIPR-SPEC-0240 / #11985.
    TypescriptWorkspaceReadLimited,
    /// Every Rust test that reaches the changed `async fn` owner creates its
    /// future and drops it without polling it: no `.await`, no executor or
    /// runtime call, no async test attribute. The owner's body never runs in
    /// those tests, so reach is not claimed. The gap is withheld and the class
    /// is `static_unknown`; no runtime is chosen. See RIPR-SPEC-0240 / #13702.
    RustFutureNeverPolled,
    /// A changed predicate boundary's compared operand does not bind to an
    /// owner argument ripr can read from a test call: it is local, computed
    /// (`cents % 100 > 49`), iterator-derived or closure-derived, so no test
    /// input can be matched against the boundary value. The producer withholds
    /// the repair packet; the class is unchanged (a `no_static_path` finding
    /// stays `no_static_path`), and the sub-case is carried by the repair
    /// route, not by this label. This names the unresolved boundary input,
    /// not a coverage claim. See RIPR-SPEC-0068 (#13892, #14951).
    ActivationBoundaryInputUnresolved,
    /// A Rust owner compiled only under a cfg ripr cannot evaluate
    /// (`#[cfg(error_generic_member_access)]`) has no test seen calling it,
    /// and a doc example in the same library is gated by the same cfg, so
    /// the doctest admission did not read it. That example may check the
    /// owner, so the producer withholds the gap as `static_unknown`. Nothing
    /// is credited; this names the unread example, not a coverage claim.
    /// See RIPR-SPEC-0240 (#14935).
    RustGatedDoctestUnread,
    /// A changed Rust string literal sits outside every function (a row of a
    /// `static` help table, a `const` array) and no test is seen reading it:
    /// the related tests only share its file or a name token. ripr does not
    /// follow the item to the code that reads it, so a test that compares the
    /// text (a golden file, rendered help output) is not seen either. The
    /// gap is withheld and the class is `static_unknown`; nothing is
    /// credited. See RIPR-SPEC-0240 (#13843).
    RustUnownedLiteralReaderUnresolved,
    /// The only related tests carry an activation or collection control:
    /// a skip or xfail mark, a `collect_ignore` entry, an `addopts`
    /// selection or a collection hook. The control is on the test, not on
    /// the changed owner, and static evidence does not establish that the
    /// test runs and that a failing assertion fails verification. Nothing is
    /// credited; this names the unestablished activation, not a coverage
    /// claim (#19342).
    TestActivationUnresolved,
    /// A changed Rust `match` arm's input is computed inside its owner (a
    /// tuple of parsed values, an iterator's `next()`), not read from a
    /// parameter or `self`, so ripr cannot tell which arm a test's inputs
    /// select. A related test already pins the owner's result with an exact
    /// direct-call assertion, so the gap is not a missing assertion. The
    /// class stays `weakly_exposed`: this label names the unknown arm
    /// selection, not a coverage claim, and no repair packet is offered.
    /// See RIPR-SPEC-0229 / #15320.
    RustComputedArmInput,
    /// A constrained Go file has no configured build context, so ripr cannot determine
    /// whether the file participates.
    GoBuildContextUnresolved,
    /// The Go module or workspace graph is incomplete, so ripr cannot establish the
    /// package identity or dependency edge.
    GoModuleGraphUnresolved,
    /// The call uses a Go interface method, and ripr cannot establish which concrete
    /// implementation it invokes.
    GoInterfaceDispatch,
    /// The call uses a Go function or method value, and ripr cannot establish which
    /// function body it invokes.
    GoFunctionValue,
    /// The Go source refers to C through cgo, and ripr cannot trace behavior across
    /// that boundary.
    GoCgoBoundary,
    /// The Go path reaches assembly or `go:linkname`, and ripr cannot trace the linked
    /// implementation.
    GoAssemblyOrLinkname,
    /// The observation depends on a goroutine or channel, and ripr cannot trace the
    /// changed value to the observer.
    GoConcurrencyObserver,
    /// The Go table row or subtest cannot be identified statically, so ripr cannot
    /// establish which case is selected.
    GoDynamicTableOrSubtest,
    /// The package has a non-transparent or unresolved `TestMain` that may skip,
    /// filter or repeat `m.Run`.
    GoTestmainGate,
    /// The configured build context excludes the changed Go file, so ripr cannot
    /// analyze its behavior in that context.
    GoExcludedByContext,
    /// The Go helper or public-API chain exceeds the two-call-edge bound, or traversal
    /// stops at a cycle or dynamic edge, so ripr cannot establish whether it reaches
    /// the changed owner.
    GoTransitiveHelperUnresolved,
    /// Custom or unresolved go-cmp options, a reachable `Equal` method on a compared
    /// or nested type, or an unresolved compared type prevent ordinary equality
    /// semantics.
    GoCustomCmpOptions,
    /// Internal and external Go tests in one package directory share the selected
    /// runtime name, so `-json` events cannot be attributed to either variant.
    GoTestVariantAmbiguous,
    /// The selected Go analysis target has no established compatible test runner or
    /// execution wrapper.
    GoTestRunnerUnavailable,
}

impl StaticLimitKind {
    /// Family-specific assertion spelling without changing the limit's identity.
    pub fn describe_for_family(
        &self,
        family: &super::ProbeFamily,
    ) -> std::borrow::Cow<'static, str> {
        if *self == Self::RustAssertionContextUnresolved && *family == super::ProbeFamily::MatchArm
        {
            std::borrow::Cow::Owned(self.describe().replace("`assert_eq!`", "`assert!`"))
        } else {
            std::borrow::Cow::Borrowed(self.describe())
        }
    }

    /// Stable wire string used when this kind is serialized into the
    /// additive optional `static_limit_kind` output field.
    pub fn as_str(&self) -> &'static str {
        match self {
            StaticLimitKind::DynamicDispatch => "dynamic_dispatch",
            StaticLimitKind::Metaprogramming => "metaprogramming",
            StaticLimitKind::MissingImportGraph => "missing_import_graph",
            StaticLimitKind::DecoratorIndirection => "decorator_indirection",
            StaticLimitKind::MockedModule => "mocked_module",
            StaticLimitKind::OpaqueCustomAssertionHelper => "opaque_custom_assertion_helper",
            StaticLimitKind::PropertyBasedTest => "property_based_test",
            StaticLimitKind::UnresolvedPytestFixture => "unresolved_pytest_fixture",
            StaticLimitKind::UnsupportedSyntax => "unsupported_syntax",
            StaticLimitKind::CrossLanguageOracleVisibilityUnresolved => {
                "cross_language_oracle_visibility_unresolved"
            }
            StaticLimitKind::RustTransitiveReachUnresolved => "rust_transitive_reach_unresolved",
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved => {
                "rust_integration_public_api_path_unresolved"
            }
            StaticLimitKind::RustTraitDispatchUnresolved => "rust_trait_dispatch_unresolved",
            StaticLimitKind::RustMacroReachUnresolved => "rust_macro_reach_unresolved",
            StaticLimitKind::RustMacroWrappedTestCallUnresolved => {
                "rust_macro_wrapped_test_call_unresolved"
            }
            StaticLimitKind::RustMacroWrappedAssertionUnresolved => {
                "rust_macro_wrapped_assertion_unresolved"
            }
            StaticLimitKind::RustValuePropagationUnresolved => "rust_value_propagation_unresolved",
            StaticLimitKind::RustFieldMatchSelectorUnresolved => {
                "rust_field_match_selector_unresolved"
            }
            StaticLimitKind::RustSubprocessBinaryReachUnresolved => {
                "rust_subprocess_binary_reach_unresolved"
            }
            StaticLimitKind::WrapperErrorBindingUnresolved => "wrapper_error_binding_unresolved",
            StaticLimitKind::PythonTransitiveReachUnresolved => {
                "python_transitive_reach_unresolved"
            }
            StaticLimitKind::RustAssertionContextUnresolved => "rust_assertion_context_unresolved",
            StaticLimitKind::RustLogCaptureUnresolved => "rust_log_capture_unresolved",
            StaticLimitKind::RustReceiverStateUnresolved => "rust_receiver_state_unresolved",
            StaticLimitKind::RustPanicOutcomeUnresolved => "rust_panic_outcome_unresolved",
            StaticLimitKind::RustDebugAssertionProfileUnresolved => {
                "rust_debug_assertion_profile_unresolved"
            }
            StaticLimitKind::RustCallFactBudget => "rust_call_fact_budget",
            StaticLimitKind::RustFrameworkOracleUnresolved => "rust_framework_oracle_unresolved",
            StaticLimitKind::RustPinnedShapeUnresolved => "rust_pinned_shape_unresolved",
            StaticLimitKind::RustImplicitCallUnresolved => "rust_implicit_call_unresolved",
            StaticLimitKind::RustIndirectOwnerCallUnresolved => {
                "rust_indirect_owner_call_unresolved"
            }
            StaticLimitKind::RustInherentReceiverUnestablished => {
                "rust_inherent_receiver_unestablished"
            }
            StaticLimitKind::RustCallerLoopSelectorUnresolved => {
                "rust_caller_loop_selector_unresolved"
            }
            StaticLimitKind::ProofHarnessNotEvaluated => "proof_harness_not_evaluated",
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated => {
                "typescript_workspace_discovery_truncated"
            }
            StaticLimitKind::TypescriptWorkspaceReadLimited => "typescript_workspace_read_limited",
            StaticLimitKind::RustFutureNeverPolled => "rust_future_never_polled",
            StaticLimitKind::ActivationBoundaryInputUnresolved => {
                "activation_boundary_input_unresolved"
            }
            StaticLimitKind::RustGatedDoctestUnread => "rust_gated_doctest_unread",
            StaticLimitKind::RustUnownedLiteralReaderUnresolved => {
                "rust_unowned_literal_reader_unresolved"
            }
            StaticLimitKind::TestActivationUnresolved => "test_activation_unresolved",
            StaticLimitKind::RustComputedArmInput => "rust_computed_arm_input",
            StaticLimitKind::GoBuildContextUnresolved => "go_build_context_unresolved",
            StaticLimitKind::GoModuleGraphUnresolved => "go_module_graph_unresolved",
            StaticLimitKind::GoInterfaceDispatch => "go_interface_dispatch",
            StaticLimitKind::GoFunctionValue => "go_function_value",
            StaticLimitKind::GoCgoBoundary => "go_cgo_boundary",
            StaticLimitKind::GoAssemblyOrLinkname => "go_assembly_or_linkname",
            StaticLimitKind::GoConcurrencyObserver => "go_concurrency_observer",
            StaticLimitKind::GoDynamicTableOrSubtest => "go_dynamic_table_or_subtest",
            StaticLimitKind::GoTestmainGate => "go_testmain_gate",
            StaticLimitKind::GoExcludedByContext => "go_excluded_by_context",
            StaticLimitKind::GoTransitiveHelperUnresolved => "go_transitive_helper_unresolved",
            StaticLimitKind::GoCustomCmpOptions => "go_custom_cmp_options",
            StaticLimitKind::GoTestVariantAmbiguous => "go_test_variant_ambiguous",
            StaticLimitKind::GoTestRunnerUnavailable => "go_test_runner_unavailable",
        }
    }

    /// One-sentence plain-English explanation of what this limitation means and
    /// why ripr cannot resolve the path — surfaced next to the stable
    /// [`as_str`](Self::as_str) token so a reader sees *why* a finding is
    /// limited, not just an opaque snake_case label (#1162 explain enhancement).
    /// Conservative static language only: these describe what ripr could NOT
    /// statically resolve; none assert coverage or adequacy.
    pub fn describe(&self) -> &'static str {
        match self {
            StaticLimitKind::DynamicDispatch => {
                "Dynamic dispatch (the call target is chosen at runtime) hides which implementation \
                 runs, so ripr cannot statically resolve whether a test reaches this change."
            }
            StaticLimitKind::Metaprogramming => {
                "Metaprogramming (macros or code generation) produces calls ripr cannot see in the \
                 source, so the reaching path is not statically resolvable."
            }
            StaticLimitKind::MissingImportGraph => {
                "The import graph could not be resolved (for example a relative or dynamic import), \
                 so ripr cannot connect a test to this change."
            }
            StaticLimitKind::DecoratorIndirection => {
                "A decorator wraps the changed owner, so ripr cannot statically confirm a test \
                 exercises the underlying behavior."
            }
            StaticLimitKind::MockedModule => {
                "A related test replaces a module with a mock, so a passing test may not \
                 observe the actual changed behavior."
            }
            StaticLimitKind::OpaqueCustomAssertionHelper => {
                "A custom assertion helper hides what is checked, so ripr cannot confirm the \
                 assertion would discriminate this change."
            }
            StaticLimitKind::PropertyBasedTest => {
                "A property-based test generates its inputs at runtime, so ripr cannot statically \
                 confirm it exercises this specific change."
            }
            StaticLimitKind::UnresolvedPytestFixture => {
                "A pytest fixture could not be resolved, so ripr cannot statically connect the test \
                 setup to this change."
            }
            StaticLimitKind::UnsupportedSyntax => {
                "The surrounding syntax is not yet supported by ripr's static model, so the \
                 reaching path is not resolvable."
            }
            StaticLimitKind::CrossLanguageOracleVisibilityUnresolved => {
                "This owner is exposed across a language boundary (FFI or binding), itself or as \
                 part of a library only another language can call; whether an \
                 external-language test observes the change is not statically known \u{2014} verify \
                 the external oracle rather than adding a same-language test."
            }
            StaticLimitKind::RustTransitiveReachUnresolved => {
                "A test may reach this change through an internal helper-call chain ripr cannot \
                 fully trace (macros, generics, trait dispatch, or depth greater than 5). This is a \
                 named limitation, not a coverage claim."
            }
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved => {
                "An integration test may reach this change through a crate public API or test-helper \
                 path ripr cannot fully trace. This is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustTraitDispatchUnresolved => {
                "A trait implementation method may run through formatting, comparison, or other \
                 generic call syntax without naming the method. ripr does not trace trait dispatch; \
                 this is a named reach limitation, not a coverage claim."
            }
            StaticLimitKind::RustMacroReachUnresolved => {
                "A test may reach this change through a Rust macro path ripr cannot expand. The \
                 macro edge is unresolved; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustMacroWrappedTestCallUnresolved => {
                "A test directly invokes a Rust macro whose definition mentions this change, but \
                 ripr cannot expand the macro to confirm the path. This is a named limitation, not \
                 a coverage claim."
            }
            StaticLimitKind::RustMacroWrappedAssertionUnresolved => {
                "A reachable Rust test uses an assertion-like macro that ripr does not classify, \
                 so the assertion semantics are unresolved. This is a named limitation, not a \
                 coverage claim."
            }
            StaticLimitKind::RustValuePropagationUnresolved => {
                "A changed Rust value binding uses a bounded string or character operation, but \
                 ripr cannot carry that value into the same-owner equality predicate. This is a \
                 named analyzer limitation, not a coverage or repair claim."
            }
            StaticLimitKind::RustFieldMatchSelectorUnresolved => {
                "A plain owner-parameter field selects this match, but ripr cannot align its value \
                 at the owner invocation or establish whether an assertion observes that invocation's return. This names an analyzer \
                 limitation without changing classification or claiming coverage."
            }
            StaticLimitKind::RustSubprocessBinaryReachUnresolved => {
                "An integration test invokes a Cargo-built binary, but ripr cannot yet map that \
                 executable back to the changed owner. This is a named subprocess boundary \
                 limitation, not a reach, receipt, or coverage claim."
            }
            StaticLimitKind::WrapperErrorBindingUnresolved => {
                "The changed line converts a callee's error into another error (for example \
                 `map_err(Into::into)` or a `map_err` closure), so which error variant the \
                 converted error carries is not statically established; ripr cannot credit \
                 a downcast witness to this conversion."
            }
            StaticLimitKind::PythonTransitiveReachUnresolved => {
                "A Python test may reach this change through another method on the owner's \
                 class, a bound-method alias, a protocol entry point, a function that holds \
                 this owner as a value (dispatch table, partial or callback), or a chain of \
                 callers that ripr does not fully trace. This is a named limitation, not a \
                 coverage claim."
            }
            StaticLimitKind::RustAssertionContextUnresolved => {
                "A related Rust test has an `assert_eq!`, but ripr could not read whether it runs \
                 as the standard macro on the path that reaches this change (for example the \
                 file did not parse, the test carries a feature `cfg`, or a glob import may \
                 rebind the macro). ripr does not claim a gap; this is a named limitation, not \
                 a coverage claim."
            }
            StaticLimitKind::RustLogCaptureUnresolved => {
                "A related Rust test installs a capturing logger, runs this code and asserts on \
                 the captured records, but ripr does not resolve the logger or match the log \
                 format against the asserted text. ripr does not claim a gap; this is a named \
                 limitation, not a coverage claim."
            }
            StaticLimitKind::RustReceiverStateUnresolved => {
                "A related Rust test calls this method and then compares the object it changes \
                 with an exact assertion, but ripr does not follow the change through the object. \
                 ripr does not claim a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustPanicOutcomeUnresolved => {
                "A related Rust `#[should_panic]` test contains a call to this code and passes \
                 only if something panics, and this code can panic at or after the change, but \
                 ripr does not resolve whether the panic comes from the changed code or from an \
                 earlier call. ripr does not claim a gap; this is a named limitation, not a \
                 coverage claim."
            }
            StaticLimitKind::RustDebugAssertionProfileUnresolved => {
                "A related Rust test calls this code and checks its result with \
                 `debug_assert_eq!`, which runs under the default test profile but is compiled out \
                 when tests run with `--release`. ripr does not resolve which profile runs the \
                 tests, so it does not claim a gap; this is a named limitation, not a coverage \
                 claim."
            }
            StaticLimitKind::RustCallFactBudget => {
                "A related Rust test has a source line with as many distinct calls as ripr \
                 keeps per line (256), so more calls on that line may have been omitted. \
                 Whether the test contains another call, helper or assertion there is not \
                 established, so ripr does not claim a gap; this is a named limitation, not \
                 a coverage claim."
            }
            StaticLimitKind::RustFrameworkOracleUnresolved => {
                "A related Rust test checks this code through a test-framework idiom that ripr \
                 does not evaluate (an environment variable the test sets or removes, a mockall \
                 closure that reads the call's arguments, an expect-test debug literal, an \
                 insta snapshot kept outside the source, a helper-built receiver under a changed \
                 closure, a hand-written recording double, or an async owner driven by an \
                 executor helper in the test's file), so ripr cannot say whether the check \
                 notices the change. ripr does not claim a gap; this is a named limitation, not \
                 a coverage claim."
            }
            StaticLimitKind::RustPinnedShapeUnresolved => {
                "A related Rust test calls this code and pins its whole result with an exact \
                 `assert_eq!`, but the change sits in a closure the call runs, a statement \
                 acting on the returned value, or the `else` exit of a `let ... else`, and ripr \
                 does not follow the pinned value through that shape. ripr does not claim a gap; \
                 this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustImplicitCallUnresolved => {
                "A Rust test names the type of the changed trait-impl method, or gets a value of \
                 that type from a function, and may run that method through an operator, scope exit, loop, index or a method call on a \
                 receiver whose type ripr does not infer (`dyn Trait`, a second impl of the \
                 trait), but ripr does not follow that call to the changed method. ripr does \
                 not claim a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustIndirectOwnerCallUnresolved => {
                "A Rust test reaches this code without a call to the owner that ripr can place: \
                 the owner is passed as a function value, is generated by a macro ripr does not \
                 expand, or is called as the argument of an executor helper such as `block_on`. \
                 Whether the test's assertion observes the changed behavior is not established, so \
                 ripr does not claim a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustInherentReceiverUnestablished => {
                "A Rust test calls the changed inherent method inside a standard assertion, and \
                 the receiver resolves to the owner's type if that assertion macro is the \
                 standard one, but ripr cannot verify the macro binding because it cannot place \
                 the test in a Cargo target (an unresolved `include!` or `#[path]` in the \
                 workspace). The receiver was not shown to differ. ripr does not claim a gap; \
                 this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustCallerLoopSelectorUnresolved => {
                "This match arm is selected by a bounded loop inside an iterator's `next`, and a \
                 related Rust test collects that iterator and compares the whole collection. \
                 ripr reads the loop's selector range but does not prove the loop runs for the \
                 test's input or that the arm's value reaches the compared items, so it does not \
                 claim a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::ProofHarnessNotEvaluated => {
                "A Rust proof harness (`#[kani::proof]` or `#[kani::proof_for_contract]`) calls \
                 this code, but ripr does not evaluate proofs: a harness is not a test and \
                 its assertions are not oracle evidence, so no test path is established. A \
                 passing verifier run is a separate authority ripr does not read. This is a \
                 named limitation, not a coverage claim."
            }
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated => {
                "TypeScript workspace discovery stopped at its source-file limit or its total \
                 directory-entry limit before it covered the workspace, so tests past the limit \
                 were never read. ripr cannot say that no test \
                 reaches this change, so it does not claim a gap; this is a named limitation, \
                 not a coverage claim."
            }
            StaticLimitKind::TypescriptWorkspaceReadLimited => {
                "TypeScript workspace source files were not read because they exceeded the \
                 per-file or aggregate byte limit. They may contain tests or a call path to \
                 this change, so ripr does not claim that no test reaches it; this is a named \
                 limitation, not a coverage claim."
            }
            StaticLimitKind::RustFutureNeverPolled => {
                "Future created but never polled: the Rust tests that call this `async fn` build \
                 its future and drop it without `.await`, an executor or an async test \
                 attribute, so the changed body does not run in them. ripr does not claim reach \
                 or a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::ActivationBoundaryInputUnresolved => {
                "The changed boundary compares a local, computed, iterator-derived or \
                 closure-derived operand that ripr cannot map to a test call's arguments, so it \
                 cannot tell which side of the boundary a test input lands on. The repair is \
                 withheld; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustGatedDoctestUnread => {
                "Doc example not read: the changed Rust function is compiled only under a cfg \
                 ripr cannot evaluate, and a doc example in the same library is gated by that \
                 cfg, so ripr did not read the example that may check it. ripr does not claim \
                 a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustUnownedLiteralReaderUnresolved => {
                "String literal reader not resolved: the change is string-literal text outside \
                 every function, and the related tests only share its file or a name token. \
                 ripr does not follow the text to the code that reads it, so it does not claim \
                 a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::TestActivationUnresolved => {
                "Test activation not established: a skip or xfail mark, a collection ignore \
                 entry, a command-line selection or a collection hook controls whether the \
                 related test runs, so ripr cannot confirm that its assertions run. ripr does \
                 not claim a gap; this is a named limitation, not a coverage claim."
            }
            StaticLimitKind::RustComputedArmInput => {
                "Arm selection not established: the changed match arm's input is computed inside \
                 the owner, so ripr cannot tell which arm a test's inputs select. A related \
                 test already asserts an exact value on the owner's result, so the missing piece \
                 is the arm selection, not an assertion. This is a named limitation, not a \
                 coverage claim."
            }
            StaticLimitKind::GoBuildContextUnresolved => {
                "A constrained Go file has no configured build context, so ripr cannot determine \
                 whether the file participates."
            }
            StaticLimitKind::GoModuleGraphUnresolved => {
                "The Go module or workspace graph is incomplete, so ripr cannot establish the package \
                 identity or dependency edge."
            }
            StaticLimitKind::GoInterfaceDispatch => {
                "The call uses a Go interface method, and ripr cannot establish which concrete \
                 implementation it invokes."
            }
            StaticLimitKind::GoFunctionValue => {
                "The call uses a Go function or method value, and ripr cannot establish which \
                 function body it invokes."
            }
            StaticLimitKind::GoCgoBoundary => {
                "The Go source refers to C through cgo, and ripr cannot trace behavior across that \
                 boundary."
            }
            StaticLimitKind::GoAssemblyOrLinkname => {
                "The Go path reaches assembly or `go:linkname`, and ripr cannot trace the linked \
                 implementation."
            }
            StaticLimitKind::GoConcurrencyObserver => {
                "The observation depends on a goroutine or channel, and ripr cannot trace the changed \
                 value to the observer."
            }
            StaticLimitKind::GoDynamicTableOrSubtest => {
                "The Go table row or subtest cannot be identified statically, so ripr cannot \
                 establish which case is selected."
            }
            StaticLimitKind::GoTestmainGate => {
                "The package has a non-transparent or unresolved `TestMain` that may skip, filter \
                 or repeat `m.Run`, so ripr cannot establish how its tests run."
            }
            StaticLimitKind::GoExcludedByContext => {
                "The configured build context excludes the changed Go file, so ripr cannot analyze \
                 its behavior in that context."
            }
            StaticLimitKind::GoTransitiveHelperUnresolved => {
                "The Go helper or public-API chain exceeds the two-call-edge bound, or traversal \
                 stops at a cycle or dynamic edge, so ripr cannot establish whether it reaches \
                 the changed owner."
            }
            StaticLimitKind::GoCustomCmpOptions => {
                "Custom or unresolved go-cmp options, a reachable `Equal` method on a compared or \
                 nested type, or an unresolved compared type prevent ordinary equality semantics."
            }
            StaticLimitKind::GoTestVariantAmbiguous => {
                "Internal (`package foo`) and external (`package foo_test`) tests in one package \
                 directory share the selected runtime name, so `-json` events cannot be attributed \
                 to either variant."
            }
            StaticLimitKind::GoTestRunnerUnavailable => {
                "The selected analysis target has no established compatible test runner or \
                 execution wrapper, so ripr cannot establish that its tests can run."
            }
        }
    }
}

#[cfg(test)]
mod tests;
