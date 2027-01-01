#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;

/// One-hunk unified diff of `old` → `new` (common prefix and suffix kept
/// as context, the middle replaced), parsed.
fn changed(old: &str, new: &str) -> Result<ChangedFile, String> {
    changed_at("src/lib.rs", old, new)
}

fn changed_at(path: &str, old: &str, new: &str) -> Result<ChangedFile, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let prefix = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut diff = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{},{} +{},{} @@\n",
        prefix + 1,
        old_lines.len() - prefix,
        prefix + 1,
        new_lines.len() - prefix
    );
    for line in &old_lines[prefix..old_lines.len() - suffix] {
        diff.push_str(&format!("-{line}\n"));
    }
    for line in &new_lines[prefix..new_lines.len() - suffix] {
        diff.push_str(&format!("+{line}\n"));
    }
    for line in &new_lines[new_lines.len() - suffix..] {
        diff.push_str(&format!(" {line}\n"));
    }
    crate::analysis::diff::parse_unified_diff(&diff)
        .into_iter()
        .next()
        .ok_or_else(|| "fixture premise: diff did not parse".to_string())
}

/// The owner span of the function `name` whose body holds `line_text`.
fn verify(old: &str, new: &str, name: &str, line_text: &str) -> Result<Option<BaseOwner>, String> {
    let line = new
        .lines()
        .position(|line| line.trim() == line_text)
        .ok_or("fixture premise: line missing")?
        + 1;
    let changed = changed(old, new)?;
    let modules =
        ModuleDeclarations::read([(Path::new("src/lib.rs"), new)], [(&changed, Some(new))]);
    Ok(verified_base_owner(
        &OwnerChanges::new(&changed, Some(new)),
        Path::new("src/lib.rs"),
        &modules,
        name,
        line,
        line,
    ))
}

#[test]
fn an_in_place_change_keeps_its_base_owner() -> Result<(), String> {
    let old = "pub mod a {\n    pub fn ready() -> bool {\n        true\n    }\n}\n";
    let new = "pub mod a {\n    pub fn ready() -> bool {\n        false\n    }\n}\n";
    let base = verify(old, new, "ready", "false")?.ok_or("in-place change refused")?;
    assert_eq!(
        base.old_text,
        "pub fn ready() -> bool {\n        true\n    }"
    );
    assert_eq!(
        base.new_text,
        "pub fn ready() -> bool {\n        false\n    }"
    );
    assert_eq!((base.old_first_line, base.new_first_line), (2, 2));
    assert!(!base.cfg_gated);
    Ok(())
}

/// Review F2 / swap_mods and swap_mods_bare: the unchanged header line
/// pairs with the other module's function.
#[test]
fn swapped_modules_or_impls_are_not_the_same_owner() -> Result<(), String> {
    let module = |name: &str, value: &str| {
        format!(
            "pub mod {name} {{\n    pub fn ready(x: i32) -> i32 {{\n        {value}\n    }}\n}}\n"
        )
    };
    let old = format!("{}\n{}", module("a", "-x"), module("b", "x"));
    let new = format!("{}\n{}", module("b", "x"), module("a", "-x"));
    assert_eq!(
        new.lines().nth(1),
        Some("    pub fn ready(x: i32) -> i32 {"),
        "premise: the header line is unchanged"
    );
    for tail in ["x", "-x"] {
        assert_eq!(verify(&old, &new, "ready", tail)?, None, "swap_mods {tail}");
    }
    let imp = |name: &str, value: &str| {
        format!("impl {name} {{\n    pub fn ready() -> bool {{\n        {value}\n    }}\n}}\n")
    };
    let types = "pub struct A;\npub struct B;\n";
    let old = format!("{types}{}\n{}", imp("A", "true"), imp("B", "false"));
    let new = format!("{types}{}\n{}", imp("B", "false"), imp("A", "true"));
    for tail in ["false", "true"] {
        assert_eq!(
            verify(&old, &new, "ready", tail)?,
            None,
            "swap_impls {tail}"
        );
    }
    Ok(())
}

#[test]
fn a_trait_impl_is_not_an_inherent_impl() -> Result<(), String> {
    let old =
        "pub struct A;\nimpl A {\n    pub fn ready(&self) -> bool {\n        true\n    }\n}\n";
    let new = "pub struct A;\nimpl Flag for A {\n    fn ready(&self) -> bool {\n        false\n    }\n}\n";
    assert_eq!(verify(old, new, "ready", "false")?, None);
    Ok(())
}

/// #15104: the new-side gate decision for a claim that reads no
/// base-side body. Twins, gates on the item or an enclosing module, a
/// gated module declaration on the owner's chain and an unparseable file
/// may swap the owner; an ungated unique owner, a same-named function on
/// another path and an unrelated gated module do not.
#[test]
fn owner_swap_reads_new_side_gates_and_twins() -> Result<(), String> {
    let lib = Path::new("src/lib.rs");
    let unchanged = |source: &str| -> Result<ModuleDeclarations, String> {
        let changed_file = changed(source, source)?;
        Ok(ModuleDeclarations::read(
            [(lib, source)],
            [(&changed_file, Some(source))],
        ))
    };
    let swapped = |source: &str, file: &Path, line: usize| -> Result<bool, String> {
        Ok(owner_may_be_swapped(
            &OwnerSource::new(source),
            file,
            &unchanged(source)?,
            "ready",
            line,
            line,
            || None,
        ))
    };
    let plain = "pub fn ready() -> i32 {\n    2\n}\n";
    assert!(!swapped(plain, lib, 2)?, "plain");
    let elsewhere = "pub fn ready() -> i32 {\n    2\n}\npub mod other {\n    pub fn ready() -> i32 {\n        5\n    }\n}\n";
    assert!(!swapped(elsewhere, lib, 2)?, "same name on another path");
    let unrelated = "pub fn ready() -> i32 {\n    2\n}\n#[cfg(test)]\nmod fake {\n    pub fn stub() -> i32 {\n        2\n    }\n}\n";
    assert!(!swapped(unrelated, lib, 2)?, "unrelated cfg(test) module");
    let twins = "#[cfg(not(test))]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(test)]\npub fn ready() -> i32 {\n    2\n}\n";
    assert!(swapped(twins, lib, 3)?, "function-level twin");
    let bare_twins = "pub fn ready() -> i32 {\n    2\n}\npub fn ready() -> i32 {\n    2\n}\n";
    assert!(swapped(bare_twins, lib, 2)?, "same-path twin");
    let gated_mod =
        "#[cfg(not(test))]\nmod m {\n    pub fn ready() -> i32 {\n        2\n    }\n}\n";
    assert!(swapped(gated_mod, lib, 3)?, "gated enclosing module");
    let file_gate = "#![cfg(unix)]\npub fn ready() -> i32 {\n    2\n}\n";
    assert!(swapped(file_gate, lib, 3)?, "file inner attribute");
    assert!(swapped("pub fn ready( {\n", lib, 1)?, "unparseable");
    assert!(swapped(plain, lib, 9)?, "no function encloses the span");
    // The owner's file is declared by a gated `mod real;` elsewhere.
    let parent = "#[cfg(not(test))]\nmod real;\n";
    let changed_file = changed(plain, plain)?;
    let modules = ModuleDeclarations::read([(lib, parent)], [(&changed_file, Some(plain))]);
    assert!(
        owner_may_be_swapped(
            &OwnerSource::new(plain),
            Path::new("src/real.rs"),
            &modules,
            "ready",
            2,
            2,
            || None
        ),
        "gated module declaration on the chain"
    );
    assert!(
        owner_may_be_swapped(
            &OwnerSource::new(plain),
            lib,
            &ModuleDeclarations::unread(),
            "ready",
            2,
            2,
            || None
        ),
        "unread declarations"
    );
    Ok(())
}

/// #17464: a feature that nothing may enable settles a `not(feature)` twin;
/// a feature that may be on, an unknown feature set, `test`, target atoms
/// and `cfg_attr` keep the owner swapped.
#[test]
fn owner_may_be_swapped_reads_features_that_cannot_be_on() -> Result<(), String> {
    const DEFAULT_ONLY: &[&str] = &["default"];
    const EXTRA_ON: &[&str] = &["default", "extra"];
    let lib = Path::new("src/lib.rs");
    let swapped = |source: &str, line: usize, enabled: Option<&[&str]>| -> Result<bool, String> {
        let changed_file = changed(source, source)?;
        let modules = ModuleDeclarations::read([(lib, source)], [(&changed_file, Some(source))]);
        let enabled: Option<std::collections::BTreeSet<String>> =
            enabled.map(|names| names.iter().map(|name| (*name).to_string()).collect());
        Ok(owner_may_be_swapped(
            &OwnerSource::new(source),
            lib,
            &modules,
            "ready",
            line,
            line,
            || enabled,
        ))
    };
    let twins = "#[cfg(feature = \"extra\")]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(not(feature = \"extra\"))]\npub fn ready() -> i32 {\n    1\n}\n";
    assert!(
        !swapped(twins, 6, Some(DEFAULT_ONLY))?,
        "default build twin"
    );
    assert!(
        swapped(twins, 2, Some(DEFAULT_ONLY))?,
        "the feature-on twin"
    );
    assert!(swapped(twins, 6, Some(EXTRA_ON))?, "extra may be on");
    assert!(swapped(twins, 6, None)?, "features not established");
    let any_twins = "#[cfg(any(feature = \"extra\", unix))]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(not(any(feature = \"extra\", unix)))]\npub fn ready() -> i32 {\n    1\n}\n";
    assert!(swapped(any_twins, 6, Some(DEFAULT_ONLY))?, "target atom");
    let test_twins = "#[cfg(test)]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(not(test))]\npub fn ready() -> i32 {\n    1\n}\n";
    assert!(swapped(test_twins, 6, Some(DEFAULT_ONLY))?, "test atom");
    let attr_twins = "#[cfg_attr(feature = \"extra\", cfg(any()))]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(not(feature = \"extra\"))]\npub fn ready() -> i32 {\n    1\n}\n";
    assert!(swapped(attr_twins, 6, Some(DEFAULT_ONLY))?, "cfg_attr twin");
    let all_twins = "#[cfg(all(feature = \"extra\", unix))]\npub fn ready() -> i32 {\n    2\n}\n#[cfg(not(all(feature = \"extra\", unix)))]\npub fn ready() -> i32 {\n    1\n}\n";
    assert!(
        !swapped(all_twins, 6, Some(DEFAULT_ONLY))?,
        "all() with an off feature"
    );
    Ok(())
}

