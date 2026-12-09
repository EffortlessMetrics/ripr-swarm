//! Explicit repository-owned Go contexts for syntax-only file selection.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Go build configuration for the selected repository.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GoLanguageConfig {
    /// Distinct validated contexts, sorted by OS, architecture and tags.
    /// An empty collection means the repository did not select any context.
    pub(crate) contexts: Vec<GoBuildContext>,
}

/// One host-independent OS/architecture and exact set of configured tags.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct GoBuildContext {
    /// Target operating system.
    pub goos: String,
    /// Target architecture.
    pub goarch: String,
    /// Explicit tag membership, including `cgo` when requested.
    pub tags: BTreeSet<String>,
}

impl GoBuildContext {
    // Config validation excludes these separators from each component.
    pub(crate) fn identity(&self) -> String {
        let tags = self
            .tags
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",");
        format!("{}/{}:{tags}", self.goos, self.goarch)
    }

    /// Go 1.27's known filename suffixes include historical ports.
    pub fn is_goos(name: &str) -> bool {
        matches!(
            name,
            "aix"
                | "android"
                | "darwin"
                | "dragonfly"
                | "freebsd"
                | "hurd"
                | "illumos"
                | "ios"
                | "js"
                | "linux"
                | "nacl"
                | "netbsd"
                | "openbsd"
                | "plan9"
                | "solaris"
                | "wasip1"
                | "windows"
                | "zos"
        )
    }

    /// Go 1.27's architecture suffixes include historical ports.
    pub fn is_goarch(name: &str) -> bool {
        matches!(
            name,
            "386"
                | "amd64"
                | "amd64p32"
                | "arm"
                | "armbe"
                | "arm64"
                | "arm64be"
                | "loong64"
                | "mips"
                | "mipsle"
                | "mips64"
                | "mips64le"
                | "mips64p32"
                | "mips64p32le"
                | "ppc"
                | "ppc64"
                | "ppc64le"
                | "riscv"
                | "riscv64"
                | "s390"
                | "s390x"
                | "sparc"
                | "sparc64"
                | "wasm"
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawGoLanguageConfig {
    pub(super) contexts: Option<Vec<RawGoBuildContext>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawGoBuildContext {
    goos: String,
    goarch: String,
    #[serde(default)]
    tags: Vec<String>,
}

// Supported target pairs from Go 1.27's internal/platform.List. This is
// distinct from the longer OS/architecture suffix vocabulary in go/build.
fn supported_target(os: &str, arch: &str) -> bool {
    match os {
        "aix" => arch == "ppc64",
        "android" | "netbsd" => matches!(arch, "386" | "amd64" | "arm" | "arm64"),
        "darwin" | "ios" => matches!(arch, "amd64" | "arm64"),
        "dragonfly" | "illumos" | "solaris" => arch == "amd64",
        "freebsd" => matches!(arch, "386" | "amd64" | "arm" | "arm64" | "riscv64"),
        "js" | "wasip1" => arch == "wasm",
        "linux" => matches!(
            arch,
            "386"
                | "amd64"
                | "arm"
                | "arm64"
                | "loong64"
                | "mips"
                | "mips64"
                | "mips64le"
                | "mipsle"
                | "ppc64"
                | "ppc64le"
                | "riscv64"
                | "s390x"
                | "sparc64"
        ),
        "openbsd" => matches!(
            arch,
            "386" | "amd64" | "arm" | "arm64" | "ppc64" | "riscv64"
        ),
        "plan9" => matches!(arch, "386" | "amd64" | "arm"),
        "windows" => matches!(arch, "386" | "amd64" | "arm64"),
        _ => false,
    }
}

impl RawGoLanguageConfig {
    pub(super) fn resolve(self) -> Result<GoLanguageConfig, String> {
        let Some(rows) = self.contexts else {
            return Ok(GoLanguageConfig::default());
        };
        if !(1..=32).contains(&rows.len()) {
            return Err(
                "languages.go.contexts must contain 1 to 32 contexts when specified".into(),
            );
        }
        let mut contexts = BTreeSet::new();
        for row in rows {
            if !supported_target(&row.goos, &row.goarch) {
                return Err(
                    "languages.go.contexts contains an unsupported goos/goarch target".into(),
                );
            }
            if row.tags.len() > 64 {
                return Err("languages.go.contexts permits at most 64 tags per context".into());
            }
            let mut tags = BTreeSet::new();
            for tag in row.tags {
                if tag.is_empty()
                    || tag.len() > 128
                    || !tag
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                {
                    return Err("languages.go.contexts tags must be 1 to 128 ASCII letters, digits, underscores or dots".into());
                }
                if GoBuildContext::is_goos(&tag) || GoBuildContext::is_goarch(&tag) || tag == "unix"
                {
                    return Err("languages.go.contexts tags cannot override platform tags".into());
                }
                if !tags.insert(tag) {
                    return Err("languages.go.contexts contains a duplicate tag".into());
                }
            }
            if !contexts.insert(GoBuildContext {
                goos: row.goos,
                goarch: row.goarch,
                tags,
            }) {
                return Err("languages.go.contexts contains a duplicate context".into());
            }
        }
        Ok(GoLanguageConfig {
            contexts: contexts.into_iter().collect(),
        })
    }
}

impl GoLanguageConfig {
    /// The validated contexts in canonical order. An empty slice means that
    /// the repository did not select a platform.
    pub fn contexts(&self) -> &[GoBuildContext] {
        &self.contexts
    }

    pub(super) fn identity(&self) -> String {
        // All components are validated identifiers that exclude these separators.
        self.contexts
            .iter()
            .map(GoBuildContext::identity)
            .collect::<Vec<_>>()
            .join(";")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{check_artifact_config_identity_hash, parse_config};

    #[test]
    fn parsed_contexts_are_normalized_and_change_the_configuration_identity() -> Result<(), String>
    {
        let first = parse_config(
            r#"[languages.go]
contexts = [{goos="windows",goarch="arm64"}, {goos="linux",goarch="amd64",tags=["integration","cgo"]}]
"#,
        )?;
        let reordered = parse_config(
            r#"[languages.go]
contexts = [{goos="linux",goarch="amd64",tags=["cgo","integration"]}, {goos="windows",goarch="arm64",tags=[]}]
"#,
        )?;
        let changed = parse_config(
            r#"[languages.go]
contexts = [{goos="linux",goarch="amd64",tags=["integration"]}]
"#,
        )?;
        let absent = parse_config("")?;
        let empty_table = parse_config("[languages.go]")?;
        assert_eq!(first.languages.go, reordered.languages.go);
        assert_eq!(
            first
                .languages
                .go
                .contexts
                .first()
                .map(|row| row.goos.as_str()),
            Some("linux")
        );
        assert_eq!(first.languages.enabled, absent.languages.enabled);
        assert_eq!(
            check_artifact_config_identity_hash(&first),
            check_artifact_config_identity_hash(&reordered)
        );
        assert_ne!(
            check_artifact_config_identity_hash(&first),
            check_artifact_config_identity_hash(&changed)
        );
        assert_ne!(
            check_artifact_config_identity_hash(&changed),
            check_artifact_config_identity_hash(&absent)
        );
        assert_eq!(
            check_artifact_config_identity_hash(&absent),
            check_artifact_config_identity_hash(&empty_table)
        );
        Ok(())
    }

    #[test]
    fn context_budgets_accept_the_boundary_and_refuse_overflow() {
        fn parse_rows(n: usize, tag_count: usize, tag_len: usize) -> bool {
            let rows = (0..n)
                .map(|row| {
                    let tags = (0..tag_count)
                        .map(|tag| {
                            let prefix = format!("{row}_{tag}");
                            let padding = "x".repeat(tag_len.saturating_sub(prefix.len()));
                            format!("\"{prefix}{padding}\"")
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(r#"{{goos="linux",goarch="amd64",tags=[{tags}]}}"#)
                })
                .collect::<Vec<_>>()
                .join(",");
            parse_config(&format!("[languages.go]\ncontexts=[{rows}]")).is_ok()
        }
        assert!(parse_rows(32, 1, 8));
        assert!(!parse_rows(33, 1, 8));
        assert!(parse_rows(1, 64, 128));
        assert!(!parse_rows(1, 65, 128));
        assert!(!parse_rows(1, 64, 129));
    }

    #[test]
    fn malformed_repeated_and_spoofed_contexts_fail_to_parse() {
        for value in [
            "[]",
            r#"[{goos="linux",goarch=7}]"#,
            r#"[{goos="not-a-platform",goarch="amd64"}]"#,
            r#"[{goos="linux",goarch="wasm"}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["fast","fast"]}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["windows"]}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["fast||slow"]}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["δοκιμή"]}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["fast\n"]}]"#,
            r#"[{goos="linux",goarch="amd64",extra=true}]"#,
            r#"[{goos="linux",goarch="amd64",tags=["a","b"]},{goos="linux",goarch="amd64",tags=["b","a"]}]"#,
        ] {
            assert!(
                parse_config(&format!("[languages.go]\ncontexts = {value}")).is_err(),
                "{value}"
            );
        }
    }
}
