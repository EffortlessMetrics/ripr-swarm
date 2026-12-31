//! #19663: a `match *k` (`k: &Kind`) or `match &k` (`k: Kind`) scrutinee is
//! read through the same arm selection as a plain `match k`, so a bare input
//! that is a test-side constant named like the variant (`f(&Beta)` with
//! `const Beta: Kind = Kind::Alpha;`) no longer lets the token fallback
//! credit an arm the call never takes. A `*k` call must pass exactly
//! `&<expr>`; any other argument is unreadable and credits nothing. #23228: a
//! plain `match k` with `k: &Kind` reads `f(&Kind::Beta)` the same way. Every
//! case writes a small crate and reads the finding through `check_workspace`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-match-arm-deref-scrutinee-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the `match_arm` findings on the changed fallback arm at
/// `line`, with `tests/t.rs` holding `test`.
fn changed_arm_classes(
    lib: &str,
    diff: &str,
    line: u64,
    test: &str,
) -> Result<Vec<String>, String> {
    changed_arm_classes_with(lib, diff, line, test, &[])
}

/// [`changed_arm_classes`] with `extra` files (path, text) written too.
fn changed_arm_classes_with(
    lib: &str,
    diff: &str,
    line: u64,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    for (path, text) in extra {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| {
            finding["probe"]["family"] == "match_arm" && finding["probe"]["line"] == line
        })
        .map(|finding| {
            finding["classification"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    if classes.is_empty() {
        return Err(format!("no match_arm finding on line {line}: {json}"));
    }
    Ok(classes)
}

/// A crate declaring `Kind` whose `f` matches `scrutinee` with the three
/// `arms` (the one holding `@V@` is the changed arm), and the diff that
/// changes that arm's value from `6` to `7`. `line` is the changed arm's
/// line.
struct Owner {
    lib: String,
    diff: String,
    line: u64,
}

fn owner(signature: &str, scrutinee: &str, arms: [&str; 3]) -> Owner {
    let enum_lines = [
        "pub enum Kind {",
        "    Alpha,",
        "    Beta,",
        "    Gamma,",
        "}",
        "",
    ];
    let side = |value: &str| {
        let mut lines: Vec<String> = enum_lines.iter().map(|line| line.to_string()).collect();
        lines.push(format!("pub fn f({signature}) -> u32 {{"));
        lines.push(format!("    match {scrutinee} {{"));
        lines.extend(
            arms.iter()
                .map(|arm| format!("        {}", arm.replace("@V@", value))),
        );
        lines.push("    }".to_string());
        lines.push("}".to_string());
        lines
    };
    let (old, new) = (side("6"), side("7"));
    let mut diff = String::from(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,7 +7,7 @@\n",
    );
    let mut line = 0;
    for index in 6..old.len() {
        if old[index] == new[index] {
            diff.push_str(&format!(" {}\n", old[index]));
        } else {
            diff.push_str(&format!("-{}\n+{}\n", old[index], new[index]));
            line = index as u64 + 1;
        }
    }
    Owner {
        lib: new.join("\n") + "\n",
        diff,
        line,
    }
}

fn deref_owner() -> Owner {
    owner(
        "k: &Kind",
        "*k",
        [
            "Kind::Alpha => 1,",
            "Kind::Beta => @V@,",
            "Kind::Gamma => 3,",
        ],
    )
}

fn borrow_owner() -> Owner {
    owner(
        "k: Kind",
        "&k",
        [
            "Kind::Alpha => 1,",
            "Kind::Beta => @V@,",
            "Kind::Gamma => 3,",
        ],
    )
}

/// `_ => 7` taking `Gamma` and anything else but `Alpha`.
fn deref_wildcard_owner() -> Owner {
    owner(
        "k: &Kind",
        "*k",
        ["Kind::Alpha => 1,", "Kind::Gamma => 3,", "_ => @V@,"],
    )
}

fn arm_classes(owner: &Owner, prelude: &str, body: &str) -> Result<Vec<String>, String> {
    let test =
        format!("use demo::{{f, Kind}};\n{prelude}\n#[test]\nfn picks() {{\n    {body}\n}}\n");
    changed_arm_classes(&owner.lib, &owner.diff, owner.line, &test)
}

fn expect_exposed(classes: &[String], what: &str) -> Result<(), String> {
    if classes.iter().any(|class| class == "exposed") {
        Ok(())
    } else {
        Err(format!("{what} lost its credit: {classes:?}"))
    }
}

fn expect_not_exposed(classes: &[String], what: &str) -> Result<(), String> {
    if classes.iter().any(|class| class == "exposed") {
        Err(format!("{what} was credited: {classes:?}"))
    } else {
        Ok(())
    }
}

const CONST_BETA_IS_ALPHA: &str =
    "#[allow(non_upper_case_globals)]\nconst Beta: Kind = Kind::Alpha;\n";

/// #19663: `f(&Beta)` with `const Beta = Kind::Alpha` takes `Alpha`, so the
/// test passes on the old and the new `Beta` arm.
#[test]
fn a_deref_scrutinee_does_not_credit_a_constant_named_like_the_variant() -> Result<(), String> {
    let classes = arm_classes(
        &deref_owner(),
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(&Beta), 7);",
    )?;
    expect_not_exposed(&classes, "f(&Beta) on `match *k`")
}

/// #19663: the same through a `static`.
#[test]
fn a_deref_scrutinee_does_not_credit_a_static_named_like_the_variant() -> Result<(), String> {
    let classes = arm_classes(
        &deref_owner(),
        "#[allow(non_upper_case_globals)]\nstatic Beta: Kind = Kind::Alpha;\n",
        "assert_eq!(f(&Beta), 7);",
    )?;
    expect_not_exposed(&classes, "f(&Beta) with a static on `match *k`")
}

/// #19663: `match &k` for a by-value `k: Kind` reads like `match k`.
#[test]
fn a_borrow_scrutinee_does_not_credit_a_constant_named_like_the_variant() -> Result<(), String> {
    let classes = arm_classes(
        &borrow_owner(),
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(Beta), 7);",
    )?;
    expect_not_exposed(&classes, "f(Beta) on `match &k`")
}

/// The controls: a readable argument that selects the changed arm and a
/// test asserting its new value still read `exposed`.
#[test]
fn a_deref_scrutinee_keeps_credit_for_the_selecting_input() -> Result<(), String> {
    let classes = arm_classes(&deref_owner(), "", "assert_eq!(f(&Kind::Beta), 7);")?;
    expect_exposed(&classes, "f(&Kind::Beta) on `match *k`")
}

#[test]
fn a_borrow_scrutinee_keeps_credit_for_the_selecting_input() -> Result<(), String> {
    let classes = arm_classes(&borrow_owner(), "", "assert_eq!(f(Kind::Beta), 7);")?;
    expect_exposed(&classes, "f(Kind::Beta) on `match &k`")
}

/// An input that selects another arm is not credited, with the variant
/// token nowhere near the assertion.
#[test]
fn a_deref_scrutinee_does_not_credit_an_input_selecting_another_arm() -> Result<(), String> {
    let classes = arm_classes(&deref_owner(), "", "assert_eq!(f(&Kind::Alpha), 1);")?;
    expect_not_exposed(&classes, "f(&Kind::Alpha)")?;
    let classes = classes_for_borrow("assert_eq!(f(Kind::Alpha), 1);")?;
    expect_not_exposed(&classes, "f(Kind::Alpha) on `match &k`")
}

fn classes_for_borrow(body: &str) -> Result<Vec<String>, String> {
    arm_classes(&borrow_owner(), "", body)
}

/// A bare `Beta` brought in by a glob import is the variant itself.
#[test]
fn a_deref_scrutinee_reads_a_glob_imported_variant() -> Result<(), String> {
    let classes = arm_classes(
        &deref_owner(),
        "use demo::Kind::*;\n",
        "assert_eq!(f(&Beta), 7);",
    )?;
    expect_exposed(&classes, "f(&Beta) with a glob import")
}

/// A wildcard arm is credited only by an input that provably reaches it
/// (`Gamma`: no earlier arm takes it), and not by one an earlier arm takes.
#[test]
fn a_deref_wildcard_arm_is_credited_only_by_an_input_that_reaches_it() -> Result<(), String> {
    let owner = deref_wildcard_owner();
    let classes_gamma = arm_classes(&owner, "", "assert_eq!(f(&Kind::Beta), 7);")?;
    expect_exposed(&classes_gamma, "f(&Kind::Beta) reaching `_`")?;
    let classes_alpha = arm_classes(&owner, "", "assert_eq!(f(&Kind::Alpha), 1);")?;
    expect_not_exposed(&classes_alpha, "f(&Kind::Alpha) not reaching `_`")?;
    let classes_const = arm_classes(&owner, CONST_BETA_IS_ALPHA, "assert_eq!(f(&Beta), 1);")?;
    expect_not_exposed(&classes_const, "f(&Beta) with a constant not reaching `_`")
}

/// An argument that is neither `&<expr>` nor a plain local that holds one is
/// unreadable: a rebound or mutable local, `&&x`, `&mut x`. None of them may
/// read `exposed` on a token coincidence (#19663).
#[test]
fn a_deref_scrutinee_does_not_read_an_argument_that_is_not_a_borrow_expression()
-> Result<(), String> {
    let owner = deref_owner();
    // #21775: a plain local reads as its initializer, so these pass `&Beta`.
    for (setup, argument) in [
        ("let k = Kind::Beta;", "&k"),
        ("let k = Kind::Beta; let r = &k;", "r"),
    ] {
        let body = format!("{setup} assert_eq!(f({argument}), 7);");
        let classes = arm_classes(&owner, "", &body)?;
        expect_exposed(&classes, &format!("{setup} f({argument}) on `match *k`"))?;
    }
    for (setup, argument) in [
        ("let k = Kind::Alpha;", "&k"),
        ("let k = Kind::Alpha; let k = Kind::Beta;", "&k"),
        ("let mut k = Kind::Beta; k = Kind::Alpha;", "&k"),
        ("", "&&Kind::Beta"),
        ("", "&mut Kind::Beta"),
    ] {
        let body = format!("{setup} assert_eq!(f({argument}), 7);");
        let classes = arm_classes(&owner, "", &body)?;
        expect_not_exposed(&classes, &format!("f({argument}) on `match *k`"))?;
    }
    Ok(())
}

/// The `*k` refusals stay: a `&mut` or `mut` parameter, a reassigned
/// parameter, a double reference and a `Box` leave the arm to the token
/// route, which a constant fools. Nothing here is newly credited either.
#[test]
fn a_deref_scrutinee_over_an_unread_parameter_reads_as_before() -> Result<(), String> {
    for (signature, call) in [
        ("mut k: &Kind", "f(&Beta)"),
        ("k: &&Kind", "f(&&Beta)"),
        ("k: &mut Kind", "f(&mut Beta)"),
        ("k: Box<Kind>", "f(Box::new(Beta))"),
    ] {
        let owner = owner(
            signature,
            "*k",
            [
                "Kind::Alpha => 1,",
                "Kind::Beta => @V@,",
                "Kind::Gamma => 3,",
            ],
        );
        let classes = arm_classes(
            &owner,
            CONST_BETA_IS_ALPHA,
            &format!("assert_eq!({call}, 7);"),
        )?;
        // Recorded behavior of the base: the token route credits these.
        expect_exposed(
            &classes,
            &format!("`{signature}` with {call} (unchanged reading)"),
        )?;
    }
    Ok(())
}

fn tuple_deref_owner() -> Owner {
    owner(
        "k: &Kind, n: u32",
        "(*k, n)",
        [
            "(Kind::Alpha, _) => 1,",
            "(Kind::Beta, _) => @V@,",
            "(Kind::Gamma, _) => 3,",
        ],
    )
}

fn tuple_borrow_owner() -> Owner {
    owner(
        "k: Kind, n: u32",
        "(&k, n)",
        [
            "(Kind::Alpha, _) => 1,",
            "(Kind::Beta, _) => @V@,",
            "(Kind::Gamma, _) => 3,",
        ],
    )
}

/// #19663 residual: `match (*k, n)` reads the deref component like a plain
/// `match *k`, so a constant named like the variant no longer credits the
/// changed tuple arm.
#[test]
fn a_tuple_deref_component_does_not_credit_a_constant_named_like_the_variant() -> Result<(), String>
{
    let classes = arm_classes(
        &tuple_deref_owner(),
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(&Beta, 0), 7);",
    )?;
    expect_not_exposed(&classes, "f(&Beta, 0) on `match (*k, n)`")?;
    let classes = arm_classes(
        &tuple_borrow_owner(),
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(Beta, 0), 7);",
    )?;
    expect_not_exposed(&classes, "f(Beta, 0) on `match (&k, n)`")
}

