//! Go filename and leading comment selection for a single explicit context.
use super::{
    build_expression::{self, Error},
    parser::FileHeader,
};
use crate::config::GoBuildContext;
use std::ops::Range;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BuildLimit {
    Unresolved,
    Excluded,
    Misplaced,
    DuplicateModern,
    Expression(Error),
}

impl BuildLimit {
    pub(super) fn description(&self) -> &'static str {
        match self {
            Self::Unresolved => {
                "go_build_context_unresolved: Go file participation requires a build context or an unmodeled toolchain tag."
            }
            Self::Excluded => {
                "go_excluded_by_context: The selected Go build context excludes this file."
            }
            Self::Misplaced => {
                "A Go build directive is outside its permitted, blank-line-separated header."
            }
            Self::DuplicateModern => "The Go file has multiple go:build directives.",
            Self::Expression(Error::Mismatch) => {
                "The go:build and +build directives select different configurations."
            }
            Self::Expression(Error::Contradictory) => "The Go build expression contradicts itself.",
            Self::Expression(Error::TooComplex) => {
                "The Go build expression exceeded its analysis bound."
            }
            Self::Expression(_) => "The Go build expression is invalid or unsupported.",
        }
    }
}

#[derive(Default)]
pub(super) struct Directives {
    modern: Option<Range<usize>>,
    legacy: Vec<Range<usize>>,
    last_end: usize,
    error: Option<BuildLimit>,
}

impl Directives {
    /// Only parser-confirmed, leading line comments can introduce directives.
    pub(super) fn observe(&mut self, source: &str, range: Range<usize>) {
        let comment = &source[range.clone()];
        let Some(tail) = comment.strip_prefix("//") else {
            return;
        };
        let modern = tail.strip_prefix("go:build");
        let legacy = tail.trim_start_matches([' ', '\t']).strip_prefix("+build");
        let Some(rest) = modern.or(legacy) else {
            return;
        };
        if rest.starts_with(|c: char| !c.is_whitespace()) {
            return;
        }
        let line = source[..range.start]
            .rsplit('\n')
            .next()
            .unwrap_or_default();
        if !line.trim_start_matches('\u{feff}').trim().is_empty() {
            return;
        }
        let body = range.end - rest.len()..range.end;
        self.last_end = range.end;
        if modern.is_some() {
            if self.modern.replace(body).is_some() {
                self.error = Some(BuildLimit::DuplicateModern);
            }
        } else if self.legacy.len() < 64 {
            self.legacy.push(body);
        } else {
            self.error = Some(BuildLimit::Expression(Error::TooComplex));
        }
    }

    pub(super) fn finish(&mut self, separated_through: usize, legacy_separated_through: usize) {
        if self.last_end > separated_through
            || self
                .legacy
                .last()
                .is_some_and(|rule| rule.end > legacy_separated_through)
        {
            self.error = Some(BuildLimit::Misplaced);
        }
    }
}

pub(super) fn select(
    path: &str,
    header: &FileHeader<'_>,
    context: Option<&GoBuildContext>,
) -> Result<(), BuildLimit> {
    let rules = &header.directives;
    if let Some(error) = &rules.error {
        return Err(error.clone());
    }
    let modern = rules
        .modern
        .as_ref()
        .map(|r| &header.before_package[r.clone()]);
    let legacy = rules
        .legacy
        .iter()
        .map(|r| &header.before_package[r.clone()])
        .collect::<Vec<_>>();
    let expression = build_expression::parse(modern, &legacy).map_err(BuildLimit::Expression)?;
    let (os, arch) = filename_constraints(path);
    if os.is_none() && arch.is_none() && expression.is_none() && !header.imports_c {
        return Ok(());
    }
    if let Some(expr) = &expression
        && (os.is_some() || arch.is_some() || header.imports_c)
        && expr.evaluate(|tag| implicit_tag_value(tag, os, arch, header.imports_c)) == Some(false)
    {
        return Err(BuildLimit::Expression(Error::Contradictory));
    }
    let context = context.ok_or(BuildLimit::Unresolved)?;
    if os.is_some_and(|os| !matches_os(os, &context.goos))
        || arch.is_some_and(|arch| context.goarch != arch)
        || (header.imports_c && !context.tags.contains("cgo"))
    {
        return Err(BuildLimit::Excluded);
    }
    match expression.map_or(Some(true), |expr| {
        expr.evaluate(|tag| tag_value(tag, context))
    }) {
        Some(true) => Ok(()),
        Some(false) => Err(BuildLimit::Excluded),
        None => Err(BuildLimit::Unresolved),
    }
}

fn filename_constraints(path: &str) -> (Option<&str>, Option<&str>) {
    // go/build matches everything before the first dot, and requires a
    // nonempty prefix followed by an underscore before applying suffix tags.
    let name = path.rsplit('/').next().unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    let Some((_, suffixes)) = stem.split_once('_') else {
        return (None, None);
    };
    let suffixes = suffixes.strip_suffix("_test").unwrap_or(suffixes);
    let mut parts = suffixes.rsplit('_');
    let last = parts.next().unwrap_or_default();
    if GoBuildContext::is_goarch(last) {
        (
            parts.next().filter(|os| GoBuildContext::is_goos(os)),
            Some(last),
        )
    } else {
        (GoBuildContext::is_goos(last).then_some(last), None)
    }
}

