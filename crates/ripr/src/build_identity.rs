//! The commit this binary was built from, as recorded by `build.rs`.
//!
//! `ripr --version` prints it so a candidate binary can be bound to source
//! without hashing it, and `ripr doctor` reports it next to the binary's path.

use crate::domain::LanguageId;

const COMMIT: &str = env!("RIPR_BUILD_COMMIT");
const COMMIT_DIRTY: &str = env!("RIPR_BUILD_COMMIT_DIRTY");

/// The full commit id, or `None` when the build had no commit record (for
/// example a source archive built outside Git).
pub(crate) fn commit() -> Option<&'static str> {
    (!COMMIT.is_empty()).then_some(COMMIT)
}

/// Whether the crate sources differed from [`commit`] when it was built.
pub(crate) fn commit_dirty() -> bool {
    COMMIT_DIRTY == "true"
}

/// The `ripr --version` line: `ripr <version>`, followed by
/// `(<commit>)` or `(<commit>-dirty)` when the commit is known.
pub(crate) fn version_line() -> String {
    render_version_line(env!("CARGO_PKG_VERSION"), commit(), commit_dirty())
}

fn render_version_line(version: &str, commit: Option<&str>, dirty: bool) -> String {
    match commit {
        None => format!("ripr {version}"),
        Some(commit) if dirty => format!("ripr {version} ({commit}-dirty)"),
        Some(commit) => format!("ripr {version} ({commit})"),
    }
}

const SOURCE_DIGEST: &str = env!("RIPR_BUILD_SOURCE_DIGEST");

// Cargo can enable a feature on ripr-contract without enabling the matching
// feature on ripr. Encode the linked answers in LanguageId::ALL order, even
// when the two sets agree. Older keys cannot establish that agreement.
fn with_linked_languages(mut identity: String, available: [bool; 5]) -> String {
    identity.push_str("+linked-languages-v1:");
    identity.extend(available.map(|enabled| if enabled { '1' } else { '0' }));
    identity
}

/// The analysis-code identity that persisted caches key on.
///
/// The package version alone is not enough: every build between two
/// releases carries the same version, so a cache written by one build would
/// be served to another whose extraction or classification differs. A clean
/// build is identified by its commit. A dirty or commit-less build has no
/// commit that describes its code, so it is identified by the digest
/// `build.rs` takes of its sources. Without that digest the identity is
/// unique to this process and nothing persisted is reused.
/// Linked language availability and the facade's compiled language
/// features are separate semantic inputs. Two binaries built from
/// identical sources can expose different analysis producers.
/// They must not share persisted facts even when every schema version agrees.
pub(crate) fn cache_identity() -> &'static str {
    static IDENTITY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    IDENTITY.get_or_init(|| {
        let mut source_identity = render_cache_identity(
            env!("CARGO_PKG_VERSION"),
            commit(),
            commit_dirty(),
            (!SOURCE_DIGEST.is_empty()).then_some(SOURCE_DIGEST),
        );
        // #6352: a build that links the Go parser must not share persisted
        // facts with an identity-only build, even while the parser is dormant.
        if cfg!(feature = "lang-go") {
            source_identity.push_str("+parser:go");
        }
        with_analysis_features(
            with_linked_languages(
                source_identity,
                LanguageId::ALL.map(LanguageId::is_available),
            ),
            [
                cfg!(feature = "lang-rust"),
                cfg!(feature = "lang-typescript"),
                cfg!(feature = "lang-python"),
                cfg!(feature = "lang-perl"),
            ],
            cfg!(feature = "go-identity-preview"),
        )
    })
}

fn with_analysis_features(
    identity: String,
    [rust, typescript, python, perl]: [bool; 4],
    go_preview: bool,
) -> String {
    let preview = if go_preview { "+preview:go" } else { "" };
    format!(
        "{identity}+languages:rust={},typescript={},python={},perl={}{preview}",
        u8::from(rust),
        u8::from(typescript),
        u8::from(python),
        u8::from(perl),
    )
}

fn render_cache_identity(
    version: &str,
    commit: Option<&str>,
    dirty: bool,
    source_digest: Option<&str>,
) -> String {
    let source = match commit {
        Some(commit) if !dirty => return format!("{version}+{commit}"),
        Some(commit) => format!("{commit}-dirty"),
        None => "unknown".to_string(),
    };
    match source_digest {
        Some(digest) => format!("{version}+{source}+src:{digest}"),
        None => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            format!("{version}+{source}+process:{}:{nanos}", std::process::id())
        }
    }
}

#[cfg(test)]
mod tests;
