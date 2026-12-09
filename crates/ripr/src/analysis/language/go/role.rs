//! Role of a repository-relative file. Discovery owns directory admission and
//! supplies bounded bytes and the established ordinary package name. This
//! producer performs no I/O and does not construct a package identity.

use std::path::{Component, Path};

use ripr_contract::domain::CanonicalSourceRole;

use super::parser::{self, Limit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GoFileRole {
    Production,
    SamePackageTest,
    ExternalTest,
    Generated,
    Vendor,
    Testdata,
    Ignored,
    Config,
    Unknown,
}

impl From<GoFileRole> for CanonicalSourceRole {
    fn from(role: GoFileRole) -> Self {
        match role {
            GoFileRole::Production => Self::Production,
            GoFileRole::SamePackageTest | GoFileRole::ExternalTest => Self::Test,
            GoFileRole::Generated => Self::Generated,
            GoFileRole::Vendor => Self::Vendor,
            GoFileRole::Testdata => Self::Fixture,
            GoFileRole::Config => Self::Config,
            GoFileRole::Ignored | GoFileRole::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RoleLimit {
    InvalidPath,
    UnsupportedFile,
    SourceUnavailable,
    SourceTruncated,
    Parser(Limit),
    InvalidSyntax,
    Build(super::build_context::BuildLimit),
    PackageUnknown,
    PackageMismatch,
}

/// A role and the independent reason its evidence is incomplete. A generated
/// file can retain its role even if a declaration following the header is bad.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileRoleFact {
    pub(super) role: GoFileRole,
    pub(super) limitation: Option<RoleLimit>,
}

/// Exactly one bucket per observed file. The role and limitation retain the
/// reason. Changed Go files in either non-selected bucket contribute to the
/// adapter’s skipped-file tally and incomplete evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileDisposition {
    Selected,
    Skipped,
    Excluded,
}

impl FileRoleFact {
    pub(super) fn disposition(&self) -> FileDisposition {
        match self.role {
            GoFileRole::Production | GoFileRole::SamePackageTest | GoFileRole::ExternalTest
                if self.limitation.is_none() =>
            {
                FileDisposition::Selected
            }
            GoFileRole::Ignored | GoFileRole::Vendor | GoFileRole::Testdata => {
                FileDisposition::Excluded
            }
            _ => FileDisposition::Skipped,
        }
    }

    fn known(role: GoFileRole) -> Self {
        Self {
            role,
            limitation: None,
        }
    }

    pub(super) fn unknown(limit: RoleLimit) -> Self {
        Self {
            role: GoFileRole::Unknown,
            limitation: Some(limit),
        }
    }
}

/// A bounded reader must positively establish EOF before supplying complete
/// bytes. A valid package clause can also be a prefix of a damaged file.
pub(super) enum SourceInput<'a> {
    Complete(&'a str),
    Unavailable,
    Truncated,
}

pub(super) fn classify(
    path: &Path,
    source: SourceInput<'_>,
    ordinary_package: Option<&str>,
    cancelled: impl Fn() -> bool,
) -> FileRoleFact {
    match observe(path, source, cancelled) {
        Ok(header) => package_role(path, header.package, ordinary_package),
        Err(fact) => fact,
    }
}

/// Inspect syntax once. Only admitted declarations enter the package resolver.
pub(super) fn observe<'a>(
    path: &Path,
    source: SourceInput<'a>,
    cancelled: impl Fn() -> bool,
) -> Result<parser::FileHeader<'a>, FileRoleFact> {
    observe_input(path, source, cancelled, false)
}

/// Test registration can use undamaged declarations when all syntax damage is
/// confined to named function bodies in an otherwise admitted test file.
pub(super) fn observe_input<'a>(
    path: &Path,
    source: SourceInput<'a>,
    cancelled: impl Fn() -> bool,
    allow_damaged_tests: bool,
) -> Result<parser::FileHeader<'a>, FileRoleFact> {
    use GoFileRole as Role;

    let mut parts = path.iter();
    let Some(name) = parts.next_back().and_then(|s| s.to_str()) else {
        return Err(FileRoleFact::unknown(RoleLimit::InvalidPath));
    };
    // Validate the entire input before returning a path-only classification.
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(FileRoleFact::unknown(RoleLimit::InvalidPath));
    }
    for ancestor in parts {
        if ancestor == "vendor" {
            return Err(FileRoleFact::known(Role::Vendor));
        }
        if ancestor == "testdata" {
            return Err(FileRoleFact::known(Role::Testdata));
        }
        if ancestor.as_encoded_bytes().starts_with(b".")
            || ancestor.as_encoded_bytes().starts_with(b"_")
        {
            return Err(FileRoleFact::known(Role::Ignored));
        }
    }
    if name.starts_with(['.', '_']) {
        return Err(FileRoleFact::known(Role::Ignored));
    }
    if matches!(name, "go.mod" | "go.work") {
        return Err(FileRoleFact::known(Role::Config));
    }
    if !name.ends_with(".go") {
        return Err(FileRoleFact::unknown(RoleLimit::UnsupportedFile));
    }
    let source = match source {
        SourceInput::Complete(bytes) => bytes,
        SourceInput::Unavailable => {
            return Err(FileRoleFact::unknown(RoleLimit::SourceUnavailable));
        }
        SourceInput::Truncated => return Err(FileRoleFact::unknown(RoleLimit::SourceTruncated)),
    };
    let header = match parser::file_header(source, &cancelled) {
        Ok(Some(header)) => header,
        Ok(None) => return Err(FileRoleFact::unknown(RoleLimit::InvalidSyntax)),
        Err(limit) => return Err(FileRoleFact::unknown(RoleLimit::Parser(limit))),
    };
    let before = header
        .before_package
        .strip_prefix('\u{feff}')
        .unwrap_or(header.before_package);
    if before.lines().any(|line| {
        line.strip_prefix("// Code generated ")
            .is_some_and(|rest| rest.ends_with(" DO NOT EDIT."))
    }) {
        return Err(FileRoleFact {
            role: GoFileRole::Generated,
            limitation: header.bad_syntax.then_some(RoleLimit::InvalidSyntax),
        });
    }
    if header.bad_syntax
        && !(allow_damaged_tests && name.ends_with("_test.go") && header.damaged_bodies_only)
    {
        return Err(FileRoleFact::unknown(RoleLimit::InvalidSyntax));
    }
    Ok(header)
}

pub(super) fn package_role(
    path: &Path,
    package: &str,
    ordinary_package: Option<&str>,
) -> FileRoleFact {
    if !path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().ends_with(b"_test.go"))
    {
        return if ordinary_package.is_none_or(|name| name == package) {
            FileRoleFact::known(GoFileRole::Production)
        } else {
            FileRoleFact::unknown(RoleLimit::PackageMismatch)
        };
    }
    match ordinary_package {
        Some(name) if name == package => FileRoleFact::known(GoFileRole::SamePackageTest),
        Some(name) if package.strip_suffix("_test") == Some(name) => {
            FileRoleFact::known(GoFileRole::ExternalTest)
        }
        Some(_) => FileRoleFact::unknown(RoleLimit::PackageMismatch),
        None => FileRoleFact::unknown(RoleLimit::PackageUnknown),
    }
}