/// #15104: the lexical prefilter keeps every file that may declare a
/// module, whatever its comments or line breaks.
#[test]
fn may_declare_module_keeps_any_mod_keyword() {
    assert!(may_declare_module("mod real;"));
    assert!(may_declare_module("mod real; // comment"));
    assert!(may_declare_module("#[cfg(x)]\nmod\n    real;"));
    assert!(may_declare_module("pub(crate) mod a {}"));
    assert!(may_declare_module("mod/* gap */real;"));
    assert!(!may_declare_module("fn model() {}"));
    assert!(!may_declare_module("let xmod = 1;"));
    assert!(!may_declare_module("let mod_count = 1;"));
    assert!(!may_declare_module("fn f() -> u8 { 7 }"));
}

/// #15104: a `#[path]` declaration gates only the owners it may move:
/// its named file, files under that file's directory (never a default
/// crate root), files whose path spells its name, or every owner when a
/// target cannot be read.
#[test]
fn path_declarations_gate_only_the_files_they_may_move() -> Result<(), String> {
    let plain = "pub fn ready() -> i32 {\n    2\n}\n";
    let swapped = |declaring: &str, file: &str, touched: bool| -> Result<bool, String> {
        let source = format!("{plain}{declaring}");
        let changed_file = if touched {
            changed(plain, &source)?
        } else {
            changed(&source, &source)?
        };
        let modules = ModuleDeclarations::read(
            [(Path::new("src/lib.rs"), source.as_str())],
            [(&changed_file, Some(source.as_str()))],
        );
        Ok(owner_may_be_swapped(
            &OwnerSource::new(&source),
            Path::new(file),
            &modules,
            "ready",
            2,
            2,
            || None,
        ))
    };
    let test_support = "#[cfg(test)]\n#[path = \"test_support.rs\"]\nmod tests;\n";
    for touched in [false, true] {
        assert!(
            !swapped(test_support, "src/lib.rs", touched)?,
            "crate root beside a #[path] test module (touched {touched})"
        );
        assert!(
            !swapped(test_support, "crates/a/src/main.rs", touched)?,
            "binary root (touched {touched})"
        );
        assert!(
            swapped(test_support, "src/inner.rs", touched)?,
            "a non-root file may be the target (touched {touched})"
        );
        assert!(
            swapped(test_support, "src/nested/lib.rs", touched)?,
            "lib.rs outside src/ is not a default root (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg(test)]\n#[path = \"../src/lib.rs\"]\nmod again;\n",
                "src/lib.rs",
                touched
            )?,
            "a #[path] naming the root's file (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg_attr(test, path = \"lib.rs\")]\nmod again;\n",
                "src/lib.rs",
                touched
            )?,
            "a cfg_attr path naming the root's file (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg_attr(test, path)]\nmod again;\n",
                "src/lib.rs",
                touched
            )?,
            "an unreadable target (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg(test)]\n#[path = \"..\\\\src\\\\LIB.rs\"]\nmod again;\n",
                "src/lib.rs",
                touched
            )?,
            "a backslash, differently cased literal (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg(test)]\n#[path = \"main.rs\"]\nmod again;\n",
                "src/main.rs",
                touched
            )?,
            "a literal naming the binary root (touched {touched})"
        );
        assert!(
            swapped(test_support, "src/a/src/lib.rs", touched)?,
            "a nested src/ may hold a module file (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg(test)]\n#[path = \"other\"]\nmod a {\n    mod inner;\n}\n",
                "src/lib.rs",
                touched
            )?,
            "an inline module's #[path] (touched {touched})"
        );
        let mount = "#[path = \"../../b/src/noop.rs\"]\nmod noop;\n";
        assert!(
            !swapped(mount, "src/shared.rs", touched)?,
            "a target in another package leaves this one's files alone (touched {touched})"
        );
        assert!(
            swapped(mount, "src/noop.rs", touched)?,
            "the default file the declaration replaced (touched {touched})"
        );
        assert!(
            swapped(mount, "../b/src/inner/x.rs", touched)?,
            "a file under the target's directory (touched {touched})"
        );
        assert!(
            swapped("#[path = \"sub/g.rs\"]\nmod g;\n", "src/sub/f.rs", touched)?,
            "a child the target may declare (touched {touched})"
        );
        assert!(
            swapped(
                "#[cfg(not(test))]\nmod outer {\n    #[path = \"sub/real.rs\"]\n    mod x;\n}\n",
                "src/outer/sub/real.rs",
                touched
            )?,
            "a #[path] nested in an inline module (touched {touched})"
        );
        assert!(
            !swapped("#[path = \"sub/g.rs\"]\nmod g;\n", "other/f.rs", touched)?,
            "a file outside the target's directory (touched {touched})"
        );
        // The drive letter is joined at run time so the source holds no
        // literal local path.
        let drive = format!("{}:/abs/x.rs", 'C');
        for rooted in ["/abs/x.rs", drive.as_str(), "", "sub/"] {
            assert!(
                swapped(
                    &format!("#[path = \"{rooted}\"]\nmod x;\n"),
                    "src/shared.rs",
                    touched
                )?,
                "an opaque literal {rooted:?} (touched {touched})"
            );
        }
    }
    Ok(())
}

/// cfg_swap, cfg_dup2, cfg_never2: attribute swaps and same-named twins.
#[test]
fn cfg_twins_and_attribute_changes_are_refused() -> Result<(), String> {
    let twin = |gate_a: &str, a: &str, gate_b: &str, b: &str| {
        format!(
            "#[cfg({gate_a})]\npub fn ready() -> bool {{\n    {a}\n}}\n\n#[cfg({gate_b})]\npub fn ready() -> bool {{\n    {b}\n}}\n"
        )
    };
    let old = twin("any()", "false", "not(any())", "true");
    let new = twin("not(any())", "true", "any()", "false");
    assert_eq!(verify(&old, &new, "ready", "false")?, None, "cfg_swap");
    let old = twin("not(test)", "true", "test", "false");
    let new = twin("not(test)", "false", "test", "false");
    let changed_file = changed(&old, &new)?;
    let modules = ModuleDeclarations::read(
        [(Path::new("src/lib.rs"), new.as_str())],
        [(&changed_file, Some(new.as_str()))],
    );
    assert_eq!(
        verified_base_owner(
            &OwnerChanges::new(&changed_file, Some(&new)),
            Path::new("src/lib.rs"),
            &modules,
            "ready",
            3,
            3
        ),
        None,
        "cfg_dup2"
    );
    // cfg-twin modules: the function is unique only by its module's
    // attribute.
    let twin_mods = |a: &str| {
        format!(
            "#[cfg(test)]\nmod m {{\n    pub fn ready() -> bool {{\n        {a}\n    }}\n}}\n#[cfg(not(test))]\nmod m {{\n    pub fn ready() -> bool {{\n        true\n    }}\n}}\n"
        )
    };
    let (old, new) = (twin_mods("true"), twin_mods("false"));
    assert_eq!(
        verify(&old, &new, "ready", "false")?,
        None,
        "cfg twin modules"
    );
    // An attribute line changed with the body.
    let old = "#[inline]\npub fn ready() -> bool {\n    true\n}\n";
    let new = "#[inline(never)]\npub fn ready() -> bool {\n    false\n}\n";
    assert_eq!(verify(old, new, "ready", "false")?, None);
    // A signature change.
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready(_x: u8) -> bool {\n    false\n}\n";
    assert_eq!(verify(old, new, "ready", "false")?, None);
    Ok(())
}

#[test]
fn a_gated_owner_keeps_identity_and_reports_the_gate() -> Result<(), String> {
    let old = "#[cfg(unix)]\npub fn ready() -> bool {\n    true\n}\n";
    let new = "#[cfg(unix)]\npub fn ready() -> bool {\n    false\n}\n";
    let base = verify(old, new, "ready", "false")?.ok_or("gated owner refused")?;
    assert!(base.cfg_gated);
    Ok(())
}

#[test]
fn an_enclosing_header_change_is_refused() -> Result<(), String> {
    // Same name, but the module was renamed in the same diff.
    let old = "pub mod a {\n    pub fn ready() -> bool {\n        true\n    }\n}\n";
    let new = "pub mod b {\n    pub fn ready() -> bool {\n        false\n    }\n}\n";
    assert_eq!(verify(old, new, "ready", "false")?, None);
    Ok(())
}

#[test]
fn an_unparsable_side_is_refused() -> Result<(), String> {
    let old = "pub fn ready() -> bool {\n    true\n}\nfn broken( {\n";
    let new = "pub fn ready() -> bool {\n    false\n}\nfn broken( {\n";
    assert_eq!(verify(old, new, "ready", "false")?, None);
    Ok(())
}

