//! `ripr init --agents`: the user-facing agent instruction block.
//!
//! The block is a short find-gap, write-test, verify loop with an explicit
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

/// The instruction block. `docs/AGENT_QUICKSTART.md` carries the identical
/// text; a unit test keeps the two equal.
pub(super) const AGENT_BLOCK: &str = r#"## ripr: static test-gap finder (Rust). Run it after you change behavior.
ripr reads your diff and says which changed lines no test appears to check. It never runs
tests or mutants; "exposed" is static evidence only. It does not edit files.

Before you start: save the source change; steps 1-5 read it uncommitted. Commit it only for guided repair.
Only edit tests; never change production code to make a gap go away. Resolve the intended base
to a commit once (`git rev-parse <branch>`) and pass `--worktree` with that fixed `--base <sha>`
to every check; untracked files are invisible until `git add -N PATH`; `/target/` in .gitignore. Run `cargo test` on the change first: a test that fails already notices it, so STOP and report that instead of writing one.

Write the tests for your change first, then use this loop (2 `ripr check` runs in total is normal, 3 is the limit):
1. FIND    `ripr check --quiet --format agent --worktree --base <sha>`.
           Read gap, test and next lines. Exit 0 can still mean gaps; 2/3 = stop (read stderr).
           `unconfirmed_gaps=` rows are gaps too (advisory). `unanalyzed=`: `git add -N` a file only if your change needs it. Never force-add ignored generated files.
2. DETAIL  Optional, most gaps do not need it. Skip when `missing=` is one code value (`missing=total == 100`): not `-`, a sentence, `…` or `(+N more)`.
           Otherwise follow the printed `ripr explain ...` with its selector and scope. Add `--format agent`
           only if no `--format` is present; for `--from` plus `--suppression-policy`, keep it as printed.
           Under `open=`, follow a printed `next=ripr context ...` as-is (JSON); skip it after `done=` or `stop=`. Optional: `ripr agent stub --at FILE:LINE --kind KIND [--write]`.
3. WRITE   One focused test next to the related test, pinning what the change is meant to do (from the task or the diff's purpose,
           not copied from a run): assert_eq! on exact values for every changed field, branch and boundary (below, equal, above). Not `.is_some()`, `.is_empty()`, `<=`, or only whole-struct equality.
4. VERIFY  `cargo test <your_test_name>` must pass; run the full `cargo test` once too. If the code returns a value the change
           does not intend, or another test fails, STOP and report it (the change may be unintended; do not pin it).
           Then run `ripr check --quiet --format agent` once more with the same root, `--base` and `--worktree` on the saved source
           (new files need `git add -N PATH`); check its exit status before reading it, and change no inputs before DONE.
5. DONE    Use that same report; require exit 0 and its last line `verify=complete|...` or
           `verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`).
           `verify=refused` with gap rows (`gaps=` or `unconfirmed_gaps=` above 0): return to WRITE with this report as your FIND; if inputs change, repeat VERIFY before DONE.
           `verify=refused` with no gap row, a missing `verify=` line, or a cut-off report means STOP; `done=` or an empty gap list alone is never enough.
           Report tests and static result; this does not establish runtime bug detection.

STOP and report instead of looping when:
- the outcome names empty scope, no changed behavior, partial analysis, unsupported input or failed analysis;
- verify is refused with no gap row: only `limits=` remain (analyzer limits; rows without `missing=` are limits, not gaps); report them and any `stop=` advice as unproven;
- the same gap remains after one more exact-assert test, or after your third `ripr check` (maybe an equivalent change, e.g. `>` vs `>=` with equal results); or `ripr check` exits 2 or 3.

Optional guided repair (Rust seams ripr can bind to one test file; commit the production change first, as above — tests stay editable):
  `ripr repair <seam-id-or-probe-id> --root .` -> edit only the named test file -> `ripr continue`
  If it refuses (exit 2 or 3), fall back to steps 3-5. `ripr status --root .` resumes an attempt.

