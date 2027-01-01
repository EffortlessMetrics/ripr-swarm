//! Typed, producer-owned command descriptions.
//!
//! A [`CommandSpec`] describes a route for a consumer. It is not permission
//! to execute that route. In particular, the human display string is never
//! the source from which a consumer may reconstruct `program` or `args`.

use super::operational_identity::CommandId;
use std::fmt;
use std::path::{Component, Path};

const MAX_DISPLAY_LENGTH: usize = 512;
const MAX_TIMEOUT_MS: u64 = 3_600_000;

/// The Python producer's pytest display, shared with its rooted projection.
/// `node` is the qualified test name with `::` separators, not a shell token.
pub fn python_pytest_verify_display(path: &str, node: &str, windows: bool) -> Option<String> {
    python_pytest_verify_display_for("python", path, node, windows)
}

/// [`python_pytest_verify_display`] spelled with one of
/// [`crate::domain::PYTEST_VERIFY_INTERPRETERS`] (#13801). Any other
/// interpreter yields no display.
pub fn python_pytest_verify_display_for(
    interpreter: &str,
    path: &str,
    node: &str,
    windows: bool,
) -> Option<String> {
    if !crate::domain::PYTEST_VERIFY_INTERPRETERS.contains(&interpreter) {
        return None;
    }
    let selector = if windows {
        shell_quote_file_arg_for_host(&format!("{path}::{node}"), true)?
    } else {
        format!("{}::{node}", shell_quote_file_arg_for_host(path, false)?)
    };
    Some(format!("{interpreter} -m pytest {selector}"))
}

/// The Python producer's `unittest` display for `qualified` in the file at
/// `path`. Returns `None` when the path, once a trailing `.py` is removed,
/// still holds a dot, since `unittest` would read it as a module separator and
/// could select a different file.
pub fn python_unittest_verify_display(
    path: &str,
    qualified: &str,
    windows: bool,
) -> Option<String> {
    let module = unittest_module_for_path(path)?;
    let selector = if windows {
        shell_quote_file_arg_for_host(&format!("{module}.{qualified}"), true)?
    } else {
        format!(
            "{}.{qualified}",
            shell_quote_file_arg_for_host(&module, false)?
        )
    };
    Some(format!("python -m unittest {selector}"))
}

/// The pytest verify display for a test file and a `python -m unittest`
/// dotted label that names a test inside it (#21870).
pub fn python_pytest_verify_display_for_unittest_label(
    path: &str,
    unittest_label: &str,
    windows: bool,
) -> Option<String> {
    let module = unittest_module_for_path(path)?;
    let qualified = unittest_label.strip_prefix(&format!("{module}."))?;
    let node = qualified.replace('.', "::");
    python_pytest_verify_display(path, &node, windows)
}

fn unittest_module_for_path(path: &str) -> Option<String> {
    let module_path = path.strip_suffix(".py").unwrap_or(path);
    // unittest splits every dot as a module separator. A literal path dot
    // can therefore select a different file, even when shell quoting is
    // correct. Keep that unresolved identity out of verification routes.
    if module_path.contains('.') {
        return None;
    }
    Some(module_path.replace(['/', '\\'], "."))
}

/// Quote one path or module token for the host's default shell grammar.
///
/// Suggested verify commands are text an agent may paste into a shell, so the
/// quoting must match the host's grammar or the command fails for exactly the
/// paths that need quoting (#8752). A relative path made of ASCII letters,
/// digits, `.`, `_`, `/`, `-` stays readable (`:` too on Windows, where it is
/// not a metachar and the pytest `::` separator must not force quotes); any
/// other byte is quoted so spaces, unicode, and shell metacharacters reach
/// the test runner intact. On POSIX hosts the quote is single-quote escaping
/// (`'\''`), so `$()`, backticks, spaces, and quotes are not expanded. On
/// Windows hosts the quote is double quotes — the common denominator of cmd
/// and PowerShell for literal text — but both shells still expand some bytes
/// inside double quotes (PowerShell: `$()`, `$var`, and backtick escapes;
/// cmd: `%VAR%`), and PowerShell reads the typographic quotes U+201C-U+201E
/// as a closing double quote. A token carrying any of those bytes gets no paste-ready
/// command at all: the verify route stays silent rather than emitting a
/// command whose paste executes the file name. An embedded `"` in a
/// quotable token is doubled per the PowerShell grammar; cmd has no
/// representation for an embedded quote, which stays a documented limit.
/// Stored node ids and test-file paths stay the raw spelling; only the
/// command text is quoted. This does not run the command.
///
/// The TypeScript verify route quotes its test-file argument here too
/// (#20657), so both preview languages follow one rule per host.
pub fn shell_quote_file_arg_for_host(file_str: &str, windows: bool) -> Option<String> {
    let in_safe_class = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-') || (windows && c == ':')
    };
    if !file_str.is_empty() && file_str.chars().all(in_safe_class) {
        return Some(file_str.to_string());
    }
    if windows {
        // PowerShell also closes a double-quoted string at U+201C-U+201E,
        // which NTFS allows in a file name.
        if file_str.contains(['$', '`', '%', '\u{201c}', '\u{201d}', '\u{201e}']) {
            return None;
        }
        return Some(format!("\"{}\"", file_str.replace('"', "\"\"")));
    }
    Some(format!("'{}'", file_str.replace('\'', "'\\''")))
}

