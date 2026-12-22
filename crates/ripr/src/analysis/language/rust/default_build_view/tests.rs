use super::{
    apply, config_above_root_is_inert, declared_and_never_set, default_build_text,
    manifest_has_no_rustflags, names_off_by_default, package_manifest_allows, table_has_key,
    toolchain_file_only_pins_a_channel, under_tests_directory,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| name.to_string()).collect()
}

const DECLARES: &str = "fn main() {\n    println!(\"cargo:rustc-check-cfg=cfg(test_node)\");\n}\n";

#[test]
fn a_declared_name_the_script_never_sets_is_off() {
    assert_eq!(declared_and_never_set(DECLARES), names(&["test_node"]));
    // Another literal name printed beside it does not turn it on.
    let other = format!("{DECLARES}fn more() {{ println!(\"cargo:rustc-cfg=no_alloc\"); }}\n");
    assert_eq!(declared_and_never_set(&other), names(&["test_node"]));
    // The two-colon directive form declares as well.
    assert_eq!(
        declared_and_never_set("fn main() { println!(\"cargo::rustc-check-cfg=cfg(extra)\"); }"),
        names(&["extra"])
    );
}

#[test]
fn a_script_that_is_not_a_list_of_literal_directives_decides_nothing() {
    let with = |body: &str| format!("{DECLARES}fn more(n: &str) {{\n    {body}\n}}\n");
    for (label, script) in [
        (
            "printed as a literal",
            with("println!(\"cargo:rustc-cfg=test_node\");"),
        ),
        (
            "two-colon literal",
            with("println!(\"cargo::rustc-cfg=test_node\");"),
        ),
        (
            "computed value",
            with("println!(\"cargo:rustc-cfg={}\", n);"),
        ),
        (
            "inline placeholder",
            with("println!(\"cargo:rustc-cfg={n}\");"),
        ),
        (
            "directive name passed as an argument",
            with("println!(\"cargo:{}={}\", \"rustc-cfg\", n);"),
        ),
        (
            "name split over two prints",
            with("print!(\"cargo:rustc-cfg=test_\"); println!(\"node\");"),
        ),
        (
            "escape in the directive",
            with("println!(\"cargo:\\x72ustc-cfg=test_node\");"),
        ),
        (
            "concat in the argument",
            with("println!(concat!(\"cargo:rustc-cfg=test_\", \"node\"));"),
        ),
        (
            "text read from a file",
            with("println!(\"cargo:{}\", std::fs::read_to_string(n).unwrap());"),
        ),
        (
            "raw string",
            with("println!(r\"cargo:rustc-cfg=test_node\");"),
        ),
        ("standard output handle", with("let _ = std::io::stdout();")),
        (
            "child told to write to standard output",
            with(
                "let _ = std::process::Command::new(n).stdout(std::process::Stdio::inherit()).output();",
            ),
        ),
        (
            "standard output by path",
            with("use std::process::Stdio; let _ = stdout;"),
        ),
        (
            "inherited child output",
            with("let _ = std::process::Command::new(n).status();"),
        ),
        (
            "println inside another macro",
            with("if true { vec![println!(\"cargo:rustc-cfg=test_node\")]; }"),
        ),
        (
            "a second way to print",
            with("eprint!(\"x\"); write!(out, \"x\");"),
        ),
        ("another module", format!("mod helper;\n{DECLARES}")),
        (
            "included text",
            format!("{DECLARES}include!(\"more.rs\");\n"),
        ),
        (
            "local macro",
            format!("macro_rules! p {{ () => {{}} }}\n{DECLARES}"),
        ),
        (
            "declaration with values",
            "fn main() { println!(\"cargo:rustc-check-cfg=cfg(test_node, values(\\\"a\\\"))\"); }"
                .to_string(),
        ),
        (
            "compiler-set name",
            "fn main() { println!(\"cargo:rustc-check-cfg=cfg(miri)\"); }".to_string(),
        ),
        ("no declaration", "fn main() {}".to_string()),
        ("does not parse", format!("{DECLARES}fn broken( {{")),
    ] {
        assert_eq!(declared_and_never_set(&script), names(&[]), "{label}");
    }
    // Routes to standard output that need no printing macro.
    for (label, body) in [
        (
            "file copy to the output device",
            "std::fs::copy(\"cfg.txt\", \"/dev/stdout\").unwrap();",
        ),
        (
            "shell child writing to the parent",
            "let x = std::process::Command::new(\"sh\").arg(\"-c\").arg(\"cat cfg.txt > /proc/$PPID/fd/1\").output();",
        ),
        (
            "probe of another program",
            "let sh = std::env::var_os(\"SHELL\").unwrap(); let x = std::process::Command::new(sh).arg(\"--version\").output();",
        ),
        (
            "probe with a script argument",
            "let rustc = std::env::var_os(\"RUSTC\").unwrap(); let x = std::process::Command::new(rustc).arg(\"run.rs\").output();",
        ),
        (
            "program name rebound",
            "let rustc = std::env::var_os(\"RUSTC\").unwrap(); { let rustc = n; let x = std::process::Command::new(rustc).arg(\"--version\").output(); }",
        ),
        (
            "a const of the program name in another scope",
            "const P: &str = \"./gen.sh\"; let x = std::process::Command::new(P).arg(\"--version\").output(); } fn other() { let P = std::env::var_os(\"RUSTC\").unwrap();",
        ),
        (
            "environment override on the probe",
            "let rustc = std::env::var_os(\"RUSTC\").unwrap(); let x = std::process::Command::new(rustc).env(\"LD_PRELOAD\", \"./libx.so\").arg(\"-V\").output();",
        ),
        (
            "constructor passed by name",
            "let make = std::process::Command::new; let x = make(n);",
        ),
        ("a name outside the vocabulary", "let x = n.to_uppercase();"),
        ("a cast", "let x = 47u8 as char;"),
        ("another macro", "let x = format!(\"x\");"),
        ("an attribute", "#[allow(unused)] let x = 1;"),
    ] {
        assert_eq!(declared_and_never_set(&with(body)), names(&[]), "{label}");
    }
    // The same helper body with the plain probe is read, so each case above
    // is refused for its own reason.
    let plain = with(
        "let rustc = std::env::var_os(\"RUSTC\").unwrap(); let x = std::process::Command::new(rustc).arg(\"--version\").output();",
    );
    assert_eq!(declared_and_never_set(&plain), names(&["test_node"]));
    // The compiler version probe real crates use is read.
    let probing = "use std::env;
use std::process::Command;
use std::str;

fn main() {
    println!(\"cargo:rerun-if-changed=build.rs\");
    let Some(compiler) = rustc_minor_version() else {
        return;
    };
    if compiler >= 80 {
        println!(\"cargo:rustc-check-cfg=cfg(test_node)\");
    }
}

fn rustc_minor_version() -> Option<u32> {
    let rustc = env::var_os(\"RUSTC\")?;
    let output = Command::new(rustc).arg(\"--version\").output().ok()?;
    let version = str::from_utf8(&output.stdout).ok()?;
    let mut pieces = version.split('.');
    if pieces.next() != Some(\"rustc 1\") {
        return None;
    }
    pieces.next()?.parse().ok()
}
";
    assert_eq!(declared_and_never_set(probing), names(&["test_node"]));
}

#[test]
fn only_files_below_tests_and_outside_src_are_read() {
    assert!(under_tests_directory(Path::new("tests/node/mod.rs")));
    assert!(under_tests_directory(Path::new("crates/a/tests/t.rs")));
    assert!(!under_tests_directory(Path::new("src/tests/t.rs")));
    assert!(!under_tests_directory(Path::new("src/lib.rs")));
    assert!(!under_tests_directory(Path::new("benches/b.rs")));
}

#[test]
fn a_file_gated_off_becomes_blank_and_keeps_its_lines() {
    let text = "#![cfg(test_node)]\n\npub struct VersionReq;\n";
    let view = default_build_text(text, &names(&["test_node"]));
    assert_eq!(
        view.as_deref(),
        Some("                  \n\n                      \n")
    );
}

#[test]
fn gated_imports_follow_the_default_build() {
    let off = names(&["test_node"]);
    let text = "mod node;\n#[cfg(test_node)]\nuse node::{req, VersionReq};\n#[cfg(not(test_node))]\nuse semver::VersionReq;\n";
    let view = default_build_text(text, &off).unwrap_or_default();
    assert_eq!(view.len(), text.len());
    assert_eq!(
        view.lines().map(str::trim).collect::<Vec<_>>(),
        ["mod node;", "", "", "", "use semver::VersionReq;"]
    );
    // A wider character in a blanked region is not rewritten.
    let wide = "#[cfg(test_node)]\nuse node::Größe;\nfn after() {}\n";
    assert_eq!(default_build_text(wide, &off), None);
}

#[test]
fn gated_items_follow_the_default_build() {
    let off = names(&["test_node"]);
    for (text, kept) in [
        (
            "#[cfg(test_node)]\nstruct Twin;\nstruct Kept;\n",
            "struct Kept;",
        ),
        (
            "#[cfg(test_node)]\nmod node;\nfn kept() {}\n",
            "fn kept() {}",
        ),
        (
            "#[cfg(test_node)]\n#[test]\nfn only_with_node() {}\nfn kept() {}\n",
            "fn kept() {}",
        ),
        (
            "mod inner {\n    #[cfg(test_node)]\n    use a::B;\n}\n",
            "mod inner {\n\n\n}",
        ),
        (
            "impl T {\n    #[cfg(test_node)]\n    fn twin(&self) {}\n    #[cfg(not(test_node))]\n    fn real(&self) {}\n}\n",
            "impl T {\n\n\n\n    fn real(&self) {}\n}",
        ),
        // A gate that all atoms decide.
        (
            "#[cfg(all(test_node, unix))]\nuse a::B;\nfn kept() {}\n",
            "fn kept() {}",
        ),
    ] {
        let view = default_build_text(text, &off).unwrap_or_default();
        assert_eq!(view.len(), text.len(), "{text}");
        let squeezed = view
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(squeezed.trim(), kept, "{text}");
    }
}

#[test]
fn everything_else_is_left_as_written() {
    let off = names(&["test_node"]);
    for text in [
        // Another atom keeps the gate undecided.
        "#![cfg(any(test_node, unix))]\npub struct A;\n",
        "#[cfg(all(not(test_node), feature = \"x\"))]\nuse a::B;\n",
        // A name outside the set.
        "#![cfg(other)]\npub struct A;\n",
        // `cfg_attr` is not a plain gate.
        "#![cfg_attr(test_node, allow(unused))]\npub struct A;\n",
        // The name as a key is not the bare atom.
        "#[cfg(test_node = \"1\")]\nuse a::B;\n",
        // Removing a field, a statement or an arm is not attempted.
        "struct S {\n    #[cfg(test_node)]\n    twin: u8,\n    real: u8,\n}\n",
        "fn f() {\n    #[cfg(test_node)]\n    let twin = 1;\n}\n",
        // A decided inner attribute below the file level.
        "mod inner {\n    #![cfg(test_node)]\n    pub struct A;\n}\n",
    ] {
        assert_eq!(default_build_text(text, &off), None, "{text}");
    }
    // A decided-off gate beside an undecided one still removes the import.
    let both = "#[cfg(unix)]\n#[cfg(test_node)]\nuse a::B;\n";
    assert!(default_build_text(both, &off).is_some_and(|view| view.trim().is_empty()));
}

#[test]
fn a_toolchain_file_is_accepted_only_as_a_channel_pin() {
    for (text, legacy) in [
        ("[toolchain]\nchannel = \"stable\"\n", false),
        (
            "[toolchain]\nchannel = \"1.80\"\ncomponents = [\"clippy\"]\ntargets = []\nprofile = \"minimal\"\n",
            false,
        ),
        (
            "[toolchain]\nchannel = \"nightly-2026-01-01\" # path\n",
            false,
        ),
        ("stable\n", true),
        ("stable-x86_64-unknown-linux-gnu", true),
        ("[toolchain]\nchannel = \"stable\"\n", true),
    ] {
        assert!(toolchain_file_only_pins_a_channel(text, legacy), "{text:?}");
    }
    for (text, legacy) in [
        ("[toolchain]\npath = \"/work/tc\"\n", false),
        ("[toolchain]\n\"\\u0070ath\" = \"/work/tc\"\n", false),
        ("[toolchain]\n\"\\u0070ath\" = \"/work/tc\"\n", true),
        ("toolchain = { 'path' = \"/work/tc\" }\n", false),
        ("[toolchain]\nchannel = \"/work/tc\"\n", false),
        ("[toolchain]\nchannel = \"stable\"\n[other]\n", false),
        ("/work/tc\n", true),
        ("./tc", true),
        ("stable\n", false),
        ("", false),
        ("", true),
        ("[toolchain\n", false),
    ] {
        assert!(
            !toolchain_file_only_pins_a_channel(text, legacy),
            "{text:?}"
        );
    }
}

/// A work tree `top/` (with a `.git` entry) holding the package at `top/p`,
/// with each `(path, text)` of `extra` written relative to the temporary
/// directory that holds `top/` (#19993).
fn nested_package(
    extra: &[(&str, &str)],
) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-default-build-above-{}",
        crate::testing::unique_temp_suffix()
    ));
    let files = [
        ("top/.git/HEAD", "ref: refs/heads/main\n"),
        (
            "top/p/Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("top/p/build.rs", DECLARES),
    ];
    for (relative, text) in files.iter().chain(extra) {
        let path = base.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{relative}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("{relative}: {error}"))?;
    }
    let root = base.join("top/p");
    Ok((base, root))
}

/// The names the package at `top/p` leaves off, analysed with `top/p` as
/// the analysis root.
fn off_names_with_extra(extra: &[(&str, &str)]) -> Result<BTreeSet<String>, String> {
    let (base, root) = nested_package(extra)?;
    let off = names_off_by_default(&root, Path::new(""), None);
    let _ = std::fs::remove_dir_all(&base);
    Ok(off)
}

/// #19993: Cargo reads configuration above the directory it runs in, so the
/// files above a narrowed analysis root are read up to the work-tree top.
#[test]
fn files_above_the_analysis_root_are_read_up_to_the_work_tree_top() -> Result<(), String> {
    let on = names(&["test_node"]);
    assert_eq!(off_names_with_extra(&[])?, on, "nothing above the root");
    let flags = "[build]\nrustflags = [\"--cfg\", \"test_node\"]\n";
    for (label, file, text) in [
        (
            "work-tree top cargo config",
            "top/.cargo/config.toml",
            flags,
        ),
        ("legacy cargo config at the top", "top/.cargo/config", flags),
        (
            "target rustflags in a cargo config",
            "top/.cargo/config.toml",
            "[target.x86_64-unknown-linux-gnu]\nrustflags = [\"--cfg\", \"test_node\"]\n",
        ),
        (
            "a config table that can pick the compiler",
            "top/.cargo/config.toml",
            "[build]\nrustc-wrapper = \"/work/wrap\"\n",
        ),
        (
            "an environment table",
            "top/.cargo/config.toml",
            "[env]\nRUSTFLAGS = \"--cfg test_node\"\n",
        ),
        (
            "a config that does not parse",
            "top/.cargo/config.toml",
            "[build\n",
        ),
        (
            "a workspace manifest with profile rustflags",
            "top/Cargo.toml",
            "[workspace]\nmembers = [\"p\"]\n\n[profile.test]\nrustflags = [\"--cfg\", \"test_node\"]\n",
        ),
        (
            "a toolchain file with a compiler path",
            "top/rust-toolchain.toml",
            "[toolchain]\npath = \"/work/tc\"\n",
        ),
    ] {
        assert!(off_names_with_extra(&[(file, text)])?.is_empty(), "{label}");
    }
    for (label, file, text) in [
        (
            "an alias-only cargo config (this repository's own shape)",
            "top/.cargo/config.toml",
            "[alias]\nb = [\"--config\", \"target.x.rustflags=['-C','x']\", \"build\"]\n",
        ),
        (
            "a plain workspace manifest",
            "top/Cargo.toml",
            "[workspace]\nmembers = [\"p\"]\n",
        ),
        (
            "a channel pin",
            "top/rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.100.0\"\n",
        ),
        // Past the work-tree top is the caller's environment (named limit).
        (
            "a cargo config above the work tree",
            ".cargo/config.toml",
            flags,
        ),
    ] {
        assert_eq!(off_names_with_extra(&[(file, text)])?, on, "{label}");
    }
    Ok(())
}

#[test]
fn a_config_above_the_root_is_accepted_only_with_inert_keys() {
    // This repository's own configuration, above every fixture.
    let own = "[alias]\nb = [\"--config\", \"target.x.rustflags=['-C','x']\", \"build\"]\n\
               [target.x86_64-pc-windows-msvc]\nlinker = \"rust-lld.exe\"\n\
               [env]\nTMPDIR = { value = \"target\", relative = true, force = true }\n";
    for accepted in [
        "",
        own,
        "[net]\noffline = true\n[build]\njobs = 2\ntarget-dir = \"t\"\n",
        "[target.'cfg(unix)']\nrunner = \"wrap\"\n",
    ] {
        assert!(config_above_root_is_inert(accepted), "{accepted:?}");
    }
    for refused in [
        "[build]\nrustc = \"/work/rustc\"\n",
        "[build]\nrustc-wrapper = \"/work/wrap\"\n",
        "[target.x86_64-unknown-linux-gnu]\nrustflags = [\"--cfg\", \"test_node\"]\n",
        "[target.x86_64-unknown-linux-gnu.node]\nrustc-cfg = [\"test_node\"]\n",
        "[env]\nRUSTFLAGS = \"--cfg test_node\"\n",
        "[env]\ncargo_encoded_rustflags = \"x\"\n",
        "[profile.dev]\nopt-level = 1\n",
        "[unstable]\nbuild-std = [\"core\"]\n",
        "include = \"other.toml\"\n",
        "[alias.rustflags]\n",
        "build = 1\n",
        "[alias\n",
    ] {
        assert!(!config_above_root_is_inert(refused), "{refused:?}");
    }
}

#[test]
fn a_manifest_key_is_found_in_any_spelling_and_depth() {
    let parse = |text: &str| text.parse::<toml::Table>().unwrap_or_default();
    assert!(table_has_key(
        &parse("[profile.dev]\n\"rust\\u0066lags\" = []\n"),
        "rustflags"
    ));
    assert!(table_has_key(
        &parse("[[bin]]\nrustflags = 1\n"),
        "rustflags"
    ));
    assert!(!table_has_key(
        &parse("[package]\nname = \"rustflags\"\n"),
        "rustflags"
    ));
}

#[test]
fn manifests_are_read_for_what_can_pass_flags_or_run_code() {
    let plain = "[package]\nname = \"p\"\nversion = \"0.1.0\"\n";
    assert!(package_manifest_allows(plain));
    assert!(manifest_has_no_rustflags(
        "[workspace]\nmembers = [\"p\"]\n"
    ));
    for refused in [
        "[workspace]\n[profile.test]\nrustflags = [\"--cfg\", \"test_node\"]\n",
        "[workspace]\n[profile.test]\n\"rust\\u0066lags\" = []\n",
        "[workspace\n",
    ] {
        assert!(!manifest_has_no_rustflags(refused), "{refused:?}");
        assert!(!package_manifest_allows(refused), "{refused:?}");
    }
    for refused in [
        format!("{plain}build = \"scripts/build.rs\"\n"),
        format!("{plain}[build-dependencies]\nautocfg = \"1\"\n"),
        format!("{plain}[target.'cfg(unix)'.build-dependencies]\nautocfg = \"1\"\n"),
    ] {
        assert!(!package_manifest_allows(&refused), "{refused:?}");
    }
}

#[test]
fn a_declaration_cannot_claim_the_compilers_target_family() {
    assert_eq!(
        declared_and_never_set(
            "fn main() {\n    println!(\"cargo:rustc-check-cfg=cfg(target_has_atomic)\");\n    println!(\"cargo:rustc-check-cfg=cfg(test_node)\");\n}\n"
        ),
        names(&["test_node"])
    );
}

/// A temporary workspace whose member `m/` holds the twin crate of #19134
/// row 6, with each `(path, text)` of `extra` written on top (#19992).
fn member_workspace(extra: &[(&str, &str)]) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-default-build-member-{}",
        crate::testing::unique_temp_suffix()
    ));
    let files = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"m\"]\nresolver = \"2\"\n",
        ),
        (
            "m/Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("m/build.rs", DECLARES),
        ("m/src/lib.rs", "pub struct T;\n"),
        ("m/tests/node/mod.rs", MEMBER_TWIN),
        ("m/tests/api.rs", MEMBER_TEST),
    ];
    for (relative, text) in files.iter().chain(extra) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{relative}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("{relative}: {error}"))?;
    }
    Ok(root)
}

