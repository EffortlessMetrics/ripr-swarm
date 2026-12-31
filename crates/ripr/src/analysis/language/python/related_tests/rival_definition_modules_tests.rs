#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Shared backing storage for rival free-function module paths (#20761).

use super::super::owners_tests::extract_owners;
use super::super::*;
use super::{RivalDefinitionIndex, apply_rival_definition_modules, owner_module_paths};
use std::path::Path;
use std::sync::Arc;

#[test]
fn rival_definitions_for_the_same_name_share_one_arc_backing() -> Result<(), String> {
    let source = "def shared_name():\n    return 1\n";
    let mut owners: Vec<PythonOwner> = (0..5)
        .map(|index| {
            extract_owners(Path::new(&format!("pkg/mod_{index}.py")), source)
                .into_iter()
                .find(|owner| owner.name == "shared_name")
                .ok_or_else(|| "expected one free-function owner".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    apply_rival_definition_modules(&mut owners, &[]);
    let shared = owners[0]
        .rival_definition_modules
        .shared()
        .ok_or_else(|| "expected shared rival table".to_string())?;
    for owner in owners.iter().skip(1) {
        let other = owner
            .rival_definition_modules
            .shared()
            .ok_or_else(|| "expected shared rival table".to_string())?;
        assert!(
            Arc::ptr_eq(shared, other),
            "owners with the same name must share the rival-definition table"
        );
    }
    Ok(())
}

#[test]
fn rival_module_paths_filter_the_owner_file_at_read_time() -> Result<(), String> {
    let source = "def quote():\n    return 1\n";
    let files = ["pkg/a.py", "pkg/b.py", "pkg/c.py"];
    let mut owners: Vec<PythonOwner> = files
        .iter()
        .flat_map(|file| {
            extract_owners(Path::new(file), source)
                .into_iter()
                .filter(|owner| owner.name == "quote")
        })
        .collect();
    apply_rival_definition_modules(&mut owners, &[]);
    for file in files {
        let owner = owners
            .iter()
            .find(|owner| owner.file == Path::new(file))
            .ok_or_else(|| format!("missing owner for {file}"))?;
        let expected: Vec<String> = files
            .iter()
            .filter(|other| **other != file)
            .flat_map(|other| owner_module_paths(Path::new(other)))
            .collect();
        let actual: Vec<String> = owner
            .rival_definition_modules
            .iter()
            .map(str::to_string)
            .collect();
        assert_eq!(actual, expected, "rival paths for {file}");
        let with_kind: Vec<String> = owner
            .rival_definition_modules
            .iter_with_kind()
            .map(|(path, _)| path.to_string())
            .collect();
        assert_eq!(with_kind, expected, "rival paths with kind for {file}");
        for path in owner_module_paths(Path::new(file)) {
            assert!(
                !actual.contains(&path),
                "owner path {path} must be excluded for {file}"
            );
        }
    }
    Ok(())
}

#[test]
fn single_file_definition_has_no_rivals() -> Result<(), String> {
    let source = "def lone():\n    pass\n";
    let mut owners = extract_owners(Path::new("pkg/only.py"), source);
    apply_rival_definition_modules(&mut owners, &[]);
    let owner = owners
        .first()
        .ok_or_else(|| "expected one owner".to_string())?;
    assert!(owner.rival_definition_modules.is_empty());
    Ok(())
}

#[test]
fn rival_index_shares_module_path_allocations_per_file() -> Result<(), String> {
    let source = "def alpha():\n    pass\n\ndef beta():\n    pass\n";
    let owners = extract_owners(Path::new("pkg/shared.py"), source);
    let mut index = RivalDefinitionIndex::default();
    index.extend(owners.iter());
    let alpha = index
        .rival_paths_for_file("alpha", Path::new("pkg/shared.py"))
        .ok_or_else(|| "expected alpha paths".to_string())?;
    let beta = index
        .rival_paths_for_file("beta", Path::new("pkg/shared.py"))
        .ok_or_else(|| "expected beta paths".to_string())?;
    assert!(Arc::ptr_eq(&alpha, &beta));
    Ok(())
}

#[test]
fn repeated_apply_shares_frozen_arc_across_owner_slices() -> Result<(), String> {
    let source = "def shared():\n    pass\n";
    let owners: Vec<PythonOwner> = (0..3)
        .map(|index| {
            extract_owners(Path::new(&format!("pkg/mod_{index}.py")), source)
                .into_iter()
                .find(|owner| owner.name == "shared")
                .ok_or_else(|| "expected one owner".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut index = RivalDefinitionIndex::default();
    index.extend(owners.iter());
    let mut first = vec![owners[0].clone()];
    let mut second = vec![owners[1].clone()];
    index.apply(&mut first);
    index.apply(&mut second);
    let first_shared = first[0]
        .rival_definition_modules
        .shared()
        .ok_or_else(|| "expected shared table on first apply".to_string())?;
    let second_shared = second[0]
        .rival_definition_modules
        .shared()
        .ok_or_else(|| "expected shared table on second apply".to_string())?;
    assert!(Arc::ptr_eq(first_shared, second_shared));
    Ok(())
}

#[test]
fn index_apply_matches_legacy_filtering_for_duplicate_module_paths() -> Result<(), String> {
    let source = "def dup():\n    return 0\n";
    let mut owners = extract_owners(Path::new("services/dup.py"), source);
    apply_rival_definition_modules(&mut owners, &[]);
    let mut index = RivalDefinitionIndex::default();
    index.extend(owners.iter());
    let mut replay = owners.clone();
    index.apply(&mut replay);
    for (before, after) in owners.iter().zip(replay.iter()) {
        let before_paths: Vec<String> = before
            .rival_definition_modules
            .iter()
            .map(str::to_string)
            .collect();
        let after_paths: Vec<String> = after
            .rival_definition_modules
            .iter()
            .map(str::to_string)
            .collect();
        assert_eq!(before_paths, after_paths);
    }
    Ok(())
}

#[test]
fn a_method_shares_the_table_unless_a_rival_may_wrap_it() -> Result<(), String> {
    let method = "class Encoder:\n    def encode(self, x):\n        return x\n";
    let plain = "def encode(x):\n    return x\n";
    let wrapper = "def encode(x):\n    return Encoder().encode(x)\n";
    for (api, method_rivals, shares) in [(plain, true, true), (wrapper, false, false)] {
        let mut owners = extract_owners(Path::new("pkg/enc.py"), method);
        owners.extend(extract_owners(Path::new("pkg/api.py"), api));
        owners.extend(extract_owners(Path::new("lib/other.py"), plain));
        apply_rival_definition_modules(&mut owners, &[]);
        let find = |name: &str, file: &str| {
            owners
                .iter()
                .find(|owner| owner.qualified_name == name && owner.file == Path::new(file))
                .map(|owner| &owner.rival_definition_modules)
                .ok_or_else(|| format!("missing {name} in {file}"))
        };
        let encoder = find("Encoder.encode", "pkg/enc.py")?;
        let other = find("encode", "lib/other.py")?;
        assert_eq!(
            encoder.iter().any(|module| module == "pkg.api"),
            method_rivals,
            "{api}"
        );
        assert!(encoder.iter().any(|module| module == "lib.other"), "{api}");
        assert!(other.iter().any(|module| module == "pkg.api"), "{api}");
        let (Some(for_method), Some(for_function)) = (encoder.shared(), other.shared()) else {
            return Err(format!("expected shared tables: {api}"));
        };
        assert_eq!(Arc::ptr_eq(for_method, for_function), shares, "{api}");
    }
    Ok(())
}
