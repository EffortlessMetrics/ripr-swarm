//! RIPR-SPEC-0197 (#20528, #22612): an owner whose changed tail sits below
//! early-return guards must have a reachable difference before agreement at
//! the pinned input can withhold credit.
//!
//! With `if n > 100 { return None; }` above `Some(n * 2)` changed to
//! `Some(n * 3)`, a pin at `bump(0)` passes on both versions: the guard is
//! the same text in both, and both tails give `Some(0)`. `cargo test` on a
//! scratch crate confirmed that (1 passed on each version), yet the pin read
//! `exposed`. A pin at `bump(2)` separates the versions and keeps its credit,
//! and a guard whose condition changes what the tail reads is not read past.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// One owner: its signature, the lines between it and the tail, and the old
/// and new tail.
struct Owner {
    signature: &'static str,
    guards: &'static [&'static str],
    old_tail: &'static str,
    new_tail: &'static str,
}

const OPTION_GUARD: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    guards: &["    if n > 100 { return None; }"],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// #22612: the only input that reaches the two products is zero.
const ONLY_ZERO: Owner = Owner {
    guards: &["    if n != 0 { return None; }"],
    ..OPTION_GUARD
};

const RESULT_GUARD: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Result<i32, String> {",
    guards: &["    if n > 100 { return Err(String::from(\"big\")); }"],
    old_tail: "    Ok(n * 2)",
    new_tail: "    Ok(n * 3)",
};

const TWO_GUARDS: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    guards: &[
        "    if n > 100 { return None; }",
        "    if n < -100 {",
        "        return None",
        "    }",
    ],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// The condition adds five to `n` before the tail reads it, so the versions
/// return `Some(10)` and `Some(15)` at zero.
const WRITING_GUARD: Owner = Owner {
    signature: "pub fn bump(mut n: i32) -> Option<i32> {",
    guards: &["    if { n += 5; n > 100 } { return None; }"],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// The class of the return-value finding on the changed tail line.
fn return_value_class(name: &str, owner: &Owner, body: &str) -> Result<&'static str, String> {
    return_value_reading(name, owner, "", body).map(|(class, _)| class)
}

/// The class and infection state, optionally reaching the owner through a wrapper.
fn return_value_reading(
    name: &str,
    owner: &Owner,
    wrapper: &str,
    body: &str,
) -> Result<(&'static str, &'static str), String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("guarded_tail_same_value_pin")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guarded_tail_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let Owner {
        signature,
        guards,
        old_tail,
        new_tail,
    } = owner;
    let guard_text: String = guards.iter().map(|line| format!("{line}\n")).collect();
    let source = format!(
        "{signature}\n{guard_text}{new_tail}\n}}\n{wrapper}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn bump_is_pinned() {{\n{body}\n    }}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let context: String = guards.iter().map(|line| format!(" {line}\n")).collect();
    let before = guards.len() + 3;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{before} +1,{before} @@\n {signature}\n{context}-{old_tail}\n+{new_tail}\n }}\n"
    );
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let changed_line = guards.len() + 2;
    let mut found = report.findings.iter().filter(|finding| {
        finding.probe.family.as_str() == "return_value"
            && finding.probe.location.line == changed_line
            && finding.probe.expression.trim() == new_tail.trim()
    });
    match (found.next(), found.next()) {
        (Some(finding), None) => {
            assert_eq!(finding.related_tests_total(), 1, "{name}");
            Ok((finding.class.as_str(), finding.ripr.infect.state.as_str()))
        }
        (None, _) => Err(format!("{name}: no return_value finding on the new tail")),
        _ => Err(format!("{name}: more than one return_value finding")),
    }
}

