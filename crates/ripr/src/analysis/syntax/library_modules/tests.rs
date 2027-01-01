use super::*;

fn file(source: &str, directory: &str) -> LibraryFile {
    LibraryFile {
        source: source.to_string(),
        directory: PathBuf::from(directory),
        default_directory: PathBuf::from(directory),
    }
}

/// Two libraries can hold the same `lib.rs` text, and an answer names
/// files below its own directory, so the memo keeps them apart (#20592).
#[test]
fn equal_sources_in_two_directories_keep_their_own_paths() {
    let source = "mod parse;\n#[path = \"other.rs\"]\nmod renamed;\n";
    let _scope = run_memo::enter();
    for _ in 0..2 {
        assert_eq!(
            library_module_paths(
                &[file(source, "a/src"), file(source, "b/src")],
                ModuleBuild::ManifestLibrary
            ),
            ["a/src", "b/src"].map(|directory| {
                let directory = Path::new(directory);
                Some(vec![
                    LibraryModulePath::Default(directory.join("parse")),
                    LibraryModulePath::Literal(directory.join("other.rs")),
                ])
            })
        );
    }
}

#[test]
fn a_memo_scope_reads_a_library_file_once() {
    let files = [file("mod parse;\n", "memo-once/src")];
    let _scope = run_memo::enter();
    let first = library_module_paths(&files, ModuleBuild::ManifestLibrary);
    let before = run_memo::memo_stats();
    assert_eq!(
        library_module_paths(&files, ModuleBuild::ManifestLibrary),
        first
    );
    assert!(run_memo::memo_stats().since(before).hits >= 1);
}

#[test]
fn module_routes_use_one_build_across_inline_parents() {
    let files = [file(
        r#"
        #[cfg(test)] mod fixtures { mod pins; #[cfg(not(test))] mod never; }
        #[cfg(not(test))] mod out;
        #[path = "foreign"] mod alias { mod hidden; }
        "#,
        "src",
    )];
    let _scope = run_memo::enter();
    for (build, path) in [
        (ModuleBuild::Production, "src/out"),
        (ModuleBuild::Test, "src/fixtures/pins"),
    ] {
        assert_eq!(
            library_module_paths(&files, build),
            [Some(vec![LibraryModulePath::Default(PathBuf::from(path))])]
        );
    }
}

/// The files of one round are parsed on the workers, and each answer stays
/// with its own file.
#[test]
fn many_library_files_are_parsed_on_the_workers_in_order() {
    let files: Vec<LibraryFile> = (0..12)
        .map(|index| match index {
            5 => file("mod broken {", "src"),
            _ => file(&format!("mod m{index};\n"), "src"),
        })
        .collect();
    let before = FILES_READ_HERE.with(std::cell::Cell::get);
    let paths = library_module_paths(&files, ModuleBuild::ManifestLibrary);
    assert_eq!(FILES_READ_HERE.with(std::cell::Cell::get), before);
    for (index, paths) in paths.iter().enumerate() {
        let expected = (index != 5).then(|| {
            vec![LibraryModulePath::Default(PathBuf::from(format!(
                "src/m{index}"
            )))]
        });
        assert_eq!(*paths, expected);
    }
}

#[test]
fn only_the_test_root_can_replace_the_harness() {
    let _scope = run_memo::enter();
    let paths = [Some(vec![LibraryModulePath::Default(PathBuf::from(
        "src/fixtures",
    ))])];
    for (header, runs) in [
        ("#![no_main]", false),
        ("#![ /* entry */ no_main ]", false),
        ("#![doc = \"[reference]\"]\n#![no_main]", false),
        ("#![cfg_attr(test, no_main)]", false),
        ("#![cfg_attr(all(), cfg_attr(test, no_main))]", false),
        ("#![cfg_attr(not(test), no_main)]", true),
        ("#![doc = \"no_main\"]", true),
    ] {
        let files = [file(&format!("{header}\nmod fixtures;"), "src")];
        assert_eq!(library_module_paths(&files, ModuleBuild::Production), paths);
        assert_eq!(library_module_paths(&files, ModuleBuild::Test), paths);
        assert_eq!(
            library_module_paths(&files, ModuleBuild::TestRoot),
            if runs { paths.clone() } else { [None] },
            "{header}"
        );
    }
}
