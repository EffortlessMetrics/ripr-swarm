//! The human closing line never reads as an all-clear when untracked source
//! was left out of the run (#20830).
//!
//! A new `src/neg.rs` that was never `git add`ed is not in the diff, so the
//! whole change can go unread while the report ends on "No findings". These
//! tests run the built binary on a real repository and replay the command the
//! closing line prints.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[path = "common/printed_words.rs"]
mod printed_words;

use printed_words::printed_words;

const ALL_CLEAR: &str = "No findings: ripr checked no changed behavior.";

const NEG: &str = "pub fn neg(x: i32) -> bool {\n    x < 0\n}\n";

/// A committed one-crate repository at `<case dir>/fx`.
struct Fixture {
    parent: PathBuf,
}

impl Fixture {
    fn new(case: &str) -> Result<Self, String> {
        let parent = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("closing-line-{case}-{}", std::process::id()));
        if parent.exists() {
            fs::remove_dir_all(&parent).map_err(|err| err.to_string())?;
        }
        let fixture = Self { parent };
        fs::create_dir_all(fixture.root().join("src")).map_err(|err| err.to_string())?;
        fixture.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        fixture.write("src/lib.rs", "pub fn a() {}\n")?;
        fixture.write("NOTES.md", "one\n")?;
        fixture.git(&["init", "-q", "-b", "main"])?;
        fixture.git(&["add", "-A"])?;
        fixture.git(&["commit", "-q", "-m", "init"])?;
        Ok(fixture)
    }

    fn root(&self) -> PathBuf {
        self.parent.join("fx")
    }

    /// The root as the printed commands spell it (absolute, `/`-separated).
    fn printed_root(&self) -> String {
        self.root().display().to_string().replace('\\', "/")
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        fs::write(self.root().join(path), text).map_err(|err| format!("write {path}: {err}"))
    }

    /// The new module and the tracked line that mounts it.
    fn add_untracked_module(&self) -> Result<(), String> {
        self.write("src/neg.rs", NEG)?;
        self.write("src/lib.rs", "pub fn a() {}\npub mod neg;\n")
    }

    fn run(&self, program: &str, args: &[&str], from_parent: bool) -> Result<String, String> {
        let dir = if from_parent {
            self.parent.clone()
        } else {
            self.root()
        };
        let output = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env("GIT_AUTHOR_NAME", "ripr")
            .env("GIT_AUTHOR_EMAIL", "ripr@example.invalid")
            .env("GIT_COMMITTER_NAME", "ripr")
            .env("GIT_COMMITTER_EMAIL", "ripr@example.invalid")
            .output()
            .map_err(|err| format!("spawn {program}: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "{program} {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|err| err.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut all = vec![
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ];
        all.extend_from_slice(args);
        self.run("git", &all, false)
    }

    fn check(&self, args: &[&str]) -> Result<String, String> {
        let mut all = vec!["check"];
        all.extend_from_slice(args);
        self.run(env!("CARGO_BIN_EXE_ripr"), &all, false)
    }
}

fn closing_line(report: &str) -> Result<&str, String> {
    report
        .lines()
        .find(|line| line.starts_with("No findings") || line.starts_with("Nothing to check"))
        .ok_or_else(|| format!("no closing line:\n{report}"))
}

/// The two backticked commands on the closing line, decoded to the argv this
/// host's shell passes (#9272): `--path` prints in the host's quoting form,
/// single quotes on Unix and double quotes on Windows (#19665).
fn printed_commands(line: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let mut commands = line.split('`').skip(1).step_by(2);
    match (commands.next(), commands.next()) {
        (Some(add), Some(rerun)) => Ok((printed_words(add)?, printed_words(rerun)?)),
        _ => Err(format!("expected two commands: {line}")),
    }
}

/// Run the printed staging command, then the printed rerun.
fn replay(fixture: &Fixture, line: &str, from_parent: bool) -> Result<String, String> {
    let (add, rerun) = printed_commands(line)?;
    let (Some(add), Some(rerun)) = (add.split_first(), rerun.split_first()) else {
        return Err(format!("commands with no words: {line}"));
    };
    if add.0 != "git" || rerun.0 != "ripr" {
        return Err(format!("unexpected commands: {line}"));
    }
    fixture.run("git", &args_of(add.1), from_parent)?;
    fixture.run(env!("CARGO_BIN_EXE_ripr"), &args_of(rerun.1), from_parent)
}

/// The arguments of a decoded command, without the program name.
fn args_of(tail: &[String]) -> Vec<&str> {
    tail.iter().map(String::as_str).collect()
}

#[test]
fn closing_line_names_the_repair_and_the_replay_reads_the_new_function() -> Result<(), String> {
    let fixture = Fixture::new("worktree")?;
    fixture.add_untracked_module()?;

    let root = fixture.printed_root();
    let expected = format!(
        "No findings reported: untracked source was not analyzed, so this is not a clean result. Run `git -C {root} --literal-pathspecs add -N -- src/neg.rs`, then re-run `ripr check --root {root} --worktree`."
    );
    for format in ["human", "human-full"] {
        let report = fixture.check(&["--format", format])?;
        assert!(!report.contains(ALL_CLEAR), "{report}");
        assert_eq!(closing_line(&report)?, expected, "{report}");
    }
    // The agent format stops on the same fact.
    let agent = fixture.check(&["--format", "agent"])?;
    assert!(agent.contains("is not a clean result"), "{agent}");

    let report = fixture.check(&[])?;
    let rerun = replay(&fixture, closing_line(&report)?, false)?;
    assert!(rerun.contains("src/neg.rs"), "{rerun}");
    assert!(rerun.contains("x < 0"), "{rerun}");
    assert!(!rerun.contains("not analyzed"), "{rerun}");
    Ok(())
}

#[test]
fn a_committed_read_and_an_outside_root_bind_the_printed_commands() -> Result<(), String> {
    let fixture = Fixture::new("committed")?;
    // The mount is committed and only the module file is untracked, so the
    // run reads committed history.
    fixture.write("src/lib.rs", "pub fn a() {}\npub mod neg;\n")?;
    fixture.git(&["commit", "-q", "-a", "-m", "mount"])?;
    fixture.write("src/neg.rs", NEG)?;
    let report = fixture.check(&[])?;
    let line = closing_line(&report)?;
    let root = fixture.printed_root();
    let commands = format!(
        "Run `git -C {root} --literal-pathspecs add -N -- src/neg.rs`, then re-run `ripr check --root {root} --worktree`."
    );
    assert!(line.ends_with(&commands), "{report}");
    assert!(!report.contains(ALL_CLEAR), "{report}");

    let outside = fixture.run(env!("CARGO_BIN_EXE_ripr"), &["check", "--root", "fx"], true)?;
    let line = closing_line(&outside)?;
    assert!(line.ends_with(&commands), "{outside}");
    let rerun = replay(&fixture, line, true)?;
    assert!(rerun.contains("x < 0"), "{rerun}");
    assert!(!rerun.contains("not analyzed"), "{rerun}");
    Ok(())
}

#[test]
fn the_printed_rerun_keeps_an_explicit_base_and_the_file_scope() -> Result<(), String> {
    // No `main`, `master` or remote: a rerun without the base is refused.
    let fixture = Fixture::new("trunk")?;
    fixture.git(&["branch", "-m", "trunk"])?;
    fixture.add_untracked_module()?;
    let refusal = match fixture.check(&[]) {
        Ok(report) => return Err(format!("expected a default-base refusal:\n{report}")),
        Err(refusal) => refusal,
    };
    assert!(refusal.contains("default base"), "{refusal}");

    let report = fixture.check(&["--base", "HEAD", "--path", "src/**"])?;
    let line = closing_line(&report)?;
    let root = fixture.printed_root();
    // The rerun keeps the base and the scope, and it ends the line. `src/**`
    // prints in the host's quoting form, so the command is read as the argv a
    // shell passes.
    assert!(
        line.contains("then re-run `") && line.ends_with("`."),
        "{report}"
    );
    let (_, rerun) = printed_commands(line)?;
    assert_eq!(
        rerun,
        [
            "ripr",
            "check",
            "--root",
            root.as_str(),
            "--base",
            "HEAD",
            "--worktree",
            "--path",
            "src/**",
        ],
        "{report}"
    );
    // The scope also stays quoted in the host's form: unquoted, it decodes to
    // the same argv, but a Unix shell would expand the glob.
    let quoted = if cfg!(windows) {
        "\"src/**\""
    } else {
        "'src/**'"
    };
    assert!(line.contains(&format!("--path {quoted}")), "{report}");

    // A scope that leaves the new file out still names it: the refusal is
    // root-wide. The replayed rerun keeps that scope and drops the refusal.
    let report = fixture.check(&["--base", "HEAD", "--path", "src/lib.rs"])?;
    let line = closing_line(&report)?;
    assert!(line.contains("add -N -- src/neg.rs"), "{report}");
    let scoped = Fixture::new("trunk-scoped")?;
    scoped.git(&["branch", "-m", "trunk"])?;
    scoped.add_untracked_module()?;
    let scoped_report = scoped.check(&["--base", "HEAD", "--path", "src/lib.rs"])?;
    let scoped_line = closing_line(&scoped_report)?;
    assert!(scoped_line.contains("--path src/lib.rs"), "{scoped_report}");
    let scoped_rerun = replay(&scoped, scoped_line, false)?;
    // The requested scope held: the new file's code is not reported.
    assert!(!scoped_rerun.contains("x < 0"), "{scoped_rerun}");
    assert!(!scoped_rerun.contains("not analyzed"), "{scoped_rerun}");
    assert!(!scoped_rerun.contains("add -N"), "{scoped_rerun}");

    let report = fixture.check(&["--base", "HEAD"])?;
    let line = closing_line(&report)?;
    assert!(
        line.ends_with(&format!(
            "then re-run `ripr check --root {root} --base HEAD --worktree`."
        )),
        "{report}"
    );
    let rerun = replay(&fixture, line, false)?;
    assert!(rerun.contains("src/neg.rs"), "{rerun}");
    assert!(rerun.contains("x < 0"), "{rerun}");
    assert!(!rerun.contains("not analyzed"), "{rerun}");
    Ok(())
}

#[test]
fn closing_line_is_unchanged_when_nothing_is_untracked() -> Result<(), String> {
    let docs = Fixture::new("docs-only")?;
    docs.write("NOTES.md", "two\n")?;
    let report = docs.check(&["--worktree"])?;
    assert_eq!(
        closing_line(&report)?,
        "Nothing to check: no changed source file in a language ripr analyzes was available, so ripr examined no behavior.",
        "{report}"
    );
    assert!(!report.contains("git add"), "{report}");

    let comment = Fixture::new("comment-only")?;
    comment.write("src/lib.rs", "// note\npub fn a() {}\n")?;
    let report = comment.check(&[])?;
    assert_eq!(closing_line(&report)?, ALL_CLEAR, "{report}");
    Ok(())
}
