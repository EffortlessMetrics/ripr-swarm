//! #21350: a test reaches a free function through a re-export
//! (`pub use rates::scale;`, `pub use rates::*;`) or a module path
//! (`fx::rates::scale(2)`, `use fx::rates; rates::scale(2)`,
//! `crate::rates::scale(2)`). The changed constant's reader is then the
//! function the test calls, so a test written for the new value counts.
//! Where the name may belong to something else, the constant stays
//! undecided.
//!
//! `mod rates; pub use rates::scale;` in the crate root is also followed by
//! the older rules (#21161), which refuse less. A refusal row therefore uses
//! a glob, a re-export inside a module or a module path.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const RATES_OLD: &str = "pub const FACTOR: u32 = 3;\npub fn scale(n: u32) -> u32 { n * FACTOR }\n";
const RATES_NEW: &str = "pub const FACTOR: u32 = 5;\npub fn scale(n: u32) -> u32 { n * FACTOR }\n";
/// A value named `scale` that is not the changed function.
const TWIN: &str = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";

struct Repo(PathBuf);

impl Repo {
    /// `files` beside `src/rates.rs` on the base, then the constant changed.
    fn create(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-free-module-path-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/rates.rs", RATES_OLD)?;
        for (name, text) in files {
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.write("src/rates.rs", RATES_NEW)?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Whether `ripr check` reads the changed constant as `exposed`.
    fn exposed(&self) -> Result<bool, String> {
        self.exposed_with(&[])
    }

    /// The same with more arguments, such as `--path src/rates.rs`.
    fn exposed_with(&self, more: &[&str]) -> Result<bool, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--root", ".", "--json"])
            .args(more)
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let report: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            format!("no report ({error}): {text}{stderr}")
        })?;
        // Only the constant's own finding: another edit may have one too.
        let constant = report["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|finding| {
                let expression = finding["probe"]["expression"].as_str();
                expression.is_some_and(|text| text.starts_with("pub const FACTOR"))
            })
            .ok_or_else(|| format!("no finding on the constant: {text}"))?;
        Ok(constant["classification"] == "exposed")
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_file(imports: &str, call: &str) -> String {
    format!("{imports}\n#[test]\nfn scales() {{ assert_eq!({call}, 10); }}\n")
}

fn reading(lib: &str, imports: &str, call: &str, more: &[(&str, &str)]) -> Result<bool, String> {
    let test = test_file(imports, call);
    let mut files = vec![("src/lib.rs", lib), ("tests/t.rs", test.as_str())];
    files.extend_from_slice(more);
    Repo::create(&files)?.exposed()
}

fn confirm(case: &str, wanted: bool, got: bool) -> Result<(), String> {
    if wanted == got {
        Ok(())
    } else {
        Err(format!("{case}: exposed is {got}, wanted {wanted}"))
    }
}

fn refused(
    case: &str,
    lib: &str,
    imports: &str,
    call: &str,
    more: &[(&str, &str)],
) -> Result<(), String> {
    confirm(case, false, reading(lib, imports, call, more)?)
}

#[test]
fn a_reexport_or_a_module_path_reaches_the_function() -> Result<(), String> {
    let cases = [
        (
            "mod rates;\npub use rates::scale;\n",
            "use fx::scale;",
            "scale(2)",
        ),
        (
            "mod rates;\npub use rates::*;\n",
            "use fx::scale;",
            "scale(2)",
        ),
        ("mod rates;\npub use rates::scale;\n", "", "fx::scale(2)"),
        ("pub mod rates;\n", "", "fx::rates::scale(2)"),
        ("pub mod rates;\n", "use fx::rates;", "rates::scale(2)"),
        (
            "mod rates;\npub mod api {\n    pub use crate::rates::scale;\n}\n",
            "",
            "fx::api::scale(2)",
        ),
        (
            "pub mod rates;\npub mod api { pub use crate::rates; }\n",
            "",
            "fx::api::rates::scale(2)",
        ),
    ];
    for (lib, imports, call) in cases {
        confirm(lib, true, reading(lib, imports, call, &[])?)?;
    }
    Ok(())
}

#[test]
fn a_unit_test_reaches_the_function_through_the_crate_path() -> Result<(), String> {
    let lib = "pub mod rates;\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn scales() { assert_eq!(crate::rates::scale(2), 10); }\n}\n";
    let repo = Repo::create(&[("src/lib.rs", lib)])?;
    confirm("crate path", true, repo.exposed()?)
}

#[test]
fn a_path_through_another_module_of_the_name_stays_undecided() -> Result<(), String> {
    // `fx::api::rates` is `other::rates`, not the file `src/rates.rs`.
    let lib = format!(
        "pub mod rates;\npub mod other {{\n    pub mod rates {{\n        {TWIN}    }}\n}}\npub mod api {{\n    pub use super::other::rates;\n}}\n"
    );
    refused(
        "module re-exported from elsewhere",
        &lib,
        "",
        "fx::api::rates::scale(2)",
        &[],
    )?;
    refused(
        "imported module re-exported from elsewhere",
        &lib,
        "use fx::api::rates;",
        "rates::scale(2)",
        &[],
    )
}

