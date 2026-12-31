//! `ripr init --agents`: the user-facing agent instruction block.
//!
//! The block is a short look-once, break, write-test procedure with an explicit
//! done rule and stop rule. It is written into the instruction file each agent
//! already reads, inside a marked section, so a rerun is idempotent and the
//! user's own content outside the markers is never touched.

use super::init::{InitAction, InitTarget, path_is_occupied};
use crate::cli::commands_options::InitAgent;
use crate::cli::suggest::unknown_value;
use crate::domain::LanguageId;
use crate::output;
use std::path::{Path, PathBuf};

/// Project MCP file Cursor reads; same `mcpServers` shape as `.mcp.json`.
pub(super) const CURSOR_MCP_FILE: &str = ".cursor/mcp.json";

const CURSOR_RULE_FILE: &str = ".cursor/rules/ripr.mdc";

const BEGIN_PREFIX: &str = "<!-- ripr:agents:begin";
const BEGIN_LINE: &str = "<!-- ripr:agents:begin (written by `ripr init --agents`; `--force` refreshes this section, keep your own notes outside the markers) -->";
const END_LINE: &str = "<!-- ripr:agents:end -->";

/// The loop every language variant shares, before [`AgentLanguages`] fills in
/// the language label, the test command and the assertion advice.
///
/// It asks for one `ripr check` and never for a second: in the #21275 runs a
/// re-check loop cost time, every one of 60 loops ended `verify=refused`, and
/// the tests were no better. The break step is what found the missing tests.
const LOOP_TEXT: &str = r#"## ripr: static test-gap finder ({label}). Run it once after you change behavior.
ripr reads your diff and names changed lines whose tests it could not confirm. It never edits files and never
runs tests or mutants, so its report is a list of places to look, not a result.{preview}
Only edit tests; never change production code to clear a line.

1. LOOK   Save the change and run the existing tests on it first: a test that fails already notices it, so STOP and report that.
          Then run `ripr check --quiet --format agent --worktree --base <sha>` once. `<sha>` is the commit
          your change starts from (`git merge-base HEAD <default-branch>`); run `git add -N PATH` first for a new source file,
          never for ignored generated files. `verify=refused` is normal here, and `verify=complete` does not mean the tests are enough.
          Do not run it again to clear its lines. No lines, a `stop=` line, or exit 2 or 3 (read stderr): go on without it and say so.
2. LIST   From the diff and those lines, list what the change is meant to do: each new branch, boundary, early exit, removed guard, error and return value.
3. BREAK  In a throwaway copy, make one small plausible mistake at a time in the changed code (shift a boundary, drop a condition,
          a call or an early exit, swap a value) and run the nearest tests with {run}. Undo it before the next one.
4. WRITE  When every test still passes and the behavior really changed, that break is a gap. Write one focused test next to the related test,
          with exact expected values worked out from what the change is meant to do, not copied from a run. {advice}
          It must fail on the break and pass on the real code. Write nothing for a break that a test already notices.
          If the real code returns a value the change does not intend, or another test fails, STOP and report it; do not pin it.
5. DONE   Stop when each behavior on the list has a break that a test notices or a reason why none can, and run the whole suite once. Report the tests you added,
          any break you left alone with the reason, and that ripr's part is static evidence that does not establish runtime bug detection.

