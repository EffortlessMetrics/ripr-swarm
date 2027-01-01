//! Weak `cli_runner_invoke` relation (#9226): a test that runs a click command
//! through `CliRunner.invoke(command, ...)` reaches the command function by
//! passing it, not by calling it, so the direct-call relations never see it.
//!
//! Structural and fail-closed. The owner must be a top-level function that
//! `click.command` / `click.group` decorates (click imported by the owner's
//! module); the test must name that function through a provenance-checked
//! import (`owner_module_callees`) and pass it as the first argument of
//! `<receiver>.invoke(`, where the receiver is a local bound once to
//! `CliRunner(...)` imported from `click.testing` / `typer.testing`, or a
//! literal `CliRunner` fixture. Reach evidence only: the relation carries no
//! oracle, so it never earns `exposed`.

use super::cli_subcommand::CliSubcommand;
use super::related_tests::{
    module_callees_named, owner_module_callees, python_text_hides_code, test_body_binds_local,
    test_imports_owner_module, test_rebinds_import_alias, text_binds_beyond_assignment,
};
use super::{PythonImport, PythonOwner, PythonTest};
use crate::domain::OwnerKind;

const RUNNER_MODULES: [&str; 2] = ["click.testing", "typer.testing"];

pub(super) fn cli_runner_invokes_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    if let Some(subcommand) = &owner.cli_subcommand {
        return cli_runner_invokes_subcommand(test, owner, subcommand);
    }
    if !is_click_command(owner) || !test.body_text.contains(".invoke(") {
        return false;
    }
    let callees = owner_module_callees(test, owner);
    if callees.is_empty() {
        return false;
    }
    runner_receivers(test).iter().any(|receiver| {
        callees
            .iter()
            .any(|callee| invokes_command(&test.body_text, receiver, callee))
    })
}

/// A test that invokes the owner's group, imported through the same
/// provenance checks as a command, with the subcommand's name as the first
/// element of a literal argument list (`runner.invoke(cli, ["greet", ...])`).
/// A name after an option, a string argument line and a name built at run time
/// make no edge.
fn cli_runner_invokes_subcommand(
    test: &PythonTest,
    owner: &PythonOwner,
    subcommand: &CliSubcommand,
) -> bool {
    if !test.body_text.contains(".invoke(") {
        return false;
    }
    let callees = module_callees_named(test, owner, &subcommand.group, false);
    if callees.is_empty() {
        return false;
    }
    runner_receivers(test).iter().any(|receiver| {
        callees
            .iter()
            .any(|callee| invokes_subcommand(&test.body_text, receiver, callee, &subcommand.name))
    })
}

/// `<receiver>.invoke(<group>, [` or `args=[` with `"<name>"` first and
/// followed by `,` or `]`.
fn invokes_subcommand(body: &str, receiver: &str, callee: &str, name: &str) -> bool {
    let needle = format!("{receiver}.invoke(");
    body.match_indices(&needle).any(|(index, _)| {
        if !invoke_at_boundary(body, index) {
            return false;
        }
        let rest = body[index + needle.len()..].trim_start();
        let Some(after_group) = rest.strip_prefix(callee) else {
            return false;
        };
        let Some(arguments) = after_group.trim_start().strip_prefix(',') else {
            return false;
        };
        let arguments = arguments.trim_start();
        let arguments = arguments.strip_prefix("args").map_or(arguments, |keyword| {
            keyword
                .trim_start()
                .strip_prefix('=')
                .map_or(arguments, str::trim_start)
        });
        let Some(items) = arguments.strip_prefix('[') else {
            return false;
        };
        first_item_is(items.trim_start(), name)
    })
}

/// Whether `items` starts with the string literal `name` as a whole element.
fn first_item_is(items: &str, name: &str) -> bool {
    let Some(quote) = items.chars().next().filter(|ch| matches!(ch, '"' | '\'')) else {
        return false;
    };
    let Some(inner) = items[1..].strip_prefix(name) else {
        return false;
    };
    inner
        .strip_prefix(quote)
        .is_some_and(|after| after.trim_start().starts_with([',', ']']))
}

