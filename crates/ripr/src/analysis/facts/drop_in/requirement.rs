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

fn split_pre(text: &str) -> (&str, &str) {
    let text = text.split_once('+').map_or(text, |(core, _)| core);
    text.split_once('-').unwrap_or((text, ""))
}

fn parse_version(text: &str) -> Option<Version> {
    let (core, pre) = split_pre(text.trim());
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
    let (core, pre) = split_pre(rest);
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
fn range(comparator: &Comparator) -> (Option<Triple>, Option<Triple>) {
    let Comparator {
        op,
        major,
        minor,
        patch,
        ..
    } = *comparator;
    let lower = (major, minor.unwrap_or(0), patch.unwrap_or(0));
    // The first release past every version that matches the given parts.
    let past_given = match (minor, patch) {
        (None, _) => (major + 1, 0, 0),
        (Some(minor), None) => (major, minor + 1, 0),
        (Some(minor), Some(patch)) => (major, minor, patch + 1),
    };
    match op {
        Op::Exact => (Some(lower), Some(past_given)),
        Op::GreaterEq => (Some(lower), None),
        Op::Greater => (Some(past_given), None),
        Op::Less => (None, Some(lower)),
        Op::LessEq => (None, Some(past_given)),
        Op::Tilde => match minor {
            None => (Some(lower), Some((major + 1, 0, 0))),
            Some(minor) => (Some(lower), Some((major, minor + 1, 0))),
        },
        Op::Caret => {
            let upper = match (major, minor, patch) {
                (0, None, _) => (1, 0, 0),
                (0, Some(0), None) => (0, 1, 0),
                (0, Some(0), Some(patch)) => (0, 0, patch + 1),
                (0, Some(minor), _) => (0, minor + 1, 0),
                (major, _, _) => (major + 1, 0, 0),
            };
            (Some(lower), Some(upper))
        }
    }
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
    let (lower, upper) = range(comparator);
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
mod tests {
    use super::satisfies;

    #[test]
    fn cargo_requirement_operators_bound_the_locked_release() {
        for (requirement, version, expected) in [
            // Bare and caret.
            ("1", "1.0.154", true),
            ("1.0.150", "1.0.154", true),
            ("1.0.155", "1.0.154", false),
            ("^1.2", "1.9.0", true),
            ("^1.2", "2.0.0", false),
            ("0.14", "0.14.0", true),
            ("0.14", "0.15.0", false),
            ("^0.0.3", "0.0.3", true),
            ("^0.0.3", "0.0.4", false),
            ("^0.0", "0.0.9", true),
            ("^0.0", "0.1.0", false),
            ("0", "0.9.9", true),
            ("0", "1.0.0", false),
            // Exact.
            ("=1.0.154", "1.0.154", true),
            ("=1.0.149", "1.0.154", false),
            ("= 1.0.154", "1.0.154", true),
            ("=1.0", "1.0.154", true),
            ("=1", "1.9.0", true),
            ("=1", "2.0.0", false),
            // Tilde.
            ("~1.2.3", "1.2.9", true),
            ("~1.2.3", "1.3.0", false),
            ("~1.2", "1.2.0", true),
            ("~1", "1.9.9", true),
            ("~1", "2.0.0", false),
            // Comparisons and ranges.
            (">=1.0.150, <1.0.155", "1.0.154", true),
            (">=1.0.150, <1.0.154", "1.0.154", false),
            (">1.0.153", "1.0.154", true),
            (">1.0", "1.0.154", false),
            (">1.0", "1.1.0", true),
            ("<=1.0", "1.0.154", true),
            ("<=1.0.153", "1.0.154", false),
            ("<2", "1.99.0", true),
            // Wildcards.
            ("*", "1.0.154", true),
            ("1.*", "1.0.154", true),
            ("1.*", "2.0.0", false),
            ("1.0.x", "1.0.154", true),
            ("1.1.*", "1.0.154", false),
            // Pre-releases match only an exact comparator on themselves.
            ("=0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", true),
            ("0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", true),
            ("0.0.0-2026-10-25-0157", "0.0.0-2026-10-25-0158", false),
            ("0", "0.0.0-2026-10-25-0158", false),
            ("*", "0.0.0-2026-10-25-0158", false),
            (">=0.0.0-2026-10-25-0158", "0.0.0-2026-10-25-0158", false),
            ("^1.0.0-alpha", "1.0.0", false),
            // Build metadata is ignored.
            ("=1.0.154+build.5", "1.0.154", true),
        ] {
            assert_eq!(
                satisfies(requirement, version),
                expected,
                "{requirement} against {version}"
            );
        }
    }

    #[test]
    fn an_unparsable_requirement_or_version_is_never_satisfied() {
        for (requirement, version) in [
            ("", "1.0.0"),
            ("latest", "1.0.0"),
            ("1.0.0.0", "1.0.0"),
            ("01.0", "1.0.0"),
            (">=*", "1.0.0"),
            ("=1.*", "1.0.0"),
            ("*.1", "1.0.0"),
            ("1.0, ", "1.0.0"),
            ("1 || 2", "1.0.0"),
            ("1.0-pre", "1.0.0"),
            ("1", "1.0"),
            ("1", "v1.0.0"),
        ] {
            assert!(
                !satisfies(requirement, version),
                "{requirement:?} against {version:?} must fail closed"
            );
        }
    }
}
