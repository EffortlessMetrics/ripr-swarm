//! Dispatch for `ripr completions`.
//!
//! CLI adapter only: command names come from the governed command catalog
//! (`crate::cli::command_catalog`) and per-command flags and closed enum values
//! come from `crate::cli::help_flags::flags_for`, so completions stay in sync
//! with `--help` without a second list to maintain.

use std::collections::{BTreeMap, BTreeSet};

use crate::accepted_value::edit_distance;
use crate::cli::command_catalog::{
    CommandCatalogEntry, CommandClass, CommandRelation, DiscoveryPosture, catalog,
};
use crate::cli::help;
use crate::cli::help_flags::{self, FlagJson};
use crate::cli::help_leaf;
use crate::cli::suggest::unknown_argument;

const SHELLS: &[&str] = &["bash", "zsh", "fish", "powershell"];
const GLOBAL_FLAGS: &[&str] = &["--help", "--verbose", "-h", "-v"];

type CommandTree = BTreeMap<&'static str, BTreeSet<&'static str>>;

struct CommandFlags {
    flags: BTreeSet<String>,
    enum_values: BTreeMap<String, Vec<String>>,
}

struct CompletionModel {
    tree: CommandTree,
    flags_by_path: BTreeMap<&'static str, CommandFlags>,
}

pub(in crate::cli) fn completions(args: &[String]) -> Result<(), String> {
    let mut shell: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                help::print_completions_help();
                return Ok(());
            }
            flag if flag == "--shell" || flag.starts_with("--shell=") => {
                let message = "completions takes the shell as a positional argument, not --shell; run `ripr completions bash` (or zsh, fish, powershell)".to_string();
                // Keep the typed refusal for a JSON request, as the generic
                // unknown-argument path did before this message (#15259).
                crate::cli::usage_refusal::note_unknown_argument(
                    "--shell",
                    &message,
                    &crate::cli::suggest::help_pointer("completions"),
                );
                return Err(message);
            }
            other if other.starts_with('-') => return Err(unknown_argument("completions", other)),
            other => {
                if shell.is_some() {
                    return Err(
                        "completions takes one shell name. Run `ripr completions --help`."
                            .to_string(),
                    );
                }
                shell = Some(other);
            }
        }
    }
    let Some(shell) = shell else {
        return Err(format!(
            "completions needs a shell name: {}. Run `ripr completions --help`.",
            SHELLS.join(", ")
        ));
    };
    if !SHELLS.contains(&shell) {
        return Err(unknown_shell(shell));
    }
    print!("{}", render(shell, catalog()));
    Ok(())
}

/// Common spellings of a supported shell that the generator does not take
/// directly.
const SHELL_ALIASES: &[(&str, &str)] = &[("pwsh", "powershell"), ("ps", "powershell")];

/// A near-miss shell suggestion only when one edit away; the wider flag/value
/// budget turned `pwsh` into `bash` and `sh` into `zsh` (#15259).
fn unknown_shell(shell: &str) -> String {
    let alias = SHELL_ALIASES
        .iter()
        .find(|(from, _)| shell.eq_ignore_ascii_case(from))
        .map(|(_, to)| *to);
    let near = || {
        SHELLS
            .iter()
            .copied()
            .find(|candidate| shell.chars().count() >= 3 && edit_distance(shell, candidate) <= 1)
    };
    let accepted = SHELLS.join(", ");
    let message = match alias.or_else(near) {
        Some(suggestion) => format!(
            "unknown completions shell {shell:?}. Did you mean `{suggestion}`? Accepted: {accepted}."
        ),
        None => format!("unknown completions shell {shell:?}. Accepted: {accepted}."),
    };
    crate::cli::usage_refusal::note_unknown_value(shell, &message, None);
    message
}

/// Top-level names and their subcommands, from ordinary public catalog rows.
fn command_tree(entries: &[CommandCatalogEntry]) -> CommandTree {
    let mut tree = CommandTree::new();
    for entry in entries {
        if entry.class != CommandClass::Public
            || entry.discovery != DiscoveryPosture::OrdinaryPublic
            || !matches!(entry.relation, CommandRelation::Canonical)
        {
            continue;
        }
        let mut parts = entry.path.split(' ');
        let Some(top) = parts.next() else { continue };
        let subs = tree.entry(top).or_default();
        if let Some(sub) = parts.next() {
            subs.insert(sub);
        }
    }
    tree
}

fn catalog_flags_for(path: &str) -> Vec<FlagJson> {
    let leaf = help_leaf::leaf_help(path);
    let body = help::help_text_for(path);
    match (leaf.as_deref(), body) {
        (Some(scoped), _) => help_flags::flags_for(path, scoped),
        (None, Some(text)) => help_flags::flags_for(path, text),
        (None, None) => Vec::new(),
    }
}

