//! #20825: a root inside a Cargo package analyzes nothing, so no message may
//! send the user there, and every command printed instead must analyze the
//! changed function when replayed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const RIPR: &str = env!("CARGO_BIN_EXE_ripr");

/// Run `program` in `dir`; returns stdout followed by stderr.
fn run(program: &str, dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "a")
        .env("GIT_AUTHOR_EMAIL", "a@b")
        .env("GIT_COMMITTER_NAME", "a")
        .env("GIT_COMMITTER_EMAIL", "a@b")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .map_err(|error| format!("spawn {program}: {error}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        Ok(text)
    } else {
        Err(format!("{program} {args:?} failed:\n{text}"))
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut full = vec![
        "-c",
        "commit.gpgSign=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    full.extend_from_slice(args);
    run("git", dir, &full).map(|_| ())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("fixture path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| format!("create {parent:?}: {error}"))?;
    std::fs::write(path, text).map_err(|error| format!("write {path:?}: {error}"))
}

/// A fixture repository, removed on drop.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A committed repository with one changed predicate in `package`, which is
/// either the repository root or a member of a workspace at the root.
fn fixture(name: &str, package: &str) -> Result<Fixture, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("subdirectory-root-guidance")
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {dir:?}: {error}"))?;
    let guard = Fixture(dir);
    let root = std::fs::canonicalize(&guard.0)
        .map_err(|error| format!("canonicalize {:?}: {error}", guard.0))?;
    let member = root.join(package);
    if !package.is_empty() {
        write(
            &root.join("Cargo.toml"),
            &format!("[workspace]\nmembers = [\"{package}\"]\nresolver = \"2\"\n"),
        )?;
    }
    write(
        &member.join("Cargo.toml"),
        "[package]\nname = \"fees\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let source = "pub fn fee(t: u32) -> u32 {\n    if t > 100 { 0 } else { 5 }\n}\n";
    write(&member.join("src/lib.rs"), source)?;
    write(
        &member.join("tests/t.rs"),
        "#[test]\nfn t() {\n    assert_eq!(fees::fee(500), 0);\n}\n",
    )?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "init"])?;
    write(
        &member.join("src/lib.rs"),
        &source.replace("> 100", ">= 100"),
    )?;
    Ok(guard)
}

/// `path` as ripr prints it: on Windows with `/` and without the verbatim
/// prefix `canonicalize` adds.
fn shown(path: &Path) -> Result<String, String> {
    let text = path.to_str().ok_or_else(|| format!("non-UTF-8 {path:?}"))?;
    if cfg!(windows) {
        let text = text.replace('\\', "/");
        return Ok(text.strip_prefix("//?/").unwrap_or(&text).to_string());
    }
    Ok(text.to_string())
}

fn canonical(fixture: &Fixture) -> Result<PathBuf, String> {
    std::fs::canonicalize(&fixture.0)
        .map_err(|error| format!("canonicalize {:?}: {error}", fixture.0))
}

/// The argv of a printed command: whitespace separates words outside quotes,
/// and `\'` is a literal quote.
fn words(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => word.get_or_insert_default().push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => word
                .get_or_insert_default()
                .push(chars.next().ok_or("trailing backslash")?),
            (None, _) if c.is_whitespace() => words.extend(word.take()),
            (None, _) => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err(format!("unterminated quote in `{command}`"));
    }
    words.extend(word);
    Ok(words)
}

/// Every `ripr check --root ...` or `ripr doctor --root ...` in `text`, from
/// backticked commands and doctor's recommendation line.
fn printed_commands(text: &str) -> Vec<String> {
    let backticked = text.split('`').skip(1).step_by(2);
    let recommended = text
        .lines()
        .filter_map(|line| line.strip_prefix("- Recommended first command: "));
    backticked
        .chain(recommended)
        .filter(|command| {
            command.starts_with("ripr check --root ") || command.starts_with("ripr doctor --root ")
        })
        .map(str::to_string)
        .collect()
}

/// Every rooted `ripr` command among a JSON document's string values.
fn json_string_commands(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => printed_commands(text),
        serde_json::Value::Array(items) => items.iter().flat_map(json_string_commands).collect(),
        serde_json::Value::Object(fields) => {
            fields.values().flat_map(json_string_commands).collect()
        }
        _ => Vec::new(),
    }
}