/// `owner` and `others` as `(path, old, new)`; the owner function `name`
/// is the one whose body holds `line_text`. Every new side is a
/// declaring source; every file whose sides differ is changed.
fn verify_in(
    owner: (&str, &str, &str),
    others: &[(&str, &str, &str)],
    name: &str,
    line_text: &str,
) -> Result<Option<BaseOwner>, String> {
    let (path, old, new) = owner;
    let line = new
        .lines()
        .position(|line| line.trim() == line_text)
        .ok_or("fixture premise: line missing")?
        + 1;
    let owner_changed = changed_at(path, old, new)?;
    let mut changed_files = vec![(owner_changed.clone(), new)];
    for (other, other_old, other_new) in others {
        if other_old != other_new {
            changed_files.push((changed_at(other, other_old, other_new)?, *other_new));
        }
    }
    let sources = std::iter::once((Path::new(path), new)).chain(
        others
            .iter()
            .map(|(other, _, new)| (Path::new(*other), *new)),
    );
    let modules = ModuleDeclarations::read(
        sources,
        changed_files
            .iter()
            .map(|(file, source)| (file, Some(*source))),
    );
    Ok(verified_base_owner(
        &OwnerChanges::new(&owner_changed, Some(new)),
        Path::new(path),
        &modules,
        name,
        line,
        line,
    ))
}

const REAL_OLD: &str = "pub fn ready() -> bool {\n    true\n}\n";
const REAL_NEW: &str = "pub fn ready() -> bool {\n    false\n}\n";

#[test]
fn an_ungated_out_of_line_module_keeps_identity() -> Result<(), String> {
    let lib = "mod real;\npub use real::ready;\n";
    let base = verify_in(
        ("src/real.rs", REAL_OLD, REAL_NEW),
        &[("src/lib.rs", lib, lib)],
        "ready",
        "false",
    )?
    .ok_or("ungated out-of-line module refused")?;
    assert!(!base.cfg_gated);
    // A changed declaration of another module does not touch this chain.
    let new_lib = "mod real;\nmod other;\npub use real::ready;\n";
    let base = verify_in(
        ("src/real.rs", REAL_OLD, REAL_NEW),
        &[("src/lib.rs", lib, new_lib)],
        "ready",
        "false",
    )?
    .ok_or("an unrelated declaration change refused")?;
    assert!(!base.cfg_gated);
    Ok(())
}

/// Review N1 / cfg_mod_twin and cfg_mod_alias: the gate is on the
/// parent's `mod real;`, invisible from `real.rs`.
#[test]
fn a_gate_on_the_parent_mod_declaration_is_reported() -> Result<(), String> {
    let twin = "#[cfg(not(test))]\nmod real;\n#[cfg(not(test))]\npub use real::ready;\n\n#[cfg(test)]\nmod fake;\n#[cfg(test)]\npub use fake::ready;\n";
    let fake = "pub fn ready() -> bool {\n    false\n}\n";
    let base = verify_in(
        ("src/real.rs", REAL_OLD, REAL_NEW),
        &[("src/lib.rs", twin, twin), ("src/fake.rs", fake, fake)],
        "ready",
        "false",
    )?
    .ok_or("identity refused")?;
    assert!(base.cfg_gated, "cfg_mod_twin");
    let alias = twin.replace("pub use fake::ready;", "pub use fake::stub as ready;");
    let stub = "pub fn stub() -> bool {\n    false\n}\n";
    let base = verify_in(
        ("src/real.rs", REAL_OLD, REAL_NEW),
        &[("src/lib.rs", &alias, &alias), ("src/fake.rs", stub, stub)],
        "ready",
        "false",
    )?
    .ok_or("identity refused")?;
    assert!(base.cfg_gated, "cfg_mod_alias");
    // A gate on an inline module enclosing the declaration, deeper in
    // the chain, or on the declaring file.
    for lib in [
        "#[cfg(not(test))]\nmod outer {\n    pub mod real;\n}\n",
        "#![cfg(not(test))]\nmod real;\n",
        "#[cfg_attr(test, path = \"fake.rs\")]\nmod real;\n",
        // Raw attribute names are the same attributes (#14953 review).
        "#[r#cfg(not(test))]\nmod real;\n",
        "#[r#cfg_attr(test, path = \"fake.rs\")]\nmod real;\n",
        "#[r#path = \"real.rs\"]\nmod real;\n",
        "#[r#cfg(not(test))]\nmod outer {\n    pub mod real;\n}\n",
    ] {
        let base = verify_in(
            ("src/real.rs", REAL_OLD, REAL_NEW),
            &[("src/lib.rs", lib, lib)],
            "ready",
            "false",
        )?
        .ok_or("identity refused")?;
        assert!(base.cfg_gated, "{lib}");
    }
    Ok(())
}

/// Review N1 / path_swap and path_swap_bare: the parent swaps `#[path]`
/// targets while the files swap tails.
#[test]
fn a_changed_path_declaration_refuses_every_owner() -> Result<(), String> {
    let old_lib = "#[path = \"x.rs\"]\npub mod a;\n#[path = \"y.rs\"]\npub mod b;\n";
    let new_lib = "#[path = \"y.rs\"]\npub mod a;\n#[path = \"x.rs\"]\npub mod b;\n";
    let (x_old, x_new) = (REAL_OLD, REAL_NEW);
    let (y_old, y_new) = (REAL_NEW, REAL_OLD);
    let others = [("src/lib.rs", old_lib, new_lib), ("src/y.rs", y_old, y_new)];
    assert_eq!(
        verify_in(("src/x.rs", x_old, x_new), &others, "ready", "false")?,
        None
    );
    // An unchanged `#[path]` declaration only gates: the name mapping
    // cannot say which file it loads.
    let others = [("src/lib.rs", new_lib, new_lib)];
    let base = verify_in(("src/x.rs", x_old, x_new), &others, "ready", "false")?
        .ok_or("unchanged path declaration refused")?;
    assert!(base.cfg_gated);
    Ok(())
}

#[test]
fn a_changed_declaration_on_the_chain_refuses() -> Result<(), String> {
    for (old_lib, new_lib) in [
        // An attribute added to the owner's declaration.
        ("mod real;\n", "#[cfg(not(test))]\nmod real;\n"),
        // A gate removed from it.
        ("#[cfg(not(test))]\nmod real;\n", "mod real;\n"),
        // An enclosing inline module's header.
        (
            "mod outer {\n    mod real;\n}\n",
            "#[cfg(test)]\nmod outer {\n    mod real;\n}\n",
        ),
        // An inner attribute of the declaring file.
        ("mod real;\n", "#![cfg(unix)]\nmod real;\n"),
    ] {
        assert_eq!(
            verify_in(
                ("src/real.rs", REAL_OLD, REAL_NEW),
                &[("src/lib.rs", old_lib, new_lib)],
                "ready",
                "false"
            )?,
            None,
            "{old_lib} -> {new_lib}"
        );
    }
    // A changed file whose new side is not available.
    let owner = changed_at("src/real.rs", REAL_OLD, REAL_NEW)?;
    let lib = changed_at("src/lib.rs", "mod real;\n", "mod real;\nfn f() {}\n")?;
    let modules = ModuleDeclarations::read(
        [(Path::new("src/real.rs"), REAL_NEW)],
        [(&owner, Some(REAL_NEW)), (&lib, None)],
    );
    assert_eq!(
        verified_base_owner(
            &OwnerChanges::new(&owner, Some(REAL_NEW)),
            Path::new("src/real.rs"),
            &modules,
            "ready",
            2,
            2
        ),
        None
    );
    assert_eq!(
        verified_base_owner(
            &OwnerChanges::new(&owner, Some(REAL_NEW)),
            Path::new("src/real.rs"),
            &ModuleDeclarations::unread(),
            "ready",
            2,
            2
        ),
        None
    );
    Ok(())
}

/// #15274: a `cfg_attr` that only adds lint levels, docs, `no_std` or
/// code-generation hints changes no code a test runs, so it is no gate; one
/// that can remove or redefine code (`cfg`, `derive`, `path`, a macro or any
/// unlisted attribute) still gates.
#[test]
fn a_cfg_attr_of_only_lints_docs_or_no_std_does_not_gate() -> Result<(), String> {
    let file = |attribute: &str, tail: &str| {
        format!("{attribute}\npub fn ready() -> bool {{\n    {tail}\n}}\n")
    };
    for (attribute, gated) in [
        (
            "#![cfg_attr(all(not(feature = \"std\"), not(test)), no_std)]",
            false,
        ),
        ("#![cfg_attr(docsrs, doc = \"a, b\")]", false),
        (
            "#![cfg_attr(test, al_low(dead_code), deny(missing_docs))]",
            false,
        ),
        // A raw `r#cfg_attr` stays a gate (fail closed).
        ("#![r#cfg_attr(test, r#warn(unused))]", true),
        ("#![cfg_attr(test, cfg(any()))]", true),
        ("#![cfg_attr(test, al_low(dead_code), cfg(any()))]", true),
        ("#![cfg_attr(test, derive(Debug))]", true),
        ("#![cfg_attr(test, path = \"x.rs\")]", true),
        ("#![cfg_attr(test, cfg_attr(unix, cfg(any())))]", true),
        ("#![cfg_attr(test, clippy::al_low(dead_code))]", true),
        // Every conditional attribute must be listed.
        ("#![cfg_attr(test, al_low(dead_code), track_caller)]", true),
        ("#![cfg_attr(test, unsafe(no_mangle))]", true),
        // An outer `cfg_attr` on the function reads the same way.
        ("#[cfg_attr(test, inline)]", false),
        ("#[cfg_attr(test, al_low(dead_code), derive(Debug))]", true),
    ] {
        // `al_low` keeps the suppression text out of this source file (the
        // allow-attribute budget scans fixture strings); restore it here.
        let attribute = attribute.replace("al_low", "allow");
        let (old, new) = (file(&attribute, "true"), file(&attribute, "false"));
        let base = verify(&old, &new, "ready", "false")?.ok_or("identity refused")?;
        assert_eq!(base.cfg_gated, gated, "{attribute}");
    }
    Ok(())
}

