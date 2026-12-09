#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::probes_for_repo_file;
use std::path::Path;

#[test]
fn cfg_test_module_probe_shapes_seed_no_repo_probes() -> Result<(), String> {
    // #3284: harness-only control flow inside an inline #[cfg(test)]
    // module must never enter the production subject inventory. The
    // repo path iterates probe_shapes without an owner-role check, so
    // a cfg(test) helper's shapes leak as repo findings.
    let root = std::env::temp_dir().join(format!(
        "ripr-repo-leak-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='repo-leak'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    fn check_price(result: i32, expected: i32) {\n        if result != expected {\n            panic!(\"price mismatch\");\n        }\n    }\n\n    #[test]\n    fn price_at_boundary() {\n        check_price(price(100), 90);\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let index =
        crate::analysis::facts::build_index(&root, &[std::path::PathBuf::from("src/lib.rs")])
            .map_err(|error| error.to_string())?;
    let lib = Path::new("src/lib.rs");
    let probes = probes_for_repo_file(&root, lib, &index);
    let leaked: Vec<_> = probes
        .iter()
        .filter(|probe| probe.expression.contains("result != expected"))
        .collect();
    assert!(
        leaked.is_empty(),
        "cfg(test) helper probe shapes must not seed repo probes: {leaked:?}"
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.expression.contains("amount > 100")),
        "production shapes still seed repo probes"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
