//! A method the standard library calls (#23553).
//!
//! ```python
//! class Encoder(json.JSONEncoder):
//!     def default(self, o):        # run by `json.dumps(value, cls=Encoder)`
//!         return o.name
//! ```
//!
//! The same goes for a base class of the project in another file, whose `dumps`
//! calls `self.payload()` that a subclass defines (`project_base.rs`).
//!
//! No test spells such a name, so "no test references it" says nothing. When a
//! test uses the class, or reaches a function of the module that does, the
//! finding names the limitation. Reach only: the class of the finding and its
//! related tests stay as they are.
//!
//! The file must import the base class, or its module, from the standard
//! library, and only the hooks written here count, or it is a class of the
//! project whose code calls the method: any other method is not one its base
//! runs.

use super::{
    PythonTransitiveWitness, enclosing_function_witness, import_provenanced_class_locals,
    owner_class_name, setup_constructed_receivers,
};
use crate::analysis::language::python::related_tests::{
    import_source_module_matches_owner, owner_class_locals,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

#[path = "base_class_hook/project_base.rs"]
mod project_base;

pub(super) const ANALYZER_ROUTE: &str = "analysis/python-base-class-hook-reach";

pub(super) const PYTHON_BASE_CLASS_HOOK_MESSAGE: &str = "ripr saw a Python test that uses this method's class; a base \
class calls the method itself, so the test may run it without naming it, but the preview adapter does not trace that. \
This is not a coverage assessment — ripr cannot confirm or deny that the change is observed.";

/// The missing line of a method that its base class `base` calls.
pub(super) fn missing_line(
    base: &str,
    owner: &PythonOwner,
    witness: &PythonTransitiveWitness,
) -> String {
    format!(
        "No statically reachable Python test path was found; `{base}` calls `{}` itself, so a test that uses `{}` may run it without naming it.",
        owner.name, witness.entry_symbol
    )
}

/// Modules, their base classes, and the methods those call on a subclass. A
/// trailing `*` stands for any ending (`visit_*`).
const HOOKS: [(&[&str], &[&str], &[&str]); 17] = [
    (&["json"], &["JSONEncoder"], &["default", "iterencode"]),
    (
        &["html.parser"],
        &["HTMLParser"],
        &["handle_*", "unknown_decl", "parse_starttag"],
    ),
    (
        &["ast"],
        &["NodeVisitor", "NodeTransformer"],
        &["visit_*", "generic_visit"],
    ),
    (
        &["threading", "multiprocessing"],
        &["Thread", "Timer", "Process"],
        &["run"],
    ),
    (
        &["cmd"],
        &["Cmd"],
        &[
            "do_*",
            "complete_*",
            "help_*",
            "emptyline",
            "default",
            "precmd",
            "postcmd",
            "preloop",
            "postloop",
            "parseline",
        ],
    ),
    (
        &["logging"],
        &["Handler", "StreamHandler", "FileHandler"],
        &["emit", "handleError"],
    ),
    (
        &["logging", "string"],
        &["Formatter"],
        &[
            "format",
            "formatTime",
            "formatException",
            "formatStack",
            "formatMessage",
            "get_value",
            "get_field",
            "format_field",
            "convert_field",
            "check_unused_args",
        ],
    ),
    (&["logging"], &["Filter"], &["filter"]),
    (&["logging"], &["LoggerAdapter"], &["process"]),
    (
        &["codecs"],
        &["BufferedIncrementalDecoder", "BufferedIncrementalEncoder"],
        &["_buffer_decode", "_buffer_encode"],
    ),
    (
        &["argparse"],
        &[
            "HelpFormatter",
            "RawDescriptionHelpFormatter",
            "RawTextHelpFormatter",
            "ArgumentDefaultsHelpFormatter",
        ],
        &[
            "_format_*",
            "_split_lines",
            "_fill_text",
            "_get_help_string",
            "_metavar_formatter",
        ],
    ),
    (
        &["argparse"],
        &["ArgumentParser"],
        &["error", "exit", "convert_arg_line_to_args"],
    ),
    (
        &["http.server"],
        &["BaseHTTPRequestHandler", "SimpleHTTPRequestHandler"],
        &[
            "do_*",
            "log_message",
            "log_request",
            "version_string",
            "end_headers",
        ],
    ),
    (
        &["socketserver"],
        &[
            "BaseRequestHandler",
            "StreamRequestHandler",
            "DatagramRequestHandler",
        ],
        &["setup", "handle", "finish"],
    ),
    (
        &["asyncio"],
        &[
            "Protocol",
            "DatagramProtocol",
            "SubprocessProtocol",
            "BufferedProtocol",
        ],
        &[
            "connection_made",
            "connection_lost",
            "data_received",
            "eof_received",
            "datagram_received",
            "error_received",
        ],
    ),
    (
        &["xml.sax"],
        &["ContentHandler"],
        &[
            "startElement",
            "endElement",
            "startElementNS",
            "endElementNS",
            "characters",
            "startDocument",
            "endDocument",
        ],
    ),
    (
        &["pickle"],
        &["Pickler", "Unpickler"],
        &[
            "persistent_id",
            "persistent_load",
            "find_class",
            "reducer_override",
        ],
    ),
];

/// The standard-library class that calls the method `owner`, if its class
/// descends from one that does.
pub(super) fn hook_base(owner: &PythonOwner) -> Option<&'static str> {
    if owner.owner_kind != Some(OwnerKind::Method) {
        return None;
    }
    let ancestors = owner.class_facts.ancestors.as_deref()?;
    HOOKS.iter().find_map(|(modules, bases, hooks)| {
        let hooked = hooks.iter().any(|hook| match hook.strip_suffix('*') {
            Some(start) => owner.name.len() > start.len() && owner.name.starts_with(start),
            None => owner.name == *hook,
        });
        if !hooked {
            return None;
        }
        bases
            .iter()
            .find(|base| {
                ancestors
                    .iter()
                    .any(|ancestor| comes_from(owner, ancestor, base, modules))
            })
            .copied()
    })
}