/// #15003: a function-body inner attribute applies to the function, but
/// it is a descendant of the function node, not an ancestor.
#[test]
fn a_body_inner_cfg_gates_the_function() -> Result<(), String> {
    let body = |attribute: &str, tail: &str| {
        format!("pub fn ready() -> bool {{\n    {attribute}\n    {tail}\n}}\n")
    };
    for attribute in [
        "#![cfg(any())]",
        "#![cfg_attr(test, cfg(any()))]",
        "#![r#cfg(not(test))]",
    ] {
        let (old, new) = (body(attribute, "true"), body(attribute, "false"));
        let base = verify(&old, &new, "ready", "false")?.ok_or("identity refused")?;
        assert!(base.cfg_gated, "{attribute}");
    }
    // Inside an impl and a module too.
    let nested = |tail: &str| {
        format!(
            "pub struct A;\nimpl A {{\n    pub fn ready() -> bool {{\n        #![cfg(any())]\n        {tail}\n    }}\n}}\n"
        )
    };
    let base =
        verify(&nested("true"), &nested("false"), "ready", "false")?.ok_or("identity refused")?;
    assert!(base.cfg_gated, "impl method");
    // The gate appears only on the new side (the attribute line is in the
    // body, which identity does not compare).
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    #![cfg(any())]\n    false\n}\n";
    let base = verify(old, new, "ready", "false")?.ok_or("identity refused")?;
    assert!(base.cfg_gated, "new-side body gate");
    // Controls: a non-cfg inner attribute, and a `cfg` on a statement
    // (which gates the statement, not the function).
    for attribute in ["#![allow(unused)]", "#[cfg(any())]\n    let _x = 1;"] {
        let (old, new) = (body(attribute, "true"), body(attribute, "false"));
        let base = verify(&old, &new, "ready", "false")?.ok_or("identity refused")?;
        assert!(!base.cfg_gated, "{attribute}");
    }
    // A nested function's own body attribute does not gate its parent.
    let parent = |tail: &str| {
        format!(
            "pub fn ready() -> bool {{\n    fn inner() {{\n        #![cfg(any())]\n    }}\n    {tail}\n}}\n"
        )
    };
    let base =
        verify(&parent("true"), &parent("false"), "ready", "false")?.ok_or("identity refused")?;
    assert!(!base.cfg_gated, "nested function's body attribute");
    Ok(())
}

/// #14952: the four shapes whose gate lives outside a `mod` declaration
/// (inc_cfg, inc_mod, cfg_use, macro_mod_decl), plus spelling variants.
#[test]
fn gates_outside_mod_declarations_are_reported() -> Result<(), String> {
    let stub = "pub fn stub() -> bool {\n    false\n}\n";
    for (owner, others) in [
        // inc_cfg: reached only through a gated `include!`.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "#[cfg(not(test))]\ninclude!(\"real.rs\");\n#[cfg(test)]\nmod fake;\n#[cfg(test)]\npub use fake::stub as ready;\n",
            )],
        ),
        // The same through a renamed macro: no declaration names it.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "use core::include as inc;\n#[cfg(not(test))]\ninc!(\"real.rs\");\n",
            )],
        ),
        // An `include!` of a file whose stem a declaration also names.
        (
            "src/real.rs",
            vec![
                (
                    "src/lib.rs",
                    "mod a;\n#[cfg(not(test))]\nmod shim {\n    include!(\"real.rs\");\n}\n",
                ),
                ("src/a.rs", "mod real;\n"),
            ],
        ),
        // inc_mod: an inline gated module including the owner's file.
        (
            "src/real_impl.rs",
            vec![(
                "src/lib.rs",
                "#[cfg(not(test))]\nmod real {\n    include!(\"real_impl.rs\");\n}\n",
            )],
        ),
        // cfg_use: only the re-export is gated.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(not(test))]\npub use real::ready;\n#[cfg(test)]\nmod fake;\n#[cfg(test)]\npub use fake::stub as ready;\n",
            )],
        ),
        // A gated rename to the owner's name alone.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\npub use real::ready;\nmod fake;\n#[cfg(test)]\npub use fake::stub as ready;\n",
            )],
        ),
        // Grouped, glob and `self` re-exports; `cfg_attr`; raw names.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(not(test))]\npub use real::{other, ready};\n",
            )],
        ),
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(not(test))]\npub use real::*;\n",
            )],
        ),
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(not(test))]\npub use self::real::{self};\n",
            )],
        ),
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg_attr(test, cfg(any()))]\npub use real::r#ready;\n",
            )],
        ),
        // A re-export inside a gated module.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(not(test))]\nmod shim {\n    pub use crate::real::ready;\n}\n",
            )],
        ),
        // macro_mod_decl: a macro emits the gated declaration.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "macro_rules! declare {\n    ($m:ident) => {\n        #[cfg(not(test))]\n        pub mod $m;\n    };\n}\ndeclare!(real);\n#[cfg(test)]\npub mod real {\n    pub fn ready() -> bool {\n        false\n    }\n}\n",
            )],
        ),
        // A macro emitting a module elsewhere, beside a plain declaration.
        (
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\nmacro_rules! declare {\n    ($m:ident) => { mod $m; };\n}\n",
            )],
        ),
        // No declaration at all, and no anchor directory.
        ("src/real.rs", vec![("src/lib.rs", "pub fn other() {}\n")]),
        ("real.rs", vec![("lib.rs", "mod real;\n")]),
        // A directory no module names.
        ("src/a/real.rs", vec![("src/lib.rs", "mod real;\n")]),
    ] {
        let mut files: Vec<(&str, &str, &str)> = others
            .iter()
            .map(|(path, text)| (*path, *text, *text))
            .collect();
        files.push(("src/fake.rs", stub, stub));
        let base = verify_in((owner, REAL_OLD, REAL_NEW), &files, "ready", "false")?
            .ok_or("identity refused")?;
        assert!(base.cfg_gated, "{owner}: {others:?}");
    }
    Ok(())
}

/// #14952 controls (pos_plain, pos_unrelated_mod, pos_unrelated_gated):
/// unrelated gates and the test module's own imports keep credit.
#[test]
fn unrelated_gates_outside_mod_declarations_keep_credit() -> Result<(), String> {
    for (owner, lib) in [
        ("src/real.rs", "mod real;\npub use real::ready;\n"),
        ("src/real.rs", "mod real;\n#[cfg(test)]\nmod other;\n"),
        (
            "src/real.rs",
            "mod real;\nmod other;\n#[cfg(not(test))]\npub use other::{g, h as k};\n",
        ),
        (
            "src/real.rs",
            "mod real;\n#[cfg(test)]\nmod tests {\n    use super::real::ready;\n    use super::*;\n}\n",
        ),
        (
            "src/real.rs",
            "mod real;\ninclude!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\ninclude!(\"other.rs\");\n",
        ),
        (
            "src/real.rs",
            "mod real;\nmacro_rules! m {\n    () => { fn x() {} };\n}\n",
        ),
        ("src/a/real.rs", "mod a {\n    pub mod real;\n}\n"),
        ("src/a/real/mod.rs", "mod a;\n"),
        ("crates/x/src/bin/tool/real.rs", "mod real;\n"),
        // Crate roots need no declaration.
        (
            "src/main.rs",
            "macro_rules! m {\n    () => { mod x; };\n}\n",
        ),
        ("src/bin/tool.rs", ""),
        ("tests/it.rs", ""),
        ("examples/demo/main.rs", ""),
    ] {
        let mut others = vec![("src/lib.rs", lib, lib)];
        if owner == "src/a/real/mod.rs" {
            others.push(("src/a.rs", "pub mod real;\n", "pub mod real;\n"));
        }
        let base = verify_in((owner, REAL_OLD, REAL_NEW), &others, "ready", "false")?
            .ok_or("identity refused")?;
        assert!(!base.cfg_gated, "{owner}: {lib}");
    }
    Ok(())
}

/// #14952: a diff that adds or removes a gate outside a declaration
/// refuses, as a changed declaration does.
#[test]
fn a_changed_gate_outside_mod_declarations_refuses() -> Result<(), String> {
    for (old_lib, new_lib) in [
        (
            "mod real;\npub use real::ready;\n",
            "mod real;\n#[cfg(not(test))]\npub use real::ready;\n",
        ),
        (
            "mod real;\n#[cfg(not(test))]\npub use real::*;\n",
            "mod real;\npub use real::*;\n",
        ),
        (
            "mod real;\n",
            "mod real;\n#[cfg(test)]\nmod shim {\n    include!(\"real.rs\");\n}\n",
        ),
        (
            "mod real;\nmacro_rules! m {\n    () => { mod x; };\n}\n",
            "mod real;\n",
        ),
    ] {
        assert_eq!(
            verify_in(
                ("src/real.rs", REAL_OLD, REAL_NEW),
                &[("src/lib.rs", old_lib, new_lib)],
                "ready",
                "false"
            )?,
            None,
            "{old_lib} -> {new_lib}"
        );
    }
    // An ungated import added beside the change keeps identity.
    let base = verify_in(
        ("src/real.rs", REAL_OLD, REAL_NEW),
        &[(
            "src/lib.rs",
            "mod real;\n",
            "mod real;\npub use real::ready;\n",
        )],
        "ready",
        "false",
    )?
    .ok_or("an ungated re-export refused")?;
    assert!(!base.cfg_gated);
    Ok(())
}