fn build_model(
    entries: &[CommandCatalogEntry],
    flags_lookup: impl Fn(&str) -> Vec<FlagJson>,
) -> CompletionModel {
    let tree = command_tree(entries);
    let mut flags_by_path: BTreeMap<&'static str, CommandFlags> = BTreeMap::new();
    for entry in entries {
        if entry.class != CommandClass::Public
            || entry.discovery != DiscoveryPosture::OrdinaryPublic
            || !matches!(entry.relation, CommandRelation::Canonical)
        {
            continue;
        }
        let record = flags_by_path
            .entry(entry.path)
            .or_insert_with(|| CommandFlags {
                flags: GLOBAL_FLAGS
                    .iter()
                    .map(|flag| (*flag).to_string())
                    .collect(),
                enum_values: BTreeMap::new(),
            });
        for flag in flags_lookup(entry.path) {
            record.flags.insert(flag.name.clone());
            if !flag.values.is_empty() {
                record.enum_values.insert(flag.name, flag.values);
            }
        }
    }
    CompletionModel {
        tree,
        flags_by_path,
    }
}

fn render(shell: &str, entries: &[CommandCatalogEntry]) -> String {
    render_with_flags(shell, entries, catalog_flags_for)
}

fn render_with_flags(
    shell: &str,
    entries: &[CommandCatalogEntry],
    flags_lookup: impl Fn(&str) -> Vec<FlagJson>,
) -> String {
    let model = build_model(entries, flags_lookup);
    match shell {
        "bash" => render_bash(&model),
        "zsh" => render_zsh(&model),
        "fish" => render_fish(&model),
        _ => render_powershell(&model),
    }
}

fn spaced<'a>(items: impl IntoIterator<Item = &'a &'static str>) -> String {
    items.into_iter().copied().collect::<Vec<_>>().join(" ")
}

fn spaced_strings<'a>(items: impl IntoIterator<Item = &'a String>) -> String {
    items
        .into_iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

fn quoted<'a>(items: impl IntoIterator<Item = &'a &'static str>) -> String {
    items
        .into_iter()
        .map(|item| format!("'{item}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn quoted_strings<'a>(items: impl IntoIterator<Item = &'a String>) -> String {
    items
        .into_iter()
        .map(|item| format!("'{item}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn with_subs(tree: &CommandTree) -> impl Iterator<Item = (&&'static str, &BTreeSet<&'static str>)> {
    tree.iter().filter(|(_, subs)| !subs.is_empty())
}

fn sub_parents(tree: &CommandTree) -> Vec<&'static str> {
    with_subs(tree).map(|(top, _)| *top).collect()
}

fn all_enum_entries(model: &CompletionModel) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for (path, cf) in &model.flags_by_path {
        for (flag, values) in &cf.enum_values {
            rows.push((format!("{path}:{flag}"), spaced_strings(values)));
        }
    }
    rows
}

fn render_bash(model: &CompletionModel) -> String {
    let global = GLOBAL_FLAGS.join(" ");
    let mut out = String::from(
        "# bash completion for ripr. Load it with: source <(ripr completions bash)\n_ripr() {\n    local cur=\"${COMP_WORDS[COMP_CWORD]}\"\n    local prev=\"${COMP_WORDS[COMP_CWORD-1]}\"\n",
    );
    out.push_str(&format!(
        "    if [ \"$COMP_CWORD\" -eq 1 ]; then\n        if [[ \"$cur\" == -* ]]; then\n            COMPREPLY=( $(compgen -W \"{global}\" -- \"$cur\") )\n        else\n            COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") )\n        fi\n        return\n    fi\n",
        spaced(model.tree.keys())
    ));
    out.push_str("    local cmd=\"${COMP_WORDS[1]}\"\n    local sub=\"\"\n");
    let parents = sub_parents(&model.tree);
    if !parents.is_empty() {
        out.push_str(&format!(
            "    if [ \"$COMP_CWORD\" -ge 3 ] && [[ \"${{COMP_WORDS[2]}}\" != -* ]]; then\n        case \"$cmd\" in\n            {}) sub=\"${{COMP_WORDS[2]}}\" ;;\n        esac\n    fi\n",
            parents.join("|")
        ));
        out.push_str(
            "    if [ \"$COMP_CWORD\" -eq 2 ] && [[ \"$cur\" != -* ]]; then\n        case \"$cmd\" in\n",
        );
        for (top, subs) in with_subs(&model.tree) {
            out.push_str(&format!(
                "            {top}) COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ; return ;;\n",
                spaced(subs)
            ));
        }
        out.push_str("        esac\n    fi\n");
    }
    out.push_str(
        "    local path=\"$cmd\"\n    if [ -n \"$sub\" ]; then\n        path=\"$cmd $sub\"\n    fi\n",
    );
    let enums = all_enum_entries(model);
    if !enums.is_empty() {
        out.push_str("    case \"$path:$prev\" in\n");
        for (key, values) in enums {
            out.push_str(&format!(
                "        \"{key}\") COMPREPLY=( $(compgen -W \"{values}\" -- \"$cur\") ) ; return ;;\n"
            ));
        }
        out.push_str("    esac\n");
    }
    out.push_str("    if [[ \"$cur\" == -* ]]; then\n        case \"$path\" in\n");
    for (path, cf) in &model.flags_by_path {
        out.push_str(&format!(
            "            \"{path}\") COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ;;\n",
            spaced_strings(&cf.flags)
        ));
    }
    out.push_str("        esac\n    fi\n}\ncomplete -F _ripr ripr\n");
    out
}