/// Whether a runner config path may appear in a verify command as
/// `--config <path>` (#17346).
///
/// The TypeScript producer and the editor's command validator share this
/// test, so a command the producer prints is one the editor accepts. The path
/// must stay inside the package (not absolute, no home or drive prefix, no
/// `..` segment), must not read as an option, and must hold only characters
/// that stay literal inside quotes in every supported shell.
pub fn verify_config_path_is_package_local(path: &str) -> bool {
    !path.is_empty()
        && path.trim() == path
        && !path.starts_with(['-', '/'])
        && path.split('/').all(|segment| segment != "..")
        && path.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-' | '@' | '+' | ' ')
        })
}

/// Recognize the closed verification-provenance set of actionable packets.
///
/// RIPR-SPEC-0057 admits an existing canonical command or the producer's
/// bounded typed-related-test fallback. A recognized label does not
/// authenticate its producer or grant command-execution authority.
pub fn actionable_verify_source_is_supported(source: &str) -> bool {
    matches!(
        source,
        "canonical_item.verify_command" | "related_test_or_observer.name"
    )
}

/// Identify the broad snapshot comparison excluded from actionable verification.
///
/// This is the existing RIPR-SPEC-0057 display-policy predicate, shared by
/// projection and passive admission. It is not a shell parser, a general cost
/// estimate, or permission to execute any other command.
pub fn verify_command_is_unbounded_repo_exposure_snapshot_compare(command: &str) -> bool {
    let normalized = command_tokens(&command.trim().replace('\\', "/")).join(" ");
    normalized.contains("ripr agent verify")
        && normalized.contains("--before")
        && normalized.contains("--after")
        && normalized.contains("repo-exposure.json")
}

/// Decode the existing passive command display words for shared policy checks.
///
/// This preserves the LSP token interpretation; it does not execute a command
/// or implement a general shell parser.
pub fn command_tokens(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in command.chars() {
        match (quote, character) {
            (Some(active), value) if value == active => quote = None,
            (None, '"' | '\'') => quote = Some(character),
            (None, value) if value.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// A typed description of one command route a producer offers to a consumer. It
/// describes the route; it does not authorize running it, and `display` is
/// never parsed back into `program` and `args`.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CommandSpec {
    /// Must equal [`CommandSpec::SCHEMA_VERSION`].
    pub schema_version: String,
    /// The route identity; must be non-empty.
    pub command_id: CommandId,
    /// What the route is for; must match `authority_boundary`.
    pub role: CommandRole,
    /// How the route may be run.
    pub execution_mode: CommandExecutionMode,
    /// The program to run; must be non-empty.
    pub program: String,
    /// The ordered arguments, passed as argv without shell parsing.
    pub args: Vec<String>,
    /// The working directory, relative to the selected root. Serialized as
    /// `working_directory`.
    #[serde(rename = "working_directory", alias = "cwd")]
    pub cwd: String,
    /// Environment variables the route sets.
    pub env_set: Vec<EnvironmentAssignment>,
    /// Environment variable names the route passes through from the caller.
    pub env_passthrough: Vec<String>,
    /// How the route's environment is built. Serialized as `environment`.
    #[serde(rename = "environment", alias = "environment_policy")]
    pub environment_policy: EnvironmentPolicy,
    /// What the route reads on stdin.
    pub stdin: StdinPolicy,
    /// The timeout in milliseconds, from 1 to 3,600,000.
    pub timeout_ms: u64,
    /// Whether the route may be cancelled.
    pub cancellation: CancellationPolicy,
    /// What network access the route needs. Serialized as `network`.
    #[serde(rename = "network", alias = "network_policy")]
    pub network_policy: NetworkPolicy,
    /// How the route's result is read.
    pub expected_result_parser: ExpectedResultParser,
    /// Exit codes that count as the expected result; must be non-empty.
    pub expected_exit_codes: Vec<i32>,
    /// Root-relative paths the route writes.
    pub expected_writes: Vec<String>,
    /// The route's cost class.
    pub cost_class: CommandCostClass,
    /// Platforms the route supports; must be non-empty.
    pub platforms: Vec<CommandPlatform>,
    /// The human display string: not blank, no NUL, at most 512 characters.
    /// Never execution authority. Serialized as `human_display`.
    #[serde(rename = "human_display", alias = "display")]
    pub display: String,
    /// The authority the route is limited to; must match `role`.
    pub authority_boundary: CommandAuthorityBoundary,
}

/// What a command route is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandRole {
    /// `verify`: check a repair.
    Verify,
    /// `receipt`: write a receipt.
    Receipt,
    /// `regeneration`: regenerate an artifact.
    Regeneration,
    /// `inspection`: inspect state without changing it.
    Inspection,
    /// `targeted_rerun`: rerun a narrowed selection.
    TargetedRerun,
    /// Start one repair attempt for a single bound seam (#6305). The
    /// task-first repair command offers this route only when its producer
    /// binds exactly one eligible subject.
    RepairStart,
}

/// How a command route may be run.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandExecutionMode {
    /// `direct`: run `program` with `args` as argv, with no shell.
    Direct,
    /// `shell_required`: the route needs a shell, for example for output
    /// redirection.
    ShellRequired,
    /// `manual`: a person runs the route.
    Manual,
}

