//! A read-only projection of one current Go test scope. The downstream runner
//! must independently admit the route and observe the requested test events.
use super::{
    build_context::BuildLimit,
    declarations::{Declarations, FileResult, Kind, subtests::Tree},
    role::{FileDisposition, GoFileRole, RoleLimit},
    workspace::{self, FileFacts},
};
use crate::{
    agent::loop_commands::shell_arg_for,
    analysis::go_package::selection::{
        self, Limits, Selection, SelectionError, SourceAdmission, SourcePolicy, Workspace,
    },
    config::GoBuildContext,
    domain::{
        CancellationPolicy, CommandAuthorityBoundary, CommandCostClass, CommandExecutionMode,
        CommandPlatform, CommandRole, CommandSpec, EnvironmentAssignment, EnvironmentPolicy,
        ExpectedResultParser, NetworkPolicy, StdinPolicy,
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

mod evidence;
pub(crate) use evidence::focused_edit;

/// The caller supplies the bytes it observed with its source occurrence.
/// Offsets are UTF-8 byte positions in that exact file.
pub struct GoCommandRequest<'a> {
    /// Portable path of the selected test source.
    pub file: &'a str,
    /// Expected current file contents, including declaration/call positions.
    pub observed: &'a [u8],
    /// An explicit root go.work or standalone module selection.
    pub workspace: Workspace,
    /// A configured analysis target and its selected tags.
    pub context: &'a GoBuildContext,
    /// Occurrence the operator wants to verify.
    pub focus: GoTestFocus,
}

/// Select a complete package, a test declaration or a registered child.
#[derive(Clone, Copy, Debug)]
pub enum GoTestFocus {
    /// Every test in one concrete package.
    Package,
    /// Top-level test function by declaration start.
    Test(usize),
    /// Top-level declaration and the exact Run call in its registration tree.
    Subtest {
        /// Owning function start.
        test: usize,
        /// Run call start.
        call: usize,
    },
}

/// The exactness of an inspectable command. A parent result cannot attest
/// that a requested child ran.
#[derive(Debug, PartialEq, Eq)]
pub enum GoTestRetrieval {
    /// A package was explicitly requested.
    Package,
    /// The registered test path is expressible as an exact selector. Go can also
    /// run its ancestors and descendants. No execution event is implied.
    Exact,
    /// Only an enclosing selection is unambiguous.
    Parent(&'static str),
    /// Multiple declarations would be selected by the same test name.
    PackageFallback,
}

/// A validated direct-argv verification suggestion; it carries no run result.
#[derive(Debug)]
pub struct FocusedTestCommand {
    /// Root-relative cwd, environment, argv, result parser and display.
    pub command: CommandSpec,
    /// The intended source occurrence, independent of parent/package retrieval.
    pub requested: GoTestFocus,
    /// The captured test source and project generations.
    pub source_digest: String,
    /// Package and build-context generation used to admit the occurrence.
    pub project_revision: String,
    /// Machine-readable scope and fallback reason. A passing parent/package cannot
    /// establish a child event. Consumers must separately admit Go JSON events.
    pub retrieval: GoTestRetrieval,
    /// Runtime name components of the test route; the package route is empty.
    pub components: Vec<String>,
    /// Every subtest selector requires Go to run its parent test(s).
    pub requires_parent_execution: bool,
    /// The local Go executable must satisfy the selected module version.
    pub module_go_version: Option<String>,
    /// Root go.work version requirement, in addition to the module requirement.
    pub workspace_go_version: Option<String>,
    /// Suggested toolchain recorded by the selected module.
    pub suggested_toolchain: Option<String>,
}

/// Reasons a current route could not be established.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GoCommandLimit {
    /// The host lacks the bounded repository reader required for command selection.
    UnsupportedPlatform,
    /// Package or workspace proof was unavailable.
    Selection(SelectionError),
    /// Input bytes no longer correspond to the supplied occurrence.
    StaleSource,
    /// The file or requested occurrence has no admitted testing identity.
    UnknownSubject,
    /// The explicit target has no established compatible native runner.
    TargetRunner,
    /// The build context or command display cannot be represented by this route.
    UnsupportedCommand,
}

/// Generate a current command without probing or invoking Go. The native
/// runner is only a compatibility prerequisite; executable presence is not inferred.
/// The bounded worktree reader currently supports Unix hosts only. On Windows
/// and other non-Unix hosts every request returns `UnsupportedPlatform`.
pub fn focused_test_command(
    root: &Path,
    request: GoCommandRequest<'_>,
) -> Result<FocusedTestCommand, GoCommandLimit> {
    if !cfg!(unix) {
        return Err(GoCommandLimit::UnsupportedPlatform);
    }
    let root = root
        .canonicalize()
        .map_err(|e| GoCommandLimit::Selection(SelectionError::Io(e.kind())))?;
    let platform = native_platform(request.context).ok_or(GoCommandLimit::TargetRunner)?;
    let files = workspace::read_files(&root).map_err(GoCommandLimit::Selection)?;
    from_snapshot(&root, &files, request, platform)
}

struct Observed<'a>(&'a BTreeMap<PathBuf, FileFacts>);
impl SourcePolicy for Observed<'_> {
    fn generation(&self) -> &str {
        workspace::GENERATION
    }
    fn header(&self, path: &str, _: &[u8]) -> SourceAdmission {
        let Some(facts) = self.0.get(Path::new(path)) else {
            return SourceAdmission::Parsed(None);
        };
        if matches!(
            facts.role.limitation,
            Some(RoleLimit::Build(BuildLimit::Excluded))
        ) || matches!(
            facts.role.role,
            GoFileRole::Ignored | GoFileRole::Vendor | GoFileRole::Testdata
        ) {
            SourceAdmission::Excluded
        } else {
            SourceAdmission::Parsed(facts.package_span.clone())
        }
    }
    fn selected(&self, path: &str, _: &[u8], _: Option<&str>) -> bool {
        self.0
            .get(Path::new(path))
            .is_some_and(|f| f.role.disposition() == FileDisposition::Selected)
    }
}

