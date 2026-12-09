//! Bounded local identity grammar. A manifest outside the admitted subset
//! remains a boundary. No replacement target is opened or resolved.

use std::ops::Range;

/// Syntax needed to identify a local module in this snapshot.
#[derive(Debug, Eq, PartialEq)]
pub struct ModuleDeclaration<'a> {
    /// Local declaration, independent of the directory containing go.mod.
    pub path: &'a str,
    /// Exact half-open byte range of the module token (including its quotes).
    pub path_span: Range<usize>,
    /// Admitted Go version, if declared.
    pub go_version: Option<&'a str>,
    /// Admitted suggested toolchain, if declared.
    pub toolchain: Option<&'a str>,
    /// Each entry is an unresolved replacement. Byte ranges refer to this
    /// manifest only; a graph consumer cannot prefer a matching local module.
    pub unresolved_replacements: Vec<Range<usize>>,
}

/// Reason a go.mod boundary cannot establish authoritative package facts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ModuleLimitation {
    /// The file exists but its contents could not be supplied.
    Unreadable,
    /// No module declaration.
    MissingDirective,
    /// The manifest stops being valid UTF-8 at this byte offset.
    InvalidUtf8 {
        /// Length in bytes of the valid prefix.
        valid_up_to: usize,
    },
    /// Malformed structure or duplicate singleton directive.
    Malformed,
    /// Syntax or path outside the local identity grammar.
    Unsupported,
}

// Common module/go/toolchain directives, canonical dependency versions, and local unversioned replacements are
// admitted. Other directives, escape sequences and version forms stay limited.
pub(super) fn parse(bytes: &[u8]) -> Result<ModuleDeclaration<'_>, ModuleLimitation> {
    parse_graph(bytes).map(|(module, _)| module)
}

/// Repository import targets can only be taken from the current module when
/// this manifest cannot add another provider through the dependency graph.
#[cfg(feature = "lang-go")]
pub(crate) fn dependency_free(bytes: &[u8]) -> bool {
    parse_graph(bytes).is_ok_and(|(_, has_dependencies)| !has_dependencies)
}

fn parse_graph(bytes: &[u8]) -> Result<(ModuleDeclaration<'_>, bool), ModuleLimitation> {
    let mut has_dependencies = false;
    use ModuleLimitation::{Malformed, MissingDirective, Unsupported};
    let text = std::str::from_utf8(bytes).map_err(|error| ModuleLimitation::InvalidUtf8 {
        valid_up_to: error.valid_up_to(),
    })?;
    let mut module = None;
    let mut go_version = None;
    let mut toolchain = None;
    let mut unresolved_replacements = Vec::new();
    let mut block = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let code = line
            .split_once("//")
            .map_or(line, |(code, _)| code)
            .trim_matches([' ', '\t', '\r', '\n']);
        if code.is_empty() {
            continue;
        }
        let words: Vec<_> = code
            .split([' ', '\t', '\r'])
            .filter(|s| !s.is_empty())
            .take(7)
            .collect();
        if words == [")"] {
            block.take().ok_or(Malformed)?;
            continue;
        }
        if let [
            keyword @ ("module" | "replace" | "require" | "exclude"),
            "(",
        ] = words.as_slice()
        {
            if block.replace(*keyword).is_some() {
                return Err(Malformed);
            }
            continue;
        }
        let (kind, args) = match block {
            Some(keyword) => (keyword, words.as_slice()),
            None => words
                .split_first()
                .map(|(k, args)| (*k, args))
                .ok_or(Malformed)?,
        };
        match (kind, args) {
            ("module", [token]) => {
                let path = unquote(token)?;
                if !portable_path(path) {
                    return Err(Unsupported);
                }
                let at = start
                    + line.find(code).ok_or(Malformed)?
                    + code.rfind(token).ok_or(Malformed)?;
                if module.replace((path, at..at + token.len())).is_some() {
                    return Err(Malformed);
                }
            }
            ("go", [version]) if release_version(version) => {
                if go_version.replace(*version).is_some() {
                    return Err(Malformed);
                }
            }
            ("toolchain", [name])
                if *name == "default"
                    || (name.starts_with("go1.")
                        && name.strip_prefix("go").is_some_and(release_version)) =>
            {
                if toolchain.replace(*name).is_some() {
                    return Err(Malformed);
                }
            }
            // A syntactically recognized requirement does not resolve the dependency.
            ("require" | "exclude", [path, version])
                if canonical_dependency(unquote(path)?, version) =>
            {
                has_dependencies = true;
            }
            // Admit only the unversioned, relative local replacement shape.
            ("replace", [old, "=>", new])
                if portable_path(unquote(old)?) && local_replacement(unquote(new)?) =>
            {
                let at = start + line.find(code).ok_or(Malformed)?;
                has_dependencies = true;
                unresolved_replacements.push(at..at + code.len());
            }
            ("module", _) => return Err(Malformed),
            _ => return Err(Unsupported),
        }
    }
    if block.is_some() {
        return Err(Malformed);
    }
    let (path, path_span) = module.ok_or(MissingDirective)?;
    Ok((
        ModuleDeclaration {
            path,
            path_span,
            go_version,
            toolchain,
            unresolved_replacements,
        },
        has_dependencies,
    ))
}

fn unquote(token: &str) -> Result<&str, ModuleLimitation> {
    if let Some(rest) = token.strip_prefix('"') {
        return rest.strip_suffix('"').ok_or(ModuleLimitation::Malformed);
    }
    Ok(token)
}

pub(super) fn release_version(version: &str) -> bool {
    let numbers: Vec<_> = version.split('.').take(4).collect();
    matches!(numbers.len(), 2 | 3)
        && !version.starts_with('0')
        && numbers.iter().all(|n| {
            !n.is_empty()
                && (*n == "0" || !n.starts_with('0'))
                && n.bytes().all(|b| b.is_ascii_digit())
        })
}

fn local_replacement(path: &str) -> bool {
    matches!(path, "." | "..")
        || path
            .strip_prefix("./")
            .or_else(|| path.strip_prefix("../"))
            .is_some_and(portable_path)
}

pub(super) fn portable_path(path: &str) -> bool {
    !path.starts_with('-')
        && path.split('/').all(|part| {
            let stem = part.split('.').next().unwrap_or("");
            let lower = stem.to_ascii_lowercase();
            let reserved = matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
                || matches!(
                    lower.as_bytes(),
                    [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
                );
            !stem.is_empty()
                && !reserved
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

/// Only canonical numeric versions in the normal major-path form. Query, pre-release,
/// +incompatible and gopkg.in spellings stay unsupported without graph resolution.
fn canonical_dependency(path: &str, version: &str) -> bool {
    let Some(version) = version.strip_prefix('v') else {
        return false;
    };
    let mut numbers = version.split('.');
    let (Some(major), Some(minor), Some(patch), None) = (
        numbers.next(),
        numbers.next(),
        numbers.next(),
        numbers.next(),
    ) else {
        return false;
    };
    if ![major, minor, patch].iter().all(|s| {
        !s.is_empty() && (*s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit())
    }) {
        return false;
    }
    let domain = path.split('/').next().unwrap_or("");
    if !portable_path(path)
        || !domain.contains('.')
        || domain == "gopkg.in"
        || !domain
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    {
        return false;
    }
    let suffix = path
        .rsplit_once('/')
        .and_then(|(_, tail)| tail.strip_prefix('v'))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    match major {
        "0" | "1" => suffix.is_none(),
        _ => suffix == Some(major),
    }
}
