use crate::agent::loop_commands::needs_terminal_escape;
use crate::domain::{
    ExposureClass, Finding, FlowSinkKind, LanguageId, OracleStrength, ProbeFamily, RelatedTest,
};
use crate::output::path::LineBreakNames;
use ripr_contract::domain::language_capability::{
    CapabilityFamily, family_established_for_any_framework,
};
use serde_json::{Map, Value, json};
use std::path::{Component, Path};

struct NativePytestRoute<'a> {
    program: &'static str,
    args: [&'a str; 3],
    /// Root-relative project directory the route runs in (`.` for the root).
    cwd: &'a str,
}

/// Evidence line the Python producer writes when a nested project owns the
/// test file (#15302); its pytest route is relative to that directory.
const VERIFY_CWD: &str = "suggested_verify_cwd: ";

/// Build only from the producer's declared file and pytest node, never by
/// parsing an arbitrary user-authored shell command.
fn native_pytest_route(finding: &Finding, windows: bool) -> Option<NativePytestRoute<'_>> {
    if finding.language != Some(LanguageId::Python)
        || finding
            .evidence
            .iter()
            .any(|line| line.starts_with("suggested_test_line: "))
    {
        return None;
    }
    let unique = |prefix: &str| {
        let mut values = finding
            .evidence
            .iter()
            .filter_map(|s| s.strip_prefix(prefix));
        let value = values.next()?;
        (values.next().is_none() && !value.is_empty()).then_some(value)
    };
    let file = unique("suggested_test_file: ")?;
    let raw = unique("suggested_verify_command: ")?;
    let selected = suggested_test(finding)?;
    let cwd = if finding.evidence.iter().any(|s| s.starts_with(VERIFY_CWD)) {
        unique(VERIFY_CWD)?
    } else {
        "."
    };
    if let Some(beside) = python_new_test_beside(finding) {
        return new_test_file_route(cwd, file, raw).filter(|_| beside == selected);
    }
    let node = unique("suggested_test_node_id: ")?;
    native_pytest_route_parts_in(cwd, file, node, raw, selected, windows, false)
}

/// The related test a repair that adds a new test puts it beside (#22006).
pub(crate) fn python_new_test_beside(finding: &Finding) -> Option<&str> {
    evidence_value(finding, crate::domain::PYTHON_NEW_TEST_BESIDE)
}

/// The function of a repair that adds the first test of a new function
/// (#21206). The test it goes beside is then no related test of the finding.
pub(crate) fn python_new_function(finding: &Finding) -> Option<&str> {
    (finding.class == ExposureClass::NoStaticPath)
        .then(|| evidence_value(finding, crate::domain::PYTHON_NEW_FUNCTION))
        .flatten()
        .filter(|_| python_new_test_beside(finding).is_some())
}

/// The test the producer's placement names.
fn suggested_test(finding: &Finding) -> Option<&str> {
    match python_new_function(finding) {
        Some(_) => evidence_value(finding, "suggested_test_name: "),
        None => {
            crate::domain::python_suggested_related_test(finding).map(|test| test.name.as_str())
        }
    }
}

/// The route of a repair that adds a new test runs the whole test file: the
/// new test has no node yet (#22006). The producer names only files that no
/// shell needs quoted, so the command repeats the path as it is.
fn new_test_file_route<'a>(
    cwd: &'a str,
    file: &'a str,
    raw: &str,
) -> Option<NativePytestRoute<'a>> {
    let relative_file = if cwd == "." {
        file
    } else {
        file.strip_prefix(cwd)?.strip_prefix('/')?
    };
    let plain = |path: &str| {
        path.split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.starts_with('-'))
            && path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
    };
    let program = crate::domain::pytest_verify_interpreter(raw)?;
    ((cwd == "." || plain(cwd))
        && plain(relative_file)
        && raw == format!("{program} -m pytest {relative_file}"))
    .then_some(NativePytestRoute {
        program,
        args: ["-m", "pytest", relative_file],
        cwd,
    })
}

#[cfg(test)]
fn native_pytest_route_parts<'a>(
    file: &str,
    node: &'a str,
    raw: &str,
    selected: &str,
    windows: bool,
    allow_qualified: bool,
) -> Option<NativePytestRoute<'a>> {
    native_pytest_route_parts_in(".", file, node, raw, selected, windows, allow_qualified)
}

/// `cwd` is the root-relative project directory (`.` for the root). The
/// producer's `raw` command and the route arguments name `file` and `node`
/// relative to it.
fn native_pytest_route_parts_in<'a>(
    cwd: &'a str,
    file: &str,
    node: &'a str,
    raw: &str,
    selected: &str,
    windows: bool,
    allow_qualified: bool,
) -> Option<NativePytestRoute<'a>> {
    let (relative_file, relative_node) = if cwd == "." {
        (file, node)
    } else {
        if cwd.split('/').any(|part| matches!(part, "" | "." | ".."))
            || cwd.chars().any(char::is_control)
        {
            return None;
        }
        (
            file.strip_prefix(cwd)?.strip_prefix('/')?,
            node.strip_prefix(cwd)?.strip_prefix('/')?,
        )
    };
    let name = node.strip_prefix(file)?.strip_prefix("::")?;
    // The producer chose the interpreter once (#13801): PATH `python`, or a
    // project venv interpreter it found statically. The route repeats that
    // choice and never looks at the filesystem itself.
    let program = crate::domain::pytest_verify_interpreter(raw)?;
    if !safe_qualified_name(&name.replace("::", "."))
        || (!allow_qualified && name.contains("::"))
        || name.rsplit("::").next()? != selected
        || crate::domain::python_pytest_verify_display_for(program, relative_file, name, windows)
            .as_deref()
            != Some(raw)
        || file.chars().chain(node.chars()).any(char::is_control)
        || Path::new(file)
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(NativePytestRoute {
        program,
        args: ["-m", "pytest", relative_node],
        cwd,
    })
}