const MEMBER_TWIN: &str = "#![cfg(test_node)]\npub struct T;\n";
const MEMBER_TEST: &str =
    "mod node;\n#[cfg(test_node)]\nuse node::T;\n#[cfg(not(test_node))]\nuse p::T;\n";

/// The view of the member's test sources, read from the workspace root.
fn member_test_view(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    apply(
        root,
        vec![
            (
                PathBuf::from("m/tests/api.rs"),
                MEMBER_TEST.as_bytes().to_vec(),
            ),
            (
                PathBuf::from("m/tests/node/mod.rs"),
                MEMBER_TWIN.as_bytes().to_vec(),
            ),
        ],
    )
}

/// #19992: the view is per package, so a workspace member analysed from the
/// workspace root is rewritten like a root package, and every file that can
/// pass flags or pick a compiler refuses wherever it sits between the member
/// and the analysis root.
#[test]
fn a_workspace_member_is_read_from_the_workspace_root() -> Result<(), String> {
    let root = member_workspace(&[])?;
    let view = member_test_view(&root);
    let _ = std::fs::remove_dir_all(&root);
    let text = |at: usize| String::from_utf8_lossy(&view[at].1).into_owned();
    assert!(!text(0).contains("node::T"), "{:?}", text(0));
    assert!(text(0).contains("use p::T;"), "{:?}", text(0));
    assert!(text(1).trim().is_empty(), "{:?}", text(1));
    let flags = "[build]\nrustflags = [\"--cfg\", \"test_node\"]\n";
    for (label, file, text) in [
        ("workspace-root cargo config", ".cargo/config.toml", flags),
        ("member cargo config", "m/.cargo/config.toml", flags),
        ("legacy member cargo config", "m/.cargo/config", flags),
        (
            "workspace manifest with profile rustflags",
            "Cargo.toml",
            "[workspace]\nmembers = [\"m\"]\n\n[profile.test]\nrustflags = [\"--cfg\", \"test_node\"]\n",
        ),
        (
            "workspace toolchain file with a compiler path",
            "rust-toolchain.toml",
            "[toolchain]\npath = \"/work/tc\"\n",
        ),
        (
            "member toolchain file with a compiler path",
            "m/rust-toolchain.toml",
            "[toolchain]\npath = \"/work/tc\"\n",
        ),
    ] {
        let root = member_workspace(&[(file, text)])?;
        let view = member_test_view(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(view[0].1, MEMBER_TEST.as_bytes(), "{label}");
        assert_eq!(view[1].1, MEMBER_TWIN.as_bytes(), "{label}");
    }
    Ok(())
}