/// The JSON document of a `--json` run and the text after it (stderr). In
/// the raw text a Windows console double quote around the root arrives
/// JSON-escaped (`\"`), and a shell reading of that splits the root in two
/// (#19665).
fn json_run(text: &str) -> Result<(serde_json::Value, &str), String> {
    let mut documents = serde_json::Deserializer::from_str(text).into_iter::<serde_json::Value>();
    let document = documents
        .next()
        .transpose()
        .map_err(|error| format!("`--json` printed no JSON document ({error}):\n{text}"))?
        .ok_or_else(|| format!("`--json` printed no JSON document:\n{text}"))?;
    let rest = text.get(documents.byte_offset()..).ok_or_else(|| {
        format!(
            "`--json` ended its document off a character boundary (byte {}):\n{text}",
            documents.byte_offset()
        )
    })?;
    Ok((document, rest))
}

/// No printed command selects `subdirectory`, every one selects `expected`,
/// and each check among them analyzes the change.
fn assert_commands(text: &str, subdirectory: &Path, expected: &Path) -> Result<(), String> {
    assert_rooted(printed_commands(text), text, subdirectory, expected)
}

fn assert_rooted(
    commands: Vec<String>,
    text: &str,
    subdirectory: &Path,
    expected: &Path,
) -> Result<(), String> {
    if !commands.iter().any(|c| c.starts_with("ripr check ")) {
        return Err(format!("no rooted check command in:\n{text}"));
    }
    let expected = shown(expected)?;
    for command in &commands {
        let words = words(command)?;
        if words.get(3) != Some(&expected) {
            return Err(format!(
                "`{command}` does not select {expected} (not {subdirectory:?}):\n{text}"
            ));
        }
        let arguments: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
        let replay = run(RIPR, subdirectory, &arguments)?;
        if arguments.first() == Some(&"check") {
            assert_analyzed(&replay)?;
        }
    }
    Ok(())
}

fn assert_analyzed(output: &str) -> Result<(), String> {
    if output.contains("Summary: ") && !output.contains("Summary: 0 ") {
        return Ok(());
    }
    Err(format!("the change was not analyzed:\n{output}"))
}

fn assert_contains(text: &str, needle: &str) -> Result<(), String> {
    if text.contains(needle) {
        return Ok(());
    }
    Err(format!("missing `{needle}` in:\n{text}"))
}

fn assert_absent(text: &str, needle: &str) -> Result<(), String> {
    if !text.contains(needle) {
        return Ok(());
    }
    Err(format!("unexpected `{needle}` in:\n{text}"))
}

/// The walk from the issue, for one package layout. `expected` is the root
/// that plain `ripr check` resolves from the subdirectory.
fn walk(name: &str, package: &str) -> Result<(), String> {
    let repository = fixture(name, package)?;
    let root = canonical(&repository)?;
    let member = if package.is_empty() {
        root.clone()
    } else {
        root.join(package)
    };
    let source = member.join("src");
    let named_package = format!("inside the Cargo package at `{}`", shown(&member)?);

    let selected_source = shown(&source)?;
    for selected in [".", selected_source.as_str()] {
        let check = run(RIPR, &source, &["check", "--root", selected])?;
        assert_contains(&check, &named_package)?;
        assert_absent(&check, "no local Cargo.toml manifest was found")?;
        assert_commands(&check, &source, &root)?;
        let json = run(RIPR, &source, &["check", "--root", selected, "--json"])?;
        assert_contains(&json, "Run `ripr check --root ")?;
        // The report itself names the rerun.
        let (report, rest) = json_run(&json)?;
        let from_report = json_string_commands(&report);
        assert!(
            !from_report.is_empty(),
            "the JSON report names no rooted rerun:\n{json}"
        );
        let commands = from_report
            .into_iter()
            .chain(printed_commands(rest))
            .collect();
        assert_rooted(commands, &json, &source, &root)?;
    }

    let doctor = run(RIPR, &source, &["doctor", "--root", &selected_source])?;
    assert_contains(
        &doctor,
        &format!("inside the Cargo package at {}", shown(&member)?),
    )?;
    assert_commands(&doctor, &source, &root)?;
    // Doctor's checks describe the selected directory, so it names the
    // doctor run that checks the recommended root; that run has no such line.
    // `assert_commands` above replayed it and held it to the package root.
    assert_contains(&doctor, "`ripr doctor --root ")?;
    let at_root = run(RIPR, &source, &["doctor", "--root", &shown(&root)?])?;
    assert_absent(&at_root, "Analysis root:")?;

    let init = run(RIPR, &source, &["init"])?;
    assert_contains(&init, &format!("the analysis root is `{}`", shown(&root)?))?;
    assert_absent(&init, "--root .`")?;
    assert_commands(&init, &source, &root)?;

    // The recommended command does not load the file init just wrote.
    let configured = run(RIPR, &source, &["doctor", "--root", &selected_source])?;
    assert_contains(
        &configured,
        &format!(
            "that command does not load {}, so move its settings to {}",
            shown(&source.join("ripr.toml"))?,
            shown(&root.join("ripr.toml"))?
        ),
    )?;
    assert_absent(&doctor, "that command does not load")?;

    // The file init just wrote is now a closer config that plain check skips.
    let plain = run(RIPR, &source, &["check"])?;
    assert_contains(&plain, "it cannot be a `--root`")?;
    assert_absent(&plain, "Pass `--root .`")?;
    assert_analyzed(&plain)
}