/// The compatibility command remains root-relative. Describe a second route
/// only when the Windows producer established a project and an exact pytest
/// function. Each shell form is rebuilt from its literal selector.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProjectPytestRoute {
    cwd: String,
    program: String,
    args: [String; 3],
}

impl ProjectPytestRoute {
    pub(crate) fn from_finding(finding: &Finding) -> Option<Self> {
        let mut directories = finding
            .evidence
            .iter()
            .filter_map(|line| line.strip_prefix(crate::domain::WINDOWS_PYTEST_PROJECT_CWD));
        let cwd = directories.next()?;
        if directories.next().is_some() {
            return None;
        }
        Self::from_root_route(cwd, native_pytest_route(finding, true)?)
    }

    pub(crate) fn from_record(
        record: &crate::output::gap_decision_ledger::GapRecord,
    ) -> Option<Self> {
        if record.language != "python" || record.verify_cwd.is_some() {
            return None;
        }
        let recorded = record.project_verify.as_ref()?;
        let repair = record.repair_route.as_ref()?;
        let file = repair.target_file.as_deref()?;
        let selected = repair.related_test.as_deref()?;
        let node = format!("{file}::{selected}");
        let [raw] = record.verification_commands.as_slice() else {
            return None;
        };
        let route = native_pytest_route_parts_in(".", file, &node, raw, selected, true, false)?;
        let rebuilt = Self::from_root_route(&recorded.cwd, route)?;
        (rebuilt == *recorded).then_some(rebuilt)
    }

    fn from_root_route(cwd: &str, root_route: NativePytestRoute<'_>) -> Option<Self> {
        if root_route.cwd != "."
            || root_route.program != "python"
            || cwd.split('/').any(|part| matches!(part, "" | "." | ".."))
            || cwd.contains([':', '\\'])
        {
            return None;
        }
        let selector = root_route.args[2].strip_prefix(cwd)?.strip_prefix('/')?;
        let (file, _) = selector.split_once("::")?;
        if file.starts_with('-')
            || !file.ends_with(".py")
            || file.contains([':', '\\'])
            || file.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return None;
        }
        Some(Self {
            cwd: cwd.to_owned(),
            program: root_route.program.to_owned(),
            args: ["-m".to_owned(), "pytest".to_owned(), selector.to_owned()],
        })
    }

    pub(crate) fn json(&self) -> Option<Value> {
        self.at_cwd(&self.cwd)
    }

    fn at_cwd(&self, cwd: &str) -> Option<Value> {
        let shells = crate::output::markdown::windows_python_pytest_forms(cwd, &self.args[2])?;
        Some(json!({
            "cwd": cwd,
            "program": self.program,
            "args": self.args,
            "shells": shells,
        }))
    }

    /// Human commands can be pasted outside the selected checkout. Bind the
    /// shell forms to its current physical directory here.
    pub(crate) fn bound(&self, root: &Path) -> Option<Value> {
        let directory = crate::output::markdown::confined_nested_directory(root, &self.cwd)?;
        let cwd = crate::agent::loop_commands::root_path_text_for_host(directory.to_str()?, true);
        self.at_cwd(&cwd)
    }
}

fn safe_qualified_name(name: &str) -> bool {
    name.split('.').all(|part| {
        let mut chars = part.chars();
        matches!(chars.next(), Some(c) if c == '_' || identifier_start(c))
            && chars.all(|c| c == '_' || identifier_continue(c))
    })
}

#[cfg(any(feature = "lang-python", feature = "lang-rust"))]
fn identifier_start(c: char) -> bool {
    unicode_ident::is_xid_start(c)
}
#[cfg(any(feature = "lang-python", feature = "lang-rust"))]
fn identifier_continue(c: char) -> bool {
    unicode_ident::is_xid_continue(c)
}
#[cfg(not(any(feature = "lang-python", feature = "lang-rust")))]
fn identifier_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}
#[cfg(not(any(feature = "lang-python", feature = "lang-rust")))]
fn identifier_continue(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

pub(crate) fn manual_python_raw(finding: &Finding) -> Option<String> {
    if finding.language != Some(LanguageId::Python) {
        return None;
    }
    let unique = |prefix: &str| {
        let mut values = finding
            .evidence
            .iter()
            .filter_map(|s| s.strip_prefix(prefix));
        let value = values.next()?;
        (values.next().is_none() && !value.is_empty()).then_some(value)
    };
    let selected = suggested_test(finding)?;
    let file = unique("suggested_test_file: ")?;
    let raw = unique("suggested_verify_command: ")?;
    if raw.chars().any(char::is_control) {
        return None;
    }
    // #15500: a nested project's command is spelled relative to its
    // directory, so it is checked there and shown wrapped in that `cd`.
    let cwd = if finding.evidence.iter().any(|s| s.starts_with(VERIFY_CWD)) {
        let dir = unique(VERIFY_CWD)?;
        if dir.split('/').any(|part| matches!(part, "" | "." | ".."))
            || dir.chars().any(char::is_control)
        {
            return None;
        }
        Some(dir)
    } else {
        None
    };
    if let Some(beside) = python_new_test_beside(finding) {
        new_test_file_route(cwd.unwrap_or("."), file, raw)?;
        if beside != selected {
            return None;
        }
    } else if let Some(node) = unique("suggested_test_node_id: ") {
        native_pytest_route_parts_in(
            cwd.unwrap_or("."),
            file,
            node,
            raw,
            selected,
            cfg!(windows),
            true,
        )?;
        let name = node.strip_prefix(file)?.strip_prefix("::")?;
        if name.contains("::") {
            let qualified = unique("suggested_test_qualified_name: ")?;
            if !safe_qualified_name(qualified) || qualified.replace('.', "::") != name {
                return None;
            }
        }
    } else {
        let qualified = unique("suggested_test_qualified_name: ")?;
        if !safe_qualified_name(qualified)
            || qualified.rsplit('.').next()? != selected
            || file.chars().any(char::is_control)
            || Path::new(file)
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            || !unittest_style_display_matches(project_relative(cwd, file)?, qualified, raw)
        {
            return None;
        }
    }
    Some(rooted_verify_display(cwd, raw))
}

/// Whether `raw` is the producer's unittest display for `qualified` in
/// `file`, spelled with PATH `python` or the project venv's interpreter, or its Django `manage.py test` spelling of the same label (#18098).
fn unittest_style_display_matches(file: &str, qualified: &str, raw: &str) -> bool {
    let Some(unittest) =
        crate::domain::python_unittest_verify_display(file, qualified, cfg!(windows))
    else {
        return false;
    };
    let label = crate::domain::python_unittest_verify_label;
    (label(raw).is_some() && label(raw) == label(&unittest))
        || crate::domain::python_django_manage_test_display(&unittest).as_deref() == Some(raw)
}

/// `file` relative to the nested project `cwd`, or unchanged at the root.
fn project_relative<'a>(cwd: Option<&str>, file: &'a str) -> Option<&'a str> {
    match cwd {
        Some(dir) => file.strip_prefix(dir)?.strip_prefix('/'),
        None => Some(file),
    }
}

