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
    /// Invalid UTF-8, malformed structure, or duplicate singleton directive.
    Malformed,
    /// Syntax or path outside the local identity grammar.
    Unsupported,
}

// Common module/go/toolchain directives and local unversioned replacements are
// admitted. Other directives, escape sequences and version forms stay limited.
pub(super) fn parse(bytes: &[u8]) -> Result<ModuleDeclaration<'_>, ModuleLimitation> {
    use ModuleLimitation::{Malformed, MissingDirective, Unsupported};
    let text = std::str::from_utf8(bytes).map_err(|_| Malformed)?;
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
        if let [keyword @ ("module" | "replace"), "("] = words.as_slice() {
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
            // Admit only the unversioned, relative local replacement shape.
            ("replace", [old, "=>", new])
                if portable_path(unquote(old)?) && local_replacement(unquote(new)?) =>
            {
                let at = start + line.find(code).ok_or(Malformed)?;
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
    Ok(ModuleDeclaration {
        path,
        path_span,
        go_version,
        toolchain,
        unresolved_replacements,
    })
}

fn unquote(token: &str) -> Result<&str, ModuleLimitation> {
    if let Some(rest) = token.strip_prefix('"') {
        return rest.strip_suffix('"').ok_or(ModuleLimitation::Malformed);
    }
    Ok(token)
}

fn release_version(version: &str) -> bool {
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
