//! #16523: import-path affinity for an owner inside an impl needs the line
//! that spells `::name` to name the owner's type or trait. A bare `::new`
//! says nothing about whose constructor a test reaches.

use super::*;

const TYPES: &str = "pub struct Alpha(pub i32);\n\
    impl Alpha { pub fn new(seed: i32) -> Self { if seed > 3 { Alpha(seed) } else { Alpha(0) } } }\n\
    pub struct Beta(pub i32);\n\
    impl Beta { pub fn new(seed: i32) -> Self { Beta(seed) } }\n\
    pub trait Build { fn build(seed: i32) -> Self; }\n\
    impl Build for Alpha { fn build(seed: i32) -> Self { if seed > 3 { Alpha(seed) } else { Alpha(1) } } }\n";

const FREE: &str = "pub fn widen(seed: i32) -> i32 { if seed > 3 { seed + 1 } else { seed } }\n";

fn fixture() -> Result<FixtureIndex, String> {
    index_from_files(&[
        (PathBuf::from("src/types.rs"), TYPES),
        (PathBuf::from("src/free.rs"), FREE),
        (
            PathBuf::from("tests/paths.rs"),
            "#[test] fn other_type() { let made = Beta::new(4); assert_eq!(made.0, 4); }\n\
             #[test] fn function_value() { let make = Alpha::new; assert_eq!(1, 1); }\n\
             #[test] fn turbofish() { let make = crate::types::Alpha::<>::new; assert_eq!(1, 1); }\n\
             #[test] fn through_trait() { let make = <Alpha as Build>::build; assert_eq!(1, 1); }\n\
             #[test] fn trait_path() { let make = Build::build; assert_eq!(1, 1); }\n\
             #[test] fn other_build() { let make = Gamma::build; assert_eq!(1, 1); }\n\
             #[test] fn free_path() { let grow = crate::free::widen; assert_eq!(1, 1); }\n\
             #[test] fn inline_use() { use crate::types::new; assert_eq!(1, 1); }\n",
        ),
    ])
}

/// Tests related to the first seam whose owner is `owner_id`, by
/// import-path affinity only.
fn import_related(
    index: &FixtureIndex,
    file: &str,
    owner_id_suffix: &str,
) -> Result<Vec<String>, String> {
    let context = CompactGripContext::new(index);
    let seams = inventory_seams_from_index(&[PathBuf::from(file)], index);
    let seam = seams
        .iter()
        .find(|seam| {
            context
                .owner_function(seam.file(), seam.display_line())
                .is_some_and(|owner| owner.id.0.ends_with(owner_id_suffix))
        })
        .ok_or_else(|| format!("no seam owned by {owner_id_suffix} in {file}"))?;
    let mut names = find_related_tests_with_context(seam, &context)
        .into_iter()
        .filter(|(_, reason)| *reason == RelationReason::ImportPathAffinity)
        .map(|(related, _)| related.test.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    Ok(names)
}

#[test]
fn an_inherent_owner_relates_only_to_paths_through_its_type() -> Result<(), String> {
    let index = fixture()?;
    let related = import_related(&index, "src/types.rs", "impl Alpha::new")?;
    // `other_type` spells `Beta::new` and `inline_use` only a `use` line:
    // neither names `Alpha`. Both related before #16523.
    assert_eq!(related, ["function_value", "turbofish"]);
    Ok(())
}

#[test]
fn a_trait_impl_owner_relates_through_its_type_or_its_trait() -> Result<(), String> {
    let index = fixture()?;
    let related = import_related(&index, "src/types.rs", "impl Build for Alpha::build")?;
    assert_eq!(related, ["through_trait", "trait_path"]);
    Ok(())
}

#[test]
fn a_free_owner_keeps_the_module_path_rule() -> Result<(), String> {
    let index = fixture()?;
    let related = import_related(&index, "src/free.rs", "::widen")?;
    assert_eq!(related, ["free_path"]);
    Ok(())
}

#[test]
fn self_names_the_owner_type_only_in_the_owner_file() -> Result<(), String> {
    let inline = "pub struct Alpha(pub i32);\n\
        impl Alpha { pub fn new(seed: i32) -> Self { if seed > 3 { Alpha(seed) } else { Alpha(0) } } }\n\
        #[cfg(test)] mod tests {\n\
        #[test] fn through_self() { let make = Self::new; assert_eq!(1, 1); }\n\
        }\n";
    let index = index_from_files(&[
        (PathBuf::from("src/types.rs"), inline),
        (
            PathBuf::from("tests/elsewhere.rs"),
            "#[test] fn foreign_self() { let make = Self::new; assert_eq!(1, 1); }\n",
        ),
    ])?;
    let related = import_related(&index, "src/types.rs", "impl Alpha::new")?;
    assert_eq!(related, ["through_self"]);
    Ok(())
}