/// The root-relative directory a nested Python project's verify command runs
/// from: the producer's single `suggested_verify_cwd` line. `None` for a
/// root-level project, or for a value that is not a plain relative path.
pub(crate) fn python_nested_verify_cwd(finding: &Finding) -> Option<String> {
    let mut values = finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix(VERIFY_CWD));
    let dir = values.next()?;
    let plain = !dir.is_empty()
        && !dir.chars().any(char::is_control)
        && Path::new(dir)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    (values.next().is_none() && plain).then(|| dir.to_string())
}

/// Render the producer's pytest selector as a Bash action at the selected root.
/// The compatibility command remains unchanged for framework/ledger consumers.
pub(crate) fn rooted_pytest_action(finding: &Finding, root: &Path) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    let route = native_pytest_route(finding, false)?;
    let root = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(root)
    };
    // `--root .` joined onto the cwd spells `/repo/./packages/b` (#17535).
    let root = root
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect::<std::path::PathBuf>();
    let root = if route.cwd == "." {
        root
    } else {
        root.join(route.cwd)
    };
    let root = root.to_str()?;
    if root.chars().any(char::is_control) {
        return None;
    }
    let quote = |s: &str| crate::agent::loop_commands::shell_arg_for(s, false);
    Some(format!(
        "(cd -P -- {} && {} {} {} {})",
        quote(root),
        quote(route.program),
        quote(route.args[0]),
        quote(route.args[1]),
        quote(route.args[2])
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PythonRepairCard {
    pub(crate) card_version: String,
    pub(crate) source: String,
    pub(crate) canonical_gap_id: String,
    pub(crate) language: String,
    pub(crate) language_status: String,
    pub(crate) authority_boundary: String,
    pub(crate) repair_action: String,
    pub(crate) changed_owner: String,
    pub(crate) changed_behavior: String,
    pub(crate) current_test_evidence: String,
    pub(crate) missing_discriminator: String,
    pub(crate) recommended_test_shape: String,
    pub(crate) suggested_assertion: String,
    pub(crate) suggested_test_file: String,
    pub(crate) suggested_test_name: String,
    pub(crate) suggested_test_node_id: Option<String>,
    pub(crate) verify_command: String,
    /// Root-relative directory the verify command runs from; `None` runs it
    /// from the selected root (#15302).
    pub(crate) verify_cwd: Option<String>,
    pub(crate) project_verify: Option<ProjectPytestRoute>,
    pub(crate) verify_command_confidence: String,
    pub(crate) receipt_command: Option<String>,
    pub(crate) receipt_status: String,
    pub(crate) receipt_guidance: String,
    pub(crate) stop_conditions: Vec<String>,
    pub(crate) limits: Vec<String>,
    /// File names the fields above quote that hold a line break. Human
    /// renderers spell them with [`LineBreakNames::spell_in`]; JSON keeps the
    /// fields as they are.
    pub(crate) line_break_names: LineBreakNames,
}

/// Input the Python analyzer found missing from the related calls. A weak
/// infection stage alone can also mean that the asserted values are too broad.
pub(super) fn python_missing_activation_input(finding: &Finding) -> Option<&str> {
    if finding.language != Some(LanguageId::Python) || finding.class != ExposureClass::WeaklyExposed
    {
        return None;
    }
    evidence_value(finding, "missing_activation_input: ")
}

pub(crate) fn python_repair_card(finding: &Finding) -> Option<PythonRepairCard> {
    let new_function = python_new_function(finding);
    if finding.language != Some(LanguageId::Python)
        || finding.class != ExposureClass::WeaklyExposed && new_function.is_none()
    {
        return None;
    }
    // Capability gate (#5531): repo-mode Python findings are shaped like
    // diff-mode ones, but the capability table registers Python
    // `repair_routing` for diff mode only (absent repo cell = `not_proven`),
    // so a repo-scoped finding never becomes a repair card.
    let mode = finding.analysis_mode()?;
    if !family_established_for_any_framework(
        LanguageId::Python,
        mode,
        CapabilityFamily::RepairRouting,
    ) {
        return None;
    }
    // A deleted or moved line is base-side evidence, never a repair target
    // (RIPR-SPEC-0156, #7587): the line it names is gone from the candidate.
    if finding.source_currentness.is_base_side() {
        return None;
    }

    let gap = finding.canonical_gap.as_ref()?;
    let missing = finding.activation.missing_discriminators.first()?;
    let missing_discriminator = missing.value.clone();
    // A module constant keeps its existing gap identity, while its producer
    // can establish a concrete reader-return sink (#12950). Render that
    // supplied sink as value guidance without making a new reach decision.
    let repair_family = if matches!(finding.probe.family, ProbeFamily::Predicate)
        && missing
            .flow_sink
            .as_ref()
            .is_some_and(|sink| sink.kind == FlowSinkKind::ReturnValue)
    {
        ProbeFamily::ReturnValue
    } else {
        finding.probe.family.clone()
    };
    let suggested_test_file = evidence_value(finding, "suggested_test_file: ")?.to_string();
    let suggested_test_name = evidence_value(finding, "suggested_test_name: ")?.to_string();
    let suggested_test_node_id =
        evidence_value(finding, "suggested_test_node_id: ").map(ToString::to_string);
    let verify_command = evidence_value(finding, "suggested_verify_command: ")?.to_string();
    let verify_command_confidence =
        evidence_value(finding, "suggested_verify_command_confidence: ")?.to_string();
    let verify_cwd = evidence_value(finding, VERIFY_CWD).map(ToString::to_string);
    let stop_conditions = stop_conditions(&repair_family, &missing_discriminator, &verify_command);
    let repair_action = evidence_value(finding, "suggested_repair_action: ")
        .unwrap_or("add_or_strengthen_test")
        .to_string();
    let missing_input = python_missing_activation_input(finding);
    // For an unentered raise, the first fact names the guard and the second
    // retains the exception to check after entering it.
    let assertion_discriminator =
        if missing_input.is_some() && repair_family == ProbeFamily::ErrorPath {
            finding
                .activation
                .missing_discriminators
                .get(1)
                .map(|fact| fact.value.as_str())
        } else {
            None
        }
        .unwrap_or(&missing_discriminator);
    // Placement already selects the first eligible runnable test. Keep the
    // card's evidence attached to that identity rather than ranking again.
    let related_test = match new_function {
        Some(_) => None,
        None => Some(crate::domain::python_suggested_related_test(finding)?),
    };
    // #19498: the suggested test leaves early before its assertions, so the
    // card names that exit beside the test it points at.
    let early_exit = evidence_value(finding, "suggested_test_early_exit: ");
    let mut current_test_evidence = match related_test {
        Some(test) => current_test_evidence(test),
        None => format!("no test calls the new `{}`", gap.owner),
    };
    let mut recommended_test_shape = match missing_input {
        Some(input) => finding
            .recommended_next_step
            .clone()
            .unwrap_or_else(|| format!("Add a test case with {input}.")),
        None => recommended_test_shape(
            &repair_family,
            &missing_discriminator,
            &verify_command,
            if repair_action == ADD_NEW_TEST {
                ADD_NEW_TEST
            } else if related_test.is_some_and(|test| {
                test.oracle_strength == OracleStrength::Unknown && test.oracle.is_some()
            }) {
                ADD_ASSERTION
            } else {
                &repair_action
            },
        ),
    };
    if let Some(beside) = python_new_test_beside(finding) {
        let call = match new_function {
            Some(_) => format!(
                "call `{}` with arguments that reach the `return` on line {} and give a result other than None",
                gap.owner, finding.probe.location.line
            ),
            None => format!("call `{}` so that it raises", gap.owner),
        };
        recommended_test_shape = format!(
            "{recommended_test_shape} Put it beside `{beside}` and {call}; leave `{beside}` as it is."
        );
    }
    if let Some(exit) = early_exit {
        current_test_evidence.push_str(&format!(
            "; it always leaves early at {exit}, so its assertions after that line never run"
        ));
        // The test already holds its assertion; what it lacks is a path
        // that runs it, so the generic strengthening shape is replaced. A
        // missing input keeps its own shape: no observed call enters the
        // changed branch, so running that assertion would still miss it.
        if missing_input.is_none() {
            recommended_test_shape = format!(
                "Let the existing assertion run: change the condition of the early exit at {exit} or remove that exit, or move the assertion before it, so the test checks `{missing_discriminator}`."
            );
        }
    }

    // #20225: the exception assertion builds the class, but other code in
    // it runs first, so a stronger `match=` alone would still be met (or
    // missed) by that code. Name it and leave only the build under the
    // assertion.
    if let Some(repair) =
        evidence_value(finding, "suggested_test_raises_first: ").and_then(raises_first_repair)
        && missing_input.is_none()
    {
        current_test_evidence.push_str(&format!(
            "; {}, so its exception assertion is not shown to reach the constructor",
            repair.0
        ));
        recommended_test_shape = format!(
            "Leave only the class build under the exception assertion: {}, then assert `{missing_discriminator}` on that build.",
            repair.1
        );
    }

    let mut line_break_names = LineBreakNames::default();
    for file in std::iter::once(finding.probe.location.file.as_path())
        .chain(related_test.map(|test| test.file.as_path()))
        .chain([Path::new(&suggested_test_file)])
    {
        line_break_names.add_path(Path::new(""), file);
    }

    Some(PythonRepairCard {
        card_version: "python_repair_card.v1".to_string(),
        source: "check_python_preview".to_string(),
        canonical_gap_id: gap.id.clone(),
        language: "python".to_string(),
        language_status: "preview".to_string(),
        authority_boundary: "preview_advisory_only".to_string(),
        repair_action,
        changed_owner: gap.owner.clone(),
        changed_behavior: changed_behavior(finding, gap.behavior_kind.as_str()),
        current_test_evidence,
        missing_discriminator: missing_discriminator.clone(),
        recommended_test_shape,
        suggested_assertion: unread_owner_result_field_assertion(
            finding,
            &suggested_test_name,
            &missing_discriminator,
        )
        .unwrap_or_else(|| match new_function {
            Some(name) => format!("assert {name}(...) == <expected result, not None>"),
            None => suggested_assertion(&repair_family, assertion_discriminator, &verify_command),
        }),
        suggested_test_file,
        suggested_test_name,
        suggested_test_node_id,
        verify_command,
        verify_cwd,
        project_verify: ProjectPytestRoute::from_finding(finding),
        verify_command_confidence,
        receipt_command: None,
        receipt_status: "unavailable_until_python_gap_ledger".to_string(),
        receipt_guidance: receipt_guidance(),
        stop_conditions,
        limits: limits(),
        line_break_names,
    })
}

/// What runs first in a class-building exception assertion and the edit
/// that leaves only the build there, for the analysis fact
/// `suggested_test_raises_first` (#20225).
fn raises_first_repair(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "with_item" => (
            "another item on its `with` line runs before the body",
            "move the other item out of the `with` header, into its own `with` or before it",
        ),
        "other_statement" => (
            "another statement in its exception assertion's body runs beside the class build",
            "move the other statements out of the exception assertion's body",
        ),
        "argument" => (
            "an argument of its class build is computed before the constructor runs",
            "compute that argument before the exception assertion and pass it as a plain name",
        ),
        _ => return None,
    })
}