/// The selecting inputs keep their credit through the tuple deref and
/// borrow components. A tuple component is judged without a scrutinee
/// type (the plain-tuple reading, #19977), so the selecting shape uses a
/// prelude variant the tuple reader credits.
#[test]
fn a_tuple_deref_component_keeps_credit_for_the_selecting_input() -> Result<(), String> {
    let option_deref = owner(
        "k: &Option<u32>, n: u32",
        "(*k, n)",
        [
            "(None, _) => 0,",
            "(Some(0), _) => @V@,",
            "(Some(_), _) => 3,",
        ],
    );
    let classes = arm_classes(&option_deref, "", "assert_eq!(f(&Some(0), 1), 7);")?;
    expect_exposed(&classes, "f(&Some(0), 1) on `match (*k, n)`")?;
    let option_borrow = owner(
        "k: Option<u32>, n: u32",
        "(&k, n)",
        [
            "(None, _) => 0,",
            "(Some(0), _) => @V@,",
            "(Some(_), _) => 3,",
        ],
    );
    let classes = arm_classes(&option_borrow, "", "assert_eq!(f(Some(0), 1), 7);")?;
    expect_exposed(&classes, "f(Some(0), 1) on `match (&k, n)`")?;
    // A qualified variant component keeps the plain-tuple withholding:
    // a tuple component has no scrutinee type to resolve it against.
    let classes = arm_classes(
        &tuple_deref_owner(),
        "",
        "assert_eq!(f(&Kind::Beta, 0), 7);",
    )?;
    expect_not_exposed(&classes, "f(&Kind::Beta, 0) on `match (*k, n)`")
}