/// #11069: a test that imports the owner's module or a package above it and
/// calls `.invoke(` on a recognised fresh `CliRunner`. The command it passes is
/// not followed, so the owner stays `no_static_path`; the test is only named so
/// the repair text does not ask for a test the project may already have.
/// A command-line test of another project in the repository imports the package
/// too, but says nothing about the rest of it (#23116).
/// The earliest such test by file and line, for a stable pointer.
pub(super) fn runner_invoking_test<'a>(
    owner: &PythonOwner,
    tests: &'a [PythonTest],
    in_scope: impl Fn(&PythonTest) -> bool,
) -> Option<&'a PythonTest> {
    tests
        .iter()
        .filter(|test| {
            test.body_text.contains(".invoke(") && test_imports_owner_module(test, owner)
        })
        .filter(|test| {
            runner_receivers(test)
                .iter()
                .any(|receiver| invokes_receiver(&test.body_text, receiver))
        })
        .filter(|test| in_scope(test))
        .min_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)))
}

fn is_click_command(owner: &PythonOwner) -> bool {
    if !owner.trusted_stdlib_click_alias {
        return false;
    }
    let Some(alias) = stdlib_click_alias(&owner.imports) else {
        return false;
    };
    owner.owner_kind == Some(OwnerKind::Function)
        && owner.class_path.is_empty()
        && owner.qualified_name == owner.name
        && owner.decorators.iter().any(|decorator| {
            is_click_decorator_name(decorator, &alias)
                && alias_decorator_is(decorator, &alias, &["command", "group"])
        })
        && owner
            .decorators
            .iter()
            .all(|decorator| is_click_decorator_name(decorator, &alias))
}

/// Method name after a provenance-checked `<alias>.` prefix, if any.
pub(super) fn alias_decorator_method<'a>(decorator: &'a str, alias: &str) -> Option<&'a str> {
    decorator
        .strip_prefix(alias)
        .and_then(|remainder| remainder.strip_prefix('.'))
}

pub(super) fn alias_decorator_is(decorator: &str, alias: &str, methods: &[&str]) -> bool {
    alias_decorator_method(decorator, alias).is_some_and(|method| methods.contains(&method))
}

/// Whether `decorator` is a provenance-checked click-alias registration decorator.
pub(super) fn is_provenance_checked_click_alias_decorator(
    decorator: &str,
    imports: &[PythonImport],
) -> bool {
    let Some(alias) = stdlib_click_alias(imports) else {
        return false;
    };
    alias_decorator_is(
        decorator,
        &alias,
        &["command", "group", "option", "argument"],
    )
}

fn import_binds_stdlib_click_module(import: &PythonImport) -> bool {
    import.imported == "click" && import.source_module.is_empty()
}

fn alias_rebound_from_non_stdlib_click(imports: &[PythonImport], alias: &str) -> bool {
    imports
        .iter()
        .any(|import| import.alias == alias && !import_binds_stdlib_click_module(import))
}

/// The alias bound to stdlib `click` when the module imports it exactly once.
pub(super) fn stdlib_click_alias(imports: &[PythonImport]) -> Option<String> {
    let mut alias = None;
    for import in imports {
        if !import_binds_stdlib_click_module(import) {
            continue;
        }
        if alias.is_some() {
            return None;
        }
        alias = Some(import.alias.clone());
    }
    alias.filter(|candidate| !alias_rebound_from_non_stdlib_click(imports, candidate))
}

pub(super) fn is_click_decorator_name(decorator: &str, alias: &str) -> bool {
    alias_decorator_method(decorator, alias)
        .is_some_and(|method| matches!(method, "command" | "group" | "option" | "argument"))
}