fn render_zsh(model: &CompletionModel) -> String {
    let global = GLOBAL_FLAGS.join(" ");
    let mut out = String::from(
        "#compdef ripr\n# zsh completion for ripr. Load it with: source <(ripr completions zsh)\n_ripr() {\n    local cur=\"${words[CURRENT]}\"\n    local prev=\"${words[CURRENT-1]}\"\n",
    );
    out.push_str(&format!(
        "    if (( CURRENT == 2 )); then\n        if [[ \"$cur\" == -* ]]; then\n            compadd -- {global}\n        else\n            compadd -- {}\n        fi\n        return\n    fi\n",
        spaced(model.tree.keys())
    ));
    out.push_str("    local cmd=\"${words[2]}\"\n    local sub=\"\"\n");
    let parents = sub_parents(&model.tree);
    if !parents.is_empty() {
        out.push_str(&format!(
            "    if (( CURRENT >= 4 )) && [[ \"${{words[3]}}\" != -* ]]; then\n        case \"$cmd\" in\n            {}) sub=\"${{words[3]}}\" ;;\n        esac\n    fi\n",
            parents.join("|")
        ));
        out.push_str(
            "    if (( CURRENT == 3 )) && [[ \"$cur\" != -* ]]; then\n        case \"$cmd\" in\n",
        );
        for (top, subs) in with_subs(&model.tree) {
            out.push_str(&format!(
                "            {top}) compadd -- {} ; return ;;\n",
                spaced(subs)
            ));
        }
        out.push_str("        esac\n    fi\n");
    }
    out.push_str(
        "    local path=\"$cmd\"\n    if [[ -n \"$sub\" ]]; then\n        path=\"$cmd $sub\"\n    fi\n",
    );
    let enums = all_enum_entries(model);
    if !enums.is_empty() {
        out.push_str("    case \"$path:$prev\" in\n");
        for (key, values) in enums {
            out.push_str(&format!(
                "        \"{key}\") compadd -- {values} ; return ;;\n"
            ));
        }
        out.push_str("    esac\n");
    }
    out.push_str("    if [[ \"$cur\" == -* ]]; then\n        case \"$path\" in\n");
    for (path, cf) in &model.flags_by_path {
        out.push_str(&format!(
            "            \"{path}\") compadd -- {} ;;\n",
            spaced_strings(&cf.flags)
        ));
    }
    out.push_str(
        "        esac\n    fi\n}\nif [ \"$funcstack[1]\" = \"_ripr\" ]; then\n    _ripr \"$@\"\nelse\n    compdef _ripr ripr\nfi\n",
    );
    out
}

fn fish_condition_for_path(path: &str, has_subs: bool) -> String {
    let mut parts = path.split(' ');
    let top = parts.next().unwrap_or(path);
    match parts.next() {
        Some(sub) => format!(
            "test (count (commandline -opc)) -ge 3; and contains -- {top} (commandline -opc)[2]; and contains -- {sub} (commandline -opc)[3]"
        ),
        None if has_subs => format!(
            "test (count (commandline -opc)) -eq 2; and contains -- {top} (commandline -opc)[2]"
        ),
        None => format!(
            "test (count (commandline -opc)) -ge 2; and contains -- {top} (commandline -opc)[2]"
        ),
    }
}