#[test]
fn single_crate_subdirectory_is_sent_to_the_package_root() -> Result<(), String> {
    walk("single crate", "")
}

#[test]
fn workspace_member_subdirectory_is_sent_to_the_workspace_root() -> Result<(), String> {
    walk("member", "crates/fees")
}

#[test]
fn roots_with_their_own_manifest_are_unchanged() -> Result<(), String> {
    let repository = fixture("control", "crates/fees")?;
    let root = canonical(&repository)?;
    for selected in [root.clone(), root.join("crates/fees")] {
        let selected = shown(&selected)?;
        let selected = selected.as_str();
        let doctor = run(RIPR, &root, &["doctor", "--root", selected])?;
        assert_contains(
            &doctor,
            &format!("Recommended first command: ripr check --root {selected}"),
        )?;
        assert_absent(&doctor, "inside the Cargo package")?;
        let check = run(RIPR, &root, &["check", "--root", selected])?;
        assert_absent(&check, "inside the Cargo package")?;
        assert_analyzed(&check)?;
        let init = run(RIPR, &root, &["init", "--root", selected, "--dry-run"])?;
        assert_absent(&init, "this is a subdirectory of a")?;
    }
    Ok(())
}

/// `ripr status --json` for `selected`, run from `dir`: the next command and
/// the reason given for it.
fn status_next(dir: &Path, selected: &str) -> Result<(String, String), String> {
    let json = run(RIPR, dir, &["status", "--root", selected, "--json"])?;
    let (report, _) = json_run(&json)?;
    let field = |name: &str| {
        report["next_command"][name]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("status names no next_command.{name}:\n{json}"))
    };
    Ok((field("command")?, field("reason")?))
}

/// The root each `missing_commands` entry of `ripr status --json` selects,
/// with the reason given for it.
fn status_missing(dir: &Path, selected: &str) -> Result<Vec<(String, String)>, String> {
    let json = run(RIPR, dir, &["status", "--root", selected, "--json"])?;
    let (report, _) = json_run(&json)?;
    let entries = report["missing_commands"]
        .as_array()
        .filter(|entries| !entries.is_empty())
        .ok_or_else(|| format!("status lists no missing_commands:\n{json}"))?;
    let mut rooted = Vec::new();
    for entry in entries {
        let command = entry["command"].as_str().unwrap_or_default();
        let words = words(command)?;
        let root = words
            .iter()
            .position(|word| word == "--root")
            .and_then(|at| words.get(at + 1))
            .ok_or_else(|| format!("`{command}` selects no root:\n{json}"))?;
        let reason = entry["reason"].as_str().unwrap_or_default();
        rooted.push((root.clone(), reason.to_string()));
    }
    Ok(rooted)
}