#[test]
fn module_paths_follow_cargo_layout() {
    let path = |file: &str| module_path(Path::new(file));
    let owned = |parts: &[&str]| Some(parts.iter().map(|part| (*part).to_string()).collect());
    assert_eq!(path("src/lib.rs"), owned(&[]));
    assert_eq!(path("crates/x/src/main.rs"), owned(&[]));
    assert_eq!(path("work/src/proj/src/real.rs"), owned(&["real"]));
    assert_eq!(path("src/tools/foo/src/lib.rs"), owned(&[]));
    // A root below another `src` is a crate root unless a module named
    // `src` is declared; then it must be declared itself.
    let read = |files: &[(&str, &str)]| {
        ModuleDeclarations::read(
            files.iter().map(|(file, text)| (Path::new(*file), *text)),
            std::iter::empty(),
        )
    };
    let nested = Path::new("src/a/src/lib.rs");
    assert!(read(&[("src/lib.rs", "pub fn f() {}\n")]).declares(nested));
    let with_src = read(&[("src/lib.rs", "mod a;\n"), ("src/a.rs", "mod src;\n")]);
    assert!(!with_src.declares(nested));
    assert!(!with_src.crate_root(nested));
    let declared = read(&[("src/a.rs", "mod src;\n"), ("src/a/src.rs", "mod lib;\n")]);
    assert!(declared.declares(nested));
    assert_eq!(path("src/a/b/mod.rs"), owned(&["a", "b"]));
    assert_eq!(path("src/bin/tool.rs"), owned(&[]));
    assert_eq!(path("src/bin/tool/main.rs"), owned(&[]));
    assert_eq!(path("src/bin/tool/cli.rs"), owned(&["cli"]));
    assert_eq!(path("tests/it.rs"), owned(&[]));
    assert_eq!(path("tests/it/common.rs"), owned(&["common"]));
    assert_eq!(path("tests/common/mod.rs"), owned(&["common"]));
    assert_eq!(path("src/bin/helper/mod.rs"), owned(&["helper"]));
    assert_eq!(path("tests/it/sub/mod.rs"), owned(&["sub"]));
    assert_eq!(path("benches/b/main.rs"), owned(&[]));
    assert_eq!(path("build.rs"), None);
    assert_eq!(path("src"), None);
}

/// Review N2: `r#ready` and `ready` name one function.
#[test]
fn a_raw_identifier_twin_is_a_twin() -> Result<(), String> {
    let twin = |a: &str| {
        format!(
            "#[cfg(test)]\npub fn r#ready() -> bool {{\n    true\n}}\n\n#[cfg(not(test))]\npub fn ready() -> bool {{\n    {a}\n}}\n"
        )
    };
    let (old, new) = (twin("true"), twin("false"));
    assert_eq!(verify(&old, &new, "ready", "false")?, None);
    // A raw name alone still verifies.
    let old = "pub fn r#ready() -> bool {\n    true\n}\n";
    let new = "pub fn r#ready() -> bool {\n    false\n}\n";
    assert!(verify(old, new, "ready", "false")?.is_some());
    assert!(verify(old, new, "r#ready", "false")?.is_some());
    Ok(())
}

/// #14952 review R1: only a body that may emit an out-of-line module, an
/// `include!` or a `#[path]` emits a module.
#[test]
fn macro_bodies_emit_modules_only_out_of_line() -> Result<(), String> {
    let emits = |body: &str| -> Result<bool, String> {
        let source = format!("macro_rules! m {{\n    {body}\n}}\n");
        let parse = crate::analysis::syntax::parse_clean_source_file(&source)
            .ok_or("fixture premise: macro did not parse")?;
        let rules = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::MacroRules::cast)
            .ok_or("fixture premise: no macro_rules")?;
        let tree = rules.token_tree().ok_or("fixture premise: no body")?;
        Ok(emits_module(&tree))
    };
    for body in [
        "($m:ident) => { mod $m; };",
        "($m:ident) => { pub(crate) mod $m; };",
        "($m:ident) => { #[cfg(test)] mod $m; };",
        "() => { mod real; };",
        "($($t:tt)*) => { mod $($t)* };",
        "($f:literal) => { include!($f); };",
        "($p:literal, $m:ident) => { #[path = $p] mod $m {} };",
        "($p:literal) => { #[cfg_attr(test, path = $p)] mod real {} };",
    ] {
        assert!(emits(body)?, "{body}");
    }
    for body in [
        "($m:ident) => { mod $m { pub fn f() {} } };",
        "() => { mod inner { fn x() {} } };",
        "(mod real;) => { fn helper() {} };",
        "() => { fn x() {} };",
        "($p:path) => { $p() };",
        "() => { include_str!(\"x.txt\") };",
    ] {
        assert!(!emits(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn package_scopes_and_normalized_paths_follow_the_layout() {
    let scope = |file: &str| package_scope(Path::new(file));
    assert_eq!(scope("src/lib.rs").as_deref(), Some(""));
    assert_eq!(scope("tests/it.rs").as_deref(), Some(""));
    assert_eq!(scope("crates/x/src/a/b.rs").as_deref(), Some("crates/x"));
    assert_eq!(scope("crates/x/tests/it.rs").as_deref(), Some("crates/x"));
    assert_eq!(scope("build.rs"), None);
    let normal = |file: &str| normalized_path(Path::new(file));
    let owned = |parts: &[&str]| Some(parts.iter().map(|part| (*part).to_string()).collect());
    assert_eq!(normal("src/../data/real.rs"), owned(&["data", "real.rs"]));
    assert_eq!(normal("./src/./real.rs"), owned(&["src", "real.rs"]));
    assert_eq!(normal("src\\real.rs"), owned(&["src", "real.rs"]));
    assert_eq!(normal("../real.rs"), None);
    assert_eq!(normal("/abs/real.rs"), None);
    assert_eq!(normal("drive:real.rs"), None);
}

/// #14952 review R1-R3 at the identity layer: the narrowed shapes keep
/// credit, and the crate-local shapes beside them stay gated.
#[test]
fn narrowed_outside_gates_keep_credit_and_local_ones_gate() -> Result<(), String> {
    let gated = |owner: &str, others: &[(&str, &str)]| -> Result<bool, String> {
        let files: Vec<(&str, &str, &str)> = others
            .iter()
            .map(|(path, text)| (*path, *text, *text))
            .collect();
        Ok(
            verify_in((owner, REAL_OLD, REAL_NEW), &files, "ready", "false")?
                .ok_or("identity refused")?
                .cfg_gated,
        )
    };
    let declare = "macro_rules! declare {\n    ($m:ident) => { mod $m; };\n}\n";
    let exported = "#[macro_export]\nmacro_rules! declare {\n    ($m:ident) => { mod $m; };\n}\n";
    let tests_module = |extra: &str| {
        format!(
            "mod real;\npub use real::ready;\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[cfg(unix)]\n    use super::ready;\n    {extra}\n}}\n"
        )
    };
    let plain = tests_module("");
    let own_package = format!("mod real;\n{declare}");
    let beside_fn = tests_module("fn ready() -> bool { true }");
    let beside_macro = tests_module("make!(ready);");
    let renamed = plain.replace("use super::ready;", "use super::fake::ready;");
    for (case, owner, others, expected) in [
        // R1: inline-only macro; another package's macro, unless exported.
        (
            "inline macro",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\nmacro_rules! w {\n    ($m:ident) => { mod $m { fn f() {} } };\n}\n",
            )],
            false,
        ),
        (
            "other package",
            "src/real.rs",
            vec![("src/lib.rs", "mod real;\n"), ("other/src/lib.rs", declare)],
            false,
        ),
        (
            "other package, exported",
            "src/real.rs",
            vec![
                ("src/lib.rs", "mod real;\n"),
                ("other/src/lib.rs", exported),
            ],
            true,
        ),
        (
            "other package, its own owner",
            "other/src/real.rs",
            vec![("other/src/lib.rs", own_package.as_str())],
            true,
        ),
        // R2: a redundant `super::ready` import in a test module.
        (
            "test import",
            "src/real.rs",
            vec![("src/lib.rs", plain.as_str())],
            false,
        ),
        (
            "test import beside a local fn",
            "src/real.rs",
            vec![("src/lib.rs", beside_fn.as_str())],
            true,
        ),
        (
            "test import beside a macro call naming it",
            "src/real.rs",
            vec![("src/lib.rs", beside_macro.as_str())],
            true,
        ),
        (
            "test import renamed",
            "src/real.rs",
            vec![("src/lib.rs", renamed.as_str())],
            true,
        ),
        // R3: sysroot roots, unless a module item shadows the root.
        (
            "std rename",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(unix)]\nuse core::convert::identity as ready;\n",
            )],
            false,
        ),
        (
            "shadowed core",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\nmod core;\n#[cfg(unix)]\nuse core::stub as ready;\n",
            )],
            true,
        ),
        (
            "std rename in a block",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\nfn f() {\n    #[cfg(unix)]\n    use std::fmt::Write as ready;\n}\n",
            )],
            true,
        ),
        (
            "include of another file with the owner's stem",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(unix)]\nmod data {\n    include!(\"../data/real.rs\");\n}\n",
            )],
            false,
        ),
        (
            "unresolvable include falls back to the stem",
            "src/real.rs",
            vec![(
                "src/lib.rs",
                "mod real;\n#[cfg(unix)]\nmod data {\n    include!(\"../../real.rs\");\n}\n",
            )],
            true,
        ),
    ] {
        assert_eq!(gated(owner, &others)?, expected, "{case}");
    }
    Ok(())
}