fn render_fish(model: &CompletionModel) -> String {
    let mut out =
        String::from("# fish completion for ripr. Load it with: ripr completions fish | source\n");
    out.push_str(&format!(
        "complete -c ripr -f -n '__fish_use_subcommand' -a '{}'\n",
        spaced(model.tree.keys())
    ));
    out.push_str("complete -c ripr -f -n '__fish_use_subcommand' -s h -l help\n");
    out.push_str("complete -c ripr -f -n '__fish_use_subcommand' -s v -l verbose\n");
    for (top, subs) in with_subs(&model.tree) {
        out.push_str(&format!(
            "complete -c ripr -f -n 'test (count (commandline -opc)) -eq 2; and contains -- {top} (commandline -opc)[2]' -a '{}'\n",
            spaced(subs)
        ));
    }
    for (path, cf) in &model.flags_by_path {
        let has_subs = model.tree.get(path).is_some_and(|subs| !subs.is_empty());
        let cond = fish_condition_for_path(path, has_subs);
        out.push_str(&format!("complete -c ripr -f -n '{cond}' -s h -l help\n"));
        out.push_str(&format!(
            "complete -c ripr -f -n '{cond}' -s v -l verbose\n"
        ));
        for flag in &cf.flags {
            if matches!(flag.as_str(), "--help" | "--verbose" | "-h" | "-v") {
                continue;
            }
            let Some(long) = flag.strip_prefix("--") else {
                continue;
            };
            if let Some(values) = cf.enum_values.get(flag) {
                out.push_str(&format!(
                    "complete -c ripr -f -n '{cond}' -l {long} -r -a '{}'\n",
                    spaced_strings(values)
                ));
            } else {
                out.push_str(&format!("complete -c ripr -f -n '{cond}' -l {long}\n"));
            }
        }
    }
    out
}

fn render_powershell(model: &CompletionModel) -> String {
    let mut out = String::from(
        "# PowerShell completion for ripr. Load it with: ripr completions powershell | Out-String | Invoke-Expression\n",
    );
    out.push_str("Register-ArgumentCompleter -Native -CommandName ripr -ScriptBlock {\n");
    out.push_str("    param($wordToComplete, $commandAst, $cursorPosition)\n");
    out.push_str(
        "    $parts = @($commandAst.CommandElements | ForEach-Object { $_.ToString() })\n",
    );
    out.push_str(
        "    $done = $parts.Count - 1\n    if ($wordToComplete -ne '') { $done = $done - 1 }\n",
    );
    out.push_str("    $prev = if ($done -ge 1) { $parts[$done] } else { '' }\n");
    out.push_str("    $choices = @()\n");
    out.push_str(&format!(
        "    if ($done -eq 0) {{\n        if ($wordToComplete -like '-*') {{ $choices = @({}) }}\n        else {{ $choices = @({}) }}\n    }} else {{\n",
        quoted(GLOBAL_FLAGS),
        quoted(model.tree.keys())
    ));
    out.push_str("        $cmd = $parts[1]\n        $sub = ''\n");
    let parents = sub_parents(&model.tree);
    if !parents.is_empty() {
        out.push_str(&format!(
            "        if ($done -ge 2 -and $parts[2] -notlike '-*' -and $cmd -in @({})) {{ $sub = $parts[2] }}\n",
            quoted(&parents)
        ));
    }
    out.push_str(
        "        $path = if ($sub -ne '') { \"$cmd $sub\" } else { $cmd }\n        $enumKey = \"${path}:${prev}\"\n",
    );
    out.push_str("        $enums = @{\n");
    for (path, cf) in &model.flags_by_path {
        for (flag, values) in &cf.enum_values {
            out.push_str(&format!(
                "            '{path}:{flag}' = @({})\n",
                quoted_strings(values)
            ));
        }
    }
    out.push_str("        }\n        $flags = @{\n");
    for (path, cf) in &model.flags_by_path {
        out.push_str(&format!(
            "            '{path}' = @({})\n",
            quoted_strings(&cf.flags)
        ));
    }
    out.push_str("        }\n");
    out.push_str(
        "        if ($enums.ContainsKey($enumKey)) {\n            $choices = $enums[$enumKey]\n        } elseif ($wordToComplete -like '-*') {\n            if ($flags.ContainsKey($path)) { $choices = $flags[$path] }\n        }",
    );
    if !parents.is_empty() {
        out.push_str(" elseif ($done -eq 1) {\n            switch ($cmd) {\n");
        for (top, subs) in with_subs(&model.tree) {
            out.push_str(&format!(
                "                '{top}' {{ $choices = @({}) }}\n",
                quoted(subs)
            ));
        }
        out.push_str("            }\n        }");
    }
    out.push_str("\n    }\n");
    out.push_str(
        "    $choices | Where-Object { $_ -like \"$wordToComplete*\" } | ForEach-Object {\n        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)\n    }\n}\n",
    );
    out
}

#[cfg(test)]
#[path = "completions_tests.rs"]
mod tests;
