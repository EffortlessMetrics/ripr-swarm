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

/// Whether an enablement tip's `[languages] enabled` list must name `rust`:
/// the root has Rust markers ([`rust_markers_at`]), or a Cargo manifest sits
/// one or two directories below it (`backend/Cargo.toml`,
/// `crates/core/Cargo.toml`). The second form is the mixed-language
/// repository whose root holds no Rust marker but whose Rust files `ripr
/// check` analyzes all the same; following a list without `rust` switches
/// that analysis off. Hidden directories and `target`, `node_modules` and
/// `vendor` trees are not searched. Presence-only, and not adapter routing.
pub fn enablement_tip_keeps_rust(root: &Path) -> bool {
    rust_markers_at(root)
        || searchable_child_dirs(root).iter().any(|child| {
            child.join("Cargo.toml").is_file()
                || searchable_child_dirs(child)
                    .iter()
                    .any(|grandchild| grandchild.join("Cargo.toml").is_file())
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
    /// tests and the changed code, a changed registration is not observed by
    /// any related test, or such a wrapper controls whether a related test
    /// runs, so reach, observation or activation could not be established. It
    /// does not show that the changed code was reached.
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
    /// executor helper (`block_on(owner(..))`). Whether the test's assertion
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
                "A mocked module replaces the real implementation, so a passing test may not \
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
                "This owner is exposed across a language boundary (FFI or binding); whether an \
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
                "The changed line converts a callee's error through a boxed wrapper \
                 (`map_err(Into::into)`), so whether the wrapper faithfully carries the \
                 callee's error variant is not statically established; ripr cannot credit \
                 a downcast witness to this conversion."
            }
            StaticLimitKind::PythonTransitiveReachUnresolved => {
                "A Python test may reach this change through another method on the owner's \
                 class, a bound-method alias, or a protocol entry point that ripr does not \
                 fully trace. This is a named limitation, not a coverage claim."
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
                "A Rust test names the type of the changed trait-impl method and may run that \
                 method through an operator, scope exit, loop, index or a method call on a \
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_is_a_gap_free_ordinal_sequence() {
        // The exhaustive match below forces an ordinal arm for a new variant.
        // Catches duplicates, gaps and a stale `ALL`. It cannot enumerate the
        // enum: a variant added to the match but to neither `COUNT` nor `ALL`
        // is not detected, only forced to be classified here.
        const COUNT: usize = 5;
        fn ordinal(language: LanguageId) -> usize {
            match language {
                LanguageId::Rust => 0,
                LanguageId::TypeScript => 1,
                LanguageId::JavaScript => 2,
                LanguageId::Python => 3,
                LanguageId::Perl => 4,
            }
        }
        let ordinals: Vec<usize> = LanguageId::ALL.iter().copied().map(ordinal).collect();
        assert_eq!(ordinals, (0..COUNT).collect::<Vec<_>>());
    }

    /// #4323: a lost string-literal continuation left ~18-space runs inside
    /// this gloss, which rendered as mid-sentence gaps in human and JSON output.
    #[test]
    fn wrapper_error_binding_gloss_has_no_whitespace_runs() {
        let gloss = StaticLimitKind::WrapperErrorBindingUnresolved.describe();
        assert!(!gloss.contains("  "), "{gloss}");
        assert!(
            gloss.contains("boxed wrapper (`map_err(Into::into)`), so"),
            "{gloss}"
        );
    }

    #[test]
    fn pytest_verify_command_accepts_module_and_legacy_bare_forms() {
        assert!(is_pytest_verify_command(
            "python -m pytest tests/test_pricing.py::test_boundary"
        ));
        assert!(is_pytest_verify_command("pytest tests/test_pricing.py"));
        assert!(!is_pytest_verify_command("python -m pytestx tests"));
        assert!(!is_pytest_verify_command("pytestx tests"));
        assert!(!is_pytest_verify_command("python -m unittest tests.test_x"));
        assert!(!is_pytest_verify_command("python -m pytest"));
    }

    #[test]
    fn pytest_verify_interpreter_names_path_or_project_venv_python_only() {
        let node = " -m pytest tests/test_pricing.py::test_boundary";
        for interpreter in PYTEST_VERIFY_INTERPRETERS {
            let command = format!("{interpreter}{node}");
            assert_eq!(pytest_verify_interpreter(&command), Some(interpreter));
            assert!(is_pytest_verify_command(&command));
        }
        for other in [
            "python3 -m pytest tests",
            "/usr/bin/python -m pytest tests",
            "env/bin/python -m pytest tests",
            ".venv/bin/python -m pytest ",
            ".venv/bin/python -m unittest tests.test_x",
            ".venv/bin/pythonx -m pytest tests",
            "pytest tests",
        ] {
            assert_eq!(pytest_verify_interpreter(other), None, "{other}");
        }
    }

    #[test]
    fn language_id_wire_strings_are_stable() {
        assert_eq!(LanguageId::Rust.as_str(), "rust");
        assert_eq!(LanguageId::TypeScript.as_str(), "typescript");
        assert_eq!(LanguageId::JavaScript.as_str(), "javascript");
        assert_eq!(LanguageId::Python.as_str(), "python");
        assert_eq!(LanguageId::Perl.as_str(), "perl");
    }

    #[test]
    fn unavailable_adapter_recovery_names_the_feature_for_non_perl_languages() {
        assert_eq!(
            LanguageId::TypeScript.unavailable_adapter_recovery(),
            format!(
                "rebuild ripr with Cargo feature `{}` to analyze TypeScript and JavaScript files",
                LanguageId::TypeScript.required_feature()
            )
        );
        for language in [LanguageId::JavaScript, LanguageId::Python] {
            let recovery = language.unavailable_adapter_recovery();
            assert_eq!(
                recovery,
                format!(
                    "rebuild ripr with Cargo feature `{}` to analyze {} files",
                    language.required_feature(),
                    language.as_str()
                )
            );
            assert!(
                !recovery.contains("perl-ripr-facts"),
                "only Perl names the external exporter: {recovery}"
            );
        }
        let perl = LanguageId::Perl.unavailable_adapter_recovery();
        assert!(perl.contains("lang-perl") && perl.contains(PERL_FACT_EXPORTER));
    }

    #[test]
    fn language_feature_availability_matches_build() {
        assert_eq!(LanguageId::Rust.is_available(), cfg!(feature = "lang-rust"));
        assert_eq!(
            LanguageId::TypeScript.is_available(),
            cfg!(feature = "lang-typescript")
        );
        assert_eq!(
            LanguageId::JavaScript.is_available(),
            cfg!(feature = "lang-typescript")
        );
        assert_eq!(
            LanguageId::Python.is_available(),
            cfg!(feature = "lang-python")
        );
        assert_eq!(LanguageId::Perl.is_available(), cfg!(feature = "lang-perl"));
        assert_eq!(LanguageId::JavaScript.required_feature(), "lang-typescript");
        assert_eq!(LanguageId::Python.required_feature(), "lang-python");
        assert_eq!(LanguageId::Perl.required_feature(), "lang-perl");
    }

    #[test]
    fn unavailable_adapter_notice_restates_recovery_owner_only_when_missing() {
        for language in [
            LanguageId::Rust,
            LanguageId::TypeScript,
            LanguageId::JavaScript,
            LanguageId::Python,
            LanguageId::Perl,
        ] {
            assert_eq!(
                language.unavailable_adapter_notice().is_some(),
                !language.is_available(),
                "{language:?}"
            );
            if let Some(notice) = language.unavailable_adapter_notice() {
                let recovery = language.unavailable_adapter_recovery();
                assert_eq!(
                    notice,
                    format!("{recovery}."),
                    "the pilot notice must restate the recovery owner's wording"
                );
            }
        }
        if !cfg!(feature = "lang-perl") {
            let perl = LanguageId::Perl.unavailable_adapter_notice();
            assert!(
                perl.as_deref().is_some_and(|text| {
                    text.contains("lang-perl")
                        && text.contains(PERL_FACT_EXPORTER)
                        && text.contains("not yet published")
                }),
                "the pilot notice must name both Perl prerequisites: {perl:?}"
            );
        }
    }

    #[test]
    fn enablement_tip_omits_default_rust_when_rust_is_not_detected() {
        assert_eq!(
            enablement_tip_languages(&[LanguageId::Rust], false, [LanguageId::TypeScript]),
            vec![LanguageId::TypeScript]
        );
        assert_eq!(
            format_languages_enabled_toml(&["typescript"]),
            r#"enabled = ["typescript"]"#
        );
    }

    #[test]
    fn enablement_tip_keeps_rust_when_rust_is_detected() {
        assert_eq!(
            enablement_tip_languages(&[LanguageId::Rust], true, [LanguageId::TypeScript]),
            vec![LanguageId::Rust, LanguageId::TypeScript]
        );
        assert_eq!(
            format_languages_enabled_toml(&["rust", "typescript"]),
            r#"enabled = ["rust", "typescript"]"#
        );
    }

    #[test]
    fn enablement_tip_keeps_other_enabled_preview_languages_without_inventing_rust() {
        assert_eq!(
            enablement_tip_languages(
                &[LanguageId::Rust, LanguageId::Python],
                false,
                [LanguageId::TypeScript]
            ),
            vec![LanguageId::Python, LanguageId::TypeScript]
        );
        assert_eq!(
            enablement_tip_languages(
                &[LanguageId::Rust, LanguageId::Python],
                true,
                [LanguageId::TypeScript]
            ),
            vec![LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript]
        );
    }

    #[test]
    fn rust_markers_at_sees_cargo_toml_and_rs_and_ignores_nested_only_rust() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("ripr-rust-markers-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        assert!(
            !rust_markers_at(&root),
            "empty root must not look like Rust"
        );
        std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
            .map_err(|err| format!("write lib.rs: {err}"))?;
        assert!(rust_markers_at(&root), ".rs under src/ is a Rust marker");
        std::fs::remove_file(root.join("src/lib.rs"))
            .map_err(|err| format!("remove lib.rs: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        assert!(rust_markers_at(&root), "root Cargo.toml is a Rust marker");
        std::fs::remove_file(root.join("Cargo.toml"))
            .map_err(|err| format!("remove Cargo.toml: {err}"))?;
        std::fs::create_dir_all(root.join("rust"))
            .map_err(|err| format!("create nested rust: {err}"))?;
        std::fs::write(
            root.join("rust/Cargo.toml"),
            "[package]\nname = \"nested\"\nversion = \"0.1.0\"\n",
        )
        .map_err(|err| format!("write nested Cargo.toml: {err}"))?;
        assert!(
            !rust_markers_at(&root),
            "nested rust/Cargo.toml is not a root marker"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// A crate one or two directories down keeps `rust` in an enablement
    /// tip; a deeper, hidden, vendored or build-output manifest does not.
    #[test]
    fn enablement_tip_keeps_rust_for_a_nested_crate() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-tip-keeps-rust-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let manifest = |relative: &str| -> Result<(), String> {
            let dir = root.join(relative);
            std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir {relative}: {err}"))?;
            std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"nested\"\n")
                .map_err(|err| format!("write {relative}: {err}"))
        };
        std::fs::create_dir_all(&root).map_err(|err| format!("mkdir root: {err}"))?;
        assert!(!enablement_tip_keeps_rust(&root), "empty root");
        for skipped in [
            "a/b/c",
            ".hidden",
            "target/package",
            "node_modules/dep",
            "vendor/dep",
            "apps/.cache",
        ] {
            manifest(skipped)?;
        }
        assert!(
            !enablement_tip_keeps_rust(&root),
            "too deep, hidden, vendored and build-output manifests"
        );
        manifest("services/api")?;
        assert!(enablement_tip_keeps_rust(&root), "a grandchild crate");
        std::fs::remove_dir_all(root.join("services")).map_err(|err| err.to_string())?;
        assert!(!enablement_tip_keeps_rust(&root), "control: removed again");
        manifest("backend")?;
        assert!(enablement_tip_keeps_rust(&root), "a child crate");
        std::fs::remove_dir_all(root.join("backend")).map_err(|err| err.to_string())?;
        manifest("")?;
        assert!(enablement_tip_keeps_rust(&root), "root markers still count");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    #[test]
    fn language_status_wire_strings_are_stable() {
        assert_eq!(LanguageStatus::Stable.as_str(), "stable");
        assert_eq!(LanguageStatus::Preview.as_str(), "preview");
    }

    #[test]
    fn owner_kind_wire_strings_are_stable() {
        assert_eq!(OwnerKind::Function.as_str(), "function");
        assert_eq!(OwnerKind::Method.as_str(), "method");
        assert_eq!(OwnerKind::ClassMethod.as_str(), "class_method");
        assert_eq!(OwnerKind::ArrowFunction.as_str(), "arrow_function");
        assert_eq!(OwnerKind::Component.as_str(), "component");
        assert_eq!(OwnerKind::ModuleFunction.as_str(), "module_function");
    }

    #[test]
    fn static_limit_kind_wire_strings_are_stable() {
        assert_eq!(
            StaticLimitKind::DynamicDispatch.as_str(),
            "dynamic_dispatch"
        );
        assert_eq!(StaticLimitKind::Metaprogramming.as_str(), "metaprogramming");
        assert_eq!(
            StaticLimitKind::MissingImportGraph.as_str(),
            "missing_import_graph"
        );
        assert_eq!(
            StaticLimitKind::DecoratorIndirection.as_str(),
            "decorator_indirection"
        );
        assert_eq!(StaticLimitKind::MockedModule.as_str(), "mocked_module");
        assert_eq!(
            StaticLimitKind::UnsupportedSyntax.as_str(),
            "unsupported_syntax"
        );
        assert_eq!(
            StaticLimitKind::OpaqueCustomAssertionHelper.as_str(),
            "opaque_custom_assertion_helper"
        );
        assert_eq!(
            StaticLimitKind::PropertyBasedTest.as_str(),
            "property_based_test"
        );
        assert_eq!(
            StaticLimitKind::UnresolvedPytestFixture.as_str(),
            "unresolved_pytest_fixture"
        );
        assert_eq!(
            StaticLimitKind::CrossLanguageOracleVisibilityUnresolved.as_str(),
            "cross_language_oracle_visibility_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustTransitiveReachUnresolved.as_str(),
            "rust_transitive_reach_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved.as_str(),
            "rust_integration_public_api_path_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustTraitDispatchUnresolved.as_str(),
            "rust_trait_dispatch_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustValuePropagationUnresolved.as_str(),
            "rust_value_propagation_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustSubprocessBinaryReachUnresolved.as_str(),
            "rust_subprocess_binary_reach_unresolved"
        );
        assert_eq!(
            StaticLimitKind::WrapperErrorBindingUnresolved.as_str(),
            "wrapper_error_binding_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustMacroReachUnresolved.as_str(),
            "rust_macro_reach_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustMacroWrappedTestCallUnresolved.as_str(),
            "rust_macro_wrapped_test_call_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustMacroWrappedAssertionUnresolved.as_str(),
            "rust_macro_wrapped_assertion_unresolved"
        );
        assert_eq!(
            StaticLimitKind::PythonTransitiveReachUnresolved.as_str(),
            "python_transitive_reach_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustAssertionContextUnresolved.as_str(),
            "rust_assertion_context_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustLogCaptureUnresolved.as_str(),
            "rust_log_capture_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustPanicOutcomeUnresolved.as_str(),
            "rust_panic_outcome_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustDebugAssertionProfileUnresolved.as_str(),
            "rust_debug_assertion_profile_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustCallFactBudget.as_str(),
            "rust_call_fact_budget"
        );
        assert_eq!(
            StaticLimitKind::RustFrameworkOracleUnresolved.as_str(),
            "rust_framework_oracle_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustPinnedShapeUnresolved.as_str(),
            "rust_pinned_shape_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustImplicitCallUnresolved.as_str(),
            "rust_implicit_call_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustIndirectOwnerCallUnresolved.as_str(),
            "rust_indirect_owner_call_unresolved"
        );
        assert_eq!(
            StaticLimitKind::ProofHarnessNotEvaluated.as_str(),
            "proof_harness_not_evaluated"
        );
        assert_eq!(
            StaticLimitKind::RustInherentReceiverUnestablished.as_str(),
            "rust_inherent_receiver_unestablished"
        );
        assert_eq!(
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated.as_str(),
            "typescript_workspace_discovery_truncated"
        );
        assert_eq!(
            StaticLimitKind::TypescriptWorkspaceReadLimited.as_str(),
            "typescript_workspace_read_limited"
        );
        assert_eq!(
            StaticLimitKind::RustFutureNeverPolled.as_str(),
            "rust_future_never_polled"
        );
        assert_eq!(
            StaticLimitKind::ActivationBoundaryInputUnresolved.as_str(),
            "activation_boundary_input_unresolved"
        );
        assert_eq!(
            StaticLimitKind::RustGatedDoctestUnread.as_str(),
            "rust_gated_doctest_unread"
        );
        assert_eq!(
            StaticLimitKind::RustUnownedLiteralReaderUnresolved.as_str(),
            "rust_unowned_literal_reader_unresolved"
        );
    }

    #[test]
    fn static_limit_kind_describe_is_present_and_distinct() {
        let kinds = [
            StaticLimitKind::DynamicDispatch,
            StaticLimitKind::Metaprogramming,
            StaticLimitKind::MissingImportGraph,
            StaticLimitKind::DecoratorIndirection,
            StaticLimitKind::MockedModule,
            StaticLimitKind::OpaqueCustomAssertionHelper,
            StaticLimitKind::PropertyBasedTest,
            StaticLimitKind::UnresolvedPytestFixture,
            StaticLimitKind::UnsupportedSyntax,
            StaticLimitKind::CrossLanguageOracleVisibilityUnresolved,
            StaticLimitKind::RustTransitiveReachUnresolved,
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
            StaticLimitKind::RustTraitDispatchUnresolved,
            StaticLimitKind::RustMacroReachUnresolved,
            StaticLimitKind::RustMacroWrappedTestCallUnresolved,
            StaticLimitKind::RustMacroWrappedAssertionUnresolved,
            StaticLimitKind::RustValuePropagationUnresolved,
            StaticLimitKind::RustFieldMatchSelectorUnresolved,
            StaticLimitKind::RustSubprocessBinaryReachUnresolved,
            StaticLimitKind::WrapperErrorBindingUnresolved,
            StaticLimitKind::PythonTransitiveReachUnresolved,
            StaticLimitKind::RustAssertionContextUnresolved,
            StaticLimitKind::RustLogCaptureUnresolved,
            StaticLimitKind::RustPanicOutcomeUnresolved,
            StaticLimitKind::RustDebugAssertionProfileUnresolved,
            StaticLimitKind::RustCallFactBudget,
            StaticLimitKind::RustFrameworkOracleUnresolved,
            StaticLimitKind::RustPinnedShapeUnresolved,
            StaticLimitKind::RustImplicitCallUnresolved,
            StaticLimitKind::RustIndirectOwnerCallUnresolved,
            StaticLimitKind::RustCallerLoopSelectorUnresolved,
            StaticLimitKind::ProofHarnessNotEvaluated,
            StaticLimitKind::RustInherentReceiverUnestablished,
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated,
            StaticLimitKind::TypescriptWorkspaceReadLimited,
            StaticLimitKind::RustFutureNeverPolled,
            StaticLimitKind::ActivationBoundaryInputUnresolved,
            StaticLimitKind::RustGatedDoctestUnread,
            StaticLimitKind::RustUnownedLiteralReaderUnresolved,
        ];
        // Every variant has a non-empty, distinct explanation. Conservative
        // static-language vocabulary is enforced repo-wide by
        // `cargo xtask check-static-language` (which scans this prose too), so it
        // is not re-checked here with literal forbidden terms.
        let mut seen = std::collections::HashSet::new();
        for kind in kinds {
            let described = kind.describe();
            assert!(described.len() > 20, "describe too short for {kind:?}");
            assert!(
                seen.insert(described),
                "duplicate describe text for {kind:?}"
            );
        }
    }

    #[test]
    fn rust_transitive_reach_description_matches_depth_contract() {
        assert!(
            StaticLimitKind::RustTransitiveReachUnresolved
                .describe()
                .contains("depth greater than 5"),
            "transitive-reach limitation text must match RIPR-SPEC-0114's depth-5 bound"
        );
    }

    #[test]
    fn python_transitive_reach_description_is_named_limitation_not_coverage() {
        let described = StaticLimitKind::PythonTransitiveReachUnresolved.describe();
        assert!(described.contains("may"));
        assert!(described.contains("named limitation"));
        assert!(!described.contains("covers"));
        assert!(!described.contains("tested"));
    }

    #[test]
    fn display_names_use_product_casing_and_round_trip_wire_strings() {
        let pairs: Vec<(&str, &str)> = LanguageId::ALL
            .into_iter()
            .map(|language| (language.as_str(), language.display_name()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("rust", "Rust"),
                ("typescript", "TypeScript"),
                ("javascript", "JavaScript"),
                ("python", "Python"),
                ("perl", "Perl"),
            ]
        );
        for language in LanguageId::ALL {
            assert_eq!(
                LanguageId::display_name_for_wire(language.as_str()),
                Some(language.display_name())
            );
        }
        assert_eq!(LanguageId::display_name_for_wire("cobol"), None);
    }

    #[test]
    fn rust_markers_reach_one_child_directory_and_no_deeper() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-rust-markers-child-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("tools/nested"))
            .map_err(|err| format!("create dirs: {err}"))?;
        std::fs::write(root.join("tools/nested/deep.rs"), "fn f() {}\n")
            .map_err(|err| format!("write deep.rs: {err}"))?;
        let grandchild_only = rust_markers_at(&root);
        std::fs::write(root.join("tools/build.rs"), "fn main() {}\n")
            .map_err(|err| format!("write build.rs: {err}"))?;
        let child = rust_markers_at(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(!grandchild_only, "a grandchild .rs is not a marker");
        assert!(child, "a .rs in one child directory is a marker");
        Ok(())
    }

    #[test]
    fn only_a_match_arm_rewrites_the_assertion_context_spelling() {
        use super::super::ProbeFamily;
        let kind = StaticLimitKind::RustAssertionContextUnresolved;
        let match_arm = kind.describe_for_family(&ProbeFamily::MatchArm);
        assert!(match_arm.contains("`assert!`"));
        assert!(!match_arm.contains("`assert_eq!`"));
        assert_eq!(
            kind.describe_for_family(&ProbeFamily::Predicate),
            kind.describe()
        );
        let other = StaticLimitKind::DynamicDispatch;
        assert_eq!(
            other.describe_for_family(&ProbeFamily::MatchArm),
            other.describe()
        );
    }

    #[test]
    fn every_language_wire_token_round_trips_and_others_are_unknown() {
        for language in LanguageId::ALL {
            assert_eq!(LanguageId::from_wire(language.as_str()), Some(language));
        }
        for token in ["", "Rust", "ts", "js", "python3", "perl "] {
            assert_eq!(LanguageId::from_wire(token), None, "{token:?}");
        }
    }

    #[test]
    fn only_perl_has_an_enable_prerequisite_and_it_names_the_fact_packet() {
        assert_eq!(
            LanguageId::Perl.enable_prerequisite(),
            Some(format!(
                "Perl also needs a fact packet: pass --perl-facts <packet.json>, or configure [perl].producer with a compatible Perl fact exporter (`{PERL_FACT_EXPORTER}`, not yet published)"
            ))
        );
        for language in LanguageId::ALL {
            if language != LanguageId::Perl {
                assert_eq!(language.enable_prerequisite(), None, "{language:?}");
            }
        }
    }

    #[test]
    fn only_a_match_arm_reads_the_assertion_context_limit_as_assert() {
        use crate::domain::ProbeFamily;
        let unresolved = StaticLimitKind::RustAssertionContextUnresolved;
        let base = unresolved.describe();
        assert!(base.contains("`assert_eq!`"), "{base}");
        let arm = unresolved.describe_for_family(&ProbeFamily::MatchArm);
        assert_eq!(arm, base.replace("`assert_eq!`", "`assert!`"));
        assert!(!arm.contains("`assert_eq!`"));
        assert_eq!(
            unresolved.describe_for_family(&ProbeFamily::Predicate),
            base
        );
        let other = StaticLimitKind::DynamicDispatch;
        assert_eq!(
            other.describe_for_family(&ProbeFamily::MatchArm),
            other.describe()
        );
    }
}