{repair}
Do not read target/ripr/pilot/*.json (2-4 MB).
MCP is optional and read-only; the CLI above is cheaper. Setup: ripr init --mcp (Codex: --agents codex --mcp)
"#;

const RUST_REPAIR: &str = "Optional guided repair of one Rust gap: commit the production change, `ripr repair <seam-id-or-probe-id> --root .` with an id the report prints, edit only the named test file, then `ripr continue`. If it refuses, go on by hand.";
const PREVIEW_REPAIR: &str = "`ripr repair` is Rust only. If the report prints a `ripr agent repair --gap-id ...` start, you may run that exact command; otherwise work by hand.";

/// Languages the written instructions cover. Every root gets the same loop; only
/// the label, the test command, the assertion advice and the repair line follow
/// the languages. An undetected root gets the Rust text.
///
/// A preview language counts only when it is both detected and enabled for
/// `ripr check`; a detected language that is not enabled is named in a note
/// instead, so the instructions never promise analysis that will not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AgentLanguages {
    pub(super) rust: bool,
    pub(super) python: bool,
    pub(super) typescript: bool,
    /// Python detected but not enabled.
    pub(super) python_not_enabled: bool,
    /// TypeScript/JavaScript detected but not enabled.
    pub(super) typescript_not_enabled: bool,
    /// Language detection stopped at its entry budget, so an undetected
    /// language cannot be treated as absent (#16387).
    pub(super) detection_partial: bool,
}

impl AgentLanguages {
    #[cfg(test)]
    pub(super) const RUST: Self = Self {
        rust: true,
        python: false,
        typescript: false,
        python_not_enabled: false,
        detection_partial: false,
        typescript_not_enabled: false,
    };

    /// Detect from the file markers `ripr check` uses, keeping the preview
    /// languages `enabled` (the effective `[languages].enabled`) turns on.
    /// Nothing covered means Rust, the primary language.
    ///
    /// The marker scan is shallow. When it finds no Rust but a nested Cargo
    /// manifest still makes `ripr check` analyze Rust
    /// ([`crate::domain::enablement_tip_nested_cargo`], for example
    /// `crates/core/Cargo.toml` with no root manifest), Rust is added to `found`
    /// when `[languages].enabled` names it (#21849). Stray `.rs` files without a
    /// crate manifest do not count. When it finds no Rust
    /// and `enabled` does not name `rust`, the enabled preview languages count
    /// as found too, so a repository `ripr init` enabled from its deeper source
    /// (#20301) is not given the Rust instructions. That branch trusts the written
    /// config: every enabled preview language is added, with no check that its
    /// source exists.
    pub(super) fn detect(root: &Path, enabled: &[LanguageId]) -> Self {
        let outcome = crate::config::language_detection::detect_languages_with_outcome(root);
        let mut found = outcome.languages;
        Self::supplement_found_languages(&mut found, root, enabled);
        let mut languages = Self::from_languages(&found, enabled);
        // A partial walk cannot prove a language absent (#16387): keep the
        // block's language choice, but disclose the incomplete scan instead
        // of silently writing instructions for the wrong language set.
        languages.detection_partial = outcome.partial;
        languages
    }

    fn supplement_found_languages(
        found: &mut Vec<LanguageId>,
        root: &Path,
        enabled: &[LanguageId],
    ) {
        if enabled.contains(&LanguageId::Rust)
            && !found.contains(&LanguageId::Rust)
            && crate::domain::enablement_tip_nested_cargo(root)
        {
            found.insert(0, LanguageId::Rust);
        }
        if !found.contains(&LanguageId::Rust) && !enabled.contains(&LanguageId::Rust) {
            found.extend_from_slice(enabled);
        }
    }

    fn from_languages(found: &[LanguageId], enabled: &[LanguageId]) -> Self {
        let python_found = found.contains(&LanguageId::Python);
        let typescript_found =
            found.contains(&LanguageId::TypeScript) || found.contains(&LanguageId::JavaScript);
        // The config's `javascript` alias parses to `TypeScript`.
        let python = python_found && enabled.contains(&LanguageId::Python);
        let typescript = typescript_found && enabled.contains(&LanguageId::TypeScript);
        let rust = found.contains(&LanguageId::Rust) || !(python || typescript);
        Self {
            rust,
            python,
            typescript,
            python_not_enabled: python_found && !python,
            detection_partial: false,
            typescript_not_enabled: typescript_found && !typescript,
        }
    }

    /// Note for detected languages `ripr check` will not analyze; empty when
    /// every detected language is enabled.
    fn not_enabled_note(self) -> String {
        let (label, entries) = match (self.python_not_enabled, self.typescript_not_enabled) {
            (false, false) => return String::new(),
            (true, true) => (
                "Python and TypeScript/JavaScript",
                "`python` and `typescript`",
            ),
            (true, false) => ("Python", "`python`"),
            (false, true) => ("TypeScript/JavaScript", "`typescript`"),
        };
        format!(
            "\n{label} files here are NOT analyzed: ripr.toml `[languages].enabled` lacks {entries}\n(or this ripr build has no support for them), so `ripr check` reports nothing for them.\nRun `ripr doctor` for the fix; do not treat them as covered.\n"
        )
    }

    fn preview_label(self) -> &'static str {
        match (self.python, self.typescript) {
            (true, true) => "Python and TypeScript/JavaScript",
            (true, false) => "Python",
            _ => "TypeScript/JavaScript",
        }
    }

    fn test_command(self) -> String {
        [
            (self.rust, "`cargo test <name>`"),
            (
                self.python,
                "`pytest -k <name>` (or `python -m unittest <module.Class.test_name>`)",
            ),
            (
                self.typescript,
                "`npx jest -t \"<name>\"` (or `npx vitest run -t \"<name>\"`)",
            ),
        ]
        .iter()
        .filter_map(|&(used, text)| used.then_some(text))
        .collect::<Vec<_>>()
        .join(" or ")
    }

    fn assertion_advice(self) -> String {
        [
            (self.rust, "Rust: `assert_eq!`, not `.is_some()` or `.is_empty()`."),
            (
                self.python,
                "Python: `assert result == expected` or `self.assertEqual`, not bare `assert result` or `is not None`.",
            ),
            (
                self.typescript,
                "TypeScript: `toBe` or `toEqual`, not `toBeTruthy()` or `toBeDefined()`.",
            ),
        ]
        .iter()
        .filter_map(|&(used, text)| used.then_some(text))
        .collect::<Vec<_>>()
        .join(" ")
    }

    /// The instruction text written between the markers.
    pub(super) fn block(self) -> String {
        format!(
            "{}{}{}",
            self.language_block(),
            self.not_enabled_note(),
            self.detection_partial_note()
        )
    }

    /// Disclosure when the detection walk stopped at its entry budget, so
    /// the written language set may be incomplete (#16387).
    fn detection_partial_note(self) -> String {
        if !self.detection_partial {
            return String::new();
        }
        "\nNote: language detection stopped at its entry budget on this root, so a language \
         present only in unscanned directories may be missing above. Pin the set with \
         `[languages] enabled` in ripr.toml, or run `ripr init --agents` from the subproject root.\n"
            .to_string()
    }

    fn language_block(self) -> String {
        let preview = self.python || self.typescript;
        let label = match (self.rust, preview) {
            (true, true) => format!("Rust; {} preview", self.preview_label()),
            (true, false) => "Rust".to_string(),
            _ => format!("{}, preview", self.preview_label()),
        };
        let note = if preview {
            format!(
                "\n{} support is a preview, so its results are advisory.",
                self.preview_label()
            )
        } else {
            String::new()
        };
        let repair = if self.rust {
            RUST_REPAIR
        } else {
            PREVIEW_REPAIR
        };
        LOOP_TEXT
            .replace("{label}", &label)
            .replace("{preview}", &note)
            .replace("{run}", &self.test_command())
            .replace("{advice}", &self.assertion_advice())
            .replace("{repair}", repair)
    }

    /// Cursor rule front matter: globs and description follow the languages.
    fn cursor_frontmatter(self) -> String {
        let mut globs: Vec<&str> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        if self.rust {
            globs.push("\"**/*.rs\"");
            names.push("Rust");
        }
        if self.python {
            globs.push("\"**/*.py\"");
            names.push("Python");
        }
        if self.typescript {
            globs.extend([
                "\"**/*.ts\"",
                "\"**/*.tsx\"",
                "\"**/*.mts\"",
                "\"**/*.cts\"",
                "\"**/*.js\"",
                "\"**/*.jsx\"",
                "\"**/*.mjs\"",
                "\"**/*.cjs\"",
            ]);
            names.push("TypeScript");
        }
        format!(
            "---\ndescription: ripr static test-gap finder; run it after changing {} behavior\nalwaysApply: false\nglobs: [{}]\n---\n",
            names.join("/"),
            globs.join(", ")
        )
    }

    /// Byte length of front matter at the start of `text` that ripr itself
    /// wrote for some language set, `None` otherwise. Only an exact match of a
    /// generated shape counts, so user-authored front matter is never touched.
    fn generated_cursor_frontmatter_len(text: &str) -> Option<usize> {
        (1u8..8)
            .map(|bits| Self {
                rust: bits & 1 != 0,
                python: bits & 2 != 0,
                typescript: bits & 4 != 0,
                python_not_enabled: false,
                detection_partial: false,
                typescript_not_enabled: false,
            })
            .map(Self::cursor_frontmatter)
            .find(|front| text.starts_with(front.as_str()))
            .map(|front| front.len())
    }
}