fn from_snapshot(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    request: GoCommandRequest<'_>,
    platform: CommandPlatform,
) -> Result<FocusedTestCommand, GoCommandLimit> {
    if files.get(request.file).map(Vec::as_slice) != Some(request.observed) {
        return Err(GoCommandLimit::StaleSource);
    }
    let facts = workspace::inspect_snapshot(files, Some(request.context))
        .map_err(GoCommandLimit::Selection)?;
    from_facts(root, files, request, platform, &facts)
}

fn from_facts(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    request: GoCommandRequest<'_>,
    platform: CommandPlatform,
    facts: &BTreeMap<PathBuf, FileFacts>,
) -> Result<FocusedTestCommand, GoCommandLimit> {
    let file = facts
        .get(Path::new(request.file))
        .ok_or(GoCommandLimit::UnknownSubject)?;
    let manifest = file
        .manifest
        .as_deref()
        .ok_or(GoCommandLimit::UnknownSubject)?;
    let Some(Ok(FileResult::Discovered(declarations))) = &file.declarations else {
        return Err(GoCommandLimit::UnknownSubject);
    };
    let selected = selection::select_snapshot(
        root,
        files,
        manifest,
        request.workspace,
        Limits {
            entries: 50_000,
            bytes: 16 * 1024 * 1024,
            packages: 50_000,
        },
        &Observed(facts),
    )
    .map_err(GoCommandLimit::Selection)?;
    let package = declarations
        .directory
        .as_ref()
        .map_or_else(|| ".".to_owned(), |d| format!("./{d}"));
    if selected.module != declarations.module || !selected.packages.contains(&package) {
        return Err(GoCommandLimit::UnknownSubject);
    }
    let (retrieval, components) = scope(request.focus, declarations, facts)?;
    let spec = spec(
        &request,
        &selected,
        &package,
        &components,
        declarations,
        platform,
    )?;
    let module = crate::analysis::go_package::parse_module_manifest(
        files.get(manifest).ok_or(GoCommandLimit::UnknownSubject)?,
    )
    .map_err(|_| GoCommandLimit::UnknownSubject)?;
    Ok(FocusedTestCommand {
        requested: request.focus,
        source_digest: declarations.source_digest.clone(),
        project_revision: declarations.project_revision.clone(),
        command: spec,
        requires_parent_execution: matches!(request.focus, GoTestFocus::Subtest { .. }),
        retrieval,
        components,
        module_go_version: module.go_version.map(str::to_owned),
        workspace_go_version: selected.workspace_go_version,
        suggested_toolchain: module.toolchain.map(str::to_owned),
    })
}