#[test]
fn a_pin_where_both_versions_agree_below_a_guard_is_not_exposed() -> Result<(), String> {
    let cases = [
        (
            "option_wrapped_zero",
            &OPTION_GUARD,
            "        assert_eq!(bump(0), Some(0));",
        ),
        (
            "option_unwrapped_zero",
            &OPTION_GUARD,
            "        assert_eq!(bump(0).unwrap(), 0);",
        ),
        (
            "result_wrapped_zero",
            &RESULT_GUARD,
            "        assert_eq!(bump(0), Ok(0));",
        ),
        (
            "result_unwrapped_zero",
            &RESULT_GUARD,
            "        assert_eq!(bump(0).unwrap(), 0);",
        ),
        (
            "two_guards_wrapped_zero",
            &TWO_GUARDS,
            "        assert_eq!(bump(0), Some(0));",
        ),
    ];
    for (name, owner, body) in cases {
        let class = return_value_class(name, owner, body)?;
        if class != "weakly_exposed" {
            return Err(format!(
                "{name}: both versions return one value at zero, expected weakly_exposed, got {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_payload_difference_must_be_reachable_past_all_guards() -> Result<(), String> {
    for (name, guards, expected) in [
        ("only_zero", ONLY_ZERO.guards, "exposed"),
        (
            "two_guards_only_zero",
            &[
                "    if n < 0 { return None; }",
                "    if n > 0 { return None; }",
            ],
            "exposed",
        ),
        (
            "unknown_guard",
            &["    if n.count_ones() != 0 { return None; }"],
            "exposed",
        ),
        // The guard spells the only input that separates the versions.
        (
            "also_at_47",
            &["    if n != 0 && n != 47 { return None; }"],
            "weakly_exposed",
        ),
        // A difference at -1 is reachable without a written zero.
        (
            "negative_inputs_reach_the_tail",
            &["    if n.is_positive() { return None; }"],
            "weakly_exposed",
        ),
        (
            "typed_limit",
            &["    if n > 12i32 { return None; }"],
            "weakly_exposed",
        ),
        (
            "signed_typed_witness",
            &["    if n != 0 && n != -47i32 { return None; }"],
            "weakly_exposed",
        ),
    ] {
        let owner = Owner {
            guards,
            ..OPTION_GUARD
        };
        let class = return_value_class(name, &owner, "        assert_eq!(bump(0), Some(0));")?;
        assert_eq!(class, expected, "{name}");
    }
    Ok(())
}

#[test]
fn a_guard_comparing_one_parameter_needs_no_shared_arithmetic_width() -> Result<(), String> {
    let owner = Owner {
        signature: "pub fn bump(n: i32, limit: u8) -> Option<i32> {",
        guards: &["    if limit > 12 { return None; }"],
        ..OPTION_GUARD
    };
    for (input, expected) in [(0, "weakly_exposed"), (1, "exposed")] {
        let name = format!("mixed_widths_{input}");
        let pin = format!("        assert_eq!(bump({input}, 1), Some({}));", input * 3);
        assert_eq!(return_value_class(&name, &owner, &pin)?, expected);
    }
    Ok(())
}

/// A fixed call asks for a separating input on the owner itself (#20135).
#[test]
fn the_fixed_argument_reading_checks_the_owners_guards() -> Result<(), String> {
    for (name, owner, input, value, expected) in [
        ("fixed_only_zero", &ONLY_ZERO, 0, 0, "exposed"),
        ("fixed_zero", &OPTION_GUARD, 0, 0, "weakly_exposed"),
        ("fixed_two", &OPTION_GUARD, 2, 6, "exposed"),
    ] {
        let (class, _) = return_value_reading(
            name,
            owner,
            &format!("pub fn call() -> Option<i32> {{ bump({input}) }}"),
            &format!("        assert_eq!(call(), Some({value}));"),
        )?;
        assert_eq!(class, expected, "{name}");
    }
    Ok(())
}

/// At four both versions call bump(2). That call now returns Some(1)
/// instead of Some(0), so the equal arguments cannot settle the comparison.
#[test]
fn the_argument_of_a_guarded_self_call_is_not_its_value() -> Result<(), String> {
    let recursive = Owner {
        guards: &["    if n <= 1 { return Some(n); }"],
        old_tail: "    bump(n - 2)",
        new_tail: "    bump(n / 2)",
        ..OPTION_GUARD
    };
    for (name, wrapper, call) in [
        ("recursive_option", "", "bump(4)"),
        ("recursive_option_distinct_arguments", "", "bump(2)"),
        (
            "recursive_option_fixed",
            "pub fn call() -> Option<i32> { bump(4) }",
            "call()",
        ),
        (
            "recursive_option_computed",
            "pub fn call(n: i32) -> Option<i32> { bump(n + 1) }",
            "call(3)",
        ),
    ] {
        let assertion = format!("        assert_eq!({call}, Some(1));");
        assert_eq!(
            return_value_reading(name, &recursive, wrapper, &assertion)?,
            ("exposed", "yes"),
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_direct_alias_can_still_call_the_changed_owner() -> Result<(), String> {
    let owner = Owner {
        guards: &["    if n <= 1 { return Some(n); }"],
        old_tail: "    recurse(n - 2)",
        new_tail: "    recurse(n / 2)",
        ..OPTION_GUARD
    };
    for (name, binding) in [
        ("renamed_owner", "use crate::bump as recurse;"),
        ("bare_rename", "use bump as recurse;"),
        ("split_rename", "use crate::bump\n    as recurse;"),
        (
            "constant_owner",
            "const recurse: fn(i32) -> Option<i32> = bump;",
        ),
        (
            "qualified_constant",
            "const recurse: fn(i32) -> Option<i32> = (self::r#bump);",
        ),
    ] {
        let pin = "        assert_eq!(bump(4), Some(1));";
        let (_, infection) = return_value_reading(name, &owner, binding, pin)?;
        assert_eq!(infection, "yes", "{name}");
    }
    let unrelated = Owner {
        old_tail: "    recurse(n * 2)",
        new_tail: "    recurse(n * 3)",
        ..OPTION_GUARD
    };
    let (_, infection) = return_value_reading(
        "different_rename",
        &unrelated,
        "use crate::other as recurse;\nfn other(n: i32) -> Option<i32> { Some(n) }",
        "        assert_eq!(bump(0), Some(0));",
    )?;
    assert_eq!(infection, "weak");
    let guard = Owner {
        guards: &["    if n == 0 { return recurse(1); }"],
        ..OPTION_GUARD
    };
    let (_, infection) = return_value_reading(
        "renamed_guard",
        &guard,
        "use crate::bump as recurse;",
        "        assert_eq!(bump(0), Some(3));",
    )?;
    assert_eq!(infection, "yes");
    Ok(())
}

/// The guard's own return can call the changed function too. The
/// independent discriminator check may still withhold credit.
#[test]
fn a_recursive_guard_can_return_a_different_value_on_each_version() -> Result<(), String> {
    for (name, guards) in [
        ("recursive_guard", &["    if n == 0 { return bump(1); }"]),
        (
            "qualified_guard",
            &["    if n == 0 { return self::bump(1); }"],
        ),
        ("raw_guard", &["    if n == 0 { return r#bump(1); }"]),
    ] {
        let owner = Owner {
            guards,
            ..OPTION_GUARD
        };
        let (_, infection) =
            return_value_reading(name, &owner, "", "        assert_eq!(bump(0), Some(3));")?;
        assert_eq!(infection, "yes", "{name}");
    }
    Ok(())
}

/// The integer recursion fold can run the whole owner, including the guard.
#[test]
fn the_whole_recursive_value_is_still_read_when_possible() -> Result<(), String> {
    let recursive = Owner {
        signature: "pub fn bump(n: i32) -> i32 {",
        guards: &["    if n <= 1 { return n; }"],
        old_tail: "    bump(n - 2)",
        new_tail: "    bump(n / 2)",
    };
    for (input, expected) in [(3, "weakly_exposed"), (4, "exposed")] {
        let name = format!("recursive_integer_at_{input}");
        let assertion = format!("        assert_eq!(bump({input}), 1);");
        assert_eq!(
            return_value_class(&name, &recursive, &assertion)?,
            expected,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_pin_where_the_versions_differ_below_a_guard_keeps_its_credit() -> Result<(), String> {
    let cases = [
        (
            "option_wrapped_two",
            &OPTION_GUARD,
            "        assert_eq!(bump(2), Some(6));",
        ),
        (
            "option_unwrapped_two",
            &OPTION_GUARD,
            "        assert_eq!(bump(2).unwrap(), 6);",
        ),
        (
            "result_wrapped_two",
            &RESULT_GUARD,
            "        assert_eq!(bump(2), Ok(6));",
        ),
        (
            "two_guards_wrapped_two",
            &TWO_GUARDS,
            "        assert_eq!(bump(2), Some(6));",
        ),
    ];
    for (name, owner, body) in cases {
        let class = return_value_class(name, owner, body)?;
        if class != "exposed" {
            return Err(format!(
                "{name}: the versions return different values at two, expected exposed, got {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_guard_the_reading_cannot_trust_keeps_the_earlier_reading() -> Result<(), String> {
    let class = return_value_class(
        "writing_guard_zero",
        &WRITING_GUARD,
        "        assert_eq!(bump(0), Some(15));",
    )?;
    if class != "exposed" {
        return Err(format!(
            "writing_guard_zero: the guard changes `n`, so the versions differ at zero; expected exposed, got {class}"
        ));
    }
    Ok(())
}