/// File each agent reads, relative to the init root.
pub(super) fn instruction_file(agent: InitAgent) -> &'static str {
    match agent {
        InitAgent::Claude => "CLAUDE.md",
        InitAgent::Codex => "AGENTS.md",
        InitAgent::Cursor => CURSOR_RULE_FILE,
    }
}

pub(super) fn wants_cursor(agents: &[InitAgent]) -> bool {
    agents.contains(&InitAgent::Cursor)
}

pub(super) fn wants_codex(agents: &[InitAgent]) -> bool {
    agents.contains(&InitAgent::Codex)
}

/// True for a path `--agents` may have written, used for the follow-up note.
pub(super) fn is_instruction_file(path: &Path) -> bool {
    [InitAgent::Claude, InitAgent::Codex, InitAgent::Cursor]
        .iter()
        .any(|agent| path.ends_with(instruction_file(*agent)))
}

/// Parse one `--agents` value; `all` expands to every target. Repeats merge
/// without duplicates, keeping request order.
pub(super) fn parse_agents(value: &str, agents: &mut Vec<InitAgent>) -> Result<(), String> {
    let requested: &[InitAgent] = match value {
        "claude" => &[InitAgent::Claude],
        "codex" => &[InitAgent::Codex],
        "cursor" => &[InitAgent::Cursor],
        "all" => &[InitAgent::Claude, InitAgent::Codex, InitAgent::Cursor],
        _ => {
            return Err(unknown_value(
                "init --agents target",
                value,
                &["claude", "codex", "cursor", "all"],
            ));
        }
    };
    for agent in requested {
        if !agents.contains(agent) {
            agents.push(*agent);
        }
    }
    Ok(())
}