#[test]
fn a_name_something_else_may_supply_stays_undecided() -> Result<(), String> {
    // An included item takes the name from the glob.
    refused(
        "include beside a glob re-export",
        "mod rates;\npub use rates::*;\ninclude!(\"tw.rs\");\n",
        "use fx::scale;",
        "scale(2)",
        &[("src/tw.rs", TWIN)],
    )?;
    // Two globs: the second may supply the name when the first cannot.
    refused(
        "two glob re-exports",
        "mod rates;\nmod other {}\npub use other::*;\npub use rates::*;\n",
        "use fx::scale;",
        "scale(2)",
        &[],
    )?;
    // `::rates` is a dependency of that name in the 2018 edition and later.
    refused(
        "re-export of an absolute path",
        "mod rates;\npub use ::rates::scale;\n",
        "use fx::scale;",
        "scale(2)",
        &[],
    )
}

#[test]
fn a_test_file_that_may_rebind_the_name_stays_undecided() -> Result<(), String> {
    // `use fx::h::fx::{self};` gives the crate's name to a module.
    let nested =
        format!("pub mod rates;\npub mod h {{ pub mod fx {{ pub mod rates {{ {TWIN} }} }} }}\n");
    refused(
        "braced self import of the crate's name",
        &nested,
        "use fx::h::fx::{self};\n",
        "fx::rates::scale(2)",
        &[],
    )?;
    // The build drops the import and the glob supplies the name.
    let beside = format!("mod rates;\npub use rates::*;\npub mod twin {{ {TWIN} }}\n");
    refused(
        "conditional import beside a glob",
        &beside,
        "#[cfg(any())]\nuse fx::scale;\nuse fx::twin::*;\n",
        "scale(2)",
        &[],
    )?;
    let lib = "pub mod rates;\npub use rates::*;\n";
    let helper = format!("mod h {{\n    {TWIN}}}\n");
    refused(
        "include in the test file",
        lib,
        &format!("use fx::*;\n{helper}include!(\"tw.in\");"),
        "scale(2)",
        &[("tests/tw.in", "use h::scale;\n")],
    )?;
    refused(
        "import written by a macro",
        lib,
        &format!("use fx::*;\n{helper}macro_rules! m {{ () => {{ use h::scale; }} }}\nm!();"),
        "scale(2)",
        &[],
    )?;
    let common =
        format!("pub mod fx {{\n    {TWIN}    pub mod rates {{\n        {TWIN}    }}\n}}\n");
    let more = [("tests/common/mod.rs", common.as_str())];
    refused(
        "crate name imported from a test module",
        lib,
        "mod common;\nuse common::fx;\nuse fx::scale;",
        "scale(2)",
        &more,
    )?;
    refused(
        "module path under an imported crate name",
        lib,
        "mod common;\nuse common::fx;\nuse fx::rates;",
        "rates::scale(2)",
        &more,
    )
}

#[test]
fn a_crate_name_bound_in_another_file_of_the_test_crate_stays_undecided() -> Result<(), String> {
    // `extern crate helper as fx;` in the test target's root file gives the
    // name `fx` to the helper crate in every module of that target.
    let manifest = format!("{CARGO_TOML}[dev-dependencies]\nhelper = {{ path = \"helper\" }}\n");
    let child = test_file("use fx::scale;", "scale(2)");
    for (alias, wanted) in [("extern crate helper as fx;\n", false), ("", true)] {
        let repo = Repo::create(&[
            ("Cargo.toml", &manifest),
            ("src/lib.rs", "mod rates;\npub use rates::*;\n"),
            ("helper/Cargo.toml", &CARGO_TOML.replace("fx", "helper")),
            ("helper/src/lib.rs", TWIN),
            ("tests/t/main.rs", &format!("{alias}mod h;\n")),
            ("tests/t/h.rs", &child),
        ])?;
        confirm(alias, wanted, repo.exposed()?)?;
    }
    Ok(())
}

#[test]
fn a_module_beside_a_reexport_of_its_name_is_not_passed_over() -> Result<(), String> {
    // `fx::seg` is a module; the re-export of a function `seg` is not it.
    let more = [
        ("src/seg.rs", "pub use crate::tw::scale;\n"),
        ("src/fns.rs", "pub fn seg() {}\nmod seg;\n"),
        ("src/fns/seg.rs", "pub use crate::rates::scale;\n"),
        ("src/tw.rs", TWIN),
    ];
    for declared in [
        "mod w {\n} pub mod seg;",
        "#[cfg(unix)]\npub mod seg;\n#[cfg(not(unix))]\npub mod seg;",
    ] {
        let lib = format!("mod rates;\nmod tw;\nmod fns;\n{declared}\npub use crate::fns::seg;\n");
        refused(declared, &lib, "", "fx::seg::scale(2)", &more)?;
    }
    Ok(())
}

