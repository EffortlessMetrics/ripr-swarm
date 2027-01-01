//! The suite programs and the member list in `Cargo.toml` must agree (#12914).
//!
//! Most integration test files are modules of one `tests/suite_*.rs` program.
//! Two lists hold that: the `mod` lines in the suite roots, and the
//! `test = false` member lines in `crates/ripr/Cargo.toml`. A file in only the
//! first list is built twice. A file in only the second list is never built by
//! `cargo test`, so its tests stop running without any failure. The tests
//! below refuse both, and refuse a file placed in the wrong suite.
//!
//! A file under `tests/` that is in neither list is still its own program and
//! still runs. So is this file: a suite that mounted it could drop it and
//! switch the check off. `docs/TESTING.md` ("Integration test suites") has the steps for
//! adding a file to a suite.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Files that must stay their own program. The suite check refuses a member
/// line for any of them.
const STANDALONE: &[(&str, &str)] = &[
    (
        "arbitrary_generator_shapes",
        "mounts a helper that runs this test program again",
    ),
    (
        "boundary_gap_closure",
        "one of its modules runs this test program again",
    ),
    ("chaos_interrupted_runs", "runs its own test program again"),
    (
        "cli_smoke",
        "already one large program, and it runs its own test program again",
    ),
    (
        "diff_file_contracts",
        "its inventory lists this program's own tests",
    ),
    (
        "first_pr_check_output_currentness",
        "its modules name items from the program root",
    ),
    (
        "integration_suite_membership",
        "this check must not depend on a suite mounting it",
    ),
    (
        "lsp_lifecycle",
        "its modules name items from the program root, and the Windows lane finds it by name",
    ),
    (
        "mcp_interrupts",
        "its subreaper must own only its own child processes",
    ),
    (
        "native_path_roots",
        "the Windows advisory lane finds its program by name",
    ),
    (
        "packaged_repair_cli",
        "its modules name items from the program root",
    ),
    (
        "predicate_assertion_strength",
        "its inventory lists this program's own tests",
    ),
    (
        "printed_command_paste",
        "its shell helper runs this test program again",
    ),
    (
        "quickcheck_generator_rendered",
        "mounts a helper that runs this test program again",
    ),
    (
        "receiver_reach",
        "its inventory lists this program's own tests",
    ),
    (
        "registered_proptest_profile",
        "runs its own test program again",
    ),
    (
        "rust_test_attribute_contracts",
        "its inventory lists this program's own tests",
    ),
    (
        "wrapped_owner_pins",
        "its inventory lists this program's own tests",
    ),
];

/// The one attribute a suite root carries. Every member mounts the shared
/// helper files itself, so that it also builds as its own program, and a
/// suite therefore loads those files once per member.
const SUITE_LINT_LINE: &str =
    "#![allow(clippy::duplicate_mod, reason = \"each member mounts shared helpers\")]";

/// The suite roots. A file with another `suite_` name is an ordinary test.
const SUITES: &[&str] = &[
    "suite_a_b",
    "suite_c",
    "suite_d_f",
    "suite_g_i",
    "suite_j_l",
    "suite_m",
    "suite_n_p",
    "suite_python",
    "suite_q_r",
    "suite_s_z",
    "suite_typescript",
];

const BEGIN: &str = "# BEGIN suite members";
const END: &str = "# END suite members";

/// The suite a file name selects. Language suites come first; every other
/// file goes by its first letter.
fn suite_for(file: &str) -> Option<&'static str> {
    if file.starts_with("typescript") || file.starts_with("javascript") {
        return Some("suite_typescript");
    }
    if file.starts_with("python") {
        return Some("suite_python");
    }
    match file.chars().next()? {
        'a' | 'b' => Some("suite_a_b"),
        'c' => Some("suite_c"),
        'd'..='f' => Some("suite_d_f"),
        'g'..='i' => Some("suite_g_i"),
        'j'..='l' => Some("suite_j_l"),
        'm' => Some("suite_m"),
        'n'..='p' => Some("suite_n_p"),
        'q' | 'r' => Some("suite_q_r"),
        's'..='z' => Some("suite_s_z"),
        _ => None,
    }
}

