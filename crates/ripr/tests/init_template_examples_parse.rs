//! #20832: the commented examples in the `ripr.toml` that `ripr init` writes
//! parse when uncommented. Block discovery is mechanical, so a later template
//! edit is covered without editing this test.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

/// Keeps the caller's git environment (a hook's `GIT_DIR`, a user or system
/// config) out of a spawned process.
fn isolate(command: &mut Command) -> &mut Command {
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
}

/// An empty repository of its own: the temp dir is inside this checkout, and
/// the `.git` entry keeps config discovery from reaching the checkout's file.
fn repo(label: &str) -> Result<Repo, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let repo = Repo(std::env::temp_dir().join(format!(
        "ripr-init-examples-{label}-{stamp}-{}",
        std::process::id()
    )));
    std::fs::create_dir_all(&repo.0).map_err(|error| error.to_string())?;
    let init = isolate(&mut Command::new("git"))
        .args(["init", "-q"])
        .current_dir(&repo.0)
        .output()
        .map_err(|error| format!("git init: {error}"))?;
    if !init.status.success() {
        return Err(format!("git init failed: {init:?}"));
    }
    Ok(repo)
}

fn ripr(root: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    let output = isolate(&mut Command::new(env!("CARGO_BIN_EXE_ripr")))
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("ripr {args:?}: {error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.code(), text))
}

/// `# key = value`, the shape of a single commented setting.
fn is_commented_setting(line: &str) -> bool {
    line.strip_prefix("# ")
        .and_then(|rest| rest.split_once(" = "))
        .is_some_and(|(key, _)| {
            !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_')
        })
}

/// The line ranges a user would uncomment. For each `# [table]` header: the
/// unbroken run of `# ` lines, and everything up to the next blank line (what
/// `sed '/header/,/^$/ s/^# //'` edits). Each commented setting outside those,
/// under an active table, is a case of its own.
fn example_ranges(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut covered_to = 0;
    for (start, line) in lines.iter().enumerate() {
        if line.starts_with("# [") {
            let rest = &lines[start..];
            let run = rest.iter().take_while(|l| l.starts_with("# ")).count();
            let paragraph = rest.iter().take_while(|l| !l.is_empty()).count();
            ranges.push((start, start + run));
            if paragraph != run {
                ranges.push((start, start + paragraph));
            }
            covered_to = start + paragraph;
        } else if start >= covered_to && is_commented_setting(line) {
            ranges.push((start, start + 1));
        }
    }
    ranges
}

fn uncomment(lines: &[&str], (start, end): (usize, usize)) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        let line = if (start..end).contains(&index) {
            line.strip_prefix("# ").unwrap_or(line)
        } else {
            line
        };
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// The placeholder paths that the uncommented range asks to exist.
fn placeholder_paths<'a>(lines: &[&'a str], (start, end): (usize, usize)) -> Vec<&'a str> {
    lines[start..end]
        .iter()
        .filter_map(|line| line.strip_prefix("# handwritten_files = [\""))
        .filter_map(|rest| rest.strip_suffix("\"]"))
        .collect()
}

/// A repository holding the config `ripr init` writes, and that config's text.
fn initialized(label: &str) -> Result<(Repo, String), String> {
    let repo = repo(label)?;
    let (code, output) = ripr(&repo.0, &["init"])?;
    if code != Some(0) {
        return Err(format!("ripr init exited {code:?}: {output}"));
    }
    let template =
        std::fs::read_to_string(repo.0.join("ripr.toml")).map_err(|error| error.to_string())?;
    Ok((repo, template))
}

/// `config validate` on a config that names `paths`: refused for exactly those
/// missing files, then accepted once they exist. Without paths, accepted.
fn check_config(root: &Path, text: &str, paths: &[&str]) -> Result<(), String> {
    std::fs::write(root.join("ripr.toml"), text).map_err(|error| error.to_string())?;
    if !paths.is_empty() {
        let (code, output) = ripr(root, &["config", "validate"])?;
        if code != Some(2)
            || !output.contains("path that is not a file")
            || !paths.iter().all(|path| output.contains(path))
        {
            return Err(format!(
                "expected only the missing-file refusal, got {code:?}: {output}"
            ));
        }
    }
    // With the named files present nothing else may be wrong.
    for path in paths {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, "").map_err(|error| error.to_string())?;
    }
    let (code, output) = ripr(root, &["config", "validate"])?;
    if code != Some(0) {
        return Err(format!("config does not validate, {code:?}: {output}"));
    }
    for path in paths {
        std::fs::remove_file(root.join(path)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn every_commented_example_in_the_init_config_validates_when_uncommented() -> Result<(), String> {
    let (repo, template) = initialized("each")?;
    let root = repo.0.as_path();
    let lines: Vec<&str> = template.lines().collect();
    let ranges = example_ranges(&lines);
    for header in [
        "# [languages.rust]",
        "# [languages.python]",
        "# [profiles.bun_ub]",
        "# [typescript]",
        "# [perl]",
    ] {
        if !ranges.iter().any(|&(start, _)| lines[start] == header) {
            return Err(format!("no example block found for {header}"));
        }
    }

    let mut placeholder_cases = 0;
    for range in ranges {
        let paths = placeholder_paths(&lines, range);
        if !paths.is_empty() {
            placeholder_cases += 1;
        }
        check_config(root, &uncomment(&lines, range), &paths)
            .map_err(|error| format!("{error}\n{}", lines[range.0..range.1].join("\n")))?;
    }
    // Rust and Python each carry one placeholder line.
    if placeholder_cases != 2 {
        return Err(format!(
            "expected 2 placeholder cases, saw {placeholder_cases}"
        ));
    }
    Ok(())
}

#[test]
fn all_commented_examples_validate_together() -> Result<(), String> {
    let (repo, template) = initialized("together")?;
    let lines: Vec<&str> = template.lines().collect();
    let ranges = example_ranges(&lines);
    let text: String = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let selected = ranges
                .iter()
                .any(|&(start, end)| (start..end).contains(&index))
                && placeholder_paths(&lines, (index, index + 1)).is_empty();
            let line = if selected {
                line.strip_prefix("# ").unwrap_or(line)
            } else {
                line
            };
            format!("{line}\n")
        })
        .collect();
    check_config(&repo.0, &text, &[])
}

#[test]
fn a_placeholder_line_with_its_header_only_asks_for_the_file() -> Result<(), String> {
    let (repo, template) = initialized("header")?;
    let lines: Vec<&str> = template.lines().collect();
    let mut cases = 0;
    for (index, _) in lines.iter().enumerate() {
        let paths = placeholder_paths(&lines, (index, index + 1));
        if paths.is_empty() {
            continue;
        }
        let header = lines[..index]
            .iter()
            .rposition(|line| line.starts_with("# ["))
            .ok_or_else(|| format!("no table header above line {index}"))?;
        // Uncomment the header, then the placeholder line, and nothing between.
        let with_header = uncomment(&lines, (header, header + 1));
        let with_header: Vec<&str> = with_header.lines().collect();
        check_config(
            &repo.0,
            &uncomment(&with_header, (index, index + 1)),
            &paths,
        )
        .map_err(|error| format!("{error}\n{}\n{}", lines[header], lines[index]))?;
        cases += 1;
    }
    if cases != 2 {
        return Err(format!("expected 2 placeholder lines, saw {cases}"));
    }
    Ok(())
}