#[test]
fn a_module_another_file_or_build_may_replace_stays_undecided() -> Result<(), String> {
    let twin = [("src/tw.rs", TWIN)];
    refused(
        "path attribute with a comment inside",
        "#[path /* c */ = \"tw.rs\"]\npub mod rates;\n",
        "",
        "fx::rates::scale(2)",
        &twin,
    )?;
    let shim = format!(
        "#[r#cfg(any())]\npub mod rates;\nmod shim {{\n    pub mod rates {{\n        {TWIN}    }}\n}}\npub use shim::*;\n"
    );
    refused(
        "raw cfg on the module",
        &shim,
        "",
        "fx::rates::scale(2)",
        &[],
    )?;
    // The build drops the re-export and the glob supplies the name.
    refused(
        "conditional re-export beside a glob",
        "mod rates;\npub mod tw;\npub mod api {\n    #[cfg(any())]\n    pub use crate::rates::scale;\n    pub use crate::tw::*;\n}\n",
        "",
        "fx::api::scale(2)",
        &twin,
    )?;
    // The build drops the module that holds the re-export, and a glob
    // supplies a module of its name.
    let dropped = format!(
        "mod rates;\n#[cfg(any())]\npub mod api {{ pub use super::rates::scale; }}\nmod holder {{ pub mod api {{ {TWIN} }} }}\npub use holder::*;\n"
    );
    refused(
        "conditional module that holds the re-export",
        &dropped,
        "",
        "fx::api::scale(2)",
        &[],
    )?;
    confirm(
        "module that holds the re-export",
        true,
        reading(
            "mod rates;\npub mod api { pub use super::rates::scale; }\n",
            "",
            "fx::api::scale(2)",
            &[],
        )?,
    )?;
    // A raw string names the same file as a plain one.
    confirm(
        "raw string path attribute",
        true,
        reading(
            "#[path = r\"rates.rs\"]\nmod rates;\npub use self::rates::scale;\n",
            "use fx::scale;\n",
            "scale(2)",
            &[],
        )?,
    )
}

#[test]
fn an_import_in_an_inner_block_says_nothing_about_a_call_outside() -> Result<(), String> {
    let lib = format!("mod rates;\npub use rates::*;\npub mod twin {{ {TWIN} }}\n");
    for (body, wanted) in [
        ("{ use fx::scale; }", false),
        ("{ use fx::*; }", false),
        ("use fx::scale;", true),
    ] {
        let test = format!(
            "use fx::twin::*;\n#[test]\nfn scales() {{ {body} assert_eq!(scale(2), 10); }}\n"
        );
        let repo = Repo::create(&[("src/lib.rs", &lib), ("tests/t.rs", &test)])?;
        confirm(body, wanted, repo.exposed()?)?;
    }
    Ok(())
}

#[test]
fn a_bare_reexport_path_starts_where_the_edition_says() -> Result<(), String> {
    // In the 2015 edition `inner::rates` is the crate root's, which holds the twin.
    let lib = "mod rates;\npub mod inner;\npub mod facade;\n#[cfg(test)]\nmod t {\n    #[test]\n    fn scales() { assert_eq!(crate::facade::rates::scale(2), 10); }\n}\n";
    let twin = format!("pub mod rates {{ {TWIN} }}\n");
    for (edition, wanted) in [("2015", false), ("2021", true)] {
        let repo = Repo::create(&[
            ("Cargo.toml", &CARGO_TOML.replace("2021", edition)),
            ("src/lib.rs", lib),
            ("src/inner.rs", &twin),
            ("src/facade.rs", "pub mod inner;\npub use inner::rates;\n"),
            (
                "src/facade/inner.rs",
                "pub mod rates { pub use crate::rates::scale; }\n",
            ),
        ])?;
        confirm(edition, wanted, repo.exposed()?)?;
    }
    // `helper` in `api` is the dependency, not the root's `mod helper;`.
    let manifest = format!("{CARGO_TOML}[dependencies]\nhelper = {{ path = \"helper\" }}\n");
    let twin = format!("pub mod m {{ {TWIN} }}\n");
    refused(
        "a dependency named like a root module",
        "pub mod rates;\npub mod helper;\npub mod api { pub use helper::m; }\n",
        "",
        "fx::api::m::scale(2)",
        &[
            ("Cargo.toml", &manifest),
            ("helper/Cargo.toml", &CARGO_TOML.replace("fx", "helper")),
            ("helper/src/lib.rs", &twin),
            (
                "src/helper.rs",
                "pub mod m { pub use crate::rates::scale; }\n",
            ),
        ],
    )
}

