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
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "The Go adapter consumes the file accounting bucket when dispatch lands (#6355)."
        )
    )]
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

    fn unknown(limit: RoleLimit) -> Self {
        Self {
            role: GoFileRole::Unknown,
            limitation: Some(limit),
        }
    }
}

/// A bounded reader must positively establish EOF before supplying complete
/// bytes. A valid package clause can also be a prefix of a damaged file.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "The bounded Go reader supplies these states when dispatch lands (#6355)."
    )
)]
pub(super) enum SourceInput<'a> {
    Complete(&'a str),
    Unavailable,
    Truncated,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Go diff and repository dispatch consume the role producer after #6355 and #6378."
    )
)]
pub(super) fn classify(
    path: &Path,
    source: SourceInput<'_>,
    ordinary_package: Option<&str>,
    cancelled: impl Fn() -> bool,
) -> FileRoleFact {
    use GoFileRole as Role;

    let mut parts = path.iter();
    let Some(name) = parts.next_back().and_then(|s| s.to_str()) else {
        return FileRoleFact::unknown(RoleLimit::InvalidPath);
    };
    // Validate the entire input before returning a path-only classification.
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return FileRoleFact::unknown(RoleLimit::InvalidPath);
    }
    for ancestor in parts {
        if ancestor == "vendor" {
            return FileRoleFact::known(Role::Vendor);
        }
        if ancestor == "testdata" {
            return FileRoleFact::known(Role::Testdata);
        }
        if ancestor.as_encoded_bytes().starts_with(b".")
            || ancestor.as_encoded_bytes().starts_with(b"_")
        {
            return FileRoleFact::known(Role::Ignored);
        }
    }
    if name.starts_with(['.', '_']) {
        return FileRoleFact::known(Role::Ignored);
    }
    if matches!(name, "go.mod" | "go.work") {
        return FileRoleFact::known(Role::Config);
    }
    if !name.ends_with(".go") {
        return FileRoleFact::unknown(RoleLimit::UnsupportedFile);
    }
    let source = match source {
        SourceInput::Complete(bytes) => bytes,
        SourceInput::Unavailable => return FileRoleFact::unknown(RoleLimit::SourceUnavailable),
        SourceInput::Truncated => return FileRoleFact::unknown(RoleLimit::SourceTruncated),
    };
    let header = match parser::file_header(source, &cancelled) {
        Ok(Some(header)) => header,
        Ok(None) => return FileRoleFact::unknown(RoleLimit::InvalidSyntax),
        Err(limit) => return FileRoleFact::unknown(RoleLimit::Parser(limit)),
    };
    let parser::FileHeader {
        package,
        before_package: header,
        bad_syntax,
    } = header;
    let header = header.strip_prefix('\u{feff}').unwrap_or(header);
    if header.lines().any(|line| {
        line.strip_prefix("// Code generated ")
            .is_some_and(|rest| rest.ends_with(" DO NOT EDIT."))
    }) {
        return FileRoleFact {
            role: GoFileRole::Generated,
            limitation: bad_syntax.then_some(RoleLimit::InvalidSyntax),
        };
    }
    if bad_syntax {
        return FileRoleFact::unknown(RoleLimit::InvalidSyntax);
    }
    if !name.ends_with("_test.go") {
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
