//! Typed Git input authority for the LSP refresh path (#2000,
//! RIPR-SPEC-0142).
//!
//! One accepted refresh request resolves its load-bearing Git inputs exactly
//! once and carries the resulting typed record. The input identity, the
//! committed snapshot, and the status projection all consume this record; no
//! consumer re-runs an equivalent resolution. The record is request-local
//! with a session cache bounded to the in-flight refresh episode and
//! explicit invalidation on root transitions, input invalidation, and
//! refresh generation acceptance — it is not a global mutable cache.

use std::path::{Path, PathBuf};

/// The resolution probe behind every `Resolved`/`Unresolved` record. Named
/// so status and spec language can point at one bounded command shape
/// instead of an implied Git interaction. The `LoaderDefault` state probes
/// through the `analysis::diff` default-base candidate search
/// (`resolve_default_base_commit`), which is bounded by the same
/// `rev-parse --verify` shape plus one `symbolic-ref` lookup.
#[cfg(test)]
pub(super) const RESOLUTION_COMMAND: &str = "git rev-parse --verify --quiet <base>^{commit}";

/// Resolver contract version. Bump when the resolution semantics change so
/// records produced under different rules are distinguishable.
#[cfg(test)]
pub(super) const RESOLVER_VERSION: &str = "lsp-git-inputs-v1";

/// Typed outcome of the one Git input resolution performed for a refresh
/// request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GitInputResolution {
    /// A requested base ref resolved to an exact commit.
    Resolved,
    /// No base ref was requested: the diff loader's default-base authority
    /// (`analysis::diff` candidate order) applies inside the analysis run.
    /// The record resolves that default base once here through
    /// `analysis::resolve_default_base_commit` and carries its commit
    /// (#2261, RIPR-SPEC-0142 amendment), so default-base workspaces dedup
    /// on the same commit authority as the explicit-base path. A workspace
    /// with no resolvable default base fails closed with no commit; the
    /// analysis run reports the named default-base failure through the
    /// unchanged `load_diff` error path.
    LoaderDefault,
    /// The requested base ref did not resolve to a commit (missing ref,
    /// non-commit target, or Git unavailable). Fail-closed: the analysis run
    /// reports the named base failure through the unchanged `load_diff`
    /// error path, and the identity records the unresolved state so a later
    /// successful resolution invalidates dedup.
    Unresolved,
}

impl GitInputResolution {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Resolved => "resolved",
            Self::LoaderDefault => "loader_default",
            Self::Unresolved => "unresolved",
        }
    }
}

/// The load-bearing Git inputs for one refresh request, resolved once and
/// shared by every refresh consumer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ResolvedGitInputs {
    /// Effective workspace root the resolution ran against. Root identity is
    /// part of the record so a stale record can never be applied to a
    /// different repository after a root transition.
    root: PathBuf,
    /// Requested base ref from repository config or session options.
    /// `None` selects the diff loader's default-base authority.
    requested_base: Option<String>,
    /// The effective base resolved to an exact commit: the requested base
    /// when one was requested and resolved, or the diff loader's default
    /// base when none was requested and the workspace has a resolvable
    /// default (#2261, RIPR-SPEC-0142 amendment). This is the same value
    /// `analysis::resolve_base_commit` / `analysis::resolve_default_base_commit`
    /// computes; it is resolved once here instead of once per identity
    /// construction. `None` when nothing resolved — never fabricated.
    resolved_base: Option<String>,
    resolution: GitInputResolution,
}

impl ResolvedGitInputs {
    /// Resolve the Git inputs for one refresh request. This is the single
    /// resolution site for the LSP refresh path: one bounded probe runs per
    /// call — a single `git rev-parse` for a requested base, or the loader's
    /// default-base candidate probe when no base was requested.
    ///
    /// `git_timeout` is the cooperative per-invocation deadline (#2303),
    /// sourced from the `gitTimeoutMs` session option on the production
    /// scheduler path. A probe that exceeds the deadline fails closed: the
    /// requested-base path records `Unresolved` and the default-base path
    /// records the loader-default state with no commit — a timed-out probe
    /// is never mistaken for a resolved input.
    pub(super) fn resolve(
        root: &Path,
        requested_base: Option<&str>,
        git_timeout: Option<std::time::Duration>,
    ) -> Self {
        let (resolved_base, resolution) = match requested_base {
            Some(base) => {
                let resolved = crate::analysis::resolve_base_commit(root, Some(base), git_timeout);
                let resolution = if resolved.is_some() {
                    GitInputResolution::Resolved
                } else {
                    GitInputResolution::Unresolved
                };
                (resolved, resolution)
            }
            None => {
                let resolved = crate::analysis::resolve_default_base_commit(root, git_timeout)
                    .ok()
                    .map(|(_base, commit)| commit);
                (resolved, GitInputResolution::LoaderDefault)
            }
        };
        Self {
            root: root.to_path_buf(),
            requested_base: requested_base.map(str::to_string),
            resolved_base,
            resolution,
        }
    }

    #[cfg(test)]
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn requested_base(&self) -> Option<&str> {
        self.requested_base.as_deref()
    }

    pub(super) fn resolved_base(&self) -> Option<&str> {
        self.resolved_base.as_deref()
    }

    pub(super) fn resolution(&self) -> GitInputResolution {
        self.resolution
    }

    /// True when this record still governs a request for `root` and
    /// `requested_base`: the record's root and requested base match, so the
    /// resolved value was computed against the same repository and the same
    /// requested input. Revision/generation freshness is decided by the
    /// scheduler; this check only binds the record to its inputs.
    pub(super) fn governs(&self, root: &Path, requested_base: Option<&str>) -> bool {
        self.root == root && self.requested_base.as_deref() == requested_base
    }
}

#[cfg(test)]
mod tests;