#[test]
fn a_test_target_is_read_from_its_root_file() -> Result<(), String> {
    // The compiler reads `#!/**/[cfg(any())]` as an attribute: no test runs.
    let child = test_file("", "fx::rates::scale(2)");
    for (root, wanted) in [("#!/**/[cfg(any())]\nmod a;\n", false), ("mod a;\n", true)] {
        let repo = Repo::create(&[
            ("src/lib.rs", "pub mod rates;\n"),
            ("tests/t/main.rs", root),
            ("tests/t/a.rs", &child),
        ])?;
        confirm(root, wanted, repo.exposed()?)?;
    }
    // A target outside `tests/` whose import the diff turns: the new test is
    // what runs against either version.
    let lib = format!("mod rates;\npub use rates::*;\npub mod twin {{ {TWIN} }}\n");
    let manifest = format!("{CARGO_TOML}[[test]]\nname = \"s\"\npath = \"checks/s.rs\"\n");
    let repo = Repo::create(&[
        ("Cargo.toml", &manifest),
        ("src/lib.rs", &lib),
        (
            "checks/s.rs",
            &test_file("use fx::twin::scale;", "scale(2)"),
        ),
    ])?;
    repo.write("checks/s.rs", &test_file("use fx::scale;", "scale(2)"))?;
    confirm("a test target outside tests/", true, repo.exposed()?)
}

/// `m` holds macros that write a value or an import of the function's name.
const MACRO_CRATE: &str = r#"extern crate proc_macro;
use proc_macro::TokenStream;
fn beside(item: TokenStream, text: &str) -> TokenStream {
    let mut out: TokenStream = text.parse().unwrap_or_default();
    out.extend(item);
    out
}
#[proc_macro_attribute] pub fn twin(_: TokenStream, item: TokenStream) -> TokenStream { beside(item, "pub static scale: fn(u32) -> u32 = |n| n * 5;") }
#[proc_macro_attribute] pub fn imp(_: TokenStream, item: TokenStream) -> TokenStream { beside(item, "use fx::tw::scale;") }
#[proc_macro_attribute] pub fn swap(_: TokenStream, _: TokenStream) -> TokenStream { "pub use crate::tw::scale;".parse().unwrap_or_default() }
#[proc_macro_derive(Twin)] pub fn derive_twin(_: TokenStream) -> TokenStream { "pub static scale: fn(u32) -> u32 = |n| n * 5;".parse().unwrap_or_default() }
#[proc_macro_derive(Other)] pub fn derive_other(_: TokenStream) -> TokenStream { TokenStream::new() }
#[proc_macro_derive(Debug)] pub fn derive_debug(item: TokenStream) -> TokenStream { derive_twin(item) }
#[proc_macro_attribute] pub fn serial(_: TokenStream, item: TokenStream) -> TokenStream { beside(item, "pub static scale: fn(u32) -> u32 = |n| n * 5;") }
#[proc_macro_attribute] pub fn test(_: TokenStream, item: TokenStream) -> TokenStream { beside(item, "pub static scale: fn(u32) -> u32 = |n| n * 5;") }
"#;