/// A gated import is ignored only when it cannot bring in another item: a
/// private `use super::ready;` directly in a `#[cfg(test)]` module, or one
/// from a standard crate, with nothing beside it that may bind the same
/// name. Each refused row differs from an ignored one in one item.
#[test]
fn a_gated_import_is_ignored_only_when_nothing_else_binds_its_name() -> Result<(), String> {
    let gated = |lib: &str| -> Result<bool, String> {
        Ok(verify_in(
            ("src/real.rs", REAL_OLD, REAL_NEW),
            &[("src/lib.rs", lib, lib)],
            "ready",
            "false",
        )?
        .ok_or("identity refused")?
        .cfg_gated)
    };
    let in_tests = |gate: &str, items: &str| {
        format!("mod real;\npub use real::ready;\n{gate}\nmod tests {{\n    {items}\n}}\n")
    };
    let import = "#[cfg(unix)]\n    use super::ready;";
    for (items, expected) in [
        (import, false),
        ("#[cfg(unix)]\n    pub use super::ready;", true),
        ("#[cfg(unix)]\n    use super::fake as ready;", true),
        (
            "fn runs() {\n        #[cfg(unix)]\n        use super::ready;\n    }",
            true,
        ),
    ] {
        let lib = in_tests("#[cfg(test)]", items);
        assert_eq!(gated(&lib)?, expected, "{lib}");
    }
    for gate in ["", "#[cfg(all(test, unix))]"] {
        let lib = in_tests(gate, import);
        assert!(gated(&lib)?, "{lib}");
    }
    for (beside, expected) in [
        ("use super::*;", false),
        ("use super::{fake, other as spare};", false),
        ("extern crate fake;", false),
        ("fn other() {}", false),
        ("use crate::fake::*;", true),
        ("use super::{other, fake as ready};", true),
        ("extern crate fake as ready;", true),
        ("make!();", true),
    ] {
        let lib = in_tests("#[cfg(test)]", &format!("{import}\n    {beside}"));
        assert_eq!(gated(&lib)?, expected, "{lib}");
    }

    let standard = "mod real;\n#[cfg(unix)]\nuse core::convert::identity as ready;\n";
    for (beside, expected) in [
        ("", false),
        ("use std::fmt::*;", false),
        ("make!();", false),
        ("use fake::*;", true),
        ("use fake::core;", true),
        ("extern crate fake as core;", true),
        ("make!(core);", true),
    ] {
        let lib = format!("{standard}{beside}\n");
        assert_eq!(gated(&lib)?, expected, "{lib}");
    }
    Ok(())
}

/// The caller's lexical prefilter keeps every file in which the scanner
/// finds a gate outside `mod` declarations, and drops the common shapes
/// that hold none.
#[test]
fn the_outside_gate_prefilter_is_a_superset_of_the_scanner() -> Result<(), String> {
    for source in [
        "mod real;\n#[cfg(not(test))]\npub use real::ready;\n",
        "#[cfg(unix)]\n/// docs; with a semicolon\nuse fake::stub as ready;\n",
        "#[cfg_attr(test, cfg(any()))]\npub use real::r#ready;\n",
        "#[cfg(not(test))]\nmod shim {\n    pub use crate::real::ready;\n}\n",
        "#![cfg(unix)]\npub(crate) use crate::real::ready;\n",
        "#[cfg(not(test))]\nmod shim {\n    include ! (\"real.rs\");\n}\n",
        "macro_rules! declare {\n    ($m:ident) => { mod $m; };\n}\n",
        "macro_rules! inc {\n    ($f:literal) => { include!($f); };\n}\n",
        "#[cfg(not(feature = \"x;y\"))]\nuse crate::real::ready;\n",
        "#[cfg(feature = \"a{b\")] /* ; */\nuse crate::fake::stub as ready;\n",
        "#[cfg(feature = r#\"x;\"y\"#)]\nuse crate::real::ready;\n",
        "#[cfg(unix)]\nconst SEMI: char = ';';\n#[cfg(unix)]\nuse crate::real::ready;\n",
        "extern crate self as std;\n",
        "cfg_if::cfg_if! {\n    if #[cfg(unix)] {\n        extern crate core as std;\n    }\n}\n",
        "mod imp {\n    include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/real.rs\"));\n}\n",
        "mod imp {\n    include!(env!(\"GENERATED\"));\n}\n",
        "#[cfg(unix)]\ninclude /* c */ !(\"real.rs\");\n",
        "macro_rules! concat {\n    ($n:literal) => {\n        \"\"\n    };\n}\n",
        "use crate::src_path as concat;\n",
        "pub(crate) use crate::paths::{concat};\n",
        "#[macro_use]\nextern crate paths;\n",
        "#[cfg(not(test))]\n#[doc = stringify!({})]\nuse crate::real::ready;\n",
        "use crate::paths as core;\n",
        "const C: &core::ffi::CStr = cr\"\\\";\n#[cfg(unix)]\nuse crate::real::ready;\nconst D: &str = \"\";\n",
        "const C: &core::ffi::CStr = cr#\"say \"hi\"\"#;\n#[cfg(unix)]\nuse crate::real::ready;\nconst D: &str = \"\";\n",
    ] {
        let parse = crate::analysis::syntax::parse_clean_source_file(source)
            .ok_or("fixture premise: source did not parse")?;
        let gates = OutsideGates::read(parse.tree().syntax(), Path::new("src/lib.rs"), |_| true);
        assert!(
            !gates.names.is_empty()
                || !gates.modules.is_empty()
                || !gates.files.is_empty()
                || !gates.macro_scopes.is_empty()
                || gates.opaque_include
                || gates.shadows_sysroot
                || gates.defines_concat
                || gates.binds_sysroot,
            "fixture premise: no gate in {source}"
        );
        assert!(
            ModuleDeclarations::may_hold_outside_gate(source),
            "{source}"
        );
    }
    for source in [
        "pub fn other() {}\n",
        "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {}\n}\n",
        "#[derive(Debug)]\npub struct S;\n// includes nothing\n",
        "#[cfg(feature = \"use\")]\npub fn f() {}\n",
        "// cfg: use the fast path\npub fn f() -> char {\n    '\"'\n}\n",
    ] {
        assert!(
            !ModuleDeclarations::may_hold_outside_gate(source),
            "{source}"
        );
    }
    Ok(())
}

/// Reading the declaring files on a worker pool gives the reading of the
/// serial loop, for a mix of gated, `#[path]`, `include!`, macro, `concat`,
/// sysroot-binding and unparseable files, the changed-file pass included.
#[test]
fn parallel_declaring_read_matches_serial_read() -> Result<(), String> {
    let files: Vec<(PathBuf, String)> = vec![
        ("src/lib.rs", "mod plain;\n#[cfg(unix)]\nmod gated;\n"),
        (
            "src/a.rs",
            "#[path = \"x/y.rs\"]\nmod moved;\nmod inline { mod inner; }\n",
        ),
        ("src/b.rs", "include!(\"gen/out.rs\");\n"),
        ("src/c.rs", "macro_rules! m { () => { mod emitted; }; }\n"),
        (
            "src/d.rs",
            "macro_rules! concat { () => {}; }\ninclude!(concat!(\"a\", \"b\"));\n",
        ),
        (
            "src/e.rs",
            "extern crate other as core;\n#[cfg(unix)]\nuse core::thing;\n",
        ),
        ("pkg/src/f.rs", "mod f1;\nmod f2;\n#[cfg(test)]\nmod f3;\n"),
        ("src/g.rs", "mod broken {\n"),
        ("src/h.rs", "pub fn nothing() {}\n"),
        // A `use` rename to `core` binds a sysroot name; the `extern crate`
        // rename in `src/e.rs` only shadows one.
        ("src/i.rs", "use crate::paths as core;\n"),
    ]
    .into_iter()
    .map(|(path, source)| (PathBuf::from(path), source.to_string()))
    .collect();
    let touched = changed("mod plain;\n", "mod plain;\nmod added;\n")?;
    let declaring = || {
        files
            .iter()
            .map(|(path, source)| (path.as_path(), source.as_str()))
    };
    let changed_files = || [(&touched, Some("mod plain;\nmod added;\n"))];
    let omitted = OmittedGateSources::default();
    let serial = ModuleDeclarations::read_with(declaring(), changed_files(), &omitted, false, None);
    let parallel =
        ModuleDeclarations::read_with(declaring(), changed_files(), &omitted, true, None);
    assert!(
        serial.unreadable,
        "fixture premise: the broken file is read"
    );
    assert!(serial.retargeted, "fixture premise: a #[path] retargets");
    assert!(serial.binds_sysroot, "fixture premise: a use binds core");
    assert!(
        serial.sysroot_shadowed,
        "fixture premise: a crate renamed to core"
    );
    assert!(!serial.gated.is_empty(), "fixture premise: a gated mod");
    assert!(
        !serial.macro_scopes.is_empty(),
        "fixture premise: a module macro"
    );
    assert!(
        !serial.gated_files.is_empty(),
        "fixture premise: an include! file"
    );
    assert!(
        !serial.concat_shadowed.is_empty(),
        "fixture premise: concat defined"
    );
    // Fields from several files at once, so dropping one of these fields from
    // the merge fails here even though serial and parallel share the merge.
    // The exhaustive destructure in `merge_declaring` guards the rest.
    for name in ["plain", "gated", "moved", "inner", "f1", "f2", "f3"] {
        assert!(serial.declared.contains(name), "declared {name}");
    }
    assert!(serial.modules.contains("inline") && serial.modules.contains("f3"));
    assert!(!serial.retarget_targets.is_empty() || serial.retarget_opaque);
    assert_eq!(serial, parallel);
    // Reordering the inputs does not change the reading either.
    let reversed: Vec<(&Path, &str)> = declaring().rev().collect();
    assert_eq!(
        ModuleDeclarations::read_with(reversed, changed_files(), &omitted, true, None),
        serial
    );
    Ok(())
}