/// What a human report prints where it has no verify command it can show.
pub(crate) const NO_VERIFIED_COMMAND: &str =
    "no verified command; select and run a project test from the selected root";

/// `command` when a human report can print it as it is, to be typed exactly:
/// `None` when it holds a character the report would not keep, which is a
/// control character, including a line break, or a format character that
/// [`needs_terminal_escape`] respells (#17514).
pub(crate) fn one_line_command(command: String) -> Option<String> {
    (!command
        .chars()
        .any(|c| c.is_control() || needs_terminal_escape(c)))
    .then_some(command)
}

/// The verify command as a person or agent runs it from the selected root: a
/// nested project's command (#15302) is wrapped in `(cd -- <dir> && ...)`;
/// a root-level command is returned unchanged.
pub(crate) fn rooted_verify_display(cwd: Option<&str>, command: &str) -> String {
    match cwd {
        Some(dir) => format!(
            "(cd -- {} && {command})",
            crate::agent::loop_commands::shell_arg(dir)
        ),
        None => command.to_string(),
    }
}

/// [`rooted_verify_display`] for human text, spelled from the directory `ripr`
/// ran in: a reader pastes the command there, and a root-relative `cd` fails
/// inside a package (#20823).
pub(crate) fn human_verify_display(root: &Path, cwd: Option<&str>, command: &str) -> String {
    rooted_verify_display(
        crate::output::path::human_run_dir(root, cwd).as_deref(),
        command,
    )
}