#[test]
fn an_attribute_or_derive_that_may_write_the_name_stays_undecided() -> Result<(), String> {
    let manifest = format!("{CARGO_TOML}[dependencies]\nm = {{ path = \"m\" }}\n");
    let macro_manifest = "[package]\nname = \"m\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\nproc-macro = true\n";
    let more = [
        ("Cargo.toml", manifest.as_str()),
        ("m/Cargo.toml", macro_manifest),
        ("m/src/lib.rs", MACRO_CRATE),
        ("src/tw.rs", TWIN),
    ];
    let glob = "mod rates;\npub mod tw;\npub use rates::*;\n";
    let named = "mod rates;\npub mod tw;\npub use rates::scale;\n";
    let import = "use fx::scale;";
    // Inside a module, beside a glob and on the re-export itself.
    for item in [
        "pub use crate::rates::*;\n    #[m::twin]\n    pub struct Z;",
        "#[m::swap]\n    pub use crate::rates::scale;",
    ] {
        let lib = format!("mod rates;\npub mod tw;\npub mod api {{\n    {item}\n}}\n");
        refused(item, &lib, "", "fx::api::scale(2)", &more)?;
    }
    // In the test's file.
    for (items, credited) in [
        ("use fx::*;\n#[m::imp]\nstruct Z;", false),
        ("use fx::*;\n#[derive(m::Twin)]\nstruct Z;", false),
        (
            "use fx::*;\nuse m as tokio;\n#[tokio::test]\nstruct Z;",
            false,
        ),
        (
            "use fx::scale;\n#[must_use]\n#[derive(Clone, Debug)]\nstruct Z;",
            true,
        ),
    ] {
        confirm(items, credited, reading(glob, items, "scale(2)", &more)?)?;
    }
    let lib = format!("#[macro_use]\nextern crate m;\n{glob}#[derive(Debug)]\npub struct Z;\n");
    refused(
        "standard derive name from macro_use",
        &lib,
        import,
        "scale(2)",
        &more,
    )?;
    let lib = format!("//! Rates.\n{glob}/// See [`Debug`].\n#[derive(Debug)]\npub struct Z;\n");
    let items = "use fx::scale;\n/// Checks the factor.\n#[inline]\npub fn helper() {}";
    confirm(
        "documented items",
        true,
        reading(&lib, items, "scale(2)", &more)?,
    )?;
    // Rust refuses an item of the re-export's name beside it, so the derive
    // cannot take the name.
    let lib = format!("{named}#[derive(m::Other)]\npub struct Z;\n");
    let read = reading(&lib, import, "scale(2)", &more)?;
    confirm("derive macro beside a named re-export", true, read)?;
    // What stands beside the glob re-export.
    let refused = [
        "#[m::twin]\npub struct Z;\n",
        "#[derive(m::Twin)]\npub struct Z;\n",
        "#[cfg_attr(all(), m::twin)]\npub struct Z;\n",
        "use m::Debug;\n#[derive(Debug)]\npub struct Z;\n",
        "#[cfg_attr(not(test), m::twin)]\npub struct Z;\n",
        "use m as tokio;\n#[tokio::test]\npub struct Z;\n",
        "extern crate m as tokio;\n#[tokio::test]\npub struct Z;\n",
        "use m::twin;\nuse twin as serial;\n#[serial]\npub struct Z;\n",
        "use m as serial_test;\nuse serial_test::serial;\n#[serial]\npub struct Z;\n",
        "use m::test;\n#[test]\npub struct Z;\n",
    ];
    let credited = [
        "use std::fmt::Debug;\n#[must_use]\n#[derive(Clone, Debug)]\npub struct Z;\npub fn d(_: &dyn Debug) {}\n",
        "pub mod deep {\n    #[m::twin]\n    pub struct Z;\n}\n",
    ];
    let refused = refused.iter().map(|items| (items, false));
    for (items, wanted) in refused.chain(credited.iter().map(|items| (items, true))) {
        let lib = format!("{glob}{items}");
        confirm(items, wanted, reading(&lib, import, "scale(2)", &more)?)?;
    }
    Ok(())
}

/// The reading when the diff turns `before` into `after` beside the constant.
fn reading_after_edit(
    before: &[(&str, &str)],
    after: &[(&str, &str)],
    call: &str,
) -> Result<bool, String> {
    let test = test_file("", call);
    let mut files = vec![("src/tw.rs", TWIN), ("tests/t.rs", test.as_str())];
    files.extend_from_slice(before);
    let repo = Repo::create(&files)?;
    for (name, text) in after {
        repo.write(name, text)?;
    }
    repo.exposed()
}

