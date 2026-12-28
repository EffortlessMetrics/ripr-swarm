//! #20377: beside an owner whose changed tail is its only exit, an exact pin
//! spelled `assert_eq!(owner(..).unwrap(), lit)` reads the same as the
//! wrapped spelling `assert_eq!(owner(..), Some(lit))` / `Ok(lit)`.
//! `Option::unwrap` and `Result::unwrap` panic on the other variant, so a
//! passing unwrapped comparison saw exactly the wrapped value.
//!
//! The wrapped spelling's own honesty (zero factors, a value neither version
//! returns) is pinned elsewhere; here each unwrapped pin must earn exactly
//! what its wrapped twin earns, and a return type that is not the standard
//! `Option` / `Result` must keep the refusal.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// One owner: the lines above it, its signature, old and new tail.
struct Owner {
    top: &'static str,
    signature: &'static str,
    old_tail: &'static str,
    new_tail: &'static str,
}

const OPTION_BUMP: Owner = Owner {
    top: "",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

const RESULT_BUMP: Owner = Owner {
    top: "",
    signature: "pub fn bump(n: i32) -> Result<i32, String> {",
    old_tail: "    Ok(n + 1)",
    new_tail: "    Ok(n + 2)",
};

/// The two versions agree at zero.
const OPTION_SCALE: Owner = Owner {
    top: "",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// A whole body replaced by a constant, as a mutation tool writes it.
const OPTION_CONSTANT: Owner = Owner {
    top: "",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    None",
};

/// A type with its own `unwrap`, which ignores the changed payload.
const CUSTOM_UNWRAP: Owner = Owner {
    top: "pub struct Maybe(pub i32);\nimpl Maybe {\n    pub fn unwrap(self) -> i32 {\n        7\n    }\n}\n",
    signature: "pub fn bump(n: i32) -> Maybe {",
    old_tail: "    Maybe(n + 1)",
    new_tail: "    Maybe(n + 2)",
};

/// A workspace type named `Result` whose `unwrap` reads an unchanged field.
const LOCAL_RESULT: Owner = Owner {
    top: "pub struct Result<T, E>(pub T, pub E);\nimpl<T, E> Result<T, E> {\n    pub fn unwrap(self) -> E {\n        self.1\n    }\n}\n",
    signature: "pub fn bump(n: i32) -> Result<i32, i32> {",
    old_tail: "    Result(n + 1, 7)",
    new_tail: "    Result(n + 2, 7)",
};

/// The same type imported under the standard name from a module.
const IMPORTED_RESULT: Owner = Owner {
    top: "mod other {\n    pub struct Outcome<T, E>(pub T, pub E);\n    impl<T, E> Outcome<T, E> {\n        pub fn unwrap(self) -> E {\n            self.1\n        }\n    }\n}\nuse other::Outcome as Result;\n",
    signature: "pub fn bump(n: i32) -> Result<i32, i32> {",
    old_tail: "    other::Outcome(n + 1, 7)",
    new_tail: "    other::Outcome(n + 2, 7)",
};

/// #21901: a type named `Option` that only a macro call declares.
const MACRO_MADE_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmk!(Option);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// The same, with the name handed over as a raw identifier.
const MACRO_MADE_RAW_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmk!(r#Option);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// A macro call that imports another type under the standard name.
const MACRO_IMPORTED_OPTION: Owner = Owner {
    top: "mod other {\n    pub struct Maybe<T>(pub T);\n    impl<T> Maybe<T> {\n        pub fn unwrap(self) -> i32 {\n            7\n        }\n    }\n}\nmacro_rules! bring {\n    ($n:ident) => {\n        use other::Maybe as $n;\n    };\n}\nbring!(Option);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    other::Maybe(n + 1)",
    new_tail: "    other::Maybe(n + 2)",
};

/// The name stands only in a wrapper macro's definition.
const MACRO_WRAPPED_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmacro_rules! all {\n    () => {\n        mk!(Option);\n    };\n}\nall!();\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// The wrapper reached under another name.
const MACRO_RENAMED_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmacro_rules! all {\n    () => {\n        mk!(Option);\n    };\n}\nuse all as build;\nbuild!();\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// The wrapper written by another macro.
const MACRO_GENERATED_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmacro_rules! def {\n    ($g:ident) => {\n        macro_rules! $g {\n            () => {\n                mk!(Option);\n            };\n        }\n    };\n}\ndef!(make);\nmake!();\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// A standard macro handed the name as a type argument.
const THREAD_LOCAL_OPTION: Owner = Owner {
    top: "thread_local! {\n    static LAST: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };\n}\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// The same standard macro called through `core::`: a manifest can rename a
/// dependency to `core`, so a qualified call is not taken for the standard one.
const QUALIFIED_THREAD_LOCAL: Owner = Owner {
    top: "core::thread_local! {\n    static LAST: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };\n}\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// A local macro whose body calls another harmless local macro.
const NESTED_HARMLESS_MACRO: Owner = Owner {
    top: "macro_rules! inner {\n    () => {\n        const _: () = ();\n    };\n}\nmacro_rules! outer {\n    () => {\n        inner!();\n    };\n}\nouter!();\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// The item keyword handed over, the name written in the definition.
const MACRO_KEYWORD_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($k:tt) => {\n        pub $k Option<T>(pub T);\n    };\n}\nmk!(struct);\nimpl<T> Option<T> {\n    pub fn unwrap(self) -> i32 {\n        7\n    }\n}\n\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// The name placed through a repetition.
const MACRO_REPEATED_OPTION: Owner = Owner {
    top: "macro_rules! mk {\n    ($($n:ident)* < $g:ident >) => {\n        pub struct $($n)*<$g>(pub $g);\n        impl<$g> $($n)*<$g> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmk!(Option<T>);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// A local macro handed the type in a plain type position, with no macro that declares from a metavariable.
const MACRO_TYPE_ARGUMENT: Owner = Owner {
    top: "pub trait Marker {}\nmacro_rules! marker {\n    ($t:ty) => {\n        impl Marker for $t {}\n    };\n}\nmarker!(Option<u8>);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// A local macro whose body returns the standard type.
const MACRO_BODY_TYPE: Owner = Owner {
    top: "pub struct Meters;\nmacro_rules! getter {\n    ($s:ident) => {\n        impl $s {\n            pub fn get(&self) -> Option<u32> {\n                None\n            }\n        }\n    };\n}\ngetter!(Meters);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// A module-level macro call that never meets the standard name.
const UNRELATED_MACRO: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmk!(Maybe);\nmacro_rules! nothing {\n    () => {};\n}\nnothing!();\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// The standard name inside a macro call of a function body.
const BODY_MACRO: Owner = Owner {
    top: "pub fn count() -> usize {\n    vec![Option::Some(1), Option::None].len()\n}\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// The macro call in a sibling module, its type imported under a raw name.
const MACRO_MADE_RAW_IMPORT: Owner = Owner {
    top: "macro_rules! mk {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nmod made {\n    mk!(Option);\n}\nuse made::r#Option;\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// The declaring macro defined under a standard macro's name, spelled raw.
const MACRO_NAMED_LIKE_STANDARD: Owner = Owner {
    top: "macro_rules! r#vec {\n    ($n:ident) => {\n        pub struct $n<T>(pub T);\n        impl<T> $n<T> {\n            pub fn unwrap(self) -> i32 {\n                7\n            }\n        }\n    };\n}\nvec!(Option);\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Option(n + 1)",
    new_tail: "    Option(n + 2)",
};

/// A macro call in a nested module and one in an `impl`: neither writes an
/// item of the owner's module.
const MACRO_ELSEWHERE: Owner = Owner {
    top: "macro_rules! konst {\n    () => {\n        pub const K: u8 = 1;\n    };\n}\npub mod inner {\n    konst!();\n}\npub struct Meters;\nimpl Meters {\n    konst!();\n}\n",
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    old_tail: "    Some(n + 1)",
    new_tail: "    Some(n + 2)",
};

/// The class of the return-value finding on the changed tail line.
fn return_value_class(name: &str, owner: &Owner, body: &str) -> Result<String, String> {
    return_value_class_beside(name, owner, body, &[])
}

/// The same, with further unchanged files (path under the crate, text).
fn return_value_class_beside(
    name: &str,
    owner: &Owner,
    body: &str,
    beside: &[(&str, &str)],
) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("single_exit_unwrap_pin")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"single_exit_unwrap_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let Owner {
        top,
        signature,
        old_tail,
        new_tail,
    } = owner;
    let source = format!(
        "{top}{signature}\n{new_tail}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn bump_is_pinned() {{\n{body}\n    }}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    for (path, text) in beside {
        std::fs::write(root.join(path), text).map_err(|e| e.to_string())?;
    }
    let first = top.lines().count() + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{first},3 +{first},3 @@\n {signature}\n-{old_tail}\n+{new_tail}\n }}\n"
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
    let changed_line = first + 1;
    let mut found = report.findings.iter().filter(|finding| {
        finding.probe.family.as_str() == "return_value"
            && finding.probe.location.line == changed_line
            && finding.probe.expression.trim() == new_tail.trim()
    });
    match (found.next(), found.next()) {
        (Some(finding), None) => Ok(finding.class.as_str().to_string()),
        (None, _) => Err(format!("{name}: no return_value finding on the new tail")),
        _ => Err(format!("{name}: more than one return_value finding")),
    }
}

#[test]
fn an_unwrapped_pin_beside_a_one_exit_owner_reads_exposed() -> Result<(), String> {
    let cases = [
        (
            "option_unwrap",
            &OPTION_BUMP,
            "        assert_eq!(bump(2).unwrap(), 4);",
        ),
        (
            "option_unwrap_reversed",
            &OPTION_BUMP,
            "        assert_eq!(4, bump(2).unwrap());",
        ),
        (
            "option_expect",
            &OPTION_BUMP,
            "        assert_eq!(bump(2).expect(\"some\"), 4);",
        ),
        (
            "result_unwrap",
            &RESULT_BUMP,
            "        assert_eq!(bump(2).unwrap(), 4);",
        ),
        (
            "option_scale_nonzero",
            &OPTION_SCALE,
            "        assert_eq!(bump(2).unwrap(), 6);",
        ),
    ];
    for (name, owner, body) in cases {
        assert_eq!(
            return_value_class(name, owner, body)?,
            "exposed",
            "{name}: the unwrapped pin sees the changed payload"
        );
    }
    Ok(())
}

#[test]
fn an_unwrapped_pin_earns_what_its_wrapped_twin_earns() -> Result<(), String> {
    // (name, owner, unwrapped body, wrapped twin)
    let pairs = [
        (
            "option",
            &OPTION_BUMP,
            "        assert_eq!(bump(2).unwrap(), 4);",
            "        assert_eq!(bump(2), Some(4));",
        ),
        (
            "result",
            &RESULT_BUMP,
            "        assert_eq!(bump(2).unwrap(), 4);",
            "        assert_eq!(bump(2), Ok(4));",
        ),
        // Both versions return `Some(0)` at zero.
        (
            "zero_factor",
            &OPTION_SCALE,
            "        assert_eq!(bump(0).unwrap(), 0);",
            "        assert_eq!(bump(0), Some(0));",
        ),
        (
            "zero_factor_expect",
            &OPTION_SCALE,
            "        assert_eq!(bump(0).expect(\"some\"), 0);",
            "        assert_eq!(bump(0), Some(0));",
        ),
        // Neither version returns 99 for this call.
        (
            "value_neither_returns",
            &OPTION_BUMP,
            "        assert_eq!(bump(2).unwrap(), 99);",
            "        assert_eq!(bump(2), Some(99));",
        ),
        // A computed expectation is no literal pin in either spelling.
        (
            "computed_expectation",
            &OPTION_BUMP,
            "        let want = bump(2).unwrap();\n        assert_eq!(bump(2).unwrap(), want);",
            "        let want = bump(2);\n        assert_eq!(bump(2), want);",
        ),
        // A smoke check stays a smoke check.
        (
            "is_some",
            &OPTION_BUMP,
            "        assert!(bump(2).is_some());",
            "        assert!(bump(2) != None);",
        ),
    ];
    for (name, owner, unwrapped, wrapped) in pairs {
        let unwrapped_class = return_value_class(&format!("{name}_unwrapped"), owner, unwrapped)?;
        let wrapped_class = return_value_class(&format!("{name}_wrapped"), owner, wrapped)?;
        if wrapped_class != "exposed" {
            assert_ne!(
                unwrapped_class, "exposed",
                "{name}: the unwrapped pin is credited where its wrapped twin ({wrapped_class}) is not"
            );
        }
    }
    // The zero-factor and unreturned-value pins cannot tell the versions
    // apart, whatever the wrapped twin reads.
    for (name, owner, body) in [
        (
            "zero_factor_direct",
            &OPTION_SCALE,
            "        assert_eq!(bump(0).unwrap(), 0);",
        ),
        (
            "zero_factor_expect_direct",
            &OPTION_SCALE,
            "        assert_eq!(bump(0).expect(\"some\"), 0);",
        ),
        (
            "value_neither_returns_direct",
            &OPTION_BUMP,
            "        assert_eq!(bump(2).unwrap(), 99);",
        ),
    ] {
        assert_ne!(
            return_value_class(name, owner, body)?,
            "exposed",
            "{name}: this pin passes or fails on both versions alike"
        );
    }
    Ok(())
}

#[test]
fn a_constant_body_is_noticed_by_an_unwrapped_pin() -> Result<(), String> {
    // `bump(2).unwrap()` panics once the body is `None`.
    assert_eq!(
        return_value_class(
            "constant_none",
            &OPTION_CONSTANT,
            "        assert_eq!(bump(2).unwrap(), 3);",
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_unwrap_that_is_not_the_standard_one_keeps_the_refusal() -> Result<(), String> {
    let cases = [
        (
            "custom_unwrap",
            &CUSTOM_UNWRAP,
            "        assert_eq!(bump(2).unwrap(), 7);",
        ),
        (
            "local_result",
            &LOCAL_RESULT,
            "        assert_eq!(bump(2).unwrap(), 7);",
        ),
        (
            "imported_result",
            &IMPORTED_RESULT,
            "        assert_eq!(bump(2).unwrap(), 7);",
        ),
    ];
    for (name, owner, body) in cases {
        assert_ne!(
            return_value_class(name, owner, body)?,
            "exposed",
            "{name}: this `unwrap` never reads the changed payload"
        );
    }
    Ok(())
}

#[test]
fn a_macro_that_may_bind_the_standard_name_keeps_the_refusal() -> Result<(), String> {
    // #21901: each of these `Option`s has its own `unwrap`, which returns 7
    // whatever the changed payload is.
    for (name, owner) in [
        ("macro_made_option", &MACRO_MADE_OPTION),
        ("macro_made_raw_option", &MACRO_MADE_RAW_OPTION),
        ("macro_imported_option", &MACRO_IMPORTED_OPTION),
        ("macro_wrapped_option", &MACRO_WRAPPED_OPTION),
        ("macro_renamed_option", &MACRO_RENAMED_OPTION),
        ("macro_generated_option", &MACRO_GENERATED_OPTION),
        ("macro_keyword_option", &MACRO_KEYWORD_OPTION),
        ("macro_repeated_option", &MACRO_REPEATED_OPTION),
        ("macro_made_raw_import", &MACRO_MADE_RAW_IMPORT),
        ("macro_named_like_standard", &MACRO_NAMED_LIKE_STANDARD),
    ] {
        assert_ne!(
            return_value_class(name, owner, "        assert_eq!(bump(2).unwrap(), 7);")?,
            "exposed",
            "{name}: a macro call may have given `Option` another meaning"
        );
    }
    // What a macro call in the owner's module writes is not read, so these
    // harmless ones withhold the reading too.
    for (name, owner) in [
        ("unrelated_macro", &UNRELATED_MACRO),
        ("nested_harmless_macro", &NESTED_HARMLESS_MACRO),
        ("macro_type_argument", &MACRO_TYPE_ARGUMENT),
        ("macro_body_type", &MACRO_BODY_TYPE),
        ("qualified_thread_local", &QUALIFIED_THREAD_LOCAL),
    ] {
        assert_ne!(
            return_value_class(name, owner, "        assert_eq!(bump(2).unwrap(), 4);")?,
            "exposed",
            "{name}: a macro call in the owner's module is not read"
        );
    }
    // An unchanged file over the nesting budget is not parsed, so what
    // macros it defines is not known: `thread_local!` beside the owner is
    // then not taken for the standard one.
    let deep = format!(
        "macro_rules! quiet {{\n    () => {{}};\n}}\npub fn deep() -> u32 {{\n    {}1{}\n}}\n",
        "(".repeat(400),
        ")".repeat(400)
    );
    let beside_deep = Owner {
        top: "mod deep;\nthread_local! {\n    static LAST: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };\n}\n",
        ..THREAD_LOCAL_OPTION
    };
    assert_ne!(
        return_value_class_beside(
            "thread_local_beside_unparsed_file",
            &beside_deep,
            "        assert_eq!(bump(2).unwrap(), 4);",
            &[("src/deep.rs", &deep)],
        )?,
        "exposed",
        "a file the parser declines may define a macro of any name"
    );
    // A macro call inside a function body, in a nested module or in an
    // `impl`, and `thread_local!` naming the type, leave the standard type
    // in place.
    for (name, owner) in [
        ("body_macro", &BODY_MACRO),
        ("thread_local_option", &THREAD_LOCAL_OPTION),
        ("macro_elsewhere", &MACRO_ELSEWHERE),
    ] {
        assert_eq!(
            return_value_class(name, owner, "        assert_eq!(bump(2).unwrap(), 4);")?,
            "exposed",
            "{name}: no macro call can write a type in the owner's module"
        );
    }
    Ok(())
}