/// The producer's repair placement for a weak or reached-but-unnoticed Python
/// preview finding (#17795): the suggested test, its verify command and the
/// producer's missing-check guidance. Human output prints these facts for every
/// such finding, with or without a [`PythonRepairCard`]; this is the one shared
/// projection the agent, GitHub and SARIF formats render them from.
///
/// It never names a missing discriminator: a card-less finding's `missing`
/// line is the producer's guidance prose ("Add an assertion on the changed
/// owner's output"), not a value to assert, so the agent `missing=` field stays
/// limited to concrete discriminators. Fails closed (`None`) for base-side,
/// non-current, static-limited and heuristic-only findings, matching the
/// Python no-action routing, and when any required placement fact is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PythonRepairRoute<'a> {
    /// The producer's first `missing` line, whitespace-collapsed.
    pub(crate) missing_check: Option<String>,
    pub(crate) test_file: &'a str,
    pub(crate) test_name: &'a str,
    pub(crate) test_node_id: Option<&'a str>,
    /// The repair adds a test beside `test_name` instead of editing it.
    pub(crate) new_test_beside: bool,
    /// Spelled relative to `verify_cwd`, or the selected root without one.
    pub(crate) verify_command: &'a str,
    pub(crate) verify_cwd: Option<&'a str>,
    pub(crate) verify_confidence: &'a str,
}

pub(crate) fn python_repair_route(finding: &Finding) -> Option<PythonRepairRoute<'_>> {
    if finding.language != Some(LanguageId::Python)
        || finding.language_status != Some(crate::domain::LanguageStatus::Preview)
        || !matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        ) && python_new_function(finding).is_none()
        || !finding.is_candidate_actionable()
        || finding.source_currentness.is_base_side()
        || finding.static_limit_kind.is_some()
        || python_finding_is_heuristic_only(finding)
    {
        return None;
    }
    // Each fact must be stated once and hold no control character, the same
    // rule the pytest routes apply, so every format names one test and one
    // command and no fact can break an annotation or record line.
    let fact = |prefix: &str| -> Result<Option<&str>, ()> {
        let mut values = finding
            .evidence
            .iter()
            .filter_map(|entry| entry.strip_prefix(prefix))
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let Some(value) = values.next() else {
            return Ok(None);
        };
        if values.next().is_some() || value.chars().any(char::is_control) {
            return Err(());
        }
        Ok(Some(value))
    };
    let required = |prefix: &str| fact(prefix).ok().flatten();
    let missing_check = finding
        .missing
        .first()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty());
    Some(PythonRepairRoute {
        missing_check,
        test_file: required("suggested_test_file: ")?,
        test_name: required("suggested_test_name: ")?,
        test_node_id: fact("suggested_test_node_id: ").ok()?,
        new_test_beside: fact(crate::domain::PYTHON_NEW_TEST_BESIDE).ok()?.is_some(),
        verify_command: required("suggested_verify_command: ")?,
        verify_cwd: fact(VERIFY_CWD).ok()?,
        verify_confidence: required("suggested_verify_command_confidence: ")?,
    })
}