Do not read target/ripr/pilot/*.json (2-4 MB).
MCP is optional and read-only; the CLI above is cheaper. Setup: ripr init --mcp (Codex: --agents codex --mcp)
"#;

/// Languages the written instructions cover. A Rust-only (or undetected) root
/// keeps the Rust text byte for byte; Python and TypeScript/JavaScript get the
/// verify command and assertion advice that fit them.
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

    fn verify_command(self) -> &'static str {
        match (self.python, self.typescript) {
            (true, true) => {
                "your test runner on the new test (Python: `pytest -k <name>` or `python -m unittest <module.Class.test_name>`; TypeScript: `npx jest -t \"<name>\"` or `npx vitest run -t \"<name>\"`)"
            }
            (true, false) => {
                "`pytest -k <your_test_name>` (or `python -m unittest <module.Class.test_name>`)"
            }
            _ => "`npx jest -t \"<name>\"` (or `npx vitest run -t \"<name>\"`)",
        }
    }

    fn assertion_advice(self) -> &'static str {
        match (self.python, self.typescript) {
            (true, true) => {
                "Python: `assert result == expected` or `self.assertEqual`, not bare\n           `assert result`, `is not None` or `len(x) > 0`. TypeScript: `toBe` / `toEqual` on\n           exact values, not `toBeTruthy()` or `toBeDefined()`."
            }
            (true, false) => {
                "Use `assert result == expected` (or `self.assertEqual`)\n           on exact values, not bare `assert result`, `is not None` or `len(x) > 0`."
            }
            _ => {
                "Use `toBe` / `toEqual` on exact values, not `toBeTruthy()`,\n           `toBeDefined()` or `not.toThrow()` alone."
            }
        }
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
        if !preview {
            return AGENT_BLOCK.to_string();
        }
        if self.rust {
            return format!(
                "{AGENT_BLOCK}\nPython/TypeScript files here are a preview and their results are advisory: steps 1, 2\nand 5 are the same, but `ripr repair` and `ripr agent stub` are Rust only. Before\nthe loop, run the Python/TypeScript tests on the change too: a test that fails already\nnotices it, so STOP and report that instead of writing one. Write the test by hand next\nto the related test with exact values, and verify it with {}.\n",
                self.verify_command()
            );
        }
        format!(
            r#"## ripr: static test-gap finder ({label}, preview). Run it after you change behavior.
ripr reads your diff and says which changed lines no test appears to check. It never runs
tests; "exposed" is static evidence only. It does not edit files. {label} support is a
preview, so results are advisory.

Before you start: save the source change in the worktree; steps 1-5 read it uncommitted.
Only edit tests. Never change production code to make a gap go away.
Keep the same --base and source options for every check below: resolve the intended base to a
commit once (`git rev-parse <branch>`), then pass `--worktree` with that fixed `--base <sha>` to
every check, so each run reads the same saved source against the same base. Untracked files are
invisible to the analysis until `git add -N PATH` records intent-to-add for them.
Run the project's tests on the change first: a test that fails already notices it, so STOP and
report that instead of writing one.

Write the tests for your change first, then use this loop (2 `ripr check` runs in total is normal, 3 is the limit):
1. FIND    `ripr check --quiet --format agent --worktree --base <sha>`.
           Read gap, test and next lines. Exit 0 can still mean gaps; 2/3 = stop (read stderr).
           An `open=`, `stop=` or `done=` line saying preview evidence is advisory is expected.
           `unconfirmed_gaps=` rows are gaps too (advisory). `unanalyzed=`: `git add -N` a file only if your change needs it. Never force-add ignored generated files.
2. DETAIL  Optional, most gaps do not need it. Skip when `missing=` is one code value (`missing=total == 100`): not `-`, a sentence, `…` or `(+N more)`.
           Otherwise follow the printed `ripr explain ...` command as printed, then the
           `ripr context ...` it names, if any (JSON).
3. WRITE   One focused test next to the related test. Pin what the change is meant to do: the new
           value, worked out from the task or the diff's purpose, not copied from a run (an input
           whose behavior did not change keeps its value). Assert exact values: every
           changed field, branch and boundary (below, equal, above). {advice}
4. VERIFY  Run {verify}; it must pass. Run the whole suite once too. If the code
           returns a value the change does not intend, or another test now fails,
           the change may be unintended: STOP and report it, do not pin it.
           Then run `ripr check --quiet --format agent` once with the same root, `--base` and `--worktree` on the saved source (new files need `git add -N PATH`). The new test must
           be in the analyzed source, which the saved `--worktree` source is. Check that
           run's exit status before reading it; do not change inputs before DONE.
5. DONE    Use that same report; require exit 0 and its last line `verify=complete|...` or
           `verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`).
           `verify=refused` with gap rows (`gaps=` or `unconfirmed_gaps=` above 0): return to WRITE with this report as your FIND; if inputs change, repeat VERIFY before DONE.
           `verify=refused` with no gap row, a missing `verify=` line, or a cut-off report means STOP.
           `done=` or an empty gap list alone is never enough.
           Report tests and static result; this does not establish runtime bug detection.

STOP and report instead of looping when:
- the outcome names empty scope, no changed behavior, partial analysis, unsupported input or failed analysis;
- verify is refused with no gap row: only `limits=` remain (analyzer limits; rows without `missing=` are limits, not gaps); report them and any `stop=` advice as unproven;
- the same gap remains after one more exact-assert test, or after your third `ripr check` (maybe an equivalent change, e.g. `>` vs `>=` with equal results); or `ripr check` exits 2 or 3.

`ripr repair` and `--seam-id` are Rust only. If `ripr check` prints a
`ripr agent repair --gap-id ...` start, run that exact command; otherwise use the manual loop
(advice that a repair can start once the change is committed does not change this).

Do not read target/ripr/pilot/*.json (2-4 MB).
MCP is optional and read-only; the CLI above is cheaper. Setup: ripr init --mcp (Codex: --agents codex --mcp)
"#,
            label = self.preview_label(),
            advice = self.assertion_advice(),
            verify = self.verify_command(),
        )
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