/// Whether `rhs` is exactly one `alias(...)` construction and nothing else:
/// no conditional, boolean, attribute or call chained after it.
fn is_sole_construction(rhs: &str, alias: &str) -> bool {
    let Some(rest) = rhs.strip_prefix(alias).filter(|rest| rest.starts_with('(')) else {
        return false;
    };
    let mut depth = 0usize;
    for (index, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let after = rest[index + 1..].trim();
                    return after.is_empty() || after.starts_with('#');
                }
            }
            _ => {}
        }
    }
    false
}

fn runner_alias(imports: &[PythonImport]) -> Option<&str> {
    imports
        .iter()
        .find(|import| {
            import.imported == "CliRunner"
                && RUNNER_MODULES.contains(&import.source_module.as_str())
        })
        .map(|import| import.alias.as_str())
}

/// Names the test can call `.invoke(` on that are a fresh `CliRunner`.
fn runner_receivers(test: &PythonTest) -> Vec<String> {
    let mut receivers = Vec::new();
    if let Some(alias) = runner_alias(&test.imports) {
        let mut offset = 0;
        for line in test.body_text.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            let indent = line.len() - line.trim_start().len();
            if python_text_hides_code(&test.body_text, start + indent) {
                continue;
            }
            let Some((name, rhs)) = line.trim().split_once('=') else {
                continue;
            };
            let (name, rhs) = (name.trim(), rhs.trim_start());
            let constructs =
                is_sole_construction(rhs, alias) && !test_rebinds_import_alias(test, alias);
            if constructs && is_identifier(name) && !bound_beyond_one_assignment(test, name) {
                receivers.push(name.to_string());
            }
        }
    }
    for def in &test.fixture_defs {
        let Some(alias) = runner_alias(&def.imports) else {
            continue;
        };
        if def.isolated
            && def.literal_construction.as_deref() == Some(alias)
            && test.fixtures.contains(&def.name)
            && !test_body_binds_local(test, &def.name)
        {
            receivers.push(def.name.clone());
        }
    }
    receivers.sort();
    receivers.dedup();
    receivers
}

/// Whether `name` is bound anywhere but its single `name = CliRunner(...)`
/// assignment: a parameter or fixture, a second assignment, a `with ... as`
/// target or an import alias.
fn bound_beyond_one_assignment(test: &PythonTest, name: &str) -> bool {
    let assignments = test
        .body_text
        .lines()
        .filter(|line| {
            line.trim().strip_prefix(name).is_some_and(|rest| {
                let rest = rest.trim_start();
                rest.starts_with('=') && !rest.starts_with("==")
            })
        })
        .count();
    assignments != 1
        || test.fixtures.iter().any(|fixture| fixture == name)
        || test.imports.iter().any(|import| import.alias == name)
        || text_binds_beyond_assignment(&test.body_text, name)
}

/// `<receiver>.invoke(<callee>` followed by `,` or `)`: the command object
/// itself is the first argument, not a call or attribute of it.
fn invokes_command(body: &str, receiver: &str, callee: &str) -> bool {
    let needle = format!("{receiver}.invoke(");
    body.match_indices(&needle).any(|(index, _)| {
        let rest = body[index + needle.len()..].trim_start();
        invoke_at_boundary(body, index)
            && rest
                .strip_prefix(callee)
                .is_some_and(|after| after.trim_start().starts_with([',', ')']))
    })
}

/// Whether `<receiver>.invoke(` at `index` is live code on a whole name.
fn invoke_at_boundary(body: &str, index: usize) -> bool {
    !python_text_hides_code(body, index)
        && body[..index]
            .chars()
            .next_back()
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'))
}

fn invokes_receiver(body: &str, receiver: &str) -> bool {
    let needle = format!("{receiver}.invoke(");
    body.match_indices(&needle)
        .any(|(index, _)| invoke_at_boundary(body, index))
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
}