impl PythonRepairRoute<'_> {
    /// The test to strengthen: the pytest node when the producer named one,
    /// else `FILE NAME`; or where a new test goes.
    pub(crate) fn test_display(&self) -> String {
        if self.new_test_beside {
            return format!("{} (a new test beside {})", self.test_file, self.test_name);
        }
        self.test_node_id.map_or_else(
            || format!("{} {}", self.test_file, self.test_name),
            ToString::to_string,
        )
    }

    /// [`rooted_verify_display`] for this route.
    pub(crate) fn verify_display(&self) -> String {
        rooted_verify_display(self.verify_cwd, self.verify_command)
    }
}

/// Only heuristic related-test proximity was found: the Python no-action
/// `heuristic_only` state, where bounded repair routing would overclaim.
pub(crate) fn python_finding_is_heuristic_only(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|item| item.starts_with("related_test_uncertain:"))
        || finding
            .ripr
            .reach
            .summary
            .contains("heuristic Python test link")
}

impl PythonRepairCard {
    /// [`rooted_verify_display`] for this card.
    pub(crate) fn verify_display(&self) -> String {
        rooted_verify_display(self.verify_cwd.as_deref(), &self.verify_command)
    }

    /// [`Self::verify_display`] as a human report prints it; see
    /// [`one_line_command`].
    pub(crate) fn one_line_verify_display(&self) -> Option<String> {
        one_line_command(self.verify_display())
    }
}

pub(crate) fn python_repair_card_json_value(card: &PythonRepairCard) -> Value {
    let mut suggested_location = Map::new();
    suggested_location.insert(
        "test_file".to_string(),
        json!(card.suggested_test_file.as_str()),
    );
    suggested_location.insert(
        "test_name".to_string(),
        json!(card.suggested_test_name.as_str()),
    );
    if let Some(node_id) = &card.suggested_test_node_id {
        suggested_location.insert("pytest_node_id".to_string(), json!(node_id));
    }

    let mut verify = Map::new();
    verify.insert("command".to_string(), json!(card.verify_command.as_str()));
    if let Some(cwd) = &card.verify_cwd {
        verify.insert("cwd".to_string(), json!(cwd));
    }
    if let Some(project) = card
        .project_verify
        .as_ref()
        .and_then(ProjectPytestRoute::json)
    {
        verify.insert("project".to_string(), project);
    }
    verify.insert(
        "confidence".to_string(),
        json!(card.verify_command_confidence.as_str()),
    );

    json!({
        "card_version": card.card_version.as_str(),
        "source": card.source.as_str(),
        "canonical_gap_id": card.canonical_gap_id.as_str(),
        "language": card.language.as_str(),
        "language_status": card.language_status.as_str(),
        "authority_boundary": card.authority_boundary.as_str(),
        "repair_action": card.repair_action.as_str(),
        "changed_owner": card.changed_owner.as_str(),
        "changed_behavior": card.changed_behavior.as_str(),
        "current_test_evidence": card.current_test_evidence.as_str(),
        "missing_discriminator": card.missing_discriminator.as_str(),
        "recommended_test_shape": card.recommended_test_shape.as_str(),
        "suggested_assertion": card.suggested_assertion.as_str(),
        "suggested_location": Value::Object(suggested_location),
        "verify": Value::Object(verify),
        "receipt": {
            "command": card.receipt_command.as_deref(),
            "status": card.receipt_status.as_str(),
            "guidance": card.receipt_guidance.as_str()
        },
        "stop_conditions": &card.stop_conditions,
        "limits": &card.limits
    })
}

fn changed_behavior(finding: &Finding, behavior_kind: &str) -> String {
    let expression = finding
        .probe
        .after
        .as_deref()
        .unwrap_or(finding.probe.expression.as_str())
        .trim();
    format!(
        "{behavior_kind} changed at {}:{}: `{expression}`",
        crate::output::path::display_path(&finding.probe.location.file),
        finding.probe.location.line
    )
}

fn current_test_evidence(test: &RelatedTest) -> String {
    let oracle = test
        .oracle
        .as_deref()
        .map(|value| format!(": {value}"))
        .unwrap_or_default();
    format!(
        "{}:{} {} currently has oracle_strength={}, oracle_kind={}{}",
        crate::output::path::display_path(&test.file),
        test.line,
        test.name,
        test.oracle_strength.as_str(),
        test.oracle_kind.as_str(),
        oracle
    )
}

/// The wording for a test whose shown assertion checks something else (its
/// strength stays `unknown`): there is none of that kind to strengthen (#20254).
const ADD_ASSERTION: &str = "add_assertion";
/// The producer's action for a repair that adds a test (#22006).
const ADD_NEW_TEST: &str = "add_new_test";