/// A deref component whose argument is not exactly `&<expr>` makes the
/// tuple input unreadable. A second deref component is not read at all:
/// the scrutinee keeps the token reading an unread scrutinee gets.
#[test]
fn a_tuple_deref_component_does_not_read_other_argument_shapes() -> Result<(), String> {
    let classes = arm_classes(
        &tuple_deref_owner(),
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(Beta, 0), 7);",
    )?;
    expect_not_exposed(&classes, "f(Beta, 0) on `match (*k, n)`")?;
    let two_deref = owner(
        "k: &Kind, m: &Kind",
        "(*k, *m)",
        [
            "(Kind::Alpha, _) => 1,",
            "(Kind::Beta, _) => @V@,",
            "(Kind::Gamma, _) => 3,",
        ],
    );
    let classes = arm_classes(
        &two_deref,
        CONST_BETA_IS_ALPHA,
        "assert_eq!(f(&Beta, &Kind::Alpha), 7);",
    )?;
    // Recorded behavior of the base: the token route credits these.
    expect_exposed(&classes, "f(&Beta, ..) on unread `match (*k, *m)`")
}

/// `match &k` with an arm pattern that reads through the borrow
/// (`&Kind::Beta`) is left as before.
#[test]
fn a_borrow_scrutinee_with_reference_patterns_is_left_alone() -> Result<(), String> {
    let owner = owner(
        "k: Kind",
        "&k",
        [
            "&Kind::Alpha => 1,",
            "&Kind::Beta => @V@,",
            "&Kind::Gamma => 3,",
        ],
    );
    let classes = arm_classes(&owner, CONST_BETA_IS_ALPHA, "assert_eq!(f(Beta), 7);")?;
    expect_exposed(&classes, "reference patterns keep the token reading")
}