fn native_platform(target: &GoBuildContext) -> Option<CommandPlatform> {
    let (goos, platform) = match std::env::consts::OS {
        "linux" => ("linux", CommandPlatform::Linux),
        "macos" => ("darwin", CommandPlatform::Macos),
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        _ => return None,
    };
    (target.goos == goos && target.goarch == arch).then_some(platform)
}

fn scope(
    focus: GoTestFocus,
    file: &Declarations,
    files: &BTreeMap<PathBuf, FileFacts>,
) -> Result<(GoTestRetrieval, Vec<String>), GoCommandLimit> {
    let test = match focus {
        GoTestFocus::Package => return Ok((GoTestRetrieval::Package, vec![])),
        GoTestFocus::Test(test) | GoTestFocus::Subtest { test, .. } => test,
    };
    let top = file
        .rows
        .iter()
        .find(|r| r.declaration.start == test && r.kind == Kind::Test)
        .ok_or(GoCommandLimit::UnknownSubject)?;
    let mut components = vec![top.name.clone()];
    let mut retrieval = GoTestRetrieval::Exact;
    if let GoTestFocus::Subtest { call, .. } = focus {
        let tree = file
            .subtests
            .get(&test)
            .ok_or(GoCommandLimit::UnknownSubject)?;
        let Tree::Registered { rows, .. } = tree else {
            return Err(GoCommandLimit::UnknownSubject);
        };
        let (index, row) = rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.call.start == call)
            .ok_or(GoCommandLimit::UnknownSubject)?;
        let mut next = match &row.component {
            Ok(_) => Some(index),
            Err(reason) => {
                retrieval = GoTestRetrieval::Parent(reason.description());
                row.retrieval_parent
            }
        };
        let mut path = Vec::new();
        while let Some(index) = next {
            let row = &rows[index];
            path.push(
                row.component
                    .as_ref()
                    .map_err(|_| GoCommandLimit::UnknownSubject)?
                    .clone(),
            );
            next = row.parent;
        }
        components.extend(path.into_iter().rev());
    }
    let count = files
        .values()
        .filter_map(|f| match &f.declarations {
            Some(Ok(FileResult::Discovered(d)))
                if d.module == file.module && d.directory == file.directory =>
            {
                Some(d)
            }
            _ => None,
        })
        .flat_map(|f| &f.rows)
        .filter(|r| r.name == top.name && r.kind == Kind::Test)
        .take(2)
        .count();
    if count != 1 {
        return Ok((GoTestRetrieval::PackageFallback, vec![]));
    }
    Ok((retrieval, components))
}