fn recommended_test_shape(
    family: &ProbeFamily,
    missing_discriminator: &str,
    verify_command: &str,
    repair_action: &str,
) -> String {
    let framework = framework_label(verify_command);
    let verb = if repair_action == ADD_ASSERTION {
        "Add a"
    } else if repair_action == ADD_NEW_TEST {
        "Add a new test with a"
    } else if repair_action == "strengthen_existing_test" {
        "Strengthen the existing"
    } else {
        "Add or strengthen a"
    };
    match family {
        ProbeFamily::Predicate => {
            if let Some(candidate) =
                pytest_boundary_parametrization(missing_discriminator, verify_command)
            {
                return format!(
                    "{verb} {framework} boundary assertion for `{missing_discriminator}`. Keep the equality case as the minimum repair; optional pytest parameterization can add `{}`, `{}`, and `{}` rows when expected values are clear.",
                    candidate.below, candidate.equal_value, candidate.above
                );
            }
            format!("{verb} {framework} boundary assertion for `{missing_discriminator}`.")
        }
        ProbeFamily::ReturnValue => {
            format!(
                "{verb} {framework} exact return-value assertion for `{missing_discriminator}`."
            )
        }
        ProbeFamily::ErrorPath => {
            format!("{verb} {framework} exception assertion for `{missing_discriminator}`.")
        }
        ProbeFamily::FieldConstruction => {
            format!(
                "{verb} {framework} {} for `{missing_discriminator}`.",
                field_assertion_label(missing_discriminator)
            )
        }
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            if missing_discriminator.starts_with("exit_code == ") {
                return format!(
                    "{verb} {framework} CLI exit-code assertion for `{missing_discriminator}`."
                );
            }
            if missing_discriminator.starts_with("stdout contains ")
                || missing_discriminator.starts_with("stderr contains ")
                || missing_discriminator.starts_with("output contains ")
            {
                return format!(
                    "{verb} {framework} CLI output assertion for `{missing_discriminator}`."
                );
            }
            format!(
                "{verb} {framework} output/log/call-effect assertion for `{missing_discriminator}`."
            )
        }
        _ => format!("{verb} {framework} focused assertion for `{missing_discriminator}`."),
    }
}

fn suggested_assertion(
    family: &ProbeFamily,
    missing_discriminator: &str,
    verify_command: &str,
) -> String {
    match family {
        ProbeFamily::Predicate => {
            predicate_boundary_assertion(missing_discriminator, verify_command)
        }
        ProbeFamily::ReturnValue => {
            "Assert the returned value equals the expected value for the changed inputs."
                .to_string()
        }
        ProbeFamily::ErrorPath
            if crate::domain::is_python_unittest_style_verify_command(verify_command) =>
        {
            unittest_exception_assertion(missing_discriminator)
        }
        ProbeFamily::ErrorPath => pytest_exception_assertion(missing_discriminator),
        ProbeFamily::FieldConstruction => field_assertion(missing_discriminator),
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            if missing_discriminator.starts_with("exit_code == ") {
                return format!("Assert the CLI exit code satisfies `{missing_discriminator}`.");
            }
            if missing_discriminator.starts_with("stdout contains ")
                || missing_discriminator.starts_with("stderr contains ")
                || missing_discriminator.starts_with("output contains ")
            {
                return format!("Assert the CLI output satisfies `{missing_discriminator}`.");
            }
            format!(
                "Assert the changed output, log text, or call effect for `{missing_discriminator}`."
            )
        }
        _ => format!("Assert the changed behavior for `{missing_discriminator}`."),
    }
}

fn predicate_boundary_assertion(missing_discriminator: &str, verify_command: &str) -> String {
    if let Some(candidate) = pytest_boundary_parametrization(missing_discriminator, verify_command)
    {
        return format!(
            "Assert the owner result or effect at `{}` first. Optional pytest shape: @pytest.mark.parametrize(\"{}, expected\", [({}, ...), ({}, ...), ({}, ...)]); fill expected values from domain behavior only.",
            candidate.equal,
            candidate.input_name,
            candidate.below,
            candidate.equal_value,
            candidate.above
        );
    }
    format!("Assert the owner result or effect at the boundary `{missing_discriminator}`.")
}

fn field_assertion_label(missing_discriminator: &str) -> &'static str {
    if missing_discriminator.starts_with("response.json()[") {
        return "response JSON field assertion";
    }
    if missing_discriminator.starts_with("response.status_code == ") {
        return "response status-code assertion";
    }
    if let Some((lhs, _rhs)) = split_equality_discriminator(missing_discriminator) {
        if is_python_identifier(lhs) {
            return "returned mapping field assertion";
        }
        if lhs.starts_with("result.") {
            return "returned object field assertion";
        }
        if lhs.contains('.') {
            return "object field assertion";
        }
    }
    "field/object assertion"
}

fn field_assertion(missing_discriminator: &str) -> String {
    if missing_discriminator.starts_with("response.json()[")
        || missing_discriminator.starts_with("response.status_code == ")
    {
        return format!("Assert the response field directly: `assert {missing_discriminator}`.");
    }
    if let Some((lhs, rhs)) = split_equality_discriminator(missing_discriminator) {
        if is_python_identifier(lhs) {
            return format!(
                "Assert the returned mapping field directly, e.g. `assert result[{lhs:?}] == {rhs}`."
            );
        }
        if let Some(field) = lhs.strip_prefix("self.") {
            return format!(
                "Assert the observed instance field directly, e.g. `assert <instance>.{field} == {rhs}`."
            );
        }
        // The producer's own name for what the changed function returns.
        if lhs.starts_with("result.") {
            return format!("Assert the object field directly: `assert {missing_discriminator}`.");
        }
        // #22539: the receiver is a name of the changed code. The test may
        // hold the object under another name, or something else under this one.
        if let Some((receiver, field)) = lhs.split_once('.') {
            if is_python_identifier(receiver) {
                return format!(
                    "Assert the field on the test's own object, e.g. `assert <object>.{field} == {rhs}`; `{receiver}` is its name in the changed code."
                );
            }
            return format!("Assert the object field directly: `assert {missing_discriminator}`.");
        }
    }
    format!("Assert the returned object or field satisfies `{missing_discriminator}`.")
}

/// The assertion on the test's own binding of the owner's returned instance,
/// only when the analyzer established that the selected test binds it once
/// and never reads the changed field.
fn unread_owner_result_field_assertion(
    finding: &Finding,
    test_name: &str,
    missing_discriminator: &str,
) -> Option<String> {
    let (binding, field) = crate::domain::python_unread_owner_result_field(
        finding.evidence.iter().map(String::as_str),
        test_name,
        missing_discriminator,
    )?;
    let (_, rhs) = split_equality_discriminator(missing_discriminator)?;
    Some(format!(
        "Assert the field on the owner result the test already binds: `assert {binding}.{field} == {rhs}`."
    ))
}