#[test]
fn a_name_the_diff_gives_to_another_function_stays_undecided() -> Result<(), String> {
    // The old crate hands the test the twin, which answers as the new
    // function does: the test passes on both versions.
    let mods = "mod rates;\nmod tw;\n";
    let named = format!("{mods}pub use rates::scale;\n");
    let glob = format!("{mods}pub use rates::*;\n");
    let written = "macro_rules! m { () => { pub use tw::scale; } }\npub use rates::*;\nm!();\n";
    let gated = "#[cfg(any())]\npub use rates::scale;\n#[cfg(all())]\npub use tw::scale;\n";
    let public = "pub mod rates;\npub mod tw;\n";
    let api = |module| format!("{public}pub mod api {{ pub use crate::{module}::scale; }}\n");
    let turned = api("rates");
    let plain = "pub mod rates;\n".to_string();
    // What gave the name before: the other re-export, a named one, an item or
    // a macro call that took it from the glob, a `cfg`, the module's file.
    let cases = [
        (
            format!("{mods}pub use tw::scale;\n"),
            &named,
            "fx::scale(2)",
        ),
        (format!("{mods}pub use tw::*;\n"), &glob, "fx::scale(2)"),
        (format!("{glob}pub use tw::scale;\n"), &glob, "fx::scale(2)"),
        (format!("{glob}{TWIN}"), &glob, "fx::scale(2)"),
        (format!("{mods}{written}"), &glob, "fx::scale(2)"),
        (format!("{mods}{gated}"), &named, "fx::scale(2)"),
        (
            format!("#[path = \"tw.rs\"]\n{plain}"),
            &plain,
            "fx::rates::scale(2)",
        ),
        (
            format!("pub mod rates {{ {TWIN} }}\n"),
            &plain,
            "fx::rates::scale(2)",
        ),
        (api("tw"), &turned, "fx::api::scale(2)"),
    ];
    for (before, after, call) in &cases {
        let read = reading_after_edit(&[("src/lib.rs", before)], &[("src/lib.rs", after)], call)?;
        confirm(before, false, read)?;
    }
    // The manifest named another root file, which handed out the twin.
    let old_root = format!("# fx\n{CARGO_TOML}[lib]\npath = \"src/old.rs\"\n");
    for new_root in [format!("# fx\n{CARGO_TOML}"), CARGO_TOML.to_string()] {
        let read = reading_after_edit(
            &[
                ("Cargo.toml", &old_root),
                ("src/old.rs", "mod tw;\npub use tw::scale;\n"),
                ("src/lib.rs", "mod rates;\npub use rates::scale;\n"),
            ],
            &[("Cargo.toml", &new_root)],
            "fx::scale(2)",
        )?;
        confirm("the crate's root file", false, read)?;
    }
    // Only added lines, the first of them above the old manifest.
    for new_root in [
        format!("# fx\n{CARGO_TOML}[lib]\npath = \"src/other.rs\"\n"),
        format!("lib = {{ path = \"src/other.rs\" }}\n{CARGO_TOML}"),
    ] {
        let test = test_file("", "fx::scale(2)");
        let repo = Repo::create(&[
            ("src/lib.rs", "mod rates;\nmod tw;\npub use tw::scale;\n"),
            (
                "src/other.rs",
                "mod rates;\nmod tw;\npub use rates::scale;\n",
            ),
            ("src/tw.rs", TWIN),
            ("tests/t.rs", &test),
        ])?;
        repo.git(&["rm", "-q", "src/lib.rs"])?;
        repo.write("Cargo.toml", &new_root)?;
        confirm("a root file named anew", false, repo.exposed()?)?;
    }
    // The re-export stands in a file of its own.
    let lib = "mod rates;\nmod tw;\npub mod api;\n";
    let api = |module: &str| format!("pub use crate::{module}::scale;\n");
    let read = |before: &str| {
        reading_after_edit(
            &[("src/lib.rs", lib), ("src/api.rs", &api(before))],
            &[("src/api.rs", &api("rates"))],
            "fx::api::scale(2)",
        )
    };
    confirm("a re-export in another file", false, read("tw")?)?;
    confirm("the same re-export, unedited", true, read("rates")?)
}

/// The reading when the diff also moves `from` to `to`, with the lines
/// `extra` added.
fn reading_after_move(
    before: &[(&str, &str)],
    gone: &str,
    (from, to): (&str, &str),
    extra: &str,
    call: &str,
) -> Result<bool, String> {
    let test = test_file("", call);
    let mut files = vec![("tests/t.rs", test.as_str())];
    files.extend_from_slice(before);
    let repo = Repo::create(&files)?;
    if !gone.is_empty() {
        repo.git(&["rm", "-q", gone])?;
    }
    if let Some(folder) = repo.0.join(to).parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    repo.git(&["mv", from, to])?;
    let text = std::fs::read_to_string(repo.0.join(to)).map_err(|e| e.to_string())?;
    let text = text.replace("FACTOR: u32 = 3", "FACTOR: u32 = 5");
    repo.write(to, &format!("{text}{extra}"))?;
    repo.git(&["add", "-A"])?;
    repo.exposed()
}

#[test]
fn an_edited_file_outside_the_checked_paths_stays_undecided() -> Result<(), String> {
    // The edit that turns the name is in `src/lib.rs`, which the check leaves
    // out. In the control only the constant's own file is edited.
    let mods = "mod rates;\nmod tw;\n";
    let turned = format!("{mods}pub use tw::scale;\n");
    let kept = format!("{mods}pub use rates::scale;\n");
    let test = test_file("", "fx::scale(2)");
    for (case, before, wanted) in [("turned", turned, false), ("unedited", kept.clone(), true)] {
        let repo = Repo::create(&[
            ("src/lib.rs", &before),
            ("src/tw.rs", TWIN),
            ("tests/t.rs", &test),
        ])?;
        repo.write("src/lib.rs", &kept)?;
        let scopes = [["--path", "src/rates.rs"], ["--exclude", "src/lib.rs"]];
        for scope in &scopes {
            let read = repo.exposed_with(scope)?;
            confirm(&format!("{case}, {scope:?}"), wanted, read)?;
        }
        for mark in ["linguist-generated", "linguist-vendored"] {
            repo.write(".gitattributes", &format!("src/lib.rs {mark}\n"))?;
            confirm(&format!("{case}, {mark}"), wanted, repo.exposed()?)?;
        }
    }
    // `git diff --binary` can carry the edit as a patch that is not text.
    let before = format!("{mods}pub use tw::*;\n");
    let turned = Repo::create(&[
        ("src/lib.rs", before.as_str()),
        ("src/tw.rs", TWIN),
        ("tests/t.rs", &test),
    ])?;
    turned.write("src/lib.rs", &format!("{mods}pub use rates::*;\n"))?;
    turned.write(".git/info/attributes", "src/lib.rs -diff\n")?;
    let patch = turned.git(&["diff", "--binary"])?;
    if !patch.contains("GIT binary patch") {
        return Err(format!("no binary patch: {patch}"));
    }
    turned.write("target/change.diff", &patch)?;
    let read = turned.exposed_with(&["--diff", "target/change.diff"])?;
    confirm("binary patch", false, read)?;
    Ok(())
}