/// What a route reads on stdin.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StdinPolicy {
    /// `null`: stdin is empty.
    Null,
    /// `declared`: the route declares its stdin.
    Declared,
}

/// Whether a running route may be cancelled.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancellationPolicy {
    /// `allowed`.
    Allowed,
    /// `not_allowed`.
    NotAllowed,
}

/// What network access a route needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPolicy {
    /// `forbidden`: the route must not use the network.
    Forbidden,
    /// `not_required`: the route does not need the network.
    NotRequired,
    /// `declared`: the route declares the network access it needs.
    Declared,
    /// `unrestricted`: the route may use any network access.
    Unrestricted,
}

/// How a route's environment is built.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentPolicy {
    /// `clean`: start from an empty environment. An executor may still pass a
    /// disclosed floor of platform variables such as `PATH`; `ripr`'s own
    /// verifier does.
    Clean,
    /// `declared`: use only the declared variables.
    Declared,
    /// `inherited`: inherit the caller's environment.
    Inherited,
}

/// One environment variable a route sets.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EnvironmentAssignment {
    /// The variable name; non-empty, with no `=`, NUL or whitespace.
    pub name: String,
    /// The value; must not contain NUL.
    pub value: String,
}

/// How a route's result is read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedResultParser {
    /// `exit_code`: from the exit code.
    ExitCode,
    /// `declared_json`: from the declared JSON output.
    DeclaredJson,
    /// `declared_text`: from the declared text output.
    DeclaredText,
}

/// The cost class of a command route, for scheduling.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandCostClass {
    /// `unknown`: the producer does not know the cost.
    Unknown,
    /// `pilot`.
    Pilot,
    /// `check`.
    Check,
    /// `projection_only`: renders existing evidence.
    ProjectionOnly,
    /// `bounded_static_analysis`.
    BoundedStaticAnalysis,
    /// `full_repo_analysis`.
    FullRepoAnalysis,
    /// `compile_or_test`: compiles or runs tests.
    CompileOrTest,
    /// `runtime_mutation_or_import`.
    RuntimeMutationOrImport,
}

/// A platform a route supports.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandPlatform {
    /// `linux`.
    Linux,
    /// `macos`.
    Macos,
    /// `windows`.
    Windows,
}

/// The authority a route is limited to. Each role has exactly one matching
/// boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandAuthorityBoundary {
    /// `verification_route_only`, for `verify`.
    VerificationRouteOnly,
    /// `receipt_route_only`, for `receipt`.
    ReceiptRouteOnly,
    /// `regeneration_route_only`, for `regeneration`.
    RegenerationRouteOnly,
    /// `inspection_route_only`, for `inspection`.
    InspectionRouteOnly,
    /// `targeted_rerun_route_only`, for `targeted_rerun`.
    TargetedRerunRouteOnly,
    /// `repair_start_route_only`, for `repair_start`.
    RepairStartRouteOnly,
}