/// #23228: a plain `match k` over `k: &Kind`, the everyday spelling.
fn shared_owner() -> Owner {
    owner(
        "k: &Kind",
        "k",
        [
            "Kind::Alpha => 1,",
            "Kind::Beta => @V@,",
            "Kind::Gamma => 3,",
        ],
    )
}

#[test]
fn a_shared_parameter_keeps_credit_for_the_selecting_input() -> Result<(), String> {
    for (prelude, argument) in [
        ("", "&Kind::Beta"),
        ("", "&demo::Kind::Beta"),
        ("use demo::Kind::*;\n", "&Beta"),
    ] {
        let body = format!("assert_eq!(f({argument}), 7);");
        let classes = arm_classes(&shared_owner(), prelude, &body)?;
        expect_exposed(&classes, &format!("f({argument}) on `match k`"))?;
    }
    Ok(())
}

/// Each of these tests passes on the old and the new `Beta` arm.
#[test]
fn a_shared_parameter_does_not_credit_an_input_selecting_another_arm() -> Result<(), String> {
    for (prelude, body) in [
        ("", "assert_eq!(f(&Kind::Alpha), 1);"),
        ("", "assert_eq!(f(&Kind::Gamma), 3);"),
        (CONST_BETA_IS_ALPHA, "assert_eq!(f(&Beta), 1);"),
    ] {
        let classes = arm_classes(&shared_owner(), prelude, body)?;
        expect_not_exposed(&classes, body)?;
    }
    Ok(())
}