/// Member names from the manifest block, in file order.
fn manifest_members(manifest: &str) -> Result<Vec<String>, String> {
    let mut inside = false;
    let mut closed = false;
    let mut members = Vec::new();
    for line in manifest.lines() {
        if line.starts_with(BEGIN) {
            inside = true;
            continue;
        }
        if line.starts_with(END) {
            closed = inside;
            break;
        }
        if !inside || line.starts_with('#') || line == "test = [" || line == "]" {
            continue;
        }
        let name = line
            .strip_prefix("  { name = \"")
            .and_then(|rest| rest.split_once("\", path = \"tests/"))
            .and_then(|(name, rest)| {
                (rest == format!("{name}.rs\", test = false }},")).then_some(name)
            })
            .ok_or_else(|| format!("member line has another shape: {line}"))?;
        members.push(name.to_string());
    }
    if !closed {
        return Err(format!("Cargo.toml has no `{BEGIN}` ... `{END}` block"));
    }
    let unbuilt = manifest
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| line.replace([' ', '\t', '"', '\''], ""))
        .filter(|line| line.contains("test=false") && !line.starts_with("doctest="))
        .count();
    if manifest.lines().any(|line| {
        line.replace([' ', '\t', '"', '\''], "")
            .starts_with("autotests=false")
    }) {
        return Err(
            "Cargo.toml sets `autotests = false`, so no suite root and no unlisted file is built"
                .to_string(),
        );
    }
    if unbuilt != members.len() {
        return Err(format!(
            "Cargo.toml sets `test = false` on {unbuilt} lines but the suite member block holds {}; a target switched off outside the block never runs",
            members.len()
        ));
    }
    Ok(members)
}

/// Module names a suite root mounts, in file order.
fn suite_modules(suite: &str, source: &str) -> Result<Vec<String>, String> {
    let mut modules = Vec::new();
    let mut pending: Option<String> = None;
    for line in source.lines() {
        if line.is_empty() || line.starts_with("//!") || line == SUITE_LINT_LINE {
            continue;
        }
        if let Some(file) = line
            .strip_prefix("#[path = \"")
            .and_then(|rest| rest.strip_suffix(".rs\"]"))
        {
            if pending.replace(file.to_string()).is_some() {
                return Err(format!(
                    "{suite}: two `#[path]` lines in a row before {file}"
                ));
            }
            continue;
        }
        let module = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
            .ok_or_else(|| {
                format!("{suite}: only `#[path]` and `mod` lines belong here: {line}")
            })?;
        if pending.take().as_deref() != Some(module) {
            return Err(format!(
                "{suite}: `mod {module};` needs `#[path = \"{module}.rs\"]` on the line above"
            ));
        }
        modules.push(module.to_string());
    }
    if let Some(file) = pending {
        return Err(format!(
            "{suite}: `#[path = \"{file}.rs\"]` has no `mod` line"
        ));
    }
    Ok(modules)
}

fn sorted_without_repeats(what: &str, names: &[String]) -> Option<String> {
    names
        .windows(2)
        .find(|pair| pair.first() >= pair.get(1))
        .and_then(|pair| pair.get(1))
        .map(|name| format!("{what}: {name} is out of order or repeated; keep the list sorted"))
}

/// Every disagreement between the member list, the suite roots, the files on
/// disk and the standalone list.
fn problems(
    members: &[String],
    suites: &BTreeMap<String, Vec<String>>,
    files: &BTreeSet<String>,
) -> Vec<String> {
    let mut found = Vec::new();
    found.extend(sorted_without_repeats("Cargo.toml member list", members));
    let member_set: BTreeSet<&str> = members.iter().map(String::as_str).collect();
    let mut mounted: BTreeMap<&str, &str> = BTreeMap::new();
    for (suite, modules) in suites {
        found.extend(sorted_without_repeats(suite, modules));
        for module in modules {
            if let Some(first) = mounted.insert(module, suite)
                && first != suite
            {
                found.push(format!("{module} is a module of both {first} and {suite}"));
            }
            if !member_set.contains(module.as_str()) {
                found.push(format!(
                    "{module} is a module of {suite} but has no `test = false` line in Cargo.toml, so it is built twice"
                ));
            }
            if suite_for(module) != Some(suite.as_str()) {
                found.push(format!(
                    "{module} is in {suite}; its name selects {}",
                    suite_for(module).unwrap_or("no suite")
                ));
            }
        }
    }
    for member in members {
        if !mounted.contains_key(member.as_str()) {
            found.push(format!(
                "{member} has a `test = false` line in Cargo.toml but no suite mounts it, so its tests never run; add it to {}",
                suite_for(member).unwrap_or("a suite")
            ));
        }
        if !files.contains(member) {
            found.push(format!(
                "Cargo.toml lists tests/{member}.rs, which does not exist"
            ));
        }
    }
    for (standalone, reason) in STANDALONE {
        if member_set.contains(standalone) || mounted.contains_key(standalone) {
            found.push(format!(
                "{standalone} must stay its own program ({reason}); remove it from the suite lists"
            ));
        }
    }
    found
}