/// Why [`CommandSpec::validate`] refused a spec.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandSpecValidationError {
    /// A required field is empty or blank.
    EmptyField(&'static str),
    /// A field contains a NUL character.
    EmbeddedNul(&'static str),
    /// The schema version is not [`CommandSpec::SCHEMA_VERSION`].
    InvalidSchemaVersion(String),
    /// A path is not root-relative: it is absolute, has a drive prefix or
    /// climbs with `..`. For `cwd`, a scheme prefix or a line terminator is
    /// also refused.
    InvalidRelativePath {
        /// The field holding the path.
        field: &'static str,
        /// The value found.
        value: String,
    },
    /// `display` is longer than 512 characters.
    DisplayTooLong,
    /// The timeout is zero or above 3,600,000 ms.
    InvalidTimeout(u64),
    /// `expected_exit_codes` is empty.
    EmptyExpectedExitCodes,
    /// `platforms` is empty.
    EmptyPlatforms,
    /// An environment variable name is empty or holds `=`, NUL or whitespace.
    InvalidEnvironmentName(String),
    /// `authority_boundary` does not match `role`.
    AuthorityRoleMismatch,
}

impl fmt::Display for CommandSpecValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyField(field) => write!(formatter, "{field} must not be empty"),
            Self::EmbeddedNul(field) => write!(formatter, "{field} must not contain NUL"),
            Self::InvalidSchemaVersion(version) => {
                write!(formatter, "unsupported command schema version {version:?}")
            }
            Self::InvalidRelativePath { field, value } => {
                write!(formatter, "{field} must be a root-relative path: {value:?}")
            }
            Self::DisplayTooLong => {
                write!(
                    formatter,
                    "display must be at most {MAX_DISPLAY_LENGTH} characters"
                )
            }
            Self::InvalidTimeout(timeout_ms) => {
                write!(
                    formatter,
                    "timeout must be between 1 and {MAX_TIMEOUT_MS} ms, got {timeout_ms}"
                )
            }
            Self::EmptyExpectedExitCodes => {
                write!(formatter, "expected_exit_codes must not be empty")
            }
            Self::EmptyPlatforms => write!(formatter, "platforms must not be empty"),
            Self::InvalidEnvironmentName(name) => {
                write!(formatter, "invalid environment variable name {name:?}")
            }
            Self::AuthorityRoleMismatch => {
                write!(formatter, "authority boundary does not match command role")
            }
        }
    }
}

impl std::error::Error for CommandSpecValidationError {}

impl CommandSpec {
    /// The only supported schema version.
    pub const SCHEMA_VERSION: &'static str = "1";

    /// True when both specs describe the same executable route: every field
    /// except the human display (#3999). A current producer's display names
    /// the concrete selected checkout root, so two equivalent checkouts — or
    /// a portable `--root .` display and its root-bound rendering — share
    /// one route while their displays differ. The display is never execution
    /// authority (see the module docs), so route identity excludes it.
    pub fn same_route(&self, other: &Self) -> bool {
        // Exhaustive destructuring: a field added to `CommandSpec` fails to
        // compile here until it is classified as route identity or display.
        let Self {
            schema_version,
            command_id,
            role,
            execution_mode,
            program,
            args,
            cwd,
            env_set,
            env_passthrough,
            environment_policy,
            stdin,
            timeout_ms,
            cancellation,
            network_policy,
            expected_result_parser,
            expected_exit_codes,
            expected_writes,
            cost_class,
            platforms,
            display: _,
            authority_boundary,
        } = self;
        *schema_version == other.schema_version
            && *command_id == other.command_id
            && *role == other.role
            && *execution_mode == other.execution_mode
            && *program == other.program
            && *args == other.args
            && *cwd == other.cwd
            && *env_set == other.env_set
            && *env_passthrough == other.env_passthrough
            && *environment_policy == other.environment_policy
            && *stdin == other.stdin
            && *timeout_ms == other.timeout_ms
            && *cancellation == other.cancellation
            && *network_policy == other.network_policy
            && *expected_result_parser == other.expected_result_parser
            && *expected_exit_codes == other.expected_exit_codes
            && *expected_writes == other.expected_writes
            && *cost_class == other.cost_class
            && *platforms == other.platforms
            && *authority_boundary == other.authority_boundary
    }