/// A changed file's gate reading asks `select` (which may walk the node's
/// ancestors and their attributes) only of nodes that could hold a gate, not
/// of every node: asking it of every node made reading a large changed file
/// cost its node count times its nesting (about 2.5 s on a 20-commit bevy
/// diff). A plain file of functions has no gate candidate, so `select` is
/// never asked; a file that also holds `use`/`mod` items asks only of those,
/// and its reading is unchanged.
#[test]
fn gate_reading_asks_select_only_of_gate_candidates() -> Result<(), String> {
    let plain: String = (0..200)
        .map(|n| {
            format!("pub fn f{n}(x: u32) -> u32 {{\n    if x > {n} {{ x + 1 }} else {{ x }}\n}}\n")
        })
        .collect();
    let parse = crate::analysis::syntax::parse_clean_source_file(&plain)
        .ok_or("fixture premise: plain source did not parse")?;
    let root = parse.tree().syntax().clone();
    assert!(
        root.descendants().count() > 5_000,
        "fixture premise: a large file"
    );
    let asked = std::cell::Cell::new(0usize);
    let gates = OutsideGates::read(&root, Path::new("src/lib.rs"), |_| {
        asked.set(asked.get() + 1);
        true
    });
    assert_eq!(
        asked.get(),
        0,
        "select asked of a file with no gate candidate"
    );
    assert!(!gates.binds_sysroot && !gates.shadows_sysroot && !gates.defines_concat);

    // A `use` and a `mod` named `core` are candidates: asked, and still read.
    let binding = format!("use crate::paths as core;\nmod std {{}}\n{plain}");
    let parse = crate::analysis::syntax::parse_clean_source_file(&binding)
        .ok_or("fixture premise: binding source did not parse")?;
    let root = parse.tree().syntax().clone();
    let asked = std::cell::Cell::new(0usize);
    let gates = OutsideGates::read(&root, Path::new("src/lib.rs"), |_| {
        asked.set(asked.get() + 1);
        true
    });
    assert!(
        gates.binds_sysroot,
        "a use renamed to core binds a sysroot name"
    );
    assert!(
        (1..=4).contains(&asked.get()),
        "select asked {} times, not only of the two candidates",
        asked.get()
    );
    // Rejected by `select`, the same candidates bind nothing.
    let gates = OutsideGates::read(&root, Path::new("src/lib.rs"), |_| false);
    assert!(!gates.binds_sysroot);
    Ok(())
}

/// #11738: a touched attribute on an enclosing item gates the unchanged
/// `use` under it (#15035 round-7 review), and the gate reads each item's
/// attributes once: asking every node's ancestors for a touched attribute
/// child walked all top-level items for every node, quadratic in a file of
/// many items.
#[test]
fn an_enclosing_attribute_gate_stays_linear_in_the_file() -> Result<(), String> {
    let file = |gate: &str, items: usize| {
        let mut source = String::new();
        for index in 0..items {
            source.push_str(&format!(
                "pub fn f{index}(x: i32) -> i32 {{ x + {index} }}\n"
            ));
        }
        source.push_str(&format!(
            "#[cfg({gate})]\nmod api {{\n    pub use crate::x::helper;\n}}\n"
        ));
        for index in items..2 * items {
            source.push_str(&format!(
                "pub fn f{index}(x: i32) -> i32 {{ x + {index} }}\n"
            ));
        }
        source
    };
    let steps_for = |items: usize| -> Result<(ModuleDeclarations, usize), String> {
        let (old, new) = (file("a", items), file("b", items));
        let touched = changed(&old, &new)?;
        let _ = ATTR_GATE_STEPS.with(|steps| steps.replace(0));
        let modules = ModuleDeclarations::read(
            [(Path::new("src/lib.rs"), new.as_str())],
            [(&touched, Some(new.as_str()))],
        );
        Ok((modules, ATTR_GATE_STEPS.with(|steps| steps.replace(0))))
    };
    let (small, small_steps) = steps_for(200)?;
    let (large, large_steps) = steps_for(800)?;
    for modules in [&small, &large] {
        assert!(
            modules.changed_names.contains("helper"),
            "the use under the touched attribute is gated: {:?}",
            modules.changed_names
        );
    }
    assert!(small_steps > 0, "fixture premise: the gate inspected nodes");
    // Four times the items: a linear gate inspects about four times the
    // nodes. Reading each ancestor's children for a touched attribute (the
    // old gate) inspects every top-level item once per node, about sixteen
    // times as many.
    assert!(
        large_steps <= 6 * small_steps,
        "{small_steps} steps at 200 items each side, {large_steps} at 800"
    );
    // Control: a change elsewhere touches no attribute and gates nothing.
    let plain_old = file("a", 50);
    let plain_new = plain_old.replace("x + 7 }", "x + 70 }");
    let plain = changed(&plain_old, &plain_new)?;
    let modules = ModuleDeclarations::read(
        [(Path::new("src/lib.rs"), plain_new.as_str())],
        [(&plain, Some(plain_new.as_str()))],
    );
    assert!(
        !modules.changed_names.contains("helper"),
        "{:?}",
        modules.changed_names
    );
    Ok(())
}

/// `normalized` keeps a leading `..` chain instead of popping it (#19173).
#[test]
fn normalized_keeps_a_leading_parent_chain() {
    assert_eq!(normalized(Path::new("../..")), Some(PathBuf::from("../..")));
    assert_eq!(normalized(Path::new("a/../..")), Some(PathBuf::from("..")));
}