/// Test ids in a policy ledger that name a program the default build no longer
/// has. A ledger names a test as `ripr::<program> <test path>`. For a suite
/// member the program is its suite and the path starts with the file name, so
/// an id that still names the member's own program finds no test in a default
/// run and its record stops matching. An id written without a program, as
/// `<file>::<test>`, is refused the same way when the file is a member.
fn ledger_problems(
    ledger: &str,
    text: &str,
    members: &[String],
    suites: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let Some(id) = line
            .trim()
            .strip_prefix("test = \"")
            .and_then(|rest| rest.strip_suffix('"'))
        else {
            continue;
        };
        let parts = match id.strip_prefix("ripr::") {
            Some(rest) => rest.split_once(' '),
            None if id.contains(' ') => None,
            None => id.split_once("::"),
        };
        let Some((program, path)) = parts else {
            continue;
        };
        if members.iter().any(|member| member == program) {
            let suite = suite_for(program).unwrap_or("its suite");
            found.push(format!(
                "{ledger}: `{id}` names a suite member without its suite; write `ripr::{suite} {program}::{path}`"
            ));
        } else if let Some(modules) = suites.get(program) {
            let module = path.split("::").next().unwrap_or(path);
            if !modules.iter().any(|mounted| mounted == module) {
                found.push(format!(
                    "{ledger}: `{id}` names `{module}`, which {program} does not mount"
                ));
            }
        }
    }
    found
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))
}

#[test]
fn suite_roots_and_manifest_member_list_agree() -> Result<(), String> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let members = manifest_members(&read(&package.join("Cargo.toml"))?)?;
    let tests = package.join("tests");
    let mut suites = BTreeMap::new();
    let mut files = BTreeSet::new();
    let entries =
        fs::read_dir(&tests).map_err(|error| format!("list {}: {error}", tests.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("list tests: {error}"))?
            .path();
        let Some(stem) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".rs"))
        else {
            continue;
        };
        if SUITES.contains(&stem) {
            suites.insert(stem.to_string(), suite_modules(stem, &read(&path)?)?);
        } else {
            files.insert(stem.to_string());
        }
    }
    if members.len() < 600 || suites.len() != SUITES.len() {
        return Err(format!(
            "read {} members and {} of {} suite roots; the lists were not read whole",
            members.len(),
            suites.len(),
            SUITES.len()
        ));
    }
    for (standalone, _) in STANDALONE {
        if !files.contains(*standalone) {
            return Err(format!(
                "tests/{standalone}.rs is gone; remove it from STANDALONE in this file"
            ));
        }
    }
    let mut found = problems(&members, &suites, &files);
    for ledger in ["policy/flaky-tests.toml", "policy/test-time-budget.toml"] {
        let text = read(&package.join("../..").join(ledger))?;
        if !text.contains("test = \"") {
            return Err(format!("{ledger} holds no `test` line; its shape changed"));
        }
        found.extend(ledger_problems(ledger, &text, &members, &suites));
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(found.join("\n"))
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_string()).collect()
}

fn one_suite(suite: &str, modules: &[&str]) -> BTreeMap<String, Vec<String>> {
    BTreeMap::from([(suite.to_string(), names(modules))])
}