    /// Validate fields that must be true before a producer-owned route can be
    /// advertised to a machine consumer. This does not check executable
    /// availability and does not authorize process execution.
    pub fn validate(&self) -> Result<(), CommandSpecValidationError> {
        if self.schema_version != Self::SCHEMA_VERSION {
            return Err(CommandSpecValidationError::InvalidSchemaVersion(
                self.schema_version.clone(),
            ));
        }
        validate_non_empty("command_id", self.command_id.as_str())?;
        validate_non_empty("program", &self.program)?;
        validate_non_empty("display", &self.display)?;
        validate_no_nul("command_id", self.command_id.as_str())?;
        validate_no_nul("program", &self.program)?;
        validate_no_nul("display", &self.display)?;
        for argument in &self.args {
            validate_no_nul("args", argument)?;
        }
        validate_working_directory(&self.cwd)?;
        for path in &self.expected_writes {
            validate_root_relative_path("expected_writes", path)?;
        }
        if self.timeout_ms == 0 || self.timeout_ms > MAX_TIMEOUT_MS {
            return Err(CommandSpecValidationError::InvalidTimeout(self.timeout_ms));
        }
        if self.expected_exit_codes.is_empty() {
            return Err(CommandSpecValidationError::EmptyExpectedExitCodes);
        }
        if self.platforms.is_empty() {
            return Err(CommandSpecValidationError::EmptyPlatforms);
        }
        for assignment in &self.env_set {
            validate_environment_name(&assignment.name)?;
            validate_no_nul("environment value", &assignment.value)?;
        }
        for name in &self.env_passthrough {
            validate_environment_name(name)?;
        }
        if !authority_matches_role(self.role, self.authority_boundary) {
            return Err(CommandSpecValidationError::AuthorityRoleMismatch);
        }
        Ok(())
    }
}

fn validate_non_empty(field: &'static str, value: &str) -> Result<(), CommandSpecValidationError> {
    if value.trim().is_empty() {
        return Err(CommandSpecValidationError::EmptyField(field));
    }
    if field == "display" && value.chars().count() > MAX_DISPLAY_LENGTH {
        return Err(CommandSpecValidationError::DisplayTooLong);
    }
    Ok(())
}

fn validate_no_nul(field: &'static str, value: &str) -> Result<(), CommandSpecValidationError> {
    if value.contains('\0') {
        Err(CommandSpecValidationError::EmbeddedNul(field))
    } else {
        Ok(())
    }
}

fn validate_working_directory(value: &str) -> Result<(), CommandSpecValidationError> {
    validate_root_relative_path("cwd", value)?;
    // The published working_directory pattern excludes ECMAScript line
    // terminators and a nonempty scheme prefix before the first separator.
    let has_scheme_prefix = value
        .split(['/', '\\'])
        .next()
        .is_some_and(|first| first.chars().skip(1).any(|ch| ch == ':'));
    if has_scheme_prefix || value.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        return Err(CommandSpecValidationError::InvalidRelativePath {
            field: "cwd",
            value: value.to_owned(),
        });
    }
    Ok(())
}

fn validate_root_relative_path(
    field: &'static str,
    value: &str,
) -> Result<(), CommandSpecValidationError> {
    validate_no_nul(field, value)?;
    if value.trim().is_empty() {
        return Err(CommandSpecValidationError::EmptyField(field));
    }
    let path = Path::new(value);
    let has_drive_prefix = value.as_bytes().get(1) == Some(&b':');
    let has_host_independent_escape = value.starts_with('/')
        || value.starts_with('\\')
        || value.split(['/', '\\']).any(|component| component == "..");
    let safe = !path.is_absolute()
        && !has_drive_prefix
        && !has_host_independent_escape
        && path.components().all(|component| {
            !matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        });
    if safe {
        Ok(())
    } else {
        Err(CommandSpecValidationError::InvalidRelativePath {
            field,
            value: value.to_string(),
        })
    }
}

fn validate_environment_name(name: &str) -> Result<(), CommandSpecValidationError> {
    if name.is_empty()
        || name.contains('\0')
        || name.contains('=')
        || name.chars().any(char::is_whitespace)
    {
        Err(CommandSpecValidationError::InvalidEnvironmentName(
            name.to_string(),
        ))
    } else {
        Ok(())
    }
}

fn authority_matches_role(role: CommandRole, boundary: CommandAuthorityBoundary) -> bool {
    matches!(
        (role, boundary),
        (
            CommandRole::Verify,
            CommandAuthorityBoundary::VerificationRouteOnly
        ) | (
            CommandRole::Receipt,
            CommandAuthorityBoundary::ReceiptRouteOnly
        ) | (
            CommandRole::Regeneration,
            CommandAuthorityBoundary::RegenerationRouteOnly
        ) | (
            CommandRole::Inspection,
            CommandAuthorityBoundary::InspectionRouteOnly
        ) | (
            CommandRole::TargetedRerun,
            CommandAuthorityBoundary::TargetedRerunRouteOnly
        ) | (
            CommandRole::RepairStart,
            CommandAuthorityBoundary::RepairStartRouteOnly
        )
    )
}

#[cfg(test)]
mod tests;
