//! #11400: a changed `const` value is its readers' new return value. When
//! every same-file reader returns the constant on one line, `ripr check`
//! names that returned expression as the change and `ripr repair` scopes to
//! the same code, so a weakly checked reader gets the same repair start from
//! both commands. Anything less certain keeps the constant an unknown with no
//! start.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

const GREET_OLD: &str = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}\n";

const WEAK_TEST: &str = "use fx::greet;\n\n#[test]\nfn greet_mentions_name() {\n    assert!(greet(\"bob\").contains(\"bob\"));\n}\n";

struct Repo(PathBuf);

impl Repo {
    /// `old_src` + `test` on `main`, then `new_src` on `feature`.
    fn create(old_src: &str, new_src: &str, test: &str) -> Result<Self, String> {
        Self::create_with_files(old_src, new_src, test, &[])
    }

    /// `create`, with extra test-side `files` committed in the base.
    fn create_with_files(
        old_src: &str,
        new_src: &str,
        test: &str,
        files: &[(&str, &str)],
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-const-reader-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", old_src)?;
        repo.write("tests/t.rs", test)?;
        for (name, text) in files {
            if let Some(parent) = std::path::Path::new(name).parent() {
                std::fs::create_dir_all(repo.0.join(parent)).map_err(|e| e.to_string())?;
            }
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-qb", "feature"])?;
        repo.write("src/lib.rs", new_src)?;
        repo.git(&["commit", "--allow-empty", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn ripr(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    }

    /// The `ripr check` screen and bare `ripr repair` (started, text).
    fn answers(&self) -> Result<(String, bool, String), String> {
        self.answers_with(&[])
    }

    /// `answers`, with `check_args` added to the `ripr check` command.
    fn answers_with(&self, check_args: &[&str]) -> Result<(String, bool, String), String> {
        let mut args = vec!["check", "--base", "main"];
        args.extend_from_slice(check_args);
        let check = text(&self.ripr(&args)?);
        let repair = self.ripr(&["repair", "--root", "."])?;
        Ok((check, repair.status.success(), text(&repair)))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The id after `ripr repair ` on the check screen, if check offers a start.
fn check_start_id(check: &str) -> Option<&str> {
    check.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("ripr repair ")?;
        let id = rest.split_whitespace().next()?;
        (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
    })
}

fn greet_case(new_value: &str, test: &str) -> Result<Repo, String> {
    Repo::create(GREET_OLD, &GREET_OLD.replace("\"hello\"", new_value), test)
}

/// Neither command starts a repair, and check offers no start line.
fn assert_no_start(case: &str, repo: &Repo) -> Result<(String, String), String> {
    assert_no_start_with(case, repo, &[])
}

/// `assert_no_start`, with `check_args` added to `ripr check`.
fn assert_no_start_with(
    case: &str,
    repo: &Repo,
    check_args: &[&str],
) -> Result<(String, String), String> {
    let (check, started, repair) = repo.answers_with(check_args)?;
    if started {
        return Err(format!("{case}: repair must not start:\n{repair}"));
    }
    if let Some(id) = check_start_id(&check) {
        return Err(format!(
            "{case}: check must not offer `ripr repair {id}`:\n{check}"
        ));
    }
    Ok((check, repair))
}

#[test]
fn weakly_checked_reader_of_a_changed_constant_starts_in_both_commands() -> Result<(), String> {
    // The audit `string-const` case: `greet` returns the constant in its
    // `format!`, and the only test checks `contains("bob")`.
    let repo = greet_case("\"hi\"", WEAK_TEST)?;
    let (check, started, repair) = repo.answers()?;
    let Some(id) = check_start_id(&check) else {
        return Err(format!("check must offer a repair start:\n{check}"));
    };
    if !check.contains("format!(\"{GREETING}, {name}\")") {
        return Err(format!("check must name greet's returned value:\n{check}"));
    }
    if !started || !repair.contains(&format!("seam `{id}`")) {
        return Err(format!(
            "bare repair must start on the id check prints ({id}):\n{repair}"
        ));
    }
    Ok(())
}

#[test]
fn exactly_checked_reader_is_already_checked_and_does_not_start() -> Result<(), String> {
    let repo = greet_case(
        "\"hi\"",
        "use fx::greet;\n\n#[test]\nfn greet_is_exact() {\n    assert_eq!(greet(\"bob\"), \"hi, bob\");\n}\n",
    )?;
    let (check, _) = assert_no_start("exact pin", &repo)?;
    if !check.contains("Static exposure: exposed") {
        return Err(format!("exact pin: check must read exposed:\n{check}"));
    }
    Ok(())
}

const OTHER_TEST: &str =
    "use fx::other;\n\n#[test]\nfn other_is_positive() {\n    assert!(other() > 0);\n}\n";

#[test]
fn reader_only_other_code_calls_does_not_start() -> Result<(), String> {
    // `welcome` calls `greet`, and no test reaches either.
    let old = format!(
        "{GREET_OLD}\npub fn other() -> u32 {{\n    1\n}}\n\npub fn welcome() -> String {{\n    greet(\"bob\")\n}}\n"
    );
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), OTHER_TEST)?;
    assert_no_start("no test calls greet", &repo).map(|_| ())
}

#[test]
fn reader_nothing_calls_starts_on_the_value_it_returns() -> Result<(), String> {
    // A test of what `greet` returns notices the changed constant (#20755).
    let old = format!("{GREET_OLD}\npub fn other() -> u32 {{\n    1\n}}\n");
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), OTHER_TEST)?;
    let (check, started, repair) = repo.answers()?;
    let Some(id) = check_start_id(&check) else {
        return Err(format!("check must offer a repair start:\n{check}"));
    };
    if !started || !repair.contains(&format!("seam `{id}`")) {
        return Err(format!(
            "bare repair must start on the id check prints ({id}):\n{repair}"
        ));
    }
    Ok(())
}

#[test]
fn constant_declared_twice_in_the_file_does_not_start() -> Result<(), String> {
    // An associated const of the same name cannot be told apart by spelling.
    let old = format!(
        "{GREET_OLD}\npub struct Other;\n\nimpl Other {{\n    pub const GREETING: &'static str = \"yo\";\n}}\n"
    );
    let repo = Repo::create(&old, &old.replacen("\"hello\"", "\"hi\"", 1), WEAK_TEST)?;
    assert_no_start("declared twice", &repo).map(|_| ())
}

#[test]
fn reader_that_shadows_the_name_with_its_own_constant_does_not_start() -> Result<(), String> {
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    const GREETING: &str = \"hey\";\n    format!(\"{GREETING}, {name}\")\n}\n";
    let repo = Repo::create(old, &old.replacen("\"hello\"", "\"hi\"", 1), WEAK_TEST)?;
    assert_no_start("inner const shadow", &repo).map(|_| ())
}

#[test]
fn reader_that_returns_the_constant_through_a_binding_does_not_start() -> Result<(), String> {
    // The returned line does not name the constant, so it is not tied to it.
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    let g = GREETING;\n    format!(\"{g}, {name}\")\n}\n";
    let repo = Repo::create(old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("through a binding", &repo).map(|_| ())
}

#[test]
fn a_second_reader_without_a_returned_read_keeps_the_constant_unknown() -> Result<(), String> {
    // All readers or none: `loud` reads the constant in a condition only.
    let old = format!(
        "{GREET_OLD}\npub fn loud(name: &str) -> bool {{\n    if name.starts_with(GREETING) {{\n        return true;\n    }}\n    false\n}}\n"
    );
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("second reader", &repo).map(|_| ())
}

#[test]
fn changed_static_does_not_start() -> Result<(), String> {
    let old = GREET_OLD.replace("pub const GREETING", "pub static GREETING");
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("static", &repo).map(|_| ())
}

#[test]
fn constant_the_value_evaluation_reads_keeps_its_evaluated_answer() -> Result<(), String> {
    // RIPR-SPEC-0048 evaluates `over(5)` with 10 and with 11: both return
    // `false`, so the test cannot notice the change. Moving the probe to
    // `x > LIMIT` would read the literal comparison as a check of it.
    let old = "pub const LIMIT: u32 = 10;\n\npub fn over(x: u32) -> bool {\n    x > LIMIT\n}\n";
    let repo = Repo::create(
        old,
        &old.replace("= 10;", "= 11;"),
        "use fx::over;\n\n#[test]\nfn five_is_not_over() {\n    assert_eq!(over(5), false);\n}\n",
    )?;
    let (check, _) = assert_no_start("evaluated constant", &repo)?;
    if check.contains("Static exposure: exposed") || check.contains("Changed behavior: x > LIMIT") {
        return Err(format!(
            "evaluated constant: check must keep the evaluated answer:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn constant_read_outside_any_function_does_not_start() -> Result<(), String> {
    // A compile-time assertion reads the constant too; that read is not a
    // returned value, so the change is not described through `greet`.
    let old = format!("{GREET_OLD}\nconst _: () = assert!(!GREETING.is_empty());\n");
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("item-level read", &repo).map(|_| ())
}

/// `pub fn n() -> u32 { N }` with `N` changed from `old` to `new`, tested by
/// `test_body`.
fn number_case(old: &str, new: &str, reader: &str, test_body: &str) -> Result<Repo, String> {
    let source = |value: &str| format!("pub const N: {value};\n\n{reader}\n");
    Repo::create(
        &source(old),
        &source(new),
        &format!("use fx::n;\n\n#[test]\nfn n_case() {{\n    {test_body}\n}}\n"),
    )
}

const N_READER: &str = "pub fn n() -> u32 {\n    N\n}";

#[test]
fn bare_name_return_is_left_to_the_value_evaluation_in_both_commands() -> Result<(), String> {
    // `n()` returns `N` itself: the declaration keeps its probe, so neither
    // command starts on `n`'s return while check reads the change as unknown.
    let repo = number_case("u32 = 10", "u32 = 11", N_READER, "assert!(n() > 0);")?;
    let (check, _) = assert_no_start("bare name return", &repo)?;
    if check.contains("Changed behavior: N\n") {
        return Err(format!(
            "bare name return: check must keep the declaration:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn value_flow_decided_bare_return_reads_exposed_and_does_not_start() -> Result<(), String> {
    // The pin holds on the old value and fails on the new one, so the
    // RIPR-SPEC-0048 evaluation decides the declaration: exposed.
    let repo = number_case("u32 = 10", "u32 = 11", N_READER, "assert_eq!(n(), 10);")?;
    let (check, _) = assert_no_start("exact whole return", &repo)?;
    if !check.contains("Static exposure: exposed") {
        return Err(format!(
            "exact whole return: check must read exposed:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn same_value_rewritten_does_not_start() -> Result<(), String> {
    let repo = number_case("u32 = 10", "u32 = 5 + 5", N_READER, "assert!(n() > 0);")?;
    assert_no_start("10 to 5 + 5", &repo).map(|_| ())
}

#[test]
fn type_only_change_does_not_start() -> Result<(), String> {
    let repo = number_case(
        "u32 = 10",
        "u64 = 10",
        "pub fn n() -> u64 {\n    N.into()\n}",
        "assert!(n() > 0);",
    )?;
    assert_no_start("type only", &repo).map(|_| ())
}

#[test]
fn visibility_only_change_does_not_start() -> Result<(), String> {
    let old = GREET_OLD.replace("pub const GREETING", "const GREETING");
    let repo = Repo::create(&old, GREET_OLD, WEAK_TEST)?;
    assert_no_start("const to pub const", &repo).map(|_| ())
}

#[test]
fn associated_constant_with_an_imported_free_reader_does_not_start() -> Result<(), String> {
    // (a) The free `greet` reads the imported `defaults::GREETING`, not the
    // edited associated constant.
    let old = "pub mod defaults {\n    pub const GREETING: &str = \"yo\";\n}\n\nuse crate::defaults::GREETING;\n\npub struct Greeter;\n\nimpl Greeter {\n    pub const GREETING: &'static str = \"hello\";\n}\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}\n";
    let repo = Repo::create(old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("associated const", &repo).map(|_| ())
}

#[test]
fn reader_in_another_module_importing_the_name_does_not_start() -> Result<(), String> {
    // (b) `fr::greet` reads `lang::GREETING` through a `use`.
    let old = "pub const GREETING: &str = \"hello\";\n\npub mod fr {\n    use crate::lang::GREETING;\n\n    pub fn greet(name: &str) -> String {\n        format!(\"{GREETING}, {name}\")\n    }\n}\n";
    let repo = Repo::create(
        old,
        &old.replace("\"hello\"", "\"hi\""),
        "use fx::fr::greet;\n\n#[test]\nfn greet_mentions_name() {\n    assert!(greet(\"bob\").contains(\"bob\"));\n}\n",
    )?;
    assert_no_start("other module", &repo).map(|_| ())
}

#[test]
fn trait_default_read_through_self_does_not_start() -> Result<(), String> {
    // (c) `Self::GREETING` is whatever the implementing type says.
    let old = "pub trait Greet {\n    const GREETING: &'static str = \"hello\";\n\n    fn greet(&self) -> String {\n        Self::GREETING.to_string()\n    }\n}\n\npub struct En;\n\nimpl Greet for En {}\n";
    let repo = Repo::create(
        old,
        &old.replace("\"hello\"", "\"hi\""),
        "use fx::{En, Greet};\n\n#[test]\nfn greet_is_not_empty() {\n    assert!(!En.greet().is_empty());\n}\n",
    )?;
    assert_no_start("trait default", &repo).map(|_| ())
}

#[test]
fn return_inside_a_closure_does_not_start() -> Result<(), String> {
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    [name].iter().map(|_| { return format!(\"{GREETING}\"); }).count().to_string()\n}\n";
    let repo = Repo::create(old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("closure return", &repo).map(|_| ())
}

#[test]
fn named_format_argument_that_shadows_the_name_does_not_start() -> Result<(), String> {
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    format!(\"{GREETING}\", GREETING = name)\n}\n";
    let repo = Repo::create(old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("named format argument", &repo).map(|_| ())
}

#[test]
fn conditional_return_of_the_constant_does_not_start() -> Result<(), String> {
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(flag: bool) -> String {\n    if flag {\n        return format!(\"{GREETING}\");\n    }\n    String::new()\n}\n";
    let repo = Repo::create(
        old,
        &old.replace("\"hello\"", "\"hi\""),
        "use fx::greet;\n\n#[test]\nfn greet_is_not_empty() {\n    assert!(!greet(true).is_empty());\n}\n",
    )?;
    assert_no_start("conditional return", &repo).map(|_| ())
}

/// `pub fn n() -> String { format!("{N}") }` with `N` changed from `old` to
/// `new`, loosely tested.
fn number_format_case(old: &str, new: &str) -> Result<Repo, String> {
    let source = |value: &str| {
        format!("pub const N: {value};\n\npub fn n() -> String {{\n    format!(\"{{N}}\")\n}}\n")
    };
    Repo::create(
        &source(old),
        &source(new),
        "use fx::n;\n\n#[test]\nfn n_is_not_empty() {\n    assert!(!n().is_empty());\n}\n",
    )
}

/// Check offers `ripr repair <id>` and bare repair starts on that same id.
fn assert_same_start(case: &str, repo: &Repo) -> Result<(), String> {
    let (check, started, repair) = repo.answers()?;
    let Some(id) = check_start_id(&check) else {
        return Err(format!("{case}: check must offer a repair start:\n{check}"));
    };
    if !started || !repair.contains(&format!("seam `{id}`")) {
        return Err(format!("{case}: bare repair must start on {id}:\n{repair}"));
    }
    Ok(())
}

#[test]
fn changed_number_rendered_by_format_starts_in_both_commands() -> Result<(), String> {
    // Positive twin of the two negatives below.
    let repo = number_format_case("u32 = 10", "u32 = 11")?;
    assert_same_start("number format", &repo)
}

#[test]
fn same_value_rewritten_behind_a_format_reader_does_not_start() -> Result<(), String> {
    let repo = number_format_case("u32 = 10", "u32 = 5 + 5")?;
    assert_no_start("format reader, 10 to 5 + 5", &repo).map(|_| ())
}

#[test]
fn type_only_change_behind_a_format_reader_does_not_start() -> Result<(), String> {
    let repo = number_format_case("u32 = 10", "u64 = 10")?;
    assert_no_start("format reader, u32 to u64", &repo).map(|_| ())
}

#[test]
fn single_return_statement_starts_in_both_commands() -> Result<(), String> {
    let old = "pub const GREETING: &str = \"hello\";\n\npub fn greet(name: &str) -> String {\n    return format!(\"{GREETING}, {name}\");\n}\n";
    let repo = Repo::create(old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_same_start("single return", &repo)
}

#[test]
fn test_that_builds_its_expected_value_from_the_constant_does_not_start() -> Result<(), String> {
    // The verdict-corpus case `spec0048-flow-self-computed-expected`: the
    // expected side tracks the edit, so the pin cannot notice it.
    let old = "pub const BANNER: &str = \"v1\";\n\npub fn banner_line() -> String {\n    format!(\"[{BANNER}]\")\n}\n";
    let repo = Repo::create(
        old,
        &old.replace("\"v1\"", "\"v2\""),
        "use fx::{banner_line, BANNER};\n\n#[test]\nfn banner_line_wraps_banner() {\n    assert_eq!(banner_line(), format!(\"[{BANNER}]\"));\n}\n",
    )?;
    let (check, _) = assert_no_start("self-computed expected", &repo)?;
    if check.contains("Static exposure: exposed") {
        return Err(format!(
            "self-computed expected: check must not read exposed:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn workspace_format_macro_does_not_start() -> Result<(), String> {
    let old = format!(
        "macro_rules! format {{\n    ($($t:tt)*) => {{\n        String::new()\n    }};\n}}\n\n{GREET_OLD}"
    );
    let repo = Repo::create(&old, &old.replace("\"hello\"", "\"hi\""), WEAK_TEST)?;
    assert_no_start("format macro", &repo).map(|_| ())
}

#[test]
fn cfg_alternative_module_opened_twice_does_not_start() -> Result<(), String> {
    let old = "#[cfg(unix)]\npub mod a {\n    pub const GREETING: &str = \"hello\";\n\n    pub fn greet(name: &str) -> String {\n        format!(\"{GREETING}, {name}\")\n    }\n}\n\n#[cfg(not(unix))]\npub mod a {\n    pub fn greet(name: &str) -> String {\n        format!(\"{GREETING}, {name}\")\n    }\n}\n";
    let repo = Repo::create(
        old,
        &old.replace("\"hello\"", "\"hi\""),
        "use fx::a::greet;\n\n#[test]\nfn greet_mentions_name() {\n    assert!(greet(\"bob\").contains(\"bob\"));\n}\n",
    )?;
    assert_no_start("duplicate module", &repo).map(|_| ())
}

const BANNER_OLD: &str = "pub const BANNER: &str = \"v1\";\n\npub fn banner_line() -> String {\n    format!(\"[{BANNER}]\")\n}\n";

fn banner_new(old: &str) -> String {
    old.replace("\"v1\"", "\"v2\"")
}

/// Neither command starts, and check keeps the declaration as the change
/// (so no exact check of a reader is read as a check of the constant).
fn assert_declaration_kept(case: &str, repo: &Repo) -> Result<(), String> {
    assert_declaration_kept_with(case, repo, &[])
}

/// `assert_declaration_kept`, with `check_args` added to `ripr check`.
fn assert_declaration_kept_with(
    case: &str,
    repo: &Repo,
    check_args: &[&str],
) -> Result<(), String> {
    let (check, _) = assert_no_start_with(case, repo, check_args)?;
    if !check.contains("Changed behavior: pub const BANNER") {
        return Err(format!(
            "{case}: check must keep the declaration as the change:\n{check}"
        ));
    }
    Ok(())
}

#[test]
fn loosely_checked_banner_reader_starts_in_both_commands() -> Result<(), String> {
    // Positive twin of the four self-computed negatives below.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\n\n#[test]\nfn banner_is_bracketed() {\n    assert!(banner_line().starts_with('['));\n}\n",
    )?;
    assert_same_start("banner positive", &repo)
}

#[test]
fn helper_in_a_test_file_that_builds_the_expected_value_keeps_the_declaration() -> Result<(), String>
{
    // (a) `expected()` is an ordinary fn in tests/common/mod.rs, not a test.
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "mod common;\n\nuse fx::banner_line;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), common::expected());\n}\n",
        &[(
            "tests/common/mod.rs",
            "pub fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("test helper", &repo)
}

#[test]
fn renamed_import_of_the_constant_in_a_test_keeps_the_declaration() -> Result<(), String> {
    // (b) The test reads the constant as `B`.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\nuse fx::BANNER as B;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{B}]\"));\n}\n",
    )?;
    assert_declaration_kept("renamed import", &repo)
}

#[test]
fn test_file_constant_copied_from_the_constant_keeps_the_declaration() -> Result<(), String> {
    // (c) An item outside any function holds the constant's value.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\n\nconst EXP: &str = fx::BANNER;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{EXP}]\"));\n}\n",
    )?;
    assert_declaration_kept("copied constant", &repo)
}

#[test]
fn second_reader_used_for_the_expected_value_keeps_the_declaration() -> Result<(), String> {
    // (d) `tag()` also returns the constant whole; the test builds its
    // expected value from it.
    let old = format!("{BANNER_OLD}\npub fn tag() -> String {{\n    format!(\"{{BANNER}}\")\n}}\n");
    let repo = Repo::create(
        &old,
        &banner_new(&old),
        "use fx::{banner_line, tag};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{}]\", tag()));\n}\n",
    )?;
    assert_declaration_kept("second reader", &repo)
}

#[test]
fn production_caller_of_the_reader_used_for_the_expected_value_keeps_the_declaration()
-> Result<(), String> {
    // `framed()` calls the reader, so it carries the constant's value too.
    let old = format!("{BANNER_OLD}\npub fn framed() -> String {{\n    banner_line()\n}}\n");
    let repo = Repo::create(
        &old,
        &banner_new(&old),
        "use fx::{banner_line, framed};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), framed());\n}\n",
    )?;
    assert_declaration_kept("production caller", &repo)
}

/// `BANNER_OLD` plus `extra` appended to `src/lib.rs` on both sides.
fn banner_with(extra: &str) -> (String, String) {
    let old = format!("{BANNER_OLD}{extra}");
    let new = banner_new(&old);
    (old, new)
}

const BANNER_SELF_TEST: &str = "use fx::banner_line;\n\n#[test]\nfn banner_is_bracketed() {\n    assert!(banner_line().starts_with('['));\n}\n";

#[test]
fn out_of_line_test_module_aliasing_the_constant_keeps_the_declaration() -> Result<(), String> {
    // B1: `src/tests.rs` imports and copies the constant before any #[test].
    let (old, new) = banner_with("\n#[cfg(test)]\nmod tests;\n");
    let repo = Repo::create_with_files(
        &old,
        &new,
        BANNER_SELF_TEST,
        &[(
            "src/tests.rs",
            "use crate::BANNER as B;\nconst EXP: &str = crate::BANNER;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(crate::banner_line(), format!(\"[{B}]\"));\n    assert!(!EXP.is_empty());\n}\n",
        )],
    )?;
    assert_declaration_kept("src/tests.rs alias", &repo)
}

#[test]
fn production_reexport_alias_keeps_the_declaration() -> Result<(), String> {
    // B2: `pub use crate::BANNER as LABEL;` in another file.
    let (old, new) = banner_with("\npub mod alias;\n");
    let repo = Repo::create_with_files(
        &old,
        &new,
        "use fx::{alias::LABEL, banner_line};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{LABEL}]\"));\n}\n",
        &[("src/alias.rs", "pub use crate::BANNER as LABEL;\n")],
    )?;
    assert_declaration_kept("pub use alias", &repo)
}

#[test]
fn production_constant_copied_by_path_keeps_the_declaration() -> Result<(), String> {
    // B2: `pub const LABEL: &str = crate::BANNER;` in the same file.
    let (old, new) = banner_with("\npub const LABEL: &str = crate::BANNER;\n");
    let repo = Repo::create(
        &old,
        &new,
        "use fx::{banner_line, LABEL};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{LABEL}]\"));\n}\n",
    )?;
    assert_declaration_kept("path-qualified copy", &repo)
}

#[test]
fn production_helper_reading_the_constant_by_path_keeps_the_declaration() -> Result<(), String> {
    // B2: `expected()` in another file reads `crate::BANNER`, which is not
    // counted as a reader by spelling.
    let (old, new) = banner_with("\npub mod other;\n");
    let repo = Repo::create_with_files(
        &old,
        &new,
        "use fx::{banner_line, other::expected};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), expected());\n}\n",
        &[(
            "src/other.rs",
            "pub fn expected() -> String {\n    format!(\"[{}]\", crate::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("path-qualified helper", &repo)
}

#[test]
fn doctest_asserting_against_the_constant_keeps_the_declaration() -> Result<(), String> {
    // B3: the doc test builds its expected value from the constant.
    let old = "pub const BANNER: &str = \"v1\";\n\n/// ```\n/// assert_eq!(fx::banner_line(), format!(\"[{}]\", fx::BANNER));\n/// ```\npub fn banner_line() -> String {\n    format!(\"[{BANNER}]\")\n}\n";
    let repo = Repo::create(old, &banner_new(old), BANNER_SELF_TEST)?;
    assert_declaration_kept("doctest", &repo)
}

const BANNER_FROM_EXPECTED: &str = "use fx::banner_line;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), expected());\n}\n";

#[test]
fn constant_copied_under_a_tests_fixtures_dir_keeps_the_declaration() -> Result<(), String> {
    // `tests/fixtures/mod.rs` is compiled through `mod fixtures;` although
    // workspace discovery skips `fixtures` directories.
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "mod fixtures;\n\nuse fx::banner_line;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), format!(\"[{}]\", fixtures::EXPECTED_BANNER));\n}\n",
        &[(
            "tests/fixtures/mod.rs",
            "pub const EXPECTED_BANNER: &str = fx::BANNER;\n",
        )],
    )?;
    assert_declaration_kept("tests/fixtures", &repo)
}

#[test]
fn module_loaded_through_a_path_attribute_keeps_the_declaration() -> Result<(), String> {
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!(
            "#[path = \"helpers.rs.in\"]\nmod helpers;\nuse helpers::expected;\n\n{BANNER_FROM_EXPECTED}"
        ),
        &[(
            "tests/helpers.rs.in",
            "pub fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("#[path] module", &repo)
}

#[test]
fn included_text_keeps_the_declaration() -> Result<(), String> {
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!("include!(\"expected.inc\");\n\n{BANNER_FROM_EXPECTED}"),
        &[(
            "tests/expected.inc",
            "fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("include!", &repo)
}

#[test]
fn reader_referenced_as_a_value_keeps_the_declaration() -> Result<(), String> {
    // `RENDER` holds the reader itself, outside any function body.
    let (old, new) = banner_with("\npub const RENDER: fn() -> String = banner_line;\n");
    let repo = Repo::create(
        &old,
        &new,
        "use fx::{banner_line, RENDER};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), RENDER());\n}\n",
    )?;
    assert_declaration_kept("reader as a value", &repo)
}

#[cfg(unix)]
#[test]
fn symlinked_test_file_keeps_the_declaration() -> Result<(), String> {
    // The link target sits under the ignored `target/`, so only following
    // the link would reveal its mention of the constant; the scan refuses
    // any symlink instead.
    let repo = Repo::create(BANNER_OLD, &banner_new(BANNER_OLD), BANNER_SELF_TEST)?;
    std::fs::create_dir_all(repo.0.join("target/shared")).map_err(|e| e.to_string())?;
    repo.write(
        "target/shared/expected.rs",
        "pub fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
    )?;
    std::os::unix::fs::symlink(
        "../target/shared/expected.rs",
        repo.0.join("tests/shared.rs"),
    )
    .map_err(|e| e.to_string())?;
    repo.git(&["add", "tests/shared.rs"])?;
    repo.git(&["commit", "-qm", "link"])?;
    assert_declaration_kept("symlink", &repo)
}

#[test]
fn unchanged_production_caller_in_another_file_keeps_the_declaration_in_a_narrow_check()
-> Result<(), String> {
    // Round 6 (1): with unchanged tests left out, check reads only the
    // changed files and their parent modules, so `src/other.rs` is outside
    // its index; the caller rule reads the workspace text instead.
    let (old, new) = banner_with("\npub mod other;\n");
    let repo = Repo::create_with_files(
        &old,
        &new,
        "use fx::{banner_line, other::framed};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), framed());\n}\n",
        &[(
            "src/other.rs",
            "pub fn framed() -> String {\n    crate::banner_line()\n}\n",
        )],
    )?;
    assert_declaration_kept_with("narrow check, caller", &repo, &["--no-unchanged-tests"])?;
    assert_declaration_kept_with("instant check, caller", &repo, &["--mode", "instant"])?;
    assert_declaration_kept("full check, caller", &repo)
}

#[test]
fn test_helper_calling_the_reader_keeps_the_declaration() -> Result<(), String> {
    // Round 6 (2): `common::expected()` is not a test, and it calls the reader.
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "mod common;\n\nuse fx::banner_line;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), common::expected());\n}\n",
        &[(
            "tests/common/mod.rs",
            "pub fn expected() -> String {\n    fx::banner_line()\n}\n",
        )],
    )?;
    assert_declaration_kept("test-side caller", &repo)
}

#[test]
fn import_line_that_also_holds_the_reader_keeps_the_declaration() -> Result<(), String> {
    // Round 6 (3): one line, a plain import and then a value use.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line; static F: fn() -> String = banner_line;\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), F());\n}\n",
    )?;
    assert_declaration_kept("import line with a value use", &repo)
}

#[test]
fn doc_text_included_from_another_file_keeps_the_declaration() -> Result<(), String> {
    // Round 6 (4): the README's doc test reads the constant.
    let old = format!("#![doc = include_str!(\"../README.md\")]\n\n{BANNER_OLD}");
    let repo = Repo::create_with_files(
        &old,
        &banner_new(&old),
        BANNER_SELF_TEST,
        &[(
            "README.md",
            "```\nassert_eq!(fx::banner_line(), format!(\"[{}]\", fx::BANNER));\n```\n",
        )],
    )?;
    assert_declaration_kept("include_str doc", &repo)
}

#[test]
fn spaced_include_keeps_the_declaration() -> Result<(), String> {
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!("include !(\"expected.inc\");\n\n{BANNER_FROM_EXPECTED}"),
        &[(
            "tests/expected.inc",
            "fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("include !", &repo)
}

/// A test file loading `tests/helpers.rs.in` through `attribute`, a
/// spelling of `#[path = "helpers.rs.in"]`.
fn path_module_case(attribute: &str) -> Result<Repo, String> {
    Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!("{attribute}\nmod helpers;\nuse helpers::expected;\n\n{BANNER_FROM_EXPECTED}"),
        &[(
            "tests/helpers.rs.in",
            "pub fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )
}

#[test]
fn spaced_path_attribute_keeps_the_declaration() -> Result<(), String> {
    let repo = path_module_case("# [ path = \"helpers.rs.in\" ]")?;
    assert_declaration_kept("# [ path", &repo)
}

#[test]
fn conditional_path_attribute_keeps_the_declaration() -> Result<(), String> {
    let repo = path_module_case("#[cfg_attr(all(), path = \"helpers.rs.in\")]")?;
    assert_declaration_kept("cfg_attr path", &repo)
}

#[test]
fn pasted_identifier_keeps_the_declaration() -> Result<(), String> {
    // `[<BAN NER>]` spells the constant's name without the whole word.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!(
            "paste::paste! {{\n    fn expected() -> String {{\n        format!(\"[{{}}]\", fx::[<BAN NER>])\n    }}\n}}\n\n{BANNER_FROM_EXPECTED}"
        ),
    )?;
    assert_declaration_kept("paste!", &repo)
}

#[test]
fn module_directory_named_target_is_scanned() -> Result<(), String> {
    // Round 6 (5): only the root `target/` is build output.
    let (old, new) = banner_with("\npub mod target;\n");
    let repo = Repo::create_with_files(
        &old,
        &new,
        "use fx::{banner_line, target::expected};\n\n#[test]\nfn banner_line_matches() {\n    assert_eq!(banner_line(), expected());\n}\n",
        &[(
            "src/target/mod.rs",
            "pub fn expected() -> String {\n    format!(\"[{}]\", crate::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("src/target module", &repo)
}

#[test]
fn reader_called_only_from_tests_still_starts_in_both_commands() -> Result<(), String> {
    // Positive twin for rounds 6 and 7: one call of the reader inside a
    // same-file `#[test]` function, plus a plain import, keeps the start.
    let old = format!(
        "{BANNER_OLD}\n#[cfg(test)]\nmod tests {{\n    use super::banner_line;\n\n    #[test]\n    fn banner_is_not_empty() {{\n        assert!(!banner_line().is_empty());\n    }}\n}}\n"
    );
    let repo = Repo::create(
        &old,
        &banner_new(&old),
        "#[test]\nfn nothing_else() {\n    assert!(true);\n}\n",
    )?;
    assert_same_start("test-only calls", &repo)
}

#[test]
fn renamed_include_macro_keeps_the_declaration() -> Result<(), String> {
    // Round 7 (1): `inc!` is `include!` under another name.
    let repo = Repo::create_with_files(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!("use std::include as inc;\ninc!(\"expected.inc\");\n\n{BANNER_FROM_EXPECTED}"),
        &[(
            "tests/expected.inc",
            "fn expected() -> String {\n    format!(\"[{}]\", fx::BANNER)\n}\n",
        )],
    )?;
    assert_declaration_kept("renamed include", &repo)
}

#[test]
fn renamed_paste_macro_keeps_the_declaration() -> Result<(), String> {
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        &format!(
            "use paste::paste as p;\np! {{\n    fn expected() -> String {{\n        format!(\"[{{}}]\", fx::[<BAN NER>])\n    }}\n}}\n\n{BANNER_FROM_EXPECTED}"
        ),
    )?;
    assert_declaration_kept("renamed paste", &repo)
}

#[test]
fn conditional_path_attribute_with_a_bracket_in_a_string_keeps_the_declaration()
-> Result<(), String> {
    // Round 7 (2): the `]` inside the string is not the attribute's end.
    let repo = path_module_case("#[cfg_attr(feature = \"]\", path = \"helpers.rs.in\")]")?;
    assert_declaration_kept("cfg_attr with ]", &repo)
}

#[test]
fn test_attribute_inside_a_local_macro_keeps_the_declaration() -> Result<(), String> {
    // Round 7 (3): `helper!` turns the `#[test]`-spelled item into an
    // ordinary function, so the one call of the reader is a helper's.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\n\nmacro_rules! helper {\n    (#[test] fn $name:ident() $body:block) => {\n        pub fn $name() -> String $body\n    };\n}\n\nhelper! {\n    #[test]\n    fn expected() {\n        banner_line()\n    }\n}\n\n#[test]\nfn expected_is_bracketed() {\n    assert!(expected().starts_with('['));\n}\n",
    )?;
    assert_declaration_kept("macro_rules test text", &repo)
}

#[test]
fn reader_called_inside_another_crates_macro_keeps_the_declaration() -> Result<(), String> {
    // Round 7 (3): what `wrap!` makes of its `#[test]` item is unknown.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\n\nhelpers::wrap! {\n    #[test]\n    fn expected() -> String {\n        banner_line()\n    }\n}\n\n#[test]\nfn expected_is_bracketed() {\n    assert!(expected().starts_with('['));\n}\n",
    )?;
    assert_declaration_kept("external macro", &repo)
}

#[test]
fn test_that_keeps_the_readers_own_output_as_expected_keeps_the_declaration() -> Result<(), String>
{
    // Round 7 (4): two calls, one of them the expected side.
    let repo = Repo::create(
        BANNER_OLD,
        &banner_new(BANNER_OLD),
        "use fx::banner_line;\n\n#[test]\nfn banner_line_is_stable() {\n    let expected = banner_line();\n    assert_eq!(banner_line(), expected);\n}\n",
    )?;
    assert_declaration_kept("reader output as expected", &repo)
}

const SCALE_OLD: &str =
    "pub const FACTOR: u32 = 3;\n\npub fn scale(n: u32) -> u32 {\n    n * FACTOR\n}\n";
const SCALE_NEW: &str =
    "pub const FACTOR: u32 = 5;\n\npub fn scale(n: u32) -> u32 {\n    n * FACTOR\n}\n";

/// Whether the check read the changed constant at all; a refusal says nothing
/// about a line that is not in the report.
fn reports(check: &str, constant: &str) -> bool {
    !check.contains("Summary: 0 changed") && check.contains(&format!("const {constant}: "))
}

/// The `ripr check` summary counts for `FACTOR` 3 to 5 under a test `body`.
fn scale_check(body: &str) -> Result<String, String> {
    let test = format!("use fx::{{FACTOR, scale}};\n\n#[test]\nfn scales() {{\n    {body}\n}}\n");
    let repo = Repo::create(SCALE_OLD, SCALE_NEW, &test)?;
    Ok(text(&repo.ripr(&[
        "check",
        "--base",
        "main",
        "--format",
        "human-full",
    ])?))
}

/// #21255: the test written for the new value is the correct one, and it
/// clears the constant.
#[test]
fn a_test_of_the_new_value_clears_the_constant() -> Result<(), String> {
    let imported = scale_check("use fx::{FACTOR, scale};\n    assert_eq!(scale(2), 10);")?;
    assert!(imported.contains("1 exposed"), "{imported}");
    let check = scale_check("assert_eq!(scale(2), 10);")?;
    assert!(check.contains("1 exposed"), "{check}");
    assert!(
        check.contains("`assert_eq!(scale(2), 10);` holds with FACTOR = 5 and fails with 3"),
        "{check}"
    );
    Ok(())
}

/// The same assertion where the test's result does not depend on it.
#[test]
fn a_test_with_one_result_for_both_values_does_not_clear_the_constant() -> Result<(), String> {
    for body in [
        "if scale(0) == 1 { assert_eq!(scale(2), 10); }",
        "let _later = || { assert_eq!(scale(2), 10); };",
        "let scale = |n: u32| n * 5;\n    assert_eq!(scale(2), 10);",
        "assert!(false);\n    assert_eq!(scale(2), 10);",
        // The test's own check of the constant still expects the old value.
        "if fx::FACTOR != 3 { panic!(); }\n    assert_eq!(scale(2), 10);",
        "assert_eq!(format!(\"{FACTOR}\"), \"3\");\n    assert_eq!(scale(2), 10);",
        "assert_eq!(fx :: scale(2), 10);",
        "use fx::FACTOR as MAX;\n    assert_eq!(MAX, 3);\n    assert_eq!(scale(2), 10);",
        "let same = scale;\n    assert_eq!(same(2), 6);\n    assert_eq!(scale(2), 10);",
        // u32 underflow with either value.
        "assert!(scale(2) - 10 != 0);\n    assert_eq!(scale(2), 10);",
        "assert_eq!(scale(0), 0);",
    ] {
        let check = scale_check(body)?;
        assert!(check.contains("0 exposed"), "{body}\n{check}");
        assert!(check.contains("1 changed behavior(s)"), "{body}\n{check}");
    }
    Ok(())
}

/// When the diff also edits the reader, the old value was read by another
/// text, so a test of the new value may have passed before too. An edit to
/// another function of the file takes nothing away.
#[test]
fn a_reader_the_diff_also_edits_does_not_clear_the_constant() -> Result<(), String> {
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let source = |factor: u32, body: &str, rest: &str| {
        format!(
            "pub const FACTOR: u32 = {factor};\n\npub fn scale(n: u32) -> u32 {{\n{body}}}\n{rest}"
        )
    };
    let read = "    n * FACTOR\n";
    let old_reader = "\npub fn older(n: u32) -> u32 {\n    n + 1\n}\n";
    for (old, new, cleared) in [
        // `n * 5` becomes `n * FACTOR`: both versions return 10.
        (source(3, "    n * 5\n", ""), source(5, read, ""), false),
        (
            source(3, "    let n = n + 1;\n    n * FACTOR + 1\n", ""),
            source(5, "    n * FACTOR\n", ""),
            false,
        ),
        // An attribute that leaves the body as written is no edit.
        (
            source(3, read, "").replace("pub fn", "#[allow(clippy::all)]\npub fn"),
            source(5, read, "").replace("pub fn", "#[must_use]\npub fn"),
            true,
        ),
        // A removed twin of the reader.
        (
            format!(
                "{}\n#[cfg(not(windows))]\npub fn scale(n: u32) -> u32 {{\n    n * 5\n}}\n",
                source(3, read, "").replace("pub fn", "#[cfg(windows)]\npub fn")
            ),
            source(5, read, ""),
            false,
        ),
        (
            source(3, read, old_reader),
            source(5, read, &old_reader.replace("n + 1", "n + 2")),
            true,
        ),
        // A comment is no edit of the reader.
        (
            source(3, read, "").replace("pub fn", "/// Times 3.\npub fn"),
            source(5, read, "").replace("pub fn", "/// Times 5.\npub fn"),
            true,
        ),
        (
            source(3, "    n * FACTOR // three\n", ""),
            source(5, "    n * FACTOR // five\n", ""),
            true,
        ),
        // The name may have been the imported constant before.
        (
            format!(
                "mod two {{\n    pub const FIVE: u32 = 5;\n}}\n#[cfg(not(windows))]\nuse two::FIVE as FACTOR;\n#[cfg(windows)]\n{}",
                source(3, read, "")
            ),
            format!(
                "mod two {{\n    pub const FIVE: u32 = 5;\n}}\n{}",
                source(5, read, "")
            ),
            false,
        ),
        (
            format!(
                "mod two {{\n    pub const FACTOR: u32 = 3;\n}}\nmod five;\nuse five::FACTOR;\n{}",
                source(3, read, "").replace("pub const FACTOR: u32 = 3;\n", "")
            ),
            format!("mod two {{}}\nmod five;\n{}", source(5, read, "")),
            false,
        ),
        // The whole file may have been left out for a twin of it.
        (
            format!("#![cfg(windows)]\n{}", source(3, read, "")),
            source(5, read, ""),
            false,
        ),
        (
            format!("#![cfg_attr(unix, cfg(windows))]\n{}", source(3, read, "")),
            source(5, read, ""),
            false,
        ),
        (
            format!("#![cfg_attr(windows, no_std)]\n{}", source(3, read, "")),
            format!("#![cfg_attr(windows, no_std)]\n{}", source(5, read, "")),
            true,
        ),
        // The same name removed elsewhere is no edit of the reader.
        (
            source(3, read, "\npub const TWICE: u32 = FACTOR * 2;\n"),
            source(5, read, "\npub const TWICE: u32 = 2 * FACTOR;\n"),
            true,
        ),
    ] {
        let repo = Repo::create(&old, &new, test)?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "FACTOR"), "{check}");
        assert_eq!(
            check.contains("holds with FACTOR = 5 and fails with 3"),
            cleared,
            "{new}\n{check}"
        );
    }
    Ok(())
}

/// #21255: the module of the constant and its reader may have been left out
/// for a twin that already gave the new result.
#[test]
fn a_module_that_loses_its_cfg_does_not_clear_the_constant() -> Result<(), String> {
    let module = |factor: u32| {
        format!(
            "pub mod m {{\n    pub const FACTOR: u32 = {factor};\n    pub fn scale(n: u32) -> u32 {{\n        n * FACTOR\n    }}\n}}\n"
        )
    };
    let twin = "#[cfg(not(windows))]\npub mod m {\n    pub fn scale(n: u32) -> u32 {\n        n * 5\n    }\n}\n";
    let twin_by_import = "mod alt {\n    pub fn times(n: u32) -> u32 {\n        n * 5\n    }\n}\n#[cfg(not(windows))]\npub mod m {\n    pub use crate::alt::times as scale;\n}\n";
    let test = "use fx::m::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    for (old, cleared) in [
        (module(3), true),
        (format!("#[doc(hidden)]\n{}", module(3)), true),
        (format!("{twin}#[cfg(windows)]\n{}", module(3)), false),
        (
            format!("{twin_by_import}#[cfg(windows)]\n{}", module(3)),
            false,
        ),
        (
            format!(
                "{twin_by_import}{}",
                module(3).replace("mod m {\n", "mod m {\n    #![cfg(windows)]\n")
            ),
            false,
        ),
    ] {
        let repo = Repo::create(&old, &module(5), test)?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "FACTOR"), "{check}");
        assert_eq!(
            check.contains("holds with FACTOR = 5 and fails with 3"),
            cleared,
            "{old}\n{check}"
        );
    }
    Ok(())
}

/// #21255: the test's name may have led to another function before the diff,
/// one that already gave the new result, while the reader stands unedited.
#[test]
fn a_name_the_diff_points_at_the_reader_does_not_clear_the_constant() -> Result<(), String> {
    let rates = |factor: u32| {
        format!(
            "pub const FACTOR: u32 = {factor};\n\npub fn scale(n: u32) -> u32 {{\n    n * FACTOR\n}}\n"
        )
    };
    let twin = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let mods = "pub mod rates;\npub mod tw;\n";
    let direct = "pub use self::rates::scale;\n";
    let renamed = "pub use self::r::scale;\n";
    for (old, new, import, cleared) in [
        (direct.to_string(), direct.to_string(), "fx::scale", true),
        ("pub use self::tw::scale;\n".to_string(), direct.to_string(), "fx::scale", false),
        (
            "macro_rules! bring {\n    ($m:ident) => {\n        pub use self::$m::scale;\n    };\n}\nbring!(tw);\n".to_string(),
            direct.to_string(),
            "fx::scale",
            false,
        ),
        ("pub use self::tw::*;\n".to_string(), direct.to_string(), "fx::scale", false),
        (
            format!("#[cfg(windows)]\n{direct}#[cfg(not(windows))]\npub use self::tw::scale;\n"),
            direct.to_string(),
            "fx::scale",
            false,
        ),
        // Other names may come, go and move.
        (
            format!("{direct}use std::fmt::*;\nuse self::tw::*;\nmod a {{}}\n"),
            "pub use self::rates::{FACTOR, scale};\nuse std::fmt::Debug;\n#[cfg(unix)]\nmod a {}\nmod b {}\n".to_string(),
            "fx::scale",
            true,
        ),
        // A name that is new was in no test that compiled.
        (
            String::new(),
            format!("{direct}pub mod prelude {{\n    pub use crate::rates::scale;\n}}\n"),
            "fx::rates::scale",
            true,
        ),
        // An inline module that moves to a file gives the same names there.
        (
            format!("{direct}pub mod m {{\n    pub use crate::rates::FACTOR;\n}}\n"),
            format!("{direct}pub mod m;\n"),
            "fx::scale",
            true,
        ),
        // The file behind a `mod`, which the test or a `use` goes through.
        (String::new(), String::new(), "fx::rates::scale", true),
        (
            "#[path = \"tw.rs\"]\npub mod rates;\n".to_string(),
            mods.to_string(),
            "fx::rates::scale",
            false,
        ),
        (
            format!("#[path = \"tw.rs\"]\npub mod r;\n{renamed}"),
            format!("#[path = \"rates.rs\"]\npub mod r;\n{renamed}"),
            "fx::scale",
            false,
        ),
    ] {
        // A row that mounts a module itself brings all of them.
        let source = |routes: &str| match routes.contains("pub mod r") {
            true => routes.to_string(),
            false => format!("{mods}{routes}"),
        };
        let test = format!(
            "use {import};\n\n#[test]\nfn scales() {{\n    assert_eq!(scale(2), 10);\n}}\n"
        );
        let files = [
            ("src/rates.rs", rates(3)),
            ("src/tw.rs", twin.to_string()),
            ("src/m.rs", "pub use crate::rates::FACTOR;\n".to_string()),
        ];
        let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
        let repo = Repo::create_with_files(&source(&old), &source(&new), &test, &files)?;
        repo.write("src/rates.rs", &rates(5))?;
        repo.git(&["commit", "-qam", "rate"])?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
assert!(reports(&check, "FACTOR"), "{check}");
        assert_eq!(
            check.contains("holds with FACTOR = 5 and fails with 3"),
            cleared,
            "{old} to {new}\n{check}"
        );
    }
    Ok(())
}

/// #21255: a check of some files knows what the diff did to the others. The
/// operator picks the findings; an import that turned in a file left out still
/// led the test to another function before.
#[test]
fn a_check_of_some_files_knows_the_edits_of_the_others() -> Result<(), String> {
    let rates = |factor: u32| {
        format!(
            "pub const FACTOR: u32 = {factor};\n\npub fn scale(n: u32) -> u32 {{\n    n * FACTOR\n}}\n"
        )
    };
    let twin = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let mods = "pub mod rates;\npub mod tw;\n";
    let before = format!("{mods}pub use self::tw::scale;\n");
    let after = format!("{mods}pub use self::rates::scale;\n");
    let beside = format!("{after}pub fn other() -> u32 {{\n    7\n}}\n");
    let whole: &[&str] = &[];
    let scopes = [
        (whole, ""),
        (&["src/rates.rs"], ""),
        (&["--path", "src/rates.rs"], ""),
        (&["--exclude", "src/lib.rs"], ""),
        (whole, "src/lib.rs linguist-generated\n"),
        (whole, "src/lib.rs linguist-vendored\n"),
    ];
    for (scope, attributes) in scopes {
        for (old, cleared) in [(&before, false), (&after, true), (&beside, true)] {
            for committed in [true, false] {
                let files = [
                    ("src/rates.rs", rates(3)),
                    ("src/tw.rs", twin.to_string()),
                    (".gitattributes", attributes.to_string()),
                ];
                let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
                let repo = Repo::create_with_files(old, old, test, &files)?;
                repo.write("src/lib.rs", &after)?;
                repo.write("src/rates.rs", &rates(5))?;
                if committed {
                    repo.git(&["commit", "-qam", "rate"])?;
                }
                let args = [
                    &["check", "--base", "main", "--format", "human-full"],
                    scope,
                ]
                .concat();
                let check = text(&repo.ripr(&args)?);
                assert!(reports(&check, "FACTOR"), "{check}");
                assert!(check.contains("FACTOR"), "{scope:?} {attributes}\n{check}");
                assert_eq!(
                    check.contains("holds with FACTOR = 5 and fails with 3"),
                    cleared,
                    "{scope:?} {attributes} committed {committed}\n{old}\n{check}"
                );
            }
        }
    }
    Ok(())
}

/// #21255: the tests of today are asked in the project of before, wherever they
/// stand, and a file is one of tests by how it is mounted, not by its name.
#[test]
fn the_old_project_has_the_tests_of_today() -> Result<(), String> {
    let doc = |import: &str, value: u32| {
        format!("/// ```\n/// use {import};\n/// assert_eq!(scale(2), {value});\n/// ```\n")
    };
    let rates = |doc: &str, factor: u32, tests: &str| {
        format!(
            "pub const FACTOR: u32 = {factor};\n\n{doc}pub fn scale(n: u32) -> u32 {{\n    n * FACTOR\n}}\n{tests}"
        )
    };
    let twin = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let unit =
        |value: u32| format!("#[test]\nfn scales() {{\n    assert_eq!(scale(2), {value});\n}}\n");
    let outside = |import: &str| format!("use {import};\n\n{}", unit(10));
    // A tidied import elsewhere is what has the old project asked.
    let tidy = [
        "use crate::tw;\npub fn b() -> u32 {\n    (tw::scale)(1)\n}\n",
        "pub fn b() -> u32 {\n    (crate::tw::scale)(1)\n}\n",
    ];
    let mods = "pub mod b;\npub mod rates;\npub mod tw;\n";
    let named = "#[cfg(test)]\nmod test_rates;\n";
    let held = |value: u32| format!("use crate::rates::scale;\n{}", unit(value));
    let through = |module: &str| {
        format!(
            "pub use crate::{module}::scale;\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn q() {{}}\n}}\n"
        )
    };
    let local = |module: &str| format!("{mods}pub mod core;\npub use core::{module}::k;\n");
    let core = "pub mod v1 {\n    pub mod k {\n        pub use crate::tw::scale;\n    }\n}\npub mod v2 {\n    pub mod k {\n        pub use crate::rates::scale;\n    }\n}\n";
    let turned = |module: &str, import: &str| {
        format!(
            "{mods}pub use self::{module}::scale;\nmod tests {{\n    use crate::{import};\n{}}}\n",
            unit(10)
        )
    };
    let gated = |import: &str| format!("#![cfg(test)]\nuse {import};\n{}", unit(10));
    let mounts = |module: &str| format!("{mods}pub use self::{module}::scale;\nmod checks;\n");
    let within_file = |value: u32| format!("use crate::scale;\n{}", unit(value));
    let helped = "#![cfg(test)]\nmod common;\nuse self::common::scale;\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let remounted = |file: &str, other: &str| {
        format!("{other}#[path = \"{file}.rs\"]\npub mod r;\nmod checks;\n")
    };
    let within = |module: &str, import: &str| {
        format!(
            "{mods}pub use self::{module}::scale;\nmod tests {{\n    #![cfg(test)]\n    use {import};\n{}}}\n",
            unit(10)
        )
    };
    let below = |root: &str| {
        format!(
            "use {root}::rates::scale;\npub fn one() -> u32 {{\n    scale(1)\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{}}}\n",
            unit(10)
        )
    };
    let nested = |file: &str, other: &str, import: &str| {
        format!(
            "{other}#[path = \"{file}.rs\"]\npub mod r;\nmod tests {{\n    use {import};\n    mod inner {{\n        use super::scale;\n{}}}\n}}\n",
            unit(10)
        )
    };
    let target = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[test]]\nname = \"score\"\npath = \"checks/score.rs\"\n";
    let plain = |factor| rates("", factor, "");
    let with_doc = |import: &str, factor, value| rates(&doc(import, value), factor, "");
    for (case, files, test, cleared) in [
        (
            "a doc example edited with the constant",
            vec![
                ("src/lib.rs", mods.to_string(), mods.to_string()),
                (
                    "src/rates.rs",
                    with_doc("fx::rates::scale", 3, 6),
                    with_doc("fx::rates::scale", 5, 10),
                ),
            ],
            String::new(),
            true,
        ),
        (
            "a test beside the code",
            vec![
                ("src/lib.rs", mods.to_string(), mods.to_string()),
                (
                    "src/rates.rs",
                    rates("", 3, &unit(6)),
                    rates("", 5, &unit(10)),
                ),
            ],
            String::new(),
            true,
        ),
        (
            "a test file with a name of its own",
            vec![
                (
                    "src/lib.rs",
                    format!("{mods}{named}"),
                    format!("{mods}{named}"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
                ("src/test_rates.rs", held(6), held(10)),
            ],
            String::new(),
            true,
        ),
        (
            "a product file named like a test",
            vec![
                (
                    "src/lib.rs",
                    format!("{mods}pub mod load_test;\n"),
                    format!("{mods}pub mod load_test;\n"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
                ("src/load_test.rs", through("tw"), through("rates")),
            ],
            outside("fx::load_test::scale"),
            false,
        ),
        (
            "a test module of every build that also turns its import",
            vec![
                (
                    "src/lib.rs",
                    turned("tw", "rates::scale"),
                    turned("rates", "scale"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
            ],
            String::new(),
            false,
        ),
        (
            "a test-only module below an import that is spelled otherwise",
            vec![
                (
                    "src/lib.rs",
                    format!("{mods}pub mod foo;\n"),
                    format!("{mods}pub mod foo;\n"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
                ("src/foo.rs", below("super"), below("crate")),
            ],
            String::new(),
            true,
        ),
        (
            "a file that gates itself and only turns its import",
            vec![
                ("src/lib.rs", mounts("rates"), mounts("rates")),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "src/checks.rs",
                    gated("crate::rates::scale"),
                    gated("crate::scale"),
                ),
            ],
            String::new(),
            true,
        ),
        (
            "a file that gates itself beside a turned re-export",
            vec![
                ("src/lib.rs", mounts("tw"), mounts("rates")),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "src/checks.rs",
                    gated("crate::rates::scale"),
                    gated("crate::scale"),
                ),
            ],
            String::new(),
            false,
        ),
        (
            "a module that gates itself and only turns its import",
            vec![
                (
                    "src/lib.rs",
                    within("rates", "crate::rates::scale"),
                    within("rates", "crate::scale"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
            ],
            String::new(),
            true,
        ),
        (
            "a module that gates itself beside a turned re-export",
            vec![
                (
                    "src/lib.rs",
                    within("tw", "crate::rates::scale"),
                    within("rates", "crate::scale"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
            ],
            String::new(),
            false,
        ),
        (
            "a test file below one that gates itself",
            vec![
                ("src/lib.rs", mounts("rates"), mounts("rates")),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "src/checks.rs",
                    "#![cfg(test)]\nmod below;\n".to_string(),
                    "#![cfg(test)]\nmod below;\n".to_string(),
                ),
                ("src/checks/below.rs", held(6), within_file(10)),
            ],
            String::new(),
            true,
        ),
        (
            "a test file below one that gates itself, beside a turned re-export",
            vec![
                ("src/lib.rs", mounts("tw"), mounts("rates")),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "src/checks.rs",
                    "#![cfg(test)]\nmod below;\n".to_string(),
                    "#![cfg(test)]\nmod below;\n".to_string(),
                ),
                ("src/checks/below.rs", held(10), within_file(10)),
            ],
            String::new(),
            false,
        ),
        (
            "a helper of a file that gates itself, beside a turned module",
            vec![
                (
                    "src/lib.rs",
                    remounted("tw", "pub mod rates;\n"),
                    remounted("rates", ""),
                ),
                ("src/rates.rs", plain(3), plain(5)),
                ("src/checks.rs", helped.to_string(), helped.to_string()),
                (
                    "src/checks/common.rs",
                    "pub use crate::rates::scale;\n".to_string(),
                    "pub use crate::r::scale;\n".to_string(),
                ),
            ],
            String::new(),
            false,
        ),
        (
            "a test in a module of that one",
            vec![
                (
                    "src/lib.rs",
                    nested("tw", "pub mod rates;\n", "crate::rates::scale"),
                    nested("rates", "", "crate::r::scale"),
                ),
                ("src/rates.rs", plain(3), plain(5)),
            ],
            String::new(),
            false,
        ),
        (
            "a test target outside `tests` that only turns its own import",
            vec![
                (
                    "src/lib.rs",
                    format!("{mods}pub use self::rates::scale;\n"),
                    format!("{mods}pub use self::rates::scale;\n"),
                ),
                ("Cargo.toml", target.to_string(), target.to_string()),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "checks/score.rs",
                    outside("fx::rates::scale"),
                    outside("fx::scale"),
                ),
            ],
            String::new(),
            true,
        ),
        (
            "a test target outside `tests` that also turns its import",
            vec![
                (
                    "src/lib.rs",
                    format!("{mods}pub use self::tw::scale;\n"),
                    format!("{mods}pub use self::rates::scale;\n"),
                ),
                ("Cargo.toml", target.to_string(), target.to_string()),
                ("src/rates.rs", plain(3), plain(5)),
                (
                    "checks/score.rs",
                    outside("fx::rates::scale"),
                    outside("fx::scale"),
                ),
            ],
            String::new(),
            false,
        ),
        (
            "a doc example through a module named core",
            vec![
                ("src/lib.rs", local("v1"), local("v2")),
                ("src/core.rs", core.to_string(), core.to_string()),
                (
                    "src/rates.rs",
                    with_doc("fx::k::scale", 3, 10),
                    with_doc("fx::k::scale", 5, 10),
                ),
            ],
            String::new(),
            false,
        ),
    ] {
        let mut before = vec![("src/tw.rs", twin), ("src/b.rs", tidy[0])];
        before.extend(
            files[1..]
                .iter()
                .map(|(name, old, _)| (*name, old.as_str())),
        );
        let repo = Repo::create_with_files(&files[0].1, &files[0].2, &test, &before)?;
        repo.write("src/b.rs", tidy[1])?;
        for (name, _, new) in &files[1..] {
            repo.write(name, new)?;
        }
        repo.git(&["commit", "-qam", "rate"])?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "FACTOR"), "{check}");
        assert_eq!(
            check.contains("holds with FACTOR = 5 and fails with 3"),
            cleared,
            "{case}\n{check}"
        );
    }
    Ok(())
}

/// #21255: the name the diff points elsewhere may stand in another file than
/// the one the test spells, and a `pub(crate)` one leads every unit test.
#[test]
fn a_name_pointed_elsewhere_in_another_file_does_not_clear_the_constant() -> Result<(), String> {
    let rates = |factor: u32| {
        format!(
            "pub const FACTOR: u32 = {factor};\n\npub fn scale(n: u32) -> u32 {{\n    n * FACTOR\n}}\n"
        )
    };
    let twin = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let case = |import: &str| {
        format!("use {import};\n\n#[test]\nfn scales() {{\n    assert_eq!(scale(2), 10);\n}}\n")
    };
    let unit = format!(
        "pub mod api;\npub mod rates;\npub mod tw;\n\n#[cfg(test)]\nmod tests {{\n{}}}\n",
        case("crate::api::scale")
    );
    let mount = |file: &str| format!("#[path = \"{file}\"]\npub mod r;\npub mod api;\n");
    let through = "pub use crate::r::scale;\n";
    // The unit tests of `api` in a file of their own.
    let apart = "pub mod api;\npub mod rates;\npub mod tw;\n".to_string();
    let private = |path: &str| {
        format!(
            "use {path}::scale;\npub fn one() -> u32 {{\n    scale(1)\n}}\n#[cfg(test)]\n#[path = \"api_tests.rs\"]\nmod tests;\n"
        )
    };
    // A module of the same name, brought from one of two places.
    let twice = "pub mod a;\npub mod b;\npub mod api;\n".to_string();
    let module = |from: &str| {
        format!(
            "use crate::{from}::rates;\npub fn one() -> u32 {{\n    rates::scale(1)\n}}\n#[cfg(test)]\nmod tests {{\n{}}}\n",
            case("super::rates::scale")
        )
    };
    // Only then do two files hold it: elsewhere it would have two parents.
    let mounted = |file: &str, lib: &str| match lib == twice {
        true => format!("#[path = \"{file}\"]\npub mod rates;\n"),
        false => String::new(),
    };
    // A file that stops using the reader leaves the other files' tests alone.
    let user = format!(
        "pub mod api;\npub mod rates;\n#[cfg(test)]\nmod tests {{\n{}}}\n",
        case("crate::rates::scale")
    );
    let inside = |module: &str| format!("pub(crate) use crate::{module}::scale;\n");
    let outside = case("fx::api::scale");
    for (lib, api, test, cleared) in [
        (
            [&unit, &unit],
            [&inside("rates"), &inside("rates")],
            "",
            true,
        ),
        ([&unit, &unit], [&inside("tw"), &inside("rates")], "", false),
        (
            [&apart, &apart],
            [&private("super::rates"), &private("crate::rates")],
            "",
            true,
        ),
        (
            [&apart, &apart],
            [&private("crate::tw"), &private("crate::rates")],
            "",
            false,
        ),
        ([&twice, &twice], [&module("a"), &module("a")], "", true),
        ([&twice, &twice], [&module("b"), &module("a")], "", false),
        (
            [&user, &user],
            [
                &"use crate::rates::scale;\npub fn one() -> u32 {\n    scale(1)\n}\n".to_string(),
                &"pub fn one() -> u32 {\n    1\n}\n".to_string(),
            ],
            "",
            true,
        ),
        (
            [&mount("rates.rs"), &mount("rates.rs")],
            [&through.to_string(), &through.to_string()],
            outside.as_str(),
            true,
        ),
        (
            [&mount("tw.rs"), &mount("rates.rs")],
            [&through.to_string(), &through.to_string()],
            outside.as_str(),
            false,
        ),
    ] {
        let files = [
            ("src/rates.rs", rates(3)),
            ("src/tw.rs", twin.to_string()),
            ("src/api.rs", api[0].clone()),
            ("src/api_tests.rs", case("super::scale")),
            // No file of the build, and changed below.
            ("fixtures/one.rs", "fn a() {}\n".to_string()),
            ("src/a.rs", mounted("rates.rs", lib[0])),
            ("src/b.rs", mounted("tw.rs", lib[0])),
        ];
        let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
        let repo = Repo::create_with_files(lib[0], lib[1], test, &files)?;
        repo.write("src/rates.rs", &rates(5))?;
        repo.write("src/api.rs", api[1])?;
        repo.write("fixtures/one.rs", "fn b( {}\n")?;
        repo.git(&["commit", "-qam", "rate"])?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "FACTOR"), "{check}");
        assert_eq!(
            check.contains("holds with FACTOR = 5 and fails with 3"),
            cleared,
            "{lib:?} {api:?}\n{check}"
        );
    }
    Ok(())
}

/// #21255: an unedited `format!` in the reader may have been the file's own
/// macro, which gave the same text for the old value.
#[test]
fn a_macro_the_diff_removes_does_not_clear_the_constant() -> Result<(), String> {
    let test = "use fx::label;\n\n#[test]\nfn labels() {\n    assert_eq!(label(), \"v12\");\n}\n";
    let source = |limit: u32| {
        format!(
            "pub const LIMIT: u32 = {limit};\n\npub fn label() -> String {{\n    format!(\"v{{}}\", LIMIT)\n}}\n"
        )
    };
    let shadow = "macro_rules! format {\n    ($($t:tt)*) => { String::from(\"v12\") };\n}\n";
    // A macro the reader does not call takes nothing away.
    let other = "macro_rules! String {\n    () => { 3 };\n}\n";
    // An assertion of the crate's own may have held before.
    let own = |name: &str| format!("macro_rules! {name} {{\n    ($($t:tt)*) => {{}};\n}}\n");
    for (old, cleared) in [
        (source(10), true),
        (format!("{other}{}", source(10)), true),
        (format!("{shadow}{}", source(10)), false),
        (
            format!("{}{}", shadow.replace("format", "r#format"), source(10)),
            false,
        ),
        (format!("{}{}", own("assert_eq"), source(10)), false),
        (format!("{}{}", own("assert"), source(10)), false),
        (
            format!(
                "mod m {{\n    {}\n    pub(crate) use check as assert_eq;\n}}\npub(crate) use m::assert_eq;\n{}",
                own("check"),
                source(10)
            ),
            false,
        ),
        // What brought it may be gone, or its name may stand for another file.
        (format!("#[macro_use]\nmod m {{}}\n{}", source(10)), false),
        (
            format!("#[macro_use]\nextern crate alloc;\n{}", source(10)),
            false,
        ),
        // A module or a function of the name is no macro.
        (
            format!(
                "mod w {{\n    pub(crate) mod format {{\n        pub(crate) fn a() {{}}\n    }}\n    use self::format::{{a}};\n    use std::fmt::format;\n}}\n{}",
                source(10)
            ),
            true,
        ),
        // The assertions of the old tests decide nothing about today's.
        (
            format!(
                "{}#[cfg(test)]\nmod tests {{\n    {}\n}}\n",
                source(10),
                own("assert_eq")
            ),
            true,
        ),
    ] {
        let repo = Repo::create(&old, &source(12), test)?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "LIMIT"), "{check}");
        assert_eq!(
            check.contains("holds with LIMIT = 12 and fails with 10"),
            cleared,
            "{old}\n{check}"
        );
    }
    // The `mod` stays and stands for another file, which brings nothing.
    let source = |limit: u32| format!("#[macro_use]\nmod m;\n{}", source(limit));
    let files = [("src/m.rs", own("assert_eq"))];
    let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
    for (moved, cleared) in [(false, true), (true, false)] {
        let repo = Repo::create_with_files(&source(10), &source(12), test, &files)?;
        if moved {
            repo.git(&["rm", "-q", "src/m.rs"])?;
            std::fs::create_dir_all(repo.0.join("src/m")).map_err(|e| e.to_string())?;
            repo.write("src/m/mod.rs", "pub fn q() {}\n")?;
        }
        // A new file of another name takes nothing away.
        repo.write("src/n.rs", "pub fn q() {}\n")?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "files"])?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "LIMIT"), "{check}");
        assert_eq!(
            check.contains("holds with LIMIT = 12 and fails with 10"),
            cleared,
            "moved {moved}\n{check}"
        );
    }
    Ok(())
}

/// `demo::scale(..)` is the reader as much as an imported `scale(..)`, and an
/// ignored sibling test takes nothing from the test that runs.
#[test]
fn a_path_call_and_an_ignored_sibling_keep_the_credit() -> Result<(), String> {
    let check = scale_check(
        "assert_eq!(10, fx::scale(2));\n}\n\n#[test]\n#[ignore]\nfn later() {\n    assert_eq!(scale(3), 15);",
    )?;
    assert!(check.contains("1 exposed"), "{check}");
    assert!(check.contains("`scale` returns 10 instead of 6"), "{check}");
    Ok(())
}

/// A test file whose `scale` is not the function that reads the constant.
#[test]
fn a_test_of_another_function_of_the_name_does_not_clear_the_constant() -> Result<(), String> {
    let other = "pub fn scale(n: u32) -> u32 {\n    n * 5\n}\n";
    let test = "mod support;\nuse support::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let repo = Repo::create_with_files(
        SCALE_OLD,
        SCALE_NEW,
        test,
        &[("tests/support/mod.rs", other)],
    )?;
    let check = text(&repo.ripr(&["check", "--base", "main"])?);
    assert!(check.contains("0 appear noticed"), "{check}");
    Ok(())
}

/// A `cfg` may give the build another constant or another reader.
#[test]
fn a_constant_or_reader_behind_a_cfg_is_not_cleared() -> Result<(), String> {
    let elsewhere = "pub const FACTOR: u32 = 5;\npub fn scale(n: u32) -> u32 {\n    n * 5\n}\n";
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    for item in ["FACTOR", "scale"] {
        let gated = |source: &str| {
            let spelled = if item == "FACTOR" {
                "pub const"
            } else {
                "pub fn"
            };
            format!(
                "mod elsewhere;\n#[cfg(not(windows))]\npub use elsewhere::{item};\n{}",
                source.replace(spelled, &format!("#[cfg(windows)]\n{spelled}"))
            )
        };
        let repo = Repo::create_with_files(
            &gated(SCALE_OLD),
            &gated(SCALE_NEW),
            test,
            &[("src/elsewhere.rs", elsewhere)],
        )?;
        let check = text(&repo.ripr(&["check", "--base", "main"])?);
        assert!(check.contains("0 appear noticed"), "{item}\n{check}");
    }
    Ok(())
}

/// A test of the old value fails after the change, so it notices it. That
/// credit does not depend on following the call through a re-export.
#[test]
fn an_old_value_test_through_a_re_export_keeps_its_credit() -> Result<(), String> {
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 6);\n}\n";
    let library = "mod rates;\npub use rates::scale;\n";
    let repo = Repo::create_with_files(
        library,
        &format!("{library}// rates\n"),
        test,
        &[("src/rates.rs", SCALE_OLD)],
    )?;
    repo.write("src/rates.rs", SCALE_NEW)?;
    repo.git(&["commit", "-qam", "rate"])?;
    let check = text(&repo.ripr(&["check", "--base", "main"])?);
    assert!(check.contains("1 appear noticed"), "{check}");
    Ok(())
}

/// `"ab".len() - 3` panics with either value of the flag.
#[test]
fn a_length_below_zero_is_no_result() -> Result<(), String> {
    let source = |flag: bool| {
        format!(
            "pub const STRICT: bool = {flag};\n\npub fn short(s: &str) -> bool {{\n    s.len() - 3 < 2 && STRICT\n}}\n"
        )
    };
    let test = "use fx::short;\n\n#[test]\nfn shorts() {\n    assert!(short(\"ab\"));\n}\n";
    let repo = Repo::create(&source(false), &source(true), test)?;
    let check = text(&repo.ripr(&["check", "--base", "main"])?);
    assert!(check.contains("0 appear noticed"), "{check}");
    Ok(())
}

/// `{:>WIDTH$}` reads the constant too: this test fails with both widths.
#[test]
fn a_constant_used_as_a_format_width_is_read_by_the_test() -> Result<(), String> {
    let source = |width: usize| {
        format!(
            "pub const WIDTH: usize = {width};\n\npub fn indent(level: usize) -> usize {{\n    level * WIDTH\n}}\n"
        )
    };
    let test = "use fx::{WIDTH, indent};\n\n#[test]\nfn indents() {\n    assert_eq!(format!(\"{:>WIDTH$}\", \"ab\"), \"  ab\");\n    assert_eq!(indent(2), 16);\n}\n";
    let repo = Repo::create(&source(4), &source(8), test)?;
    let check = text(&repo.ripr(&["check", "--base", "main"])?);
    assert!(check.contains("0 appear noticed"), "{check}");
    Ok(())
}

/// A rewrite (`3` to `1 + 2`) takes no credit from a test that is left out
/// half-way: what follows the pin may fail with the one value there is.
#[test]
fn a_test_left_out_half_way_does_not_clear_a_rewrite() -> Result<(), String> {
    let new = SCALE_OLD.replace("= 3;", "= 1 + 2;");
    assert_ne!(new, SCALE_OLD);
    let pin = "assert_eq!(scale(2), 6);";
    let more = "assert_eq!(scale(2) + 1, 8);";
    for (tests, cleared) in [
        (vec![pin.to_string()], true),
        (vec![format!("{pin}\n    {more}")], false),
        (vec![format!("{more}\n    {pin}")], false),
        // The test's own check of the constant fails.
        (vec![format!("assert_eq!(fx::FACTOR, 4);\n    {pin}")], true),
        (
            vec![format!(
                "use fx::FACTOR;\n    assert_eq!(FACTOR, 4);\n    {pin}"
            )],
            false,
        ),
        (
            vec![format!(
                "use fx::FACTOR;\n    assert_eq!(FACTOR, 3);\n    {pin}"
            )],
            true,
        ),
        // Another test still decides.
        (vec![format!("{pin}\n    {more}"), pin.to_string()], true),
    ] {
        let tests: String = tests
            .iter()
            .enumerate()
            .map(|(at, body)| format!("\n#[test]\nfn scales_{at}() {{\n    {body}\n}}\n"))
            .collect();
        let repo = Repo::create(SCALE_OLD, &new, &format!("use fx::scale;\n{tests}"))?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert_eq!(check.contains("1 exposed"), cleared, "{tests}\n{check}");
    }
    Ok(())
}

/// The test's own check of the constant may overflow in the constant's type
/// with the new value, and then the test fails with both.
#[test]
fn a_check_that_computes_on_the_constant_does_not_clear_it() -> Result<(), String> {
    let source = |ty: &str, limit: u32| {
        format!(
            "pub const LIMIT: {ty} = {limit};\n\npub fn within(n: {ty}) -> bool {{\n    n <= LIMIT\n}}\n"
        )
    };
    let up = "assert!(within(100));";
    let down = "assert!(!within(11));";
    for (ty, values, own, pin, cleared) in [
        ("u32", (12, 10), "assert!(LIMIT - 11 < 5);", down, false),
        ("u32", (12, 10), "assert_eq!(1, LIMIT - 11);", down, false),
        ("u8", (12, 100), "assert!(LIMIT * 3 > 5);", up, false),
        (
            "u8",
            (12, 100),
            "assert!((LIMIT * 3).min(9) == 9);",
            up,
            false,
        ),
        ("u32", (12, 10), "assert_eq!(LIMIT, 10);", down, true),
        ("u32", (12, 10), "assert_eq!(LIMIT, 2 * 5);", down, true),
        ("i32", (12, 10), "assert!(LIMIT > -5);", down, true),
        ("u32", (12, 10), "assert_eq!(LIMIT, 12);", down, false),
    ] {
        for body in [format!("{own}\n    {pin}"), format!("{pin}\n    {own}")] {
            let test =
                format!("use fx::{{LIMIT, within}};\n\n#[test]\nfn limits() {{\n    {body}\n}}\n");
            let repo = Repo::create(&source(ty, values.0), &source(ty, values.1), &test)?;
            let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
            assert!(reports(&check, "LIMIT"), "{check}");
            let credit = format!("holds with LIMIT = {} and fails with 12", values.1);
            assert_eq!(check.contains(&credit), cleared, "{ty} {body}\n{check}");
        }
    }
    // An old-value test keeps the credit it had.
    let test = "use fx::{LIMIT, within};\n\n#[test]\nfn limits() {\n    assert_eq!(LIMIT * 2, 24);\n    assert!(within(11));\n}\n";
    let repo = Repo::create(&source("u32", 12), &source("u32", 10), test)?;
    let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
    assert!(
        check.contains("holds with LIMIT = 12 and fails with 10"),
        "{check}"
    );
    Ok(())
}

/// A test file may have a constant of the same name, which its assertions are
/// about, or the name in a plain string.
#[test]
fn a_name_that_is_not_the_changed_constant_decides_nothing() -> Result<(), String> {
    let source = |limit: u32| {
        format!(
            "pub const LIMIT: u32 = {limit};\n\npub fn label() -> String {{\n    format!(\"{{{{LIMIT}}}}{{}}\", LIMIT)\n}}\n"
        )
    };
    let new = "assert_eq!(label(), \"{LIMIT}5\");";
    let old = "assert_eq!(label(), \"{LIMIT}3\");";
    for (items, body, credit) in [
        ("", new.to_string(), "with LIMIT = 5"),
        (
            "",
            format!("let l = label();\n    println!(\"{{LIMIT}}\");\n    {new}"),
            "",
        ),
        (
            "use fx::LIMIT;",
            format!("println!(\"{{LIMIT}}\");\n    {new}"),
            "",
        ),
        (
            "const LIMIT: u32 = 3;",
            format!("assert_eq!(LIMIT, 3);\n    {new}"),
            "with LIMIT = 5",
        ),
        (
            "const LIMIT: u32 = 5;",
            format!("assert_eq!(LIMIT, 5);\n    {old}"),
            "with LIMIT = 3",
        ),
        // These are the changed constant after all, and the test fails twice.
        (
            "use fx::LIMIT;",
            format!("assert_eq!(LIMIT, 3);\n    {new}"),
            "",
        ),
        (
            "const LIMIT: u32 = fx::LIMIT;",
            format!("assert_eq!(LIMIT, 3);\n    {new}"),
            "",
        ),
        (
            "const LIMIT: u32 = 3;",
            format!("assert_eq!(fx::LIMIT, 3);\n    {new}"),
            "",
        ),
        (
            "const LIMIT: u32 = 3;",
            format!("use fx::*;\n    assert_eq!(LIMIT, 3);\n    {new}"),
            "",
        ),
    ] {
        let test = format!("use fx::label;\n{items}\n\n#[test]\nfn labels() {{\n    {body}\n}}\n");
        let repo = Repo::create(&source(3), &source(5), &test)?;
        let check = text(&repo.ripr(&["check", "--base", "main", "--format", "human-full"])?);
        assert!(reports(&check, "LIMIT"), "{check}");
        let found = check
            .contains("holds with LIMIT = 5 and fails with 3")
            .then_some("with LIMIT = 5")
            .or(check
                .contains("holds with LIMIT = 3 and fails with 5")
                .then_some("with LIMIT = 3"))
            .unwrap_or_default();
        assert_eq!(found, credit, "{test}\n{check}");
    }
    Ok(())
}

/// A test that is left out takes nothing from another test, and no gap is
/// claimed for "every test" without it.
#[test]
fn a_test_left_out_neither_cancels_a_credit_nor_supports_a_gap() -> Result<(), String> {
    let left_out = "}\n\n#[test]\nfn adds() {\n    assert_eq!(scale(2) + 1, 11);";
    let credited = scale_check(&format!("assert_eq!(scale(2), 10);\n{left_out}"))?;
    assert!(credited.contains("1 exposed"), "{credited}");
    let unknown = scale_check(&format!("assert_eq!(scale(0), 0);\n{left_out}"))?;
    assert!(unknown.contains("0 weakly_exposed"), "{unknown}");
    assert!(unknown.contains("0 exposed"), "{unknown}");
    Ok(())
}

/// `const _: () = assert!(..)` may stop the build with the old value.
#[test]
fn a_constant_checked_at_compile_time_is_not_cleared() -> Result<(), String> {
    let checked = |source: &str| format!("{source}\nconst _: () = assert!(FACTOR % 2 == 1);\n");
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let repo = Repo::create(&checked(SCALE_OLD), &checked(SCALE_NEW), test)?;
    let check = text(&repo.ripr(&["check", "--base", "main"])?);
    assert!(check.contains("0 appear noticed"), "{check}");
    Ok(())
}