fn matches_os(tag: &str, os: &str) -> bool {
    tag == os
        || matches!(
            (tag, os),
            ("linux", "android") | ("darwin", "ios") | ("solaris", "illumos")
        )
}

/// Values forced by this filename/import, independent of any user context.
/// Linux, Darwin and Solaris suffixes also admit their derivative platforms.
fn implicit_tag_value(
    tag: &str,
    os: Option<&str>,
    arch: Option<&str>,
    imports_c: bool,
) -> Option<bool> {
    if tag == "cgo" && imports_c {
        return Some(true);
    }
    if GoBuildContext::is_goarch(tag) {
        return arch.map(|known| tag == known);
    }
    if !GoBuildContext::is_goos(tag) {
        return None;
    }
    let os = os?;
    let derivative = match os {
        "linux" => Some("android"),
        "darwin" => Some("ios"),
        "solaris" => Some("illumos"),
        _ => None,
    };
    let matched = matches_os(tag, os);
    if derivative.is_some_and(|other| matched != matches_os(tag, other)) {
        None
    } else {
        Some(matched)
    }
}

fn tag_value(tag: &str, context: &GoBuildContext) -> Option<bool> {
    if GoBuildContext::is_goos(tag) {
        return Some(matches_os(tag, &context.goos));
    }
    if GoBuildContext::is_goarch(tag) {
        return Some(tag == context.goarch);
    }
    if tag == "unix" {
        return Some(matches!(
            context.goos.as_str(),
            "aix"
                | "android"
                | "darwin"
                | "dragonfly"
                | "freebsd"
                | "hurd"
                | "illumos"
                | "ios"
                | "linux"
                | "netbsd"
                | "openbsd"
                | "solaris"
        ));
    }
    let tag = if tag == "boringcrypto" {
        "goexperiment.boringcrypto"
    } else {
        tag
    };
    if context.tags.contains(tag) {
        return Some(true);
    }
    // Release, architecture feature and tool tags depend on facts beyond
    // GOOS/GOARCH. With no explicit value, never borrow the analyzer host's.
    if matches!(
        tag,
        "gc" | "gccgo" | "race" | "msan" | "asan" | "boringcrypto"
    ) || tag.starts_with("go1.")
        || tag.starts_with("goexperiment.")
        || tag
            .split_once('.')
            .is_some_and(|(arch, _)| GoBuildContext::is_goarch(arch))
    {
        return None;
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::language::go::parser;
    use std::collections::BTreeSet;

    #[test]
    fn files_use_explicit_context_and_parser_confirmed_constraints() -> Result<(), &'static str> {
        let context = GoBuildContext {
            goos: "android".into(),
            goarch: "amd64".into(),
            tags: BTreeSet::from(["fast".into()]),
        };
        let cfg = Some(&context);
        for (name, source, selected, expected) in [
            ("a_linux.gen.go", "package p", cfg, Ok(())),
            (
                "a_windows.gen.go",
                "package p",
                cfg,
                Err(BuildLimit::Excluded),
            ),
            ("a.gen_windows.go", "package p", None, Ok(())),
            ("linux.go", "package p", None, Ok(())),
            (
                "a.go",
                "/* license */\n// +build windows\n\npackage p",
                cfg,
                Err(BuildLimit::Misplaced),
            ),
            (
                "a.go",
                "// +build android\n\n/* license */\npackage p",
                cfg,
                Ok(()),
            ),
            (
                "p_linux.go",
                "//go:build !linux\n\npackage p",
                None,
                Err(BuildLimit::Expression(Error::Contradictory)),
            ),
            ("p_linux.go", "//go:build android\n\npackage p", cfg, Ok(())),
            (
                "a.go",
                "/*\n//go:build windows\n\n*/\npackage p",
                None,
                Ok(()),
            ),
            (
                "a.go",
                "//go:build linux && unix && fast\n\npackage p",
                cfg,
                Ok(()),
            ),
            (
                "a.go",
                "//go:build go1.27\n\npackage p",
                cfg,
                Err(BuildLimit::Unresolved),
            ),
            (
                "a.go",
                "//go:build linux\n// +build windows\n\npackage p",
                cfg,
                Err(BuildLimit::Expression(Error::Mismatch)),
            ),
            (
                "a.go",
                "//go:build linux\npackage p",
                cfg,
                Err(BuildLimit::Misplaced),
            ),
            (
                "a.go",
                "//go:build linux\n//go:build linux\n\npackage p",
                cfg,
                Err(BuildLimit::DuplicateModern),
            ),
            (
                "a.go",
                "package p\nimport (\n\talias \"C\"\n)",
                None,
                Err(BuildLimit::Unresolved),
            ),
            (
                "a.go",
                "package p\nimport \"C\"",
                cfg,
                Err(BuildLimit::Excluded),
            ),
        ] {
            let header = parser::file_header(source, &|| false)
                .map_err(|_| "parser failed")?
                .ok_or("missing package")?;
            assert_eq!(select(name, &header, selected), expected, "{name} {source}");
        }
        Ok(())
    }
}