fn pytest_exception_assertion(missing_discriminator: &str) -> String {
    if let Some((exception, message)) = parse_exception_discriminator(missing_discriminator) {
        return format!("with pytest.raises({exception}, match={message:?}): ...");
    }
    let exception = exception_type(missing_discriminator).unwrap_or("<expected exception>");
    format!("with pytest.raises({exception}): ...")
}

fn split_equality_discriminator(value: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = value.split_once(" == ")?;
    let lhs = lhs.trim();
    let rhs = rhs.trim();
    (!lhs.is_empty() && !rhs.is_empty()).then_some((lhs, rhs))
}

fn unittest_exception_assertion(missing_discriminator: &str) -> String {
    if let Some((exception, message)) = parse_exception_discriminator(missing_discriminator) {
        return format!("with self.assertRaisesRegex({exception}, {message:?}): ...");
    }
    let exception = exception_type(missing_discriminator).unwrap_or("<expected exception>");
    format!("with self.assertRaises({exception}): ...")
}

/// The exception class named by a `raises TypeError` discriminator that carries
/// no message. Only a plain name that reads as an exception class is one the
/// test can use: `raise err`, `raise NOT_FOUND` and `raise make_error(x)` name a
/// value or a factory, and `raise ctx.Error` a scope the test may not have.
fn exception_type(missing_discriminator: &str) -> Option<&str> {
    let name = missing_discriminator.strip_prefix("raises ")?.trim();
    let identifier = name.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
    let reads_as_exception = name
        .trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
        && (["Error", "Exception", "Warning"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
            || matches!(
                name,
                "GeneratorExit"
                    | "KeyboardInterrupt"
                    | "StopAsyncIteration"
                    | "StopIteration"
                    | "SystemExit"
            ));
    (identifier && reads_as_exception).then_some(name)
}

fn parse_exception_discriminator(value: &str) -> Option<(&str, String)> {
    let rest = value.strip_prefix("raises ")?;
    let (exception, message) = rest.split_once(" matching ")?;
    let message = message.trim().trim_matches(['"', '\'']).to_string();
    if exception.trim().is_empty() || message.is_empty() {
        return None;
    }
    Some((exception.trim(), message))
}

fn framework_label(verify_command: &str) -> &'static str {
    if crate::domain::is_python_unittest_style_verify_command(verify_command) {
        "unittest"
    } else if crate::domain::is_pytest_verify_command(verify_command) {
        "pytest"
    } else {
        "Python"
    }
}

fn stop_conditions(
    family: &ProbeFamily,
    missing_discriminator: &str,
    verify_command: &str,
) -> Vec<String> {
    let mut conditions = vec![
        "Stop if imports, fixtures, or test setup cannot call the changed owner.".to_string(),
        "Stop if the expected value for the missing discriminator is ambiguous.".to_string(),
        "Stop if adding the test appears to require a production-code edit.".to_string(),
    ];
    if matches!(family, ProbeFamily::Predicate)
        && pytest_boundary_parametrization(missing_discriminator, verify_command).is_some()
    {
        conditions.push(
            "Stop before adding parametrized below/above rows if their expected values are not clear; keep only the equality-boundary assertion.".to_string(),
        );
    }
    if matches!(family, ProbeFamily::FieldConstruction)
        && missing_discriminator.starts_with("result.")
    {
        conditions.push(
            "Stop if the returned object does not expose the constructor keyword as a public field or attribute.".to_string(),
        );
    }
    conditions
}

fn limits() -> Vec<String> {
    vec![
        "Syntax-first Python preview evidence only.".to_string(),
        "No source edits, generated tests, mutation execution, provider calls, or gate authority."
            .to_string(),
        "Verify success alone is not a gap-closure receipt.".to_string(),
    ]
}

fn receipt_guidance() -> String {
    "Save this `ripr check --format json` report, then run `ripr first-pr --check-output <check.json>` or `ripr reports gap-ledger --check-output <check.json>` to materialize a gap ledger with a concrete receipt command.".to_string()
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PytestBoundaryParametrization {
    input_name: String,
    equal_value: String,
    below: String,
    equal: String,
    above: String,
}

fn pytest_boundary_parametrization(
    missing_discriminator: &str,
    verify_command: &str,
) -> Option<PytestBoundaryParametrization> {
    if !crate::domain::is_pytest_verify_command(verify_command) {
        return None;
    }
    let (input, boundary) = missing_discriminator.split_once(" == ")?;
    let input = input.trim();
    let boundary = boundary.trim();
    if !is_python_identifier(input) || !is_boundary_value_candidate(boundary) {
        return None;
    }
    let (below, equal_value, above) = boundary_candidate_values(boundary)?;
    Some(PytestBoundaryParametrization {
        input_name: input.to_string(),
        equal: format!("{input} == {equal_value}"),
        equal_value,
        below,
        above,
    })
}

fn is_boundary_value_candidate(value: &str) -> bool {
    value.parse::<i64>().is_ok() || is_python_identifier(value)
}

fn boundary_candidate_values(value: &str) -> Option<(String, String, String)> {
    if let Ok(number) = value.parse::<i64>() {
        // Python integers are not limited to i64. Widen before finding the
        // neighbors so an endpoint does not duplicate the equality row.
        let number = i128::from(number);
        return Some((
            (number - 1).to_string(),
            number.to_string(),
            (number + 1).to_string(),
        ));
    }
    is_python_identifier(value).then(|| {
        (
            format!("{value} - 1"),
            value.to_string(),
            format!("{value} + 1"),
        )
    })
}

fn is_python_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests;