#[test]
fn status_from_a_subdirectory_names_the_root_pilot_analyzes() -> Result<(), String> {
    let repository = fixture("status", "")?;
    let root = canonical(&repository)?;
    let source = root.join("src");
    let expected = shown(&root)?;

    // Control: the package root is recommended as it always was.
    let (command, reason) = status_next(&root, &expected)?;
    assert_absent(&reason, "inside the Cargo package")?;
    assert_eq!(words(&command)?.get(3), Some(&expected), "{command}");

    for (selected_root, reason) in status_missing(&root, &expected)? {
        assert_eq!(selected_root, expected);
        assert_absent(&reason, "inside the Cargo package")?;
    }

    let selected_source = shown(&source)?;
    for selected in [".", selected_source.as_str()] {
        // No command that produces a missing artifact runs at the subdirectory.
        for (selected_root, reason) in status_missing(&source, selected)? {
            assert_eq!(selected_root, expected, "{reason}");
            assert_contains(&reason, &format!("inside the Cargo package at {expected}"))?;
            assert_contains(&reason, &format!("`ripr status --root {expected}`"))?;
        }
        let (command, reason) = status_next(&source, selected)?;
        assert_contains(&reason, &format!("inside the Cargo package at {expected}"))?;
        assert_contains(&reason, &format!("`ripr status --root {expected}`"))?;
        let words = words(&command)?;
        assert_eq!(words.get(1).map(String::as_str), Some("pilot"), "{command}");
        assert_eq!(words.get(3), Some(&expected), "{command}");
        // The printed pilot analyzes the package instead of ranking nothing.
        let arguments: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
        let pilot = run(RIPR, &source, &arguments)?;
        assert_absent(&pilot, "analysis incomplete")?;
        assert_absent(&pilot, "pilot analyzed no Rust code")?;
        // The status the reason names reads that pilot.
        let after = run(RIPR, &source, &["status", "--root", &expected, "--json"])?;
        // The fixture's change is uncommitted, so the start is withheld.
        assert_contains(&after, "pilot_repair_start_premise_withheld")?;
        assert_absent(&after, "no repair gap is known yet")?;
        std::fs::remove_dir_all(root.join("target"))
            .map_err(|error| format!("remove pilot output: {error}"))?;
    }

    // A seam recovered from an artifact left under the subdirectory: no
    // missing command is offered as the next step, since each writes under
    // the package root, where this read does not look.
    let packet = source.join("target/ripr/workflow/agent-packet.json");
    write(
        &packet,
        "{\"packets\": [{\"seam_id\": \"0123456789abcdef\"}]}\n",
    )?;
    let seamed = run(RIPR, &source, &["status", "--root", ".", "--json"])?;
    let (report, _) = json_run(&seamed)?;
    if !report["seam"].is_null() {
        assert!(report["next_command"].is_null(), "{seamed}");
        assert_contains(&seamed, "selected_root_inside_cargo_package")?;
        assert_contains(&seamed, &format!("`ripr status --root {expected}`"))?;
    } else {
        return Err(format!("the fixture packet names no seam:\n{seamed}"));
    }
    std::fs::remove_dir_all(source.join("target"))
        .map_err(|error| format!("remove leftover artifacts: {error}"))?;

    // A pilot already run at the subdirectory of a package with no change
    // and no code outside it analyzed nothing; the rerun status prints must
    // not go back there.
    std::fs::remove_dir_all(root.join(".git")).map_err(|error| format!("remove .git: {error}"))?;
    std::fs::remove_dir_all(root.join("tests"))
        .map_err(|error| format!("remove tests: {error}"))?;
    // A Python file beside the Rust source adds the routed-to-check warning,
    // whose rerun is held to the same root.
    write(&source.join("helper.py"), "def helper(x):\n    return x\n")?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "init"])?;
    run(
        RIPR,
        &root,
        &["pilot", "--root", "src", "--out", "src/target/ripr/pilot"],
    )?;
    let human = run(RIPR, &root, &["status", "--root", "src"])?;
    assert_contains(&human, "pilot_found_no_code_to_analyze")?;
    assert_contains(&human, "pilot_routed_to_check_no_repair_target")?;
    let reruns: Vec<&str> = human
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|command| command.starts_with("ripr pilot --root "))
        .collect();
    assert!(!reruns.is_empty(), "status names no pilot rerun:\n{human}");
    for rerun in reruns {
        assert_eq!(words(rerun)?.get(3), Some(&expected), "{human}");
    }
    Ok(())
}
