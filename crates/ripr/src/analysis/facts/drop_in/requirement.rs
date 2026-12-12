//! Cargo version-requirement matching for the audited drop-in rows (#16334).
//!
//! An audit row trusts exact crates.io releases. The lockfile names the
//! release, but a lock that has not been refreshed since the manifest changed
//! can still name a release the manifest no longer allows, so the locked
//! version must also satisfy every requirement that names the crate.
//!
//! This covers the requirement grammar Cargo documents: comma-separated
//! comparators with `^` (and the bare default), `~`, `=`, `>`, `>=`, `<`, `<=`
//! and `*`/`x` wildcards over partial versions. Anything else is refused, so
//! an unparsed requirement leaves the crate unverified.
//!
//! Pre-release versions are matched only by an exact comparator
//! (`=V`, `^V`, or the bare `V`) on the same version. Cargo also lets a
//! range admit a pre-release on the same `major.minor.patch`; that shape is
//! refused here, which can only withhold trust, never grant it.

/// A `major.minor.patch[-pre][+build]` version. Build metadata is ignored, as
/// Cargo ignores it for matching.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    pre: String,
}

fn number(text: &str) -> Option<u64> {
    // Leading zeros and signs are not valid semver numbers.
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

/// Split `core[-pre][+build]` into `(core, pre)`. A `-` or `+` must be
/// followed by valid semver identifiers: `1.54.1-` and `1.54.1+` are not
/// versions, and are `None` rather than read as the bare release (#17169).
fn split_pre(text: &str) -> Option<(&str, &str)> {
    let text = match text.split_once('+') {
        Some((head, build)) => {
            if !identifiers(build, false) {
                return None;
            }
            head
        }
        None => text,
    };
    match text.split_once('-') {
        Some((core, pre)) => identifiers(pre, true).then_some((core, pre)),
        None => Some((text, "")),
    }
}

/// Dot-separated semver identifiers: each non-empty and made of ASCII
/// alphanumerics and `-`. In a pre-release, a numeric identifier has no
/// leading zero.
fn identifiers(text: &str, pre_release: bool) -> bool {
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !(pre_release
                && identifier.len() > 1
                && identifier.starts_with('0')
                && identifier.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn parse_version(text: &str) -> Option<Version> {
    let (core, pre) = split_pre(text.trim())?;
    let mut parts = core.split('.');
    let version = Version {
        major: number(parts.next()?)?,
        minor: number(parts.next()?)?,
        patch: number(parts.next()?)?,
        pre: pre.to_string(),
    };
    parts.next().is_none().then_some(version)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Caret,
    Tilde,
    Exact,
    Greater,
    GreaterEq,
    Less,
    LessEq,
}

/// A comparator over a partial version: `minor`/`patch` are `None` when the
/// requirement omits them or spells them as a wildcard.
struct Comparator {
    op: Op,
    major: u64,
    minor: Option<u64>,
    patch: Option<u64>,
    pre: String,
}

fn is_wildcard(text: &str) -> bool {
    matches!(text, "*" | "x" | "X")
}

/// `None` is an unparsable comparator; `Some(None)` is a bare wildcard that
/// admits every release.
fn parse_comparator(text: &str) -> Option<Option<Comparator>> {
    let text = text.trim();
    let (op, rest) = [
        (">=", Op::GreaterEq),
        ("<=", Op::LessEq),
        (">", Op::Greater),
        ("<", Op::Less),
        ("=", Op::Exact),
        ("^", Op::Caret),
        ("~", Op::Tilde),
    ]
    .into_iter()
    .find_map(|(prefix, op)| {
        text.strip_prefix(prefix)
            .map(|rest| (op, rest.trim_start()))
    })
    .unwrap_or((Op::Caret, text));
    if is_wildcard(rest) {
        // `*` alone; `>=*` and the like are not Cargo grammar.
        return (op == Op::Caret && rest == text).then_some(None);
    }
    let (core, pre) = split_pre(rest)?;
    let mut parts = core.split('.');
    let major = number(parts.next()?)?;
    let minor = partial_field(parts.next())?;
    let patch = partial_field(parts.next())?;
    if parts.next().is_some() || (minor.is_none() && patch.is_some()) {
        return None;
    }
    let wildcard = core.split('.').any(is_wildcard);
    if wildcard && op != Op::Caret {
        // `=1.*` style mixes are not worth admitting.
        return None;
    }
    // A wildcard version (`1.*`, `1.2.x`) means `=` over the given parts.
    let op = if wildcard { Op::Exact } else { op };
    if !pre.is_empty() && (minor.is_none() || patch.is_none()) {
        return None;
    }
    Some(Some(Comparator {
        op,
        major,
        minor,
        patch,
        pre: pre.to_string(),
    }))
}

/// An omitted or wildcard part is `Some(None)`; an invalid one is `None`.
fn partial_field(part: Option<&str>) -> Option<Option<u64>> {
    match part {
        None => Some(None),
        Some(part) if is_wildcard(part) => Some(None),
        Some(part) => number(part).map(Some),
    }
}

type Triple = (u64, u64, u64);

/// The half-open `[lower, upper)` release range a comparator admits, with
/// `None` for an open bound. Only called for release (non-pre) versions.
/// `None` overall is a bound past `u64::MAX`: an unchecked `+ 1` would wrap
/// to a lower bound and admit releases Cargo rejects, so such a comparator is
/// refused (#17169).
fn range(comparator: &Comparator) -> Option<(Option<Triple>, Option<Triple>)> {
    let Comparator {
        op,
        major,
        minor,
        patch,
        ..
    } = *comparator;
    let next = |part: u64| part.checked_add(1);
    let lower = (major, minor.unwrap_or(0), patch.unwrap_or(0));
    // The first release past every version that matches the given parts.
    let past_given = match (minor, patch) {
        (None, _) => (next(major)?, 0, 0),
        (Some(minor), None) => (major, next(minor)?, 0),
        (Some(minor), Some(patch)) => (major, minor, next(patch)?),
    };
    Some(match op {
        Op::Exact => (Some(lower), Some(past_given)),
        Op::GreaterEq => (Some(lower), None),
        Op::Greater => (Some(past_given), None),
        Op::Less => (None, Some(lower)),
        Op::LessEq => (None, Some(past_given)),
        Op::Tilde => match minor {
            None => (Some(lower), Some((next(major)?, 0, 0))),
            Some(minor) => (Some(lower), Some((major, next(minor)?, 0))),
        },
        Op::Caret => {
            let upper = match (major, minor, patch) {
                (0, None, _) => (1, 0, 0),
                (0, Some(0), None) => (0, 1, 0),
                (0, Some(0), Some(patch)) => (0, 0, next(patch)?),
                (0, Some(minor), _) => (0, next(minor)?, 0),
                (major, _, _) => (next(major)?, 0, 0),
            };
            (Some(lower), Some(upper))
        }
    })
}

fn comparator_matches(comparator: &Comparator, version: &Version) -> bool {
    if !version.pre.is_empty() || !comparator.pre.is_empty() {
        // Pre-releases only through an exact comparator on the same version.
        return matches!(comparator.op, Op::Exact | Op::Caret)
            && comparator.minor.is_some()
            && comparator.patch.is_some()
            && (
                comparator.major,
                comparator.minor,
                comparator.patch,
                &comparator.pre,
            ) == (
                version.major,
                Some(version.minor),
                Some(version.patch),
                &version.pre,
            );
    }
    let triple = (version.major, version.minor, version.patch);
    let Some((lower, upper)) = range(comparator) else {
        return false;
    };
    lower.is_none_or(|lower| triple >= lower) && upper.is_none_or(|upper| triple < upper)
}

/// Whether the locked `version` satisfies the Cargo `requirement`. Anything
/// unparsable on either side is `false`.
pub(super) fn satisfies(requirement: &str, version: &str) -> bool {
    let Some(version) = parse_version(version) else {
        return false;
    };
    if requirement.trim().is_empty() {
        return false;
    }
    requirement
        .split(',')
        .all(|part| match parse_comparator(part) {
            None => false,
            Some(None) => version.pre.is_empty(),
            Some(Some(comparator)) => comparator_matches(&comparator, &version),
        })
}

#[cfg(test)]
mod tests;
