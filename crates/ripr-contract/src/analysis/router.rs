//! Language router: maps source paths to language identifiers.
//!
//! See `docs/specs/RIPR-SPEC-0026-language-adapter-contract.md`.
//!
//! Routing is path-based and stable. Per-repo opt-in for preview adapters
//! is enforced at the pipeline layer where adapter dispatch happens.

use crate::domain::LanguageId;
use std::path::Path;

pub use super::source_kind::{
    JAVASCRIPT_SOURCE_EXTENSIONS, TYPESCRIPT_SOURCE_EXTENSIONS, TsJsSourceKind,
    is_ts_js_source_extension, ts_js_source_kind,
};

/// Map a source-file path to the language adapter that should handle it.
///
/// Returns `None` when no adapter handles the path. Matched paths route to
/// at most one adapter. Preview adapters (TypeScript, Python) are reported
/// here regardless of repo configuration; the pipeline layer is responsible
/// for honoring `[languages]` opt-in before dispatching to a preview
/// adapter.
pub fn route(path: &Path) -> Option<LanguageId> {
    let ext = path.extension()?.to_str()?;
    match ext {
        "rs" => Some(LanguageId::Rust),
        // The whole TS/JS family rides the TypeScript adapter; `.d.ts`
        // declarations keep routing here incidentally because
        // `Path::extension` reports "ts" for them.
        _ if is_ts_js_source_extension(ext) => Some(LanguageId::TypeScript),
        "py" => Some(LanguageId::Python),
        "pm" | "pl" | "t" | "psgi" => Some(LanguageId::Perl),
        // Routed only when the adapter is compiled in. Every other build keeps
        // naming a changed `.jl` file as unanalyzed source through
        // `UNANALYZED_SOURCE_LANGUAGES`, a typed limitation that a route
        // without an adapter would silently drop.
        "jl" if cfg!(feature = "lang-julia") => Some(LanguageId::Julia),
        _ => None,
    }
}

/// Runner config file names a Jest or Vitest run reads for its snapshot
/// location or update mode (RIPR-SPEC-0258).
const SNAPSHOT_RUNNER_CONFIG_PREFIXES: [&str; 4] = [
    "jest.config.",
    "vitest.config.",
    "vite.config.",
    "vitest.workspace.",
];

/// `true` for `<stem>.config.<ext>` where a `.`, `-` or `_` separated part of
/// the stem is exactly `jest`, `vitest` or `vite` (`jest.unit.config.js`,
/// `unit-vitest.config.ts`), and not for a name that merely contains those
/// letters (`invited.config.json`).
fn custom_runner_config(name: &str) -> bool {
    name.split_once(".config.")
        .is_some_and(|(stem, extension)| {
            !extension.is_empty()
                && stem
                    .split(['.', '-', '_'])
                    .any(|part| matches!(part, "jest" | "vitest" | "vite"))
        })
}

/// Whether `path` is a file the TypeScript committed-snapshot reading
/// (RIPR-SPEC-0258) depends on although no adapter routes it: a `.snap`
/// file, a `package.json`, or a Jest/Vitest runner config. The
/// committed-history probe records these when they differ from `HEAD`, so
/// the reading can refuse instead of crediting a working-tree entry.
pub fn snapshot_input(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.ends_with(".snap")
        || name == "package.json"
        || SNAPSHOT_RUNNER_CONFIG_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        // A config named for a runner but not at its default name
        // (`jest.unit.config.js`) is only read when a script passes it by
        // path; the committed-snapshot walk reads it as well.
        || custom_runner_config(name)
}

/// Programming-language source extensions no ripr adapter reads, with the
/// language name shown to users. A changed file with one of these carries
/// behavior ripr did not analyze, unlike documentation or configuration, so
/// the pipeline records it as a typed limitation instead of calling an empty
/// result correct. Matching is exact after ASCII case folding.
const UNANALYZED_SOURCE_LANGUAGES: &[(&str, &str)] = &[
    ("go", "Go"),
    ("java", "Java"),
    ("kt", "Kotlin"),
    ("kts", "Kotlin"),
    ("scala", "Scala"),
    ("groovy", "Groovy"),
    ("c", "C"),
    ("h", "C"),
    ("cc", "C++"),
    ("cpp", "C++"),
    ("cxx", "C++"),
    ("hh", "C++"),
    ("hpp", "C++"),
    ("hxx", "C++"),
    ("cs", "C#"),
    ("fs", "F#"),
    ("swift", "Swift"),
    ("m", "Objective-C or MATLAB"),
    ("mm", "Objective-C"),
    ("rb", "Ruby"),
    ("php", "PHP"),
    ("lua", "Lua"),
    ("ex", "Elixir"),
    ("exs", "Elixir"),
    ("erl", "Erlang"),
    ("hs", "Haskell"),
    ("ml", "OCaml"),
    ("clj", "Clojure"),
    ("dart", "Dart"),
    ("zig", "Zig"),
    // Reached only without `lang-julia`; `route` claims `.jl` with it.
    ("jl", "Julia"),
    ("sol", "Solidity"),
    ("sh", "Shell"),
    ("bash", "Shell"),
    ("zsh", "Shell"),
    ("ps1", "PowerShell"),
    ("psm1", "PowerShell"),
    ("vue", "Vue"),
    ("svelte", "Svelte"),
];

/// Unanalyzed languages that are build, CI and automation scripts rather
/// than product source. A changed script is still named as not analyzed,
/// but it does not make an otherwise complete analysis partial: nearly every
/// Rust repository carries CI scripts, and marking each such PR partial
/// buried the real signal (a changed Go or C file).
const SCRIPT_LANGUAGES: &[&str] = &["Shell", "PowerShell"];

/// Whether an unanalyzed language name is a script language; see
/// [`SCRIPT_LANGUAGES`].
pub fn is_script_language(language: &str) -> bool {
    SCRIPT_LANGUAGES.contains(&language)
}

/// The unanalyzed-language table, for tests in `ripr` that must cover every
/// row.
#[cfg(any(test, feature = "test-fixtures"))]
pub const UNANALYZED_SOURCE_LANGUAGES_FOR_TESTS: &[(&str, &str)] = UNANALYZED_SOURCE_LANGUAGES;

/// The language name of a source file that no ripr adapter reads, or `None`
/// for routed sources ([`route`]) and for non-source files such as
/// documentation, configuration and data.
pub fn unanalyzed_source_language(path: &Path) -> Option<&'static str> {
    if route(path).is_some() {
        return None;
    }
    // Case-folded: `B.C` or `Main.JAVA` is still source (unlike `route`,
    // which only claims what an adapter can actually read).
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    UNANALYZED_SOURCE_LANGUAGES
        .iter()
        .find(|(known, _)| *known == ext)
        .map(|(_, language)| *language)
}

#[cfg(test)]
mod tests;