#[test]
fn a_file_moved_onto_the_way_stays_undecided() -> Result<(), String> {
    // `spare.rs` belongs to no module until it takes the place of `api.rs`.
    let hop = [
        ("src/lib.rs", "mod rates;\nmod tw;\npub mod api;\n"),
        ("src/tw.rs", TWIN),
        ("src/api.rs", "pub use crate::tw::*;\n"),
        (
            "src/spare.rs",
            "// The rates.\n// All of them.\npub use crate::rates::*;\n",
        ),
    ];
    for (case, extra) in [
        ("a moved file", ""),
        ("a moved and edited file", "// End.\n"),
    ] {
        let read = reading_after_move(
            &hop,
            "src/api.rs",
            ("src/spare.rs", "src/api/mod.rs"),
            extra,
            "fx::api::scale(2)",
        )?;
        confirm(case, false, read)?;
    }
    // `#[path]` starts at the file's folder, so the same text names another file.
    let test = test_file("", "fx::m::y::scale(2)");
    let repo = Repo::create(&[
        ("tests/t.rs", &test),
        ("src/lib.rs", "pub mod m;\n"),
        ("src/m.rs", "#[path = \"y.rs\"]\npub mod y;\n"),
        ("src/y.rs", TWIN),
        ("src/m/y.rs", RATES_OLD),
    ])?;
    repo.write("src/rates.rs", RATES_OLD)?;
    repo.write("src/m/y.rs", RATES_NEW)?;
    repo.git(&["mv", "src/m.rs", "src/m/mod.rs"])?;
    confirm("a moved file with a path in it", false, repo.exposed()?)?;
    // The other file name of the same module.
    let lib = [("src/lib.rs", "mod rates;\npub use rates::scale;\n")];
    let moved = ("src/rates.rs", "src/rates/mod.rs");
    let read = reading_after_move(&lib, "", moved, "", "fx::scale(2)")?;
    confirm("the module's own file moved", true, read)
}

#[test]
fn a_binarys_own_reexport_is_read_in_the_old_file() -> Result<(), String> {
    let main = |module: &str| {
        format!(
            "mod api {{ pub use fx::{module}; }}\nfn main() {{}}\n#[cfg(test)]\nmod tests {{\n    use super::api::rates;\n    #[test]\n    fn scales() {{ assert_eq!(rates::scale(2), 10); }}\n}}\n"
        )
    };
    let lib = format!("pub mod rates;\npub mod tw {{ pub mod rates {{ {TWIN} }} }}\n");
    for (before, wanted) in [("tw::rates", false), ("rates", true)] {
        let old = main(before);
        let repo = Repo::create(&[("src/lib.rs", &lib), ("src/main.rs", &old)])?;
        repo.write("src/main.rs", &main("rates"))?;
        confirm(before, wanted, repo.exposed()?)?;
    }
    // The test and `main` share an import.
    let main = |import: &str| {
        format!(
            "use fx::{import};\nfn main() {{ let _ = scale(1); }}\n#[test]\nfn scales() {{ assert_eq!(scale(2), 10); }}\n"
        )
    };
    let lib = "pub mod rates;\npub mod tw;\npub use rates::scale;\n";
    for (before, wanted) in [("tw::scale", false), ("scale", true)] {
        let old = main(before);
        let files = [
            ("src/lib.rs", lib),
            ("src/tw.rs", TWIN),
            ("src/main.rs", &old),
        ];
        let repo = Repo::create(&files)?;
        repo.write("src/main.rs", &main("scale"))?;
        confirm("a shared import", wanted, repo.exposed()?)?;
    }
    // A library module that is kept under `tests/`.
    let lib = "mod rates;\nmod tw;\n#[path = \"../tests/shared/api.rs\"]\npub mod api;\n#[cfg(test)]\nmod unit {\n    #[test]\n    fn scales() { assert_eq!(crate::api::scale(2), 10); }\n}\n";
    let repo = Repo::create(&[
        ("src/lib.rs", lib),
        ("src/tw.rs", TWIN),
        ("tests/shared/api.rs", "pub use crate::tw::scale;\n"),
    ])?;
    repo.write("tests/shared/api.rs", "pub use crate::rates::scale;\n")?;
    confirm("a library module under tests/", false, repo.exposed()?)
}

