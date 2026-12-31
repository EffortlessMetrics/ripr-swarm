#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::super::OmittedGateSources;
use super::*;

/// One file for every field a declaring file can set.
const FILES: [(&str, &str); 12] = [
    ("src/lib.rs", "mod plain;\n#[cfg(unix)]\nmod gated;\n"),
    (
        "src/a.rs",
        "#[path = \"x/y.rs\"]\nmod moved;\nmod inline { mod inner; }\n",
    ),
    ("src/b.rs", "include!(\"gen/out.rs\");\ninclude!(NAME);\n"),
    ("src/c.rs", "macro_rules! m { () => { mod emitted; }; }\n"),
    (
        "src/d.rs",
        "macro_rules! concat { () => {}; }\ninclude!(concat!(\"a\", \"b\"));\n",
    ),
    (
        "src/e.rs",
        "extern crate other as core;\n#[cfg(unix)]\nuse core::thing;\n",
    ),
    (
        "pkg/src/f.rs",
        "#[cfg(test)]\nmod f3;\n#[cfg(unix)]\nuse crate::real as api;\nmacro_rules! n { () => { mod out; }; }\n",
    ),
    ("src/g.rs", "mod broken {\n"),
    ("src/h.rs", "#[cfg(unix)]\nuse std::fmt::Write as api;\n"),
    ("src/i.rs", "use crate::paths as core;\n"),
    ("src/k.rs", "#[path = \"k\"]\nmod turned { mod within; }\n"),
    ("src/j.rs", "include!(core::concat!(\"a\", \"b\"));\n"),
];

fn scratch(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-module-reading-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    Ok(dir)
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::read_dir(dir)
        .map_err(|error| error.to_string())?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| error.to_string())
        })
        .collect()
}

#[test]
fn a_stored_reading_equals_the_reading_from_source() -> Result<(), String> {
    let dir = scratch("equal")?;
    let stored = RepoModuleReadingCache::at_dir(dir.clone());
    let read = |stored| {
        ModuleDeclarations::read_with(
            FILES.map(|(file, source)| (Path::new(file), source)),
            std::iter::empty(),
            &OmittedGateSources::default(),
            false,
            stored,
        )
    };
    let from_source = read(None);
    let first = read(Some(&stored));
    let kept = entries(&dir)?.len();
    let second = read(Some(&stored));
    let one_by_one = FILES
        .iter()
        .filter(|(file, source)| {
            ModuleDeclarations::read_declaring_file_stored(&stored, Path::new(file), source)
                != ModuleDeclarations::read_declaring_file(Path::new(file), source)
        })
        .count();
    let _ = std::fs::remove_dir_all(&dir);

    // Every stored field is set by some file, so none can be dropped unseen.
    // The files are merged as read, before the whole reading is settled.
    let mut merged = ModuleDeclarations::default();
    for (file, source) in FILES {
        merged.merge_declaring(ModuleDeclarations::read_declaring_file(
            Path::new(file),
            source,
        ));
    }
    assert!(merged.unreadable, "the broken file is read");
    merged.unreadable = false;
    let form = merged
        .to_stored()
        .ok_or("the merged reading has a stored form")?;
    let empty = StoredModuleReading::default();
    assert_ne!(form.gated, empty.gated);
    assert_ne!(form.gated_names, empty.gated_names);
    assert_ne!(form.gated_files, empty.gated_files);
    assert_ne!(form.declared, empty.declared);
    assert_ne!(form.modules, empty.modules);
    assert!(form.macro_scopes.contains(&Some("pkg".to_owned())));
    assert!(form.retargeted && form.unread_include && form.retarget_opaque);
    assert_ne!(form.sysroot_gated, empty.sysroot_gated);
    assert!(form.sysroot_shadowed && form.binds_sysroot && form.qualified_concat_include);
    assert_ne!(form.retarget_targets, empty.retarget_targets);
    assert_ne!(form.retarget_names, empty.retarget_names);
    assert_ne!(form.concat_shadowed, empty.concat_shadowed);
    assert_ne!(form.bare_concat_include, empty.bare_concat_include);

    assert_eq!(first, from_source);
    assert_eq!(second, from_source);
    assert_eq!(one_by_one, 0);
    // The file that does not parse is never stored.
    assert_eq!(kept, FILES.len() - 1);
    Ok(())
}

/// The guard for the saving: a held reading is returned as it is, so the file
/// was not parsed. Another path or text, or a damaged entry, is read again.
#[test]
fn an_unchanged_file_is_served_without_a_parse() -> Result<(), String> {
    let dir = scratch("served")?;
    let stored = RepoModuleReadingCache::at_dir(dir.clone());
    let (file, source) = (Path::new("src/lib.rs"), "mod plain;\n");
    let planted = StoredModuleReading {
        declared: BTreeSet::from(["planted".to_owned()]),
        ..StoredModuleReading::default()
    };
    let key = module_reading_key(file, source).ok_or("a UTF-8 path has a key")?;
    stored.store_new(&key, &planted)?;
    let declared = |file: &str, source: &str| {
        ModuleDeclarations::read_declaring_file_stored(&stored, Path::new(file), source).declared
    };
    let served = declared("src/lib.rs", source);
    let other_path = declared("src/main.rs", source);
    let other_text = declared("src/lib.rs", "mod plain;\nmod more;\n");
    let entry = dir.join(format!("{key}.json"));
    let text = std::fs::read_to_string(&entry).map_err(|error| error.to_string())?;
    let damaged = text.replacen("planted", "changed", 1);
    std::fs::write(&entry, &damaged).map_err(|error| error.to_string())?;
    let after_damage = declared("src/lib.rs", source);
    let _ = std::fs::remove_dir_all(&dir);

    let names = |names: &[&str]| {
        names
            .iter()
            .map(|&name| name.to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(served, names(&["planted"]));
    assert_eq!(other_path, names(&["plain"]));
    assert_eq!(other_text, names(&["more", "plain"]));
    assert_ne!(damaged, text);
    assert_eq!(after_damage, names(&["plain"]));
    Ok(())
}