fn marked_section(languages: AgentLanguages) -> String {
    format!("{BEGIN_LINE}\n{}{END_LINE}\n", languages.block())
}

/// Byte range of an existing marked section, `None` when there is none.
/// A begin marker without a later end marker fails closed: replacing from an
/// unterminated marker could delete the user's content.
///
/// Markers count only as whole lines (the begin line starts with the prefix, the
/// end line is exactly the end marker), so prose that merely mentions a marker
/// is user text. Exactly one begin line followed by exactly one end line is a
/// managed section; zero of both is none; every other layout (repeated, nested,
/// reversed, orphan end) fails closed, because replacing across it could delete
/// the user's content between or after the markers.
fn find_section(text: &str, shown: &str) -> Result<Option<(usize, usize)>, String> {
    let mut begins = Vec::new();
    let mut ends = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare.starts_with(BEGIN_PREFIX) {
            begins.push(offset);
        } else if bare == END_LINE {
            ends.push(offset + line.len());
        }
        offset += line.len();
    }
    match (begins.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([start], [end]) if start < end => Ok(Some((*start, *end))),
        ([_], []) => Err(format!(
            "existing {shown} has a ripr section start marker without its end marker; fix or remove the marker, nothing was written"
        )),
        _ => Err(format!(
            "existing {shown} has repeated, nested, reversed or unpaired ripr section markers; leave exactly one begin and one end marker line, or remove them, nothing was written"
        )),
    }
}

/// Plan one agent instruction file: create it, append the marked section to
/// the user's file, refresh the section with `--force`, or leave it alone.
pub(super) fn plan_agent_target(
    agent: InitAgent,
    path: PathBuf,
    force: bool,
    languages: AgentLanguages,
) -> Result<InitTarget, String> {
    let shown = output::path::human_path(&path);
    let section = marked_section(languages);
    if !path_is_occupied(&path)? {
        let mut body = String::new();
        if agent == InitAgent::Cursor {
            body.push_str(&languages.cursor_frontmatter());
        }
        body.push_str(&section);
        return Ok(InitTarget {
            path,
            action: InitAction::Create,
            body,
        });
    }
    // The atomic write swaps the directory entry, which would replace a
    // symlinked (shared or dotfiles-managed) file with a plain copy.
    if std::fs::symlink_metadata(&path)
        .map_err(|err| {
            format!("cannot inspect {shown}: {err}; check permissions on that path, then rerun")
        })?
        .file_type()
        .is_symlink()
    {
        return Err(format!(
            "existing {shown} is a symlink; add the ripr section to its target by hand (`ripr init --agents {} --dry-run` prints it), nothing was written",
            agent_name(agent)
        ));
    }
    if !path.is_file() {
        return Err(format!(
            "existing {shown} is not a regular file; remove it or pass another --root, nothing was written"
        ));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|err| format!("cannot read existing {shown}: {err}; fix its permissions or encoding, or remove it, nothing was written"))?;
    match find_section(&text, &shown)? {
        Some((start, end)) => {
            let mut body = format!("{}{}{}", &text[..start], section, &text[end..]);
            // A refresh also brings ripr's own Cursor front matter (its globs)
            // up to the current languages; anything else before the section
            // is the user's and stays as written.
            if agent == InitAgent::Cursor
                && let Some(len) = AgentLanguages::generated_cursor_frontmatter_len(&body)
                && len <= start
            {
                body.replace_range(..len, &languages.cursor_frontmatter());
            }
            if body == text || !force {
                return Ok(InitTarget {
                    path,
                    action: InitAction::LeaveUnchanged,
                    body: text,
                });
            }
            Ok(InitTarget {
                path,
                action: InitAction::Update,
                body,
            })
        }
        None => {
            let mut body = text;
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(&section);
            Ok(InitTarget {
                path,
                action: InitAction::Update,
                body,
            })
        }
    }
}

fn agent_name(agent: InitAgent) -> &'static str {
    match agent {
        InitAgent::Claude => "claude",
        InitAgent::Codex => "codex",
        InitAgent::Cursor => "cursor",
    }
}

#[cfg(test)]
#[path = "init_agents_tests.rs"]
mod tests;