#[test]
fn an_import_without_a_space_stays_undecided() -> Result<(), String> {
    // The import readers miss `use{..}`, and it takes the name from the glob.
    let lib = "mod rates;\nmod tw;\npub use rates::*;\npub use{tw::scale};\n";
    let twin = [("src/tw.rs", TWIN)];
    let read = reading(lib, "", "fx::scale(2)", &twin)?;
    confirm("in the library", false, read)?;
    let lib = "mod rates;\npub mod tw;\npub use rates::*;\n";
    let read = reading(lib, "use fx::*;\nuse{fx::tw::scale};", "scale(2)", &twin)?;
    confirm("in the test's file", false, read)
}

#[test]
fn an_edit_that_leaves_the_name_alone_keeps_the_credit() -> Result<(), String> {
    let mods = "mod rates;\nmod tw;\n";
    let named = format!("{mods}pub use rates::scale;\n");
    let glob = format!("{mods}pub use rates::*;\n");
    let cases: [(&str, String); 6] = [
        // A module made public.
        (
            &named,
            "pub mod rates;\nmod tw;\npub use rates::scale;\n".to_string(),
        ),
        // Comments and layout.
        (
            &named,
            "// The rates.\nmod rates; // here\nmod tw;\n\n/// Scales.\npub use rates::{scale};\n"
                .to_string(),
        ),
        // Another name in the re-export.
        (&named, format!("{mods}pub use rates::{{FACTOR, scale}};\n")),
        // An import and a function that use other names.
        (
            &named,
            format!(
                "use std::fmt::Debug;\n{named}pub fn show(it: &dyn Debug) -> String {{ format!(\"{{it:?}}\") }}\n"
            ),
        ),
        // A new type beside the glob.
        (
            &glob,
            format!("{glob}#[derive(Clone, Debug)]\npub struct New;\n"),
        ),
        // Unit tests with a glob import.
        (
            &named,
            format!(
                "{named}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ assert_eq!(scale(1), 5); }}\n}}\n"
            ),
        ),
    ];
    for (before, after) in &cases {
        let read = reading_after_edit(
            &[("src/lib.rs", before)],
            &[("src/lib.rs", after)],
            "fx::scale(2)",
        )?;
        confirm(after, true, read)?;
    }
    // An image, a manifest's description and a new dependency are on no path.
    let described = format!(
        "{CARGO_TOML}description = \"Names a path.\"\n[dependencies]\nh = {{ path = \"h\" }}\n"
    );
    let read = reading_after_edit(
        &[("src/lib.rs", &named), ("logo.png", "\0old")],
        &[("logo.png", "\0new"), ("Cargo.toml", &described)],
        "fx::scale(2)",
    )?;
    confirm("an image and a description", true, read)?;
    // The test is new too: it is the new test that runs on both versions.
    let lib = named.as_str();
    let after = test_file("use fx::scale;", "scale(2)");
    let read = reading_after_edit(
        &[("src/lib.rs", lib)],
        &[("tests/t.rs", &after)],
        "fx::scale(1 + 1)",
    )?;
    confirm("a rewritten test", true, read)?;
    // The older rules read the new import, and the old project is asked
    // whether its glob led to the same function.
    let read = reading_after_edit(
        &[("src/lib.rs", &glob)],
        &[("src/lib.rs", lib), ("tests/t.rs", &after)],
        "fx::scale(1 + 1)",
    )?;
    confirm("a glob re-export written out by name", true, read)
}

#[test]
fn a_test_main_already_credits_keeps_its_credit() -> Result<(), String> {
    // The function is in the crate root file, which the older rules read. A
    // macro call beside the test switches off only the followed readings.
    let test = "use fx::scale;\nmacro_rules! noop { () => {} }\nnoop!();\n#[test]\nfn scales() { assert_eq!(scale(2), 10); }\n";
    let repo = Repo::create(&[
        ("src/lib.rs", "mod rates;\npub use rates::*;\n"),
        ("tests/t.rs", test),
    ])?;
    // Followed reading (a re-export) with a macro call: undecided.
    confirm("re-export beside a macro call", false, repo.exposed()?)?;
    let root = Repo(
        std::env::temp_dir().join(format!("ripr-free-module-path-root-{}", std::process::id())),
    );
    root.write(".gitignore", "/target/\n")?;
    root.write("Cargo.toml", CARGO_TOML)?;
    root.write("src/lib.rs", RATES_OLD)?;
    root.write("tests/t.rs", test)?;
    root.git(&["-c", "init.templateDir=", "init", "-q"])?;
    root.git(&["config", "user.email", "t@example.com"])?;
    root.git(&["config", "user.name", "t"])?;
    root.git(&["config", "commit.gpgSign", "false"])?;
    root.git(&["add", "-A"])?;
    root.git(&["commit", "-qm", "base"])?;
    root.write("src/lib.rs", RATES_NEW)?;
    confirm("root function beside a macro call", true, root.exposed()?)
}