/// Whether the class spelled `ancestor` in the owner's file is `base` of one of
/// `modules`: imported from there by name, or read from that module.
fn comes_from(owner: &PythonOwner, ancestor: &str, base: &str, modules: &[&str]) -> bool {
    let within = |inner: &str, outer: &str| {
        inner == outer
            || inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    let mut by_name = owner
        .imports
        .iter()
        .filter(|import| import.alias == ancestor && !import.source_module.is_empty())
        .peekable();
    if by_name.peek().is_some() {
        return by_name.all(|import| {
            import.imported == base
                && modules
                    .iter()
                    .any(|module| within(&import.source_module, module))
        });
    }
    // `class E(json.JSONEncoder)`: the file imports the module, or its parent.
    ancestor == base
        && owner.imports.iter().any(|import| {
            let module = match import.source_module.as_str() {
                "" => import.imported.clone(),
                source => format!("{source}.{}", import.imported),
            };
            modules
                .iter()
                .any(|known| within(known, &module) || within(&module, known))
        })
}

/// The base class that calls the changed method, with a test that uses the
/// method's class, or reaches a function of its module that does.
pub(super) fn find_base_class_hook_witness<'a>(
    owner: &PythonOwner,
    owners: &'a [PythonOwner],
    tests: &[PythonTest],
) -> Option<(&'a str, PythonTransitiveWitness)> {
    let class = owner_class_name(owner)?;
    if let Some(base) = hook_base(owner)
        && let Some(witness) = use_witness(owner, class, owners, tests)
    {
        return Some((base, witness));
    }
    project_base::classes_run_by_a_base(owner, owners)
        .into_iter()
        .find_map(|(base, used)| Some((base, use_witness(used, &used.name, owners, tests)?)))
}

/// A test that uses `class` of the file of `owner`, or a function there that
/// uses it.
fn use_witness(
    owner: &PythonOwner,
    class: &str,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    class_use_witness(owner, class, tests).or_else(|| {
        let mut users: Vec<&PythonOwner> = owners
            .iter()
            .filter(|other| {
                other.file == owner.file
                    && owner_class_name(other) != Some(class)
                    && matches!(
                        other.owner_kind,
                        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
                    )
                    && [&other.module_callees, &other.value_refs]
                        .into_iter()
                        .flatten()
                        .any(|name| name == class)
            })
            .collect();
        users.sort_by(|left, right| left.qualified_name.cmp(&right.qualified_name));
        users
            .into_iter()
            .find_map(|user| enclosing_function_witness(user, owners, tests))
    })
}

/// The first test, by file and line, whose body, setup hook or fixture uses
/// the class under a name that comes from the owner's module.
fn class_use_witness(
    owner: &PythonOwner,
    class: &str,
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    let mut found: Vec<&PythonTest> = tests
        .iter()
        .filter(|test| {
            if super::super::test_activation::never_runs(test).is_some() {
                return false;
            }
            let mut locals = import_provenanced_class_locals(test, owner, class);
            locals.extend(owner_class_locals(test, owner, class));
            locals.iter().any(|local| names(&test.body_text, local))
                || !setup_constructed_receivers(test, &locals).is_empty()
                || test.fixture_defs.iter().any(|fixture| {
                    fixture.imports.iter().any(|import| {
                        import.imported == class
                            && import_source_module_matches_owner(import, owner, &fixture.file)
                            && names(&fixture.body_text, &import.alias)
                    })
                })
        })
        .collect();
    found.sort_by_key(|test| (&test.file, test.line, &test.name));
    let first = found.first()?;
    Some(PythonTransitiveWitness {
        test_name: first.name.clone(),
        test_file: first.file.clone(),
        test_line: first.line,
        entry_symbol: class.to_string(),
        other_test_count: found.len() - 1,
    })
}

/// Whether the code of `body` holds the dotted name `local` as a whole word.
fn names(body: &str, local: &str) -> bool {
    let word = |ch: char| ch == '_' || ch.is_alphanumeric();
    body.lines().any(|line| {
        let code = line.split(" #").next().unwrap_or_default();
        !code.trim_start().starts_with('#')
            && code.match_indices(local).any(|(at, _)| {
                !code[..at].ends_with(|ch| word(ch) || matches!(ch, '.' | '\'' | '"'))
                    && !code[at + local.len()..].starts_with(word)
            })
    })
}

#[cfg(test)]
mod tests;