#[test]
fn an_agreeing_layout_has_no_problems() {
    let members = names(&["alpha", "beta"]);
    let files: BTreeSet<String> = members.iter().cloned().collect();
    assert_eq!(
        problems(
            &members,
            &one_suite("suite_a_b", &["alpha", "beta"]),
            &files
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_member_no_suite_mounts_is_refused_because_its_tests_would_not_run() {
    let members = names(&["alpha", "beta"]);
    let files: BTreeSet<String> = members.iter().cloned().collect();
    assert_eq!(
        problems(&members, &one_suite("suite_a_b", &["alpha"]), &files),
        vec![
            "beta has a `test = false` line in Cargo.toml but no suite mounts it, so its tests never run; add it to suite_a_b"
                .to_string()
        ]
    );
}

#[test]
fn a_suite_module_without_a_member_line_is_refused_because_it_builds_twice() {
    let members = names(&["alpha"]);
    let files: BTreeSet<String> = names(&["alpha", "beta"]).into_iter().collect();
    assert_eq!(
        problems(&members, &one_suite("suite_a_b", &["alpha", "beta"]), &files),
        vec![
            "beta is a module of suite_a_b but has no `test = false` line in Cargo.toml, so it is built twice"
                .to_string()
        ]
    );
}

#[test]
fn a_module_in_two_suites_or_the_wrong_suite_is_refused() {
    let members = names(&["alpha"]);
    let files: BTreeSet<String> = members.iter().cloned().collect();
    let mut suites = one_suite("suite_a_b", &["alpha"]);
    suites.insert("suite_c".to_string(), names(&["alpha"]));
    assert_eq!(
        problems(&members, &suites, &files),
        vec![
            "alpha is a module of both suite_a_b and suite_c".to_string(),
            "alpha is in suite_c; its name selects suite_a_b".to_string(),
        ]
    );
}

#[test]
fn a_member_without_a_file_and_a_standalone_member_are_refused() {
    let members = names(&["alpha", "cli_smoke"]);
    let files: BTreeSet<String> = names(&["cli_smoke"]).into_iter().collect();
    let mut suites = one_suite("suite_a_b", &["alpha"]);
    suites.insert("suite_c".to_string(), names(&["cli_smoke"]));
    assert_eq!(
        problems(&members, &suites, &files),
        vec![
            "Cargo.toml lists tests/alpha.rs, which does not exist".to_string(),
            "cli_smoke must stay its own program (already one large program, and it runs its own test program again); remove it from the suite lists"
                .to_string(),
        ]
    );
}

#[test]
fn an_unsorted_or_repeated_list_is_refused() {
    let members = names(&["beta", "alpha", "alpha"]);
    let files: BTreeSet<String> = members.iter().cloned().collect();
    let found = problems(
        &members,
        &one_suite("suite_a_b", &["alpha", "beta"]),
        &files,
    );
    assert_eq!(
        found,
        vec![
            "Cargo.toml member list: alpha is out of order or repeated; keep the list sorted"
                .to_string()
        ]
    );
}

#[test]
fn the_manifest_reader_refuses_another_line_shape_and_a_missing_block() {
    let block = |line: &str| format!("{BEGIN} (#12914).\ntest = [\n{line}\n]\n{END}\n");
    assert_eq!(
        manifest_members(&block(
            "  { name = \"alpha\", path = \"tests/alpha.rs\", test = false },"
        )),
        Ok(names(&["alpha"]))
    );
    assert_eq!(
        manifest_members(&block(
            "  { name = \"alpha\", path = \"tests/other.rs\", test = false },"
        )),
        Err(
            "member line has another shape:   { name = \"alpha\", path = \"tests/other.rs\", test = false },"
                .to_string()
        )
    );
    assert_eq!(
        manifest_members(&block(
            "  { name = \"alpha\", path = \"tests/alpha.rs\", test = true },"
        ))
        .map_err(|error| error.starts_with("member line has another shape")),
        Err(true)
    );
    assert_eq!(
        manifest_members(&format!(
            "{}[[test]]\nname = \"beta\"\ntest = false\n",
            block("  { name = \"alpha\", path = \"tests/alpha.rs\", test = false },")
        )),
        Err(
            "Cargo.toml sets `test = false` on 2 lines but the suite member block holds 1; a target switched off outside the block never runs"
                .to_string()
        )
    );
    for spelling in ["test=false", "\"test\" = false", "test  =  false"] {
        assert_eq!(
            manifest_members(&format!(
                "{}[[test]]\nname = \"beta\"\n{spelling}\n",
                block("  { name = \"alpha\", path = \"tests/alpha.rs\", test = false },")
            ))
            .map_err(|error| error.contains("on 2 lines but the suite member block holds 1")),
            Err(true),
            "{spelling}"
        );
    }
    assert_eq!(
        manifest_members(&format!(
            "{}[package]\nautotests = false\n",
            block("  { name = \"alpha\", path = \"tests/alpha.rs\", test = false },")
        )),
        Err(
            "Cargo.toml sets `autotests = false`, so no suite root and no unlisted file is built"
                .to_string()
        )
    );
    assert_eq!(
        manifest_members("[package]\n"),
        Err(format!("Cargo.toml has no `{BEGIN}` ... `{END}` block"))
    );
}

#[test]
fn the_suite_reader_refuses_a_mount_that_names_another_file_and_other_items() {
    assert_eq!(
        suite_modules(
            "suite_a_b",
            "//! Doc.\n\n#[path = \"alpha.rs\"]\nmod alpha;\n"
        ),
        Ok(names(&["alpha"]))
    );
    assert_eq!(
        suite_modules("suite_a_b", "#[path = \"beta.rs\"]\nmod alpha;\n"),
        Err("suite_a_b: `mod alpha;` needs `#[path = \"alpha.rs\"]` on the line above".to_string())
    );
    assert_eq!(
        suite_modules("suite_a_b", "mod alpha;\n"),
        Err("suite_a_b: `mod alpha;` needs `#[path = \"alpha.rs\"]` on the line above".to_string())
    );
    assert_eq!(
        suite_modules("suite_a_b", "#[test]\nfn stray() {}\n"),
        Err("suite_a_b: only `#[path]` and `mod` lines belong here: #[test]".to_string())
    );
    assert_eq!(
        suite_modules(
            "suite_a_b",
            &format!("{SUITE_LINT_LINE}\n\n#[path = \"alpha.rs\"]\nmod alpha;\n")
        ),
        Ok(names(&["alpha"]))
    );
    assert_eq!(
        suite_modules("suite_a_b", "#![recursion_limit = \"256\"]\n"),
        Err(
            "suite_a_b: only `#[path]` and `mod` lines belong here: #![recursion_limit = \"256\"]"
                .to_string()
        )
    );
    assert_eq!(
        suite_modules("suite_a_b", "#[path = \"alpha.rs\"]\n"),
        Err("suite_a_b: `#[path = \"alpha.rs\"]` has no `mod` line".to_string())
    );
}

#[test]
fn each_name_selects_one_suite() {
    let cases = [
        ("typescript_guard", "suite_typescript"),
        ("javascript_field", "suite_typescript"),
        ("python_raise", "suite_python"),
        ("agent_stub", "suite_a_b"),
        ("block_tail", "suite_a_b"),
        ("check_json", "suite_c"),
        ("doctor_root", "suite_d_f"),
        ("fmt_width", "suite_d_f"),
        ("guarded_pin", "suite_g_i"),
        ("install_first_run", "suite_g_i"),
        ("json_field", "suite_j_l"),
        ("literal_pin", "suite_j_l"),
        ("mcp_stdio", "suite_m"),
        ("nested_owner", "suite_n_p"),
        ("pilot_rank", "suite_n_p"),
        ("quiet_mode", "suite_q_r"),
        ("rust_macro", "suite_q_r"),
        ("slice_pin", "suite_s_z"),
        ("tier_boundary", "suite_s_z"),
        ("zero_factor", "suite_s_z"),
    ];
    for (file, suite) in cases {
        assert_eq!(suite_for(file), Some(suite), "{file}");
    }
    for (_, suite) in cases {
        assert!(SUITES.contains(&suite), "{suite}");
    }
    assert_eq!(suite_for(""), None);
    assert_eq!(suite_for("9lives"), None);
}

#[test]
fn a_ledger_id_that_names_a_member_program_or_an_unmounted_module_is_refused() {
    let members = names(&["python_x", "mcp_stdio"]);
    let suites = BTreeMap::from([
        ("suite_python".to_string(), names(&["python_x"])),
        ("suite_m".to_string(), names(&["mcp_stdio"])),
    ]);
    let ledger = "id = \"a\"\ntest = \"ripr::python_x one\"\ntest = \"ripr::suite_m mcp_stdio::two\"\ntest = \"ripr::suite_m gone::three\"\ntest = \"ripr::cli_smoke four\"\ntest = \"xtask::bin five\"\ntest = \"mcp_stdio::six\"\ntest = \"ripr analysis::seven\"\n";
    let found = ledger_problems("ledger.toml", ledger, &members, &suites);
    assert_eq!(found.len(), 3, "{found:?}");
    let all = found.join("\n");
    assert!(
        all.contains("write `ripr::suite_python python_x::one`"),
        "{all}"
    );
    assert!(
        all.contains("write `ripr::suite_m mcp_stdio::six`"),
        "{all}"
    );
    assert!(
        all.contains("names `gone`, which suite_m does not mount"),
        "{all}"
    );
}