fn spec(
    request: &GoCommandRequest<'_>,
    selected: &Selection,
    package: &str,
    components: &[String],
    file: &Declarations,
    platform: CommandPlatform,
) -> Result<CommandSpec, GoCommandLimit> {
    let context = request.context;
    let mut args = vec!["test".into(), "-json".into(), "-count=1".into()];
    // The configured tag set may come from a public struct. Accept only the
    // repository config grammar before projecting a comma-separated Go flag.
    if context.tags.iter().any(|tag| {
        tag.is_empty()
            || tag.len() > 128
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
            || GoBuildContext::is_goos(tag)
            || GoBuildContext::is_goarch(tag)
            || tag == "unix"
    }) || context.tags.len() > 64
    {
        return Err(GoCommandLimit::UnsupportedCommand);
    }
    let tags = context
        .tags
        .iter()
        .filter(|t| t.as_str() != "cgo")
        .map(String::as_str)
        .collect::<Vec<_>>();
    if !tags.is_empty() {
        args.push(format!("-tags={}", tags.join(",")));
    }
    args.push(package.to_owned());
    if !components.is_empty() {
        args.push("-run".into());
        args.push(
            components
                .iter()
                .map(|c| anchored(c))
                .collect::<Vec<_>>()
                .join("/"),
        );
    }
    let cwd = selected
        .manifest
        .rsplit_once('/')
        .map_or(".", |(dir, _)| dir)
        .to_owned();
    let work = selected
        .gowork
        .to_str()
        .ok_or(GoCommandLimit::UnsupportedCommand)?;
    let env_set = [
        ("GOWORK", work),
        ("GOOS", &context.goos),
        ("GOARCH", &context.goarch),
        (
            "CGO_ENABLED",
            if context.tags.contains("cgo") {
                "1"
            } else {
                "0"
            },
        ),
        ("GOTOOLCHAIN", "local"),
        ("GOENV", "off"),
        ("GOFLAGS", ""),
        ("GOPROXY", "off"),
        ("GOSUMDB", "off"),
    ]
    .into_iter()
    .map(|(name, value)| EnvironmentAssignment {
        name: name.into(),
        value: value.into(),
    })
    .collect();
    let windows = platform == CommandPlatform::Windows;
    let display = std::iter::once("go".to_owned())
        .chain(args.iter().map(|s| shell_arg_for(s, windows)))
        .collect::<Vec<_>>()
        .join(" ");
    let mut digest = Sha256::new();
    for value in [
        "ripr.go.verify/1",
        selected.currentness.as_str(),
        file.project_revision.as_str(),
        file.source_digest.as_str(),
        request.file,
        &cwd,
        &context.identity(),
    ]
    .into_iter()
    .chain(args.iter().map(String::as_str))
    {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    match request.focus {
        GoTestFocus::Package => digest.update([0]),
        GoTestFocus::Test(offset) => {
            digest.update([1]);
            digest.update((offset as u64).to_be_bytes());
        }
        GoTestFocus::Subtest { test, call } => {
            digest.update([2]);
            digest.update((test as u64).to_be_bytes());
            digest.update((call as u64).to_be_bytes());
        }
    }
    let result = CommandSpec {
        schema_version: CommandSpec::SCHEMA_VERSION.into(),
        command_id: format!("go-verify-{:x}", digest.finalize()),
        role: CommandRole::Verify,
        execution_mode: CommandExecutionMode::Direct,
        program: "go".into(),
        args,
        cwd,
        env_set,
        env_passthrough: vec![
            "PATH".into(),
            "HOME".into(),
            "GOCACHE".into(),
            "GOMODCACHE".into(),
            "TMPDIR".into(),
            "TEMP".into(),
            "USERPROFILE".into(),
            "LOCALAPPDATA".into(),
            "SystemRoot".into(),
        ],
        environment_policy: EnvironmentPolicy::Declared,
        stdin: StdinPolicy::Null,
        timeout_ms: 120_000,
        cancellation: CancellationPolicy::Allowed,
        network_policy: NetworkPolicy::Forbidden,
        expected_result_parser: ExpectedResultParser::DeclaredJson,
        expected_exit_codes: vec![0],
        expected_writes: vec![],
        cost_class: CommandCostClass::CompileOrTest,
        platforms: vec![platform],
        display,
        authority_boundary: CommandAuthorityBoundary::VerificationRouteOnly,
    };
    result
        .validate()
        .map_err(|_| GoCommandLimit::UnsupportedCommand)?;
    Ok(result)
}

fn anchored(component: &str) -> String {
    let mut regex = String::from("^");
    for c in component.chars() {
        // Hex spelling also prevents console expansion of literal $, %, quotes
        // and backticks when the display renderer quotes a Windows argument.
        match c {
            '$' | '%' | '\u{27}' | '"' | '`' | '!' | '&' | '|' | '<' | '>' => {
                regex.push_str(&format!("\\x{{{:x}}}", u32::from(c)))
            }
            '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' | '^' => {
                regex.push('\\');
                regex.push(c);
            }
            _ => regex.push(c),
        }
    }
    regex.push_str("\\z");
    regex
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