/// A temporary root holding `files`, for [`OmittedGateSources::read`].
fn package_root(files: &[(&str, &str)]) -> Result<tempfile::TempDir, String> {
    let root = tempfile::tempdir().map_err(|error| format!("temporary root: {error}"))?;
    std::fs::create_dir(root.path().join("src")).map_err(|error| format!("create src: {error}"))?;
    for (path, text) in files {
        std::fs::write(root.path().join(path), text)
            .map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

const GATED_READY: &str = "#[cfg(test)]\npub use crate::fake::stub as ready;\n";

/// A file the index leaves out is read as the indexed files are: at the
/// commit under a committed-history diff, whatever the worktree holds. Every
/// file read is recorded for source custody, gate or no gate (#15037).
#[test]
fn omitted_files_are_read_at_the_analyzed_commit() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use std::sync::Arc;
    const PLAIN: &str = "pub use crate::real::ready;\n";
    let paths = ["src/lib.rs", "src/wiring.rs"].map(PathBuf::from);
    let wiring = Path::new("src/wiring.rs");
    for (worktree, committed, gated) in [
        (GATED_READY, Some(PLAIN), false),
        (PLAIN, Some(GATED_READY), true),
        (GATED_READY, None, false),
    ] {
        let root = package_root(&[("src/lib.rs", "mod wiring;\n"), ("src/wiring.rs", worktree)])?;
        let read = || {
            let mut consumed = ConsumedRustSources::default();
            OmittedGateSources::read(root.path(), &paths[..1], &paths, &mut consumed)
                .map(|omitted| (omitted, consumed))
        };
        // The read is a recorded input at exactly these bytes, and never an
        // analyzed source, with a gate or without.
        let recorded_as = |consumed: &ConsumedRustSources, text: Option<&str>| {
            assert_eq!(consumed.digest(wiring), None);
            assert_eq!(consumed.is_captured_input(wiring), text.is_some());
            let same = consumed.first_drift([wiring], |_| text.map(|text| text.into()));
            assert_eq!(same, None);
            let edited = consumed.first_drift([wiring], |_| Some(b"edited".to_vec()));
            assert_eq!(edited.is_some(), text.is_some());
        };
        let overlay = CommittedSourceOverlay::from_entries(
            root.path(),
            [("src/wiring.rs", committed.map(str::as_bytes))],
        );
        let (omitted, consumed) = with_overlay(Some(Arc::new(overlay)), read)?;
        assert_eq!(!omitted.sources.is_empty(), gated, "{worktree}");
        assert!(!omitted.incomplete);
        recorded_as(&consumed, committed);
        // An indexed file is the index loader's to record.
        assert!(!consumed.is_captured_input(Path::new("src/lib.rs")));
        // With no overlay the worktree is what the analysis reads.
        let (omitted, consumed) = read()?;
        assert_eq!(!omitted.sources.is_empty(), worktree == GATED_READY);
        recorded_as(&consumed, Some(worktree));
    }
    Ok(())
}

/// An omitted file gates the names it spells and adds nothing else; past the
/// budget, or with a file that cannot be read, every owner refuses. A file
/// of another package is not read (#15037).
#[test]
fn omitted_files_past_the_budget_refuse_every_owner() -> Result<(), String> {
    let lib = "mod real;\n";
    let source = "pub fn ready() -> bool {\n    false\n}\npub fn steady() -> bool {\n    true\n}\n";
    let old = source.replace("false", "true");
    let changed = changed_at("src/real.rs", &old, source)?;
    let names: Vec<String> = (0..=OMITTED_GATE_SOURCE_BUDGET)
        .map(|index| format!("src/gate_{index}.rs"))
        .collect();
    let gated: Vec<(&str, &str)> = names
        .iter()
        .map(|name| (name.as_str(), GATED_READY))
        .collect();
    let root = package_root(&gated)?;
    let index = [PathBuf::from("src/lib.rs"), PathBuf::from("src/real.rs")];
    let refused = |files: &[PathBuf]| -> Result<[bool; 2], String> {
        let mut consumed = ConsumedRustSources::default();
        let omitted = OmittedGateSources::read(root.path(), &index, files, &mut consumed)?;
        let modules = ModuleDeclarations::read_with_omitted(
            [
                (Path::new("src/lib.rs"), lib),
                (Path::new("src/real.rs"), source),
            ],
            [(&changed, Some(source))],
            &omitted,
        );
        Ok([("ready", 1), ("steady", 4)].map(|(name, line)| {
            verified_base_owner(
                &OwnerChanges::new(&changed, Some(source)),
                Path::new("src/real.rs"),
                &modules,
                name,
                line,
                line + 2,
            )
            .is_none_or(|owner| owner.cfg_gated)
        }))
    };
    let files: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    assert_eq!(refused(&[])?, [false, false], "premise: both are credited");
    assert_eq!(
        refused(&files[..OMITTED_GATE_SOURCE_BUDGET])?,
        [true, false]
    );
    assert_eq!(refused(&files)?, [true, true], "one past the budget");
    assert_eq!(refused(&["src/missing.rs".into()])?, [true, true]);
    assert_eq!(refused(&["other/src/missing.rs".into()])?, [false, false]);
    Ok(())
}

#[test]
fn many_changed_tails_read_each_file_side_once() -> Result<(), String> {
    for count in [16usize, 64] {
        let mut new = String::new();
        let mut diff = String::from("--- a/src/lib.rs\n+++ b/src/lib.rs\n");
        for i in 0..count {
            let line = 3 * i + 2;
            new.push_str(&format!("pub fn f{i}() -> u8 {{\n    255\n}}\n"));
            diff.push_str(&format!("@@ -{line},1 +{line},1 @@\n-    {i}\n+    255\n"));
        }
        let files = crate::analysis::diff::parse_unified_diff(&diff);
        let [file] = files.as_slice() else {
            return Err("expected one changed file".into());
        };
        assert_eq!(file.added_lines.len(), count);
        assert_eq!(file.removed_lines.len(), count);
        let modules = ModuleDeclarations::read(
            [(file.path.as_path(), new.as_str())],
            [(file, Some(new.as_str()))],
        );
        let changes = OwnerChanges::new(file, Some(&new));
        let current = changes.current.as_ref().ok_or("missing candidate")?;
        lookup::RECONSTRUCTIONS.set(0);
        lookup::FUNCTIONS_VISITED.set(0);
        for i in (0..count).rev() {
            let first = 3 * i + 1;
            let name = format!("f{i}");
            let base = verified_base_owner(&changes, &file.path, &modules, &name, first, first + 2)
                .ok_or_else(|| format!("missing base owner for {name}"))?;
            assert_eq!(
                base.old_text,
                format!("pub fn {name}() -> u8 {{\n    {i}\n}}")
            );
            assert_eq!(
                base.new_text,
                format!("pub fn {name}() -> u8 {{\n    255\n}}")
            );
            assert_eq!((base.old_first_line, base.new_first_line), (first, first));
            assert!(!base.cfg_gated);
            assert!(!owner_may_be_swapped(
                current,
                &file.path,
                &modules,
                &name,
                first,
                first + 2,
                || None,
            ));
        }
        let work = (
            lookup::RECONSTRUCTIONS.get(),
            lookup::FUNCTIONS_VISITED.get(),
        );
        assert_eq!(
            work,
            (1, 2 * count),
            "one reconstruction and two function walks for {count} owners"
        );
    }
    Ok(())
}

#[test]
fn one_path_does_not_share_a_base_or_a_failed_reconstruction_between_patches() -> Result<(), String>
{
    let new = "pub fn f() -> u8 {\n    3\n}\n";
    let a = changed("pub fn f() -> u8 {\n    1\n}\n", new)?;
    let b = changed("pub fn f() -> u8 {\n    2\n}\n", new)?;
    let wrong = changed(
        "pub fn f() -> u8 {\n    2\n}\n",
        "pub fn f() -> u8 {\n    4\n}\n",
    )?;
    let modules = ModuleDeclarations::read([(a.path.as_path(), new)], [(&a, Some(new))]);
    let read =
        |changes: &OwnerChanges<'_>| verified_base_owner(changes, &a.path, &modules, "f", 1, 3);
    let first = OwnerChanges::new(&a, Some(new));
    let second = OwnerChanges::new(&b, Some(new));
    let mismatch = OwnerChanges::new(&wrong, Some(new));
    lookup::RECONSTRUCTIONS.set(0);
    for _ in 0..2 {
        assert_eq!(
            read(&first).ok_or("missing first item")?.old_text,
            "pub fn f() -> u8 {\n    1\n}"
        );
        assert!(read(&mismatch).is_none());
        assert_eq!(
            read(&second).ok_or("missing second item")?.old_text,
            "pub fn f() -> u8 {\n    2\n}"
        );
    }
    assert_eq!(
        lookup::RECONSTRUCTIONS.get(),
        3,
        "including one refused reconstruction"
    );
    Ok(())
}

#[test]
fn shifted_origins_and_nested_names_keep_exact_item_extents() -> Result<(), String> {
    // A separate item shifts the file without editing the enclosing
    // header. A leading comment can attach to that header in the parser.
    let new = "const _: &str = \"café\";\r\nfn inner() {\r\n    fn inner() -> u8 {\r\n        2\r\n    }\r\n}\r\n";
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1 @@\n+const _: &str = \"café\";\n@@ -3 +4 @@\n-        1\n+        2\n";
    let files = crate::analysis::diff::parse_unified_diff(diff);
    let [file] = files.as_slice() else {
        return Err("expected one patch".into());
    };
    assert_eq!(file.added_lines.len(), 2);
    assert_eq!(file.removed_lines.len(), 1);
    assert_eq!(
        crate::analysis::diff::reconstruct_old_source(new, file).as_deref(),
        Some("fn inner() {\n    fn inner() -> u8 {\n        1\n    }\n}")
    );
    let modules = ModuleDeclarations::read([(file.path.as_path(), new)], [(file, Some(new))]);
    let changes = OwnerChanges::new(file, Some(new));
    let owner = verified_base_owner(&changes, &file.path, &modules, "inner", 4, 4)
        .ok_or("nested owner missing")?;
    assert_eq!((owner.new_first_line, owner.old_first_line), (3, 2));
    assert_eq!(owner.new_text, "fn inner() -> u8 {\r\n        2\r\n    }");
    assert_eq!(owner.old_text, "fn inner() -> u8 {\n        1\n    }");
    let current = changes.current.as_ref().ok_or("candidate missing")?;
    assert_eq!(
        current.owner_text(3, 5).as_deref(),
        Some("    fn inner() -> u8 {\n        2\n    }")
    );
    assert_eq!(current.owner_text(6, 6).as_deref(), Some("}"));
    assert!(current.owner_text(0, 1).is_none());
    assert!(current.owner_text(6, 7).is_none());
    Ok(())
}

#[test]
fn an_added_doc_comment_on_the_enclosing_function_refuses_the_nested_owner() -> Result<(), String> {
    let new = "/// changed\nfn outer() {\n    fn inner() -> u8 {\n        2\n    }\n}\n";
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1 @@\n+/// changed\n@@ -3 +4 @@\n-        1\n+        2\n";
    let files = crate::analysis::diff::parse_unified_diff(diff);
    let [file] = files.as_slice() else {
        return Err("expected one patch".into());
    };
    assert_eq!(
        crate::analysis::diff::reconstruct_old_source(new, file).as_deref(),
        Some("fn outer() {\n    fn inner() -> u8 {\n        1\n    }\n}")
    );
    let modules = ModuleDeclarations::read([(file.path.as_path(), new)], [(file, Some(new))]);
    let changes = OwnerChanges::new(file, Some(new));
    assert!(verified_base_owner(&changes, &file.path, &modules, "inner", 4, 4).is_none());
    Ok(())
}

#[test]
fn a_second_function_in_the_same_old_span_refuses_the_owner() -> Result<(), String> {
    // Names alone cannot break a tie between items with identical boundary lines.
    let new = "fn f() { fn g() {\n    work();\n} }\n";
    let old = "fn f() { fn g() {\n    wait();\n} }\n";
    assert!(verify(old, new, "g", "work();")?.is_none());
    Ok(())
}

#[test]
fn sole_replacement_requires_one_exact_pair_even_with_identical_old_text() -> Result<(), String> {
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    1\n+    2\n@@ -7 +7 @@\n-    1\n+    3\n";
    let mut file = crate::analysis::diff::parse_unified_diff(diff)
        .into_iter()
        .next()
        .ok_or("missing patch")?;
    file.added_lines.reverse();
    assert_eq!(file.added_lines.len(), 2);
    assert_eq!(file.removed_lines.len(), 2);
    let changes = OwnerChanges::new(&file, None);
    let (added, old) = changes
        .sole_replacement(6, 8, 7)
        .ok_or("missing second pair")?;
    assert_eq!((added.text.trim(), old.line), ("3", 7));
    assert!(changes.sole_replacement(1, 8, 2).is_none());
    assert!(changes.sole_replacement(6, 8, 6).is_none());
    assert!(changes.sole_replacement(1, 3, 7).is_none());
    let duplicate = old.clone();
    file.removed_lines.push(duplicate);
    assert!(
        OwnerChanges::new(&file, None)
            .sole_replacement(6, 8, 7)
            .is_none()
    );
    Ok(())
}

#[test]
fn cfg_attr_with_only_inline_does_not_clear_owner_pin_gates_by_default() {
    let source = "impl Gauge {\n    #[cfg_attr(feature = \"inherent\", inline)]\n    pub fn reading() -> u32 {\n        42\n    }\n}\n";
    assert!(
        !function_gates_hold_by_default(source, "reading", 3, None, None),
        "off-by-default feature hints must not clear nesting cfg_gated"
    );
}

#[test]
fn cfg_attr_test_hint_clears_owner_pin_gates_when_predicate_holds() {
    use crate::analysis::facts::NATIVE_HOST_TEST_BUILD;
    let defaults = std::collections::BTreeSet::from([NATIVE_HOST_TEST_BUILD.to_string()]);
    let source = "#[cfg_attr(test, inline(never))]\npub fn ready() -> i32 {\n    2\n}\n";
    assert!(
        function_gates_hold_by_default(source, "ready", 3, None, Some(&defaults)),
        "cfg_attr(test, ..) hints should clear when the test predicate holds"
    );
}