/// #21959: `0 * 6` and `0 * 7` are one number, so the first two tests of each
/// spelling pass on both versions although they run the changed arm.
#[test]
fn an_arm_body_that_gives_one_number_on_both_versions_is_not_credited() -> Result<(), String> {
    let payload = |signature: &str| {
        owner(
            signature,
            "k",
            ["None => 1,", "Some(9) => 2,", "Some(a) => a * @V@,"],
        )
    };
    let by_value = payload("k: Option<u32>");
    let by_reference = payload("k: &Option<u32>");
    let argument = owner(
        "k: &Kind, n: u32",
        "k",
        [
            "Kind::Alpha => 1,",
            "Kind::Beta => n * @V@,",
            "Kind::Gamma => 3,",
        ],
    );
    for (owner, body) in [
        (&by_value, "assert_eq!(f(Some(0)), 0);"),
        (&by_reference, "assert_eq!(f(&Some(0)), 0);"),
        (&argument, "assert_eq!(f(&Kind::Beta, 0), 0);"),
    ] {
        expect_not_exposed(&arm_classes(owner, "", body)?, body)?;
    }
    for (owner, body) in [
        (&by_value, "assert_eq!(f(Some(2)), 14);"),
        (&by_reference, "assert_eq!(f(&Some(2)), 14);"),
        (&argument, "assert_eq!(f(&Kind::Beta, 2), 14);"),
        // A local of the test named like the name the arm reads is another
        // value. Reading it for itself overflowed the stack.
        (
            &argument,
            "let n = 2;\n    assert_eq!(f(&Kind::Beta, n), 14);",
        ),
        (
            &argument,
            "let n = 1;\n    assert_eq!(f(&Kind::Beta, n + 1), 14);",
        ),
    ] {
        expect_exposed(&arm_classes(owner, "", body)?, body)?;
    }
    // `Some(9)` stands first and the local's value is not read, so this one has
    // no credit to keep. It only has to end with a report.
    let body = "let a = 2;\n    assert_eq!(f(Some(a)), 14);";
    expect_not_exposed(&arm_classes(&by_value, "", body)?, body)?;
    Ok(())
}
