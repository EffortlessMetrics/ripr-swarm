//! Archive inventory acceptance for committed and publish-stage packages
//! (#15204): every ordinary entry is its committed blob or, under the stripped
//! source root, exactly the publish-stage transform of it; a dirty product Cargo VCS
//! record requires the marker naming the admitted commit. Companion archives
//! outside that root require committed ordinary bytes and no stage marker.
use super::{
    ArchiveRules, archive_inventory, extract_archive, install_args, owned_cargo_config,
    package_args, packaged_packages_in, qualified_command, qualified_command_with_environment,
    revalidate_extracted_files,
};
use crate::publish_stage::{PUBLISH_STAGE_MARKER, publish_transform, stage_workspace};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const OTHER_SHA: &str = "89abcdef0123456789abcdef0123456789abcdef";
const MANIFEST: &str = "[package]\nname = \"ripr\"\nversion = \"0.11.0\"\nedition = \"2024\"\n";
const LIB: &str = "pub fn keep() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {\n        assert_eq!(super::keep(), 1);\n    }\n}\n";
const PLAIN: &str = "pub fn plain() {}\n";
const BUILD: &str = "fn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n";
const README: &str = "readme\n";

fn committed() -> BTreeMap<String, Vec<u8>> {
    [
        ("crates/ripr/Cargo.toml", MANIFEST),
        ("crates/ripr/src/lib.rs", LIB),
        ("crates/ripr/src/plain.rs", PLAIN),
        ("crates/ripr/build.rs", BUILD),
        ("crates/ripr/README.md", README),
    ]
    .into_iter()
    .map(|(path, body)| (path.to_string(), body.as_bytes().to_vec()))
    .collect()
}

fn rules(blobs: &BTreeMap<String, Vec<u8>>) -> ArchiveRules<'_> {
    ArchiveRules {
        package_name: "ripr",
        version: "0.11.0",
        source_sha: SHA,
        package_prefix: "crates/ripr/",
        blobs,
    }
}

fn stripped(source: &str) -> Result<String, String> {
    let stripped = publish_transform(source)?;
    if !stripped.changed() {
        return Err("fixture strip removed nothing".to_string());
    }
    Ok(stripped.text)
}

fn vcs(dirty: Option<serde_json::Value>) -> String {
    let mut git = serde_json::json!({ "sha1": SHA });
    if let (Some(object), Some(dirty)) = (git.as_object_mut(), dirty) {
        object.insert("dirty".to_string(), dirty);
    }
    serde_json::json!({ "git": git, "path_in_vcs": "crates/ripr" }).to_string()
}

/// The entries `cargo package` writes for a publish stage of [`SHA`].
fn staged_entries() -> Result<BTreeMap<String, String>, String> {
    Ok([
        ("Cargo.toml", MANIFEST.to_string()),
        ("Cargo.toml.orig", MANIFEST.to_string()),
        ("Cargo.lock", "version = 4\n".to_string()),
        (
            ".cargo_vcs_info.json",
            vcs(Some(serde_json::Value::Bool(true))),
        ),
        (PUBLISH_STAGE_MARKER, format!("{SHA}\n")),
        ("src/lib.rs", stripped(LIB)?),
        ("src/plain.rs", PLAIN.to_string()),
        ("build.rs", BUILD.to_string()),
        ("README.md", README.to_string()),
    ]
    .into_iter()
    .map(|(path, body)| (path.to_string(), body))
    .collect())
}

/// The entries of a committed (unstaged) package of [`SHA`].
fn committed_entries() -> Result<BTreeMap<String, String>, String> {
    let mut entries = staged_entries()?;
    entries.remove(PUBLISH_STAGE_MARKER);
    entries.insert("src/lib.rs".to_string(), LIB.to_string());
    entries.insert(".cargo_vcs_info.json".to_string(), vcs(None));
    Ok(entries)
}

fn crate_bytes(entries: &BTreeMap<String, String>) -> Result<Vec<u8>, String> {
    crate_bytes_for(entries, "ripr")
}

fn crate_bytes_for(
    entries: &BTreeMap<String, String>,
    package_name: &str,
) -> Result<Vec<u8>, String> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut builder = tar::Builder::new(encoder);
    for (path, body) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        builder
            .append_data(
                &mut header,
                format!("{package_name}-0.11.0/{path}"),
                body.as_bytes(),
            )
            .map_err(|error| format!("fixture archive entry: {error}"))?;
    }
    builder
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .map_err(|error| format!("fixture archive: {error}"))
}

fn inventory_of(entries: &BTreeMap<String, String>) -> Result<Vec<String>, String> {
    let blobs = committed();
    archive_inventory(&crate_bytes(entries)?, &rules(&blobs))
        .map(|inventory| inventory.into_keys().collect())
}

fn refused(entries: &BTreeMap<String, String>, expected: &str) -> Result<(), String> {
    match inventory_of(entries) {
        Ok(paths) => Err(format!(
            "archive was accepted, expected `{expected}`: {paths:?}"
        )),
        Err(error) if error.contains(expected) => Ok(()),
        Err(error) => Err(format!("expected `{expected}`, got: {error}")),
    }
}

#[test]
fn a_publish_stage_archive_of_the_admitted_commit_is_accepted() -> Result<(), String> {
    let paths = inventory_of(&staged_entries()?)?;
    if !paths.iter().any(|path| path == PUBLISH_STAGE_MARKER) || paths.len() != 9 {
        return Err(format!("unexpected inventory: {paths:?}"));
    }
    Ok(())
}

#[test]
fn a_committed_archive_without_stage_is_still_accepted() -> Result<(), String> {
    inventory_of(&committed_entries()?)?;
    let mut clean = committed_entries()?;
    clean.insert(
        ".cargo_vcs_info.json".to_string(),
        vcs(Some(serde_json::Value::Bool(false))),
    );
    inventory_of(&clean).map(|_| ())
}

#[test]
fn a_companion_archive_accepts_workspace_dirty_only_with_committed_bytes() -> Result<(), String> {
    let manifest = MANIFEST.replace("name = \"ripr\"", "name = \"ripr-contract\"");
    let mut blobs = BTreeMap::new();
    blobs.insert(
        "crates/ripr-contract/Cargo.toml".to_string(),
        manifest.as_bytes().to_vec(),
    );
    blobs.insert(
        "crates/ripr-contract/src/lib.rs".to_string(),
        LIB.as_bytes().to_vec(),
    );
    let rules = ArchiveRules {
        package_name: "ripr-contract",
        version: "0.11.0",
        source_sha: SHA,
        package_prefix: "crates/ripr-contract/",
        blobs: &blobs,
    };
    let mut entries = BTreeMap::from([
        ("Cargo.toml".to_string(), manifest.clone()),
        ("Cargo.toml.orig".to_string(), manifest),
        ("Cargo.lock".to_string(), "version = 4\n".to_string()),
        ("src/lib.rs".to_string(), LIB.to_string()),
    ]);
    for dirty in [false, true] {
        entries.insert(
            ".cargo_vcs_info.json".to_string(),
            serde_json::json!({
                "git": { "sha1": SHA, "dirty": dirty },
                "path_in_vcs": "crates/ripr-contract",
            })
            .to_string(),
        );
        archive_inventory(&crate_bytes_for(&entries, "ripr-contract")?, &rules)?;
    }
    entries.insert(PUBLISH_STAGE_MARKER.to_string(), format!("{SHA}\n"));
    match archive_inventory(&crate_bytes_for(&entries, "ripr-contract")?, &rules) {
        Err(error) if error.contains("foreign publish-stage evidence") => {}
        result => {
            return Err(format!(
                "companion marker was accepted: {:?}",
                result.map(|i| i.len())
            ));
        }
    }
    entries.remove(PUBLISH_STAGE_MARKER);
    for changed in [stripped(LIB)?, format!("{LIB}pub fn injected() {{}}\n")] {
        entries.insert("src/lib.rs".to_string(), changed);
        match archive_inventory(&crate_bytes_for(&entries, "ripr-contract")?, &rules) {
            Err(error) if error.contains("not the committed source blob: src/lib.rs") => {}
            result => {
                return Err(format!(
                    "changed companion source was accepted: {:?}",
                    result.map(|i| i.len())
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_hand_edited_stripped_source_file_is_refused_with_marker_and_record_intact()
-> Result<(), String> {
    let mut entries = staged_entries()?;
    let edited = format!("{}pub fn injected() {{}}\n", stripped(LIB)?);
    entries.insert("src/lib.rs".to_string(), edited);
    refused(
        &entries,
        "packaged ordinary entry is not the committed source blob: src/lib.rs",
    )
}

#[test]
fn an_edited_or_extra_non_source_entry_is_refused() -> Result<(), String> {
    let mut edited = staged_entries()?;
    edited.insert("README.md".to_string(), "changed\n".to_string());
    refused(
        &edited,
        "packaged ordinary entry is not the committed source blob: README.md",
    )?;
    let mut extra = staged_entries()?;
    extra.insert("src/extra.rs".to_string(), PLAIN.to_string());
    refused(
        &extra,
        "packaged ordinary entry is not the committed source blob: src/extra.rs",
    )
}

#[test]
fn the_strip_is_accepted_only_under_the_stripped_source_root() -> Result<(), String> {
    // build.rs parses and strips like any source file, but the publish stage
    // never strips it, so a stripped build.rs is not an approved transform.
    let mut entries = staged_entries()?;
    entries.insert("build.rs".to_string(), stripped(BUILD)?);
    refused(
        &entries,
        "packaged ordinary entry is not the committed source blob: build.rs",
    )
}

#[test]
fn a_marker_naming_another_commit_is_refused() -> Result<(), String> {
    for marker in [format!("{OTHER_SHA}\n"), SHA.to_string(), String::new()] {
        let mut entries = staged_entries()?;
        entries.insert(PUBLISH_STAGE_MARKER.to_string(), marker);
        refused(
            &entries,
            "publish-stage marker does not name the admitted commit",
        )?;
    }
    Ok(())
}

#[test]
fn stage_evidence_is_accepted_only_all_together() -> Result<(), String> {
    let expected = "produced archive is not a committed or publish-stage package";
    // Dirty record without the marker.
    let mut no_marker = staged_entries()?;
    no_marker.remove(PUBLISH_STAGE_MARKER);
    refused(&no_marker, expected)?;
    // Dirty record and marker, nothing stripped.
    let mut no_strip = staged_entries()?;
    no_strip.insert("src/lib.rs".to_string(), LIB.to_string());
    refused(&no_strip, expected)?;
    // Marker and strip with a clean record.
    let mut clean_record = staged_entries()?;
    clean_record.insert(".cargo_vcs_info.json".to_string(), vcs(None));
    refused(&clean_record, expected)?;
    // A strip with neither marker nor dirty record.
    let mut bare_strip = committed_entries()?;
    bare_strip.insert("src/lib.rs".to_string(), stripped(LIB)?);
    refused(&bare_strip, expected)?;
    // Dirty with no stage at all.
    let mut dirty = committed_entries()?;
    dirty.insert(
        ".cargo_vcs_info.json".to_string(),
        vcs(Some(serde_json::Value::Bool(true))),
    );
    refused(&dirty, expected)?;
    // A non-boolean dirty field.
    let mut odd = staged_entries()?;
    odd.insert(
        ".cargo_vcs_info.json".to_string(),
        vcs(Some(serde_json::json!("true"))),
    );
    refused(
        &odd,
        "produced Cargo VCS identity differs from admitted source",
    )
}

#[test]
fn a_staged_archive_with_strippable_source_left_unstripped_is_refused() -> Result<(), String> {
    let mut entries = staged_entries()?;
    // Another strippable committed file, packaged unstripped beside the
    // stripped lib.rs: the stage strips every such file, so this is refused.
    entries.insert("src/more.rs".to_string(), LIB.to_string());
    let mut blobs = committed();
    blobs.insert(
        "crates/ripr/src/more.rs".to_string(),
        LIB.as_bytes().to_vec(),
    );
    match archive_inventory(&crate_bytes(&entries)?, &rules(&blobs)) {
        Err(error) if error.contains("unstripped strippable entries=1") => Ok(()),
        other => Err(format!(
            "expected refusal, got {:?}",
            other.map(|i| i.len())
        )),
    }
}

#[test]
fn only_a_staged_package_is_allowed_dirty_and_path_dependencies_are_packaged() -> Result<(), String>
{
    let manifest = "[package]\nname = \"ripr\"\nversion = \"0.11.0\"\n\n[dependencies]\nripr-contract = { path = \"../ripr-contract\", version = \"=0.11.0\" }\nserde = \"1\"\n\n[target.'cfg(unix)'.build-dependencies]\nhelper = { package = \"ripr-helper\", path = \"../helper\", version = \"=0.11.0\" }\n\n[dev-dependencies]\nfixture = { path = \"../fixture\" }\n";
    let mut blobs = BTreeMap::new();
    for (path, body) in [
        ("crates/ripr/Cargo.toml", manifest),
        (
            "crates/ripr-contract/Cargo.toml",
            "[package]\nname = \"ripr-contract\"\nversion = \"0.11.0\"\n",
        ),
        (
            "crates/helper/Cargo.toml",
            "[package]\nname = \"ripr-helper\"\nversion = \"0.11.0\"\n",
        ),
    ] {
        blobs.insert(path.to_string(), body.as_bytes().to_vec());
    }
    let specs = packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0")?;
    let packages = specs
        .iter()
        .map(|package| package.name.clone())
        .collect::<Vec<_>>();
    if packages != ["ripr", "ripr-contract", "ripr-helper"] {
        return Err(format!("unexpected packaged packages: {packages:?}"));
    }
    let path = Path::new("x");
    let staged = package_args(path, path, path, true, &packages, None);
    let checkout = package_args(path, path, path, false, &packages, Some(2));
    if !staged.iter().any(|arg| arg == "--allow-dirty")
        || staged.iter().any(|arg| arg == "--jobs")
        || checkout.iter().any(|arg| arg == "--allow-dirty")
        || !checkout.iter().any(|arg| arg == "--locked")
        || !checkout.windows(2).any(|pair| pair == ["--jobs", "2"])
    {
        return Err(format!("unexpected arguments: {staged:?} / {checkout:?}"));
    }
    Ok(())
}

#[test]
fn package_paths_preserve_other_operands_and_unsupported_manifest_spellings() {
    let config = r"\\?\C:\owner dir\package-config.toml";
    let target = r"\\?\C:\owner dir\package-target";
    let drive = 'C';
    let ordinary_manifest = format!(r"{drive}:\stage dir\Cargo.toml");
    for manifest in [
        ordinary_manifest.as_str(),
        r"\\?\UNC\server\share\Cargo.toml",
        r"\\.\C:\stage dir\Cargo.toml",
        r"\\?\C:\stage dir\..\Cargo.toml",
        r"\\?\C:\NUL\Cargo.toml",
    ] {
        for staged in [false, true] {
            let args = package_args(
                Path::new(config),
                Path::new(manifest),
                Path::new(target),
                staged,
                &["ripr".to_string()],
                None,
            );
            assert_eq!(
                &args[..8],
                [
                    "--config",
                    config,
                    "package",
                    "--locked",
                    "--manifest-path",
                    manifest,
                    "--target-dir",
                    target,
                ]
            );
        }
    }
}

#[test]
fn packaged_package_specs_require_exact_committed_path_dependencies() -> Result<(), String> {
    let workspace = "[workspace.package]\nversion = \"0.11.0\"\n";
    let product = "[package]\nname = \"ripr\"\nversion.workspace = true\n\n[dependencies]\nripr-contract = { path = \"../ripr-contract\", version = \"=0.11.0\" }\nrenamed-helper = { package = \"ripr-helper\", path = \"../helper\", version = \"=0.11.0\" }\n\n[dev-dependencies]\nfixture = { path = \"../fixture\" }\n";
    let contract = "[package]\nname = \"ripr-contract\"\nversion.workspace = true\n";
    let helper = "[package]\nname = \"ripr-helper\"\nversion = \"0.11.0\"\n";
    let mut blobs = BTreeMap::new();
    for (path, body) in [
        ("Cargo.toml", workspace),
        ("crates/ripr/Cargo.toml", product),
        ("crates/ripr-contract/Cargo.toml", contract),
        ("crates/helper/Cargo.toml", helper),
    ] {
        blobs.insert(path.to_string(), body.as_bytes().to_vec());
    }
    let packages = packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0")?;
    let actual = packages
        .iter()
        .map(|package| {
            (
                package.name.as_str(),
                package.prefix.as_str(),
                package.version.as_str(),
            )
        })
        .collect::<Vec<_>>();
    let expected = vec![
        ("ripr", "crates/ripr/", "0.11.0"),
        ("ripr-contract", "crates/ripr-contract/", "0.11.0"),
        ("ripr-helper", "crates/helper/", "0.11.0"),
    ];
    if actual != expected {
        return Err(format!("unexpected package specs: {actual:?}"));
    }

    let loose = product.replacen("version = \"=0.11.0\"", "version = \"0.11.0\"", 1);
    if loose == product {
        return Err("loose-requirement fixture setup did not change the manifest".to_string());
    }
    blobs.insert(
        "crates/ripr/Cargo.toml".to_string(),
        loose.as_bytes().to_vec(),
    );
    match packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0") {
        Err(error) if error.contains("requirement is not exact") => {}
        result => return Err(format!("loose requirement was accepted: {result:?}")),
    }

    let wrong_product = product.replacen("version = \"=0.11.0\"", "version = \"=0.10.0\"", 1);
    let wrong_contract = contract.replace("version.workspace = true", "version = \"0.10.0\"");
    if wrong_product == product || wrong_contract == contract {
        return Err("wrong-version fixture setup did not change the package pair".to_string());
    }
    blobs.insert(
        "crates/ripr/Cargo.toml".to_string(),
        wrong_product.as_bytes().to_vec(),
    );
    blobs.insert(
        "crates/ripr-contract/Cargo.toml".to_string(),
        wrong_contract.as_bytes().to_vec(),
    );
    match packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0") {
        Err(error) if error.contains("version is not the exact release version") => {}
        result => return Err(format!("wrong release version was accepted: {result:?}")),
    }
    blobs.insert(
        "crates/ripr-contract/Cargo.toml".to_string(),
        contract.as_bytes().to_vec(),
    );

    // A direct product version does not authorize a different inherited
    // companion version from the committed workspace manifest.
    let direct_product = product.replace("version.workspace = true", "version = \"0.11.0\"");
    let wrong_workspace = workspace.replace("0.11.0", "0.10.0");
    if direct_product == product || wrong_workspace == workspace {
        return Err("inherited-version fixture setup did not change the manifests".to_string());
    }
    blobs.insert("Cargo.toml".to_string(), wrong_workspace.into_bytes());
    blobs.insert(
        "crates/ripr/Cargo.toml".to_string(),
        direct_product.into_bytes(),
    );
    match packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0") {
        Err(error) if error.contains("version is not the exact release version") => {}
        result => {
            return Err(format!(
                "wrong inherited release version was accepted: {result:?}"
            ));
        }
    }
    blobs.insert("Cargo.toml".to_string(), workspace.as_bytes().to_vec());

    let escaped = product.replace("../ripr-contract", "../../../outside");
    if escaped == product {
        return Err("escaping-path fixture setup did not change the manifest".to_string());
    }
    blobs.insert(
        "crates/ripr/Cargo.toml".to_string(),
        escaped.as_bytes().to_vec(),
    );
    match packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0") {
        Err(error) if error.contains("path escapes the workspace") => {}
        result => return Err(format!("escaping dependency path was accepted: {result:?}")),
    }
    Ok(())
}

/// Real Cargo output from a real publish stage passes the inventory, so the
/// rules above describe what `cargo package` actually writes.
#[test]
fn a_real_multi_package_publish_stage_archive_passes_the_inventory() -> Result<(), String> {
    let root = std::env::current_dir()
        .map_err(|error| error.to_string())?
        .join("target")
        .join(format!("inventory-stage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let result = real_stage_archive(&root);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn real_stage_archive(root: &Path) -> Result<(), String> {
    let io = |error: std::io::Error| error.to_string();
    let workspace = root.join("workspace");
    let ripr_manifest = format!(
        "[package]\nname = \"ripr\"\nversion = \"0.11.0\"\nedition = \"2024\"\nlicense = \"MIT\"\ndescription = \"fixture\"\ninclude = [\"/src/**/*.rs\", \"/Cargo.toml\", \"/{PUBLISH_STAGE_MARKER}\"]\n\n[dependencies]\nripr-contract = {{ path = \"../ripr-contract\", version = \"=0.11.0\" }}\n"
    );
    let install_lib = "pub fn keep() -> u8 {\n    ripr_contract::plain()\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {\n        assert_eq!(super::keep(), 1);\n    }\n}\n";
    let contract_lib = "pub fn plain() -> u8 {\n    1\n}\n";
    let files = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/ripr\", \"crates/ripr-contract\"]\nresolver = \"2\"\n".to_string(),
        ),
        ("crates/ripr/Cargo.toml", ripr_manifest),
        ("crates/ripr/src/lib.rs", install_lib.to_string()),
        ("crates/ripr/src/plain.rs", PLAIN.to_string()),
        (
            "crates/ripr/src/main.rs",
            // One line, so the publish stage leaves this file as committed.
            "fn main() { println!(\"{}\", ripr::keep()); }\n".to_string(),
        ),
        (
            "crates/ripr-contract/Cargo.toml",
            "[package]\nname = \"ripr-contract\"\nversion = \"0.11.0\"\nedition = \"2024\"\nlicense = \"MIT\"\ndescription = \"fixture\"\n".to_string(),
        ),
        ("crates/ripr-contract/src/lib.rs", contract_lib.to_string()),
    ];
    for (path, body) in &files {
        let file = workspace.join(path);
        std::fs::create_dir_all(file.parent().ok_or("fixture parent")?).map_err(io)?;
        std::fs::write(&file, body).map_err(io)?;
    }
    let run = |program: &str, args: &[&str], cwd: &Path| {
        let args = args
            .iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>();
        qualified_command(
            Path::new(program),
            &args,
            cwd,
            Duration::from_mins(5),
            "inventory fixture",
        )
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    run("cargo", &["generate-lockfile", "--offline"], &workspace)?;
    run("git", &["init", "-q"], &workspace)?;
    run("git", &["add", "-A"], &workspace)?;
    run(
        "git",
        &[
            "-c",
            "user.name=inventory-test",
            "-c",
            "user.email=inventory-test@example.invalid",
            "commit",
            "-q",
            "-m",
            "fixture",
        ],
        &workspace,
    )?;
    let sha = run("git", &["rev-parse", "HEAD"], &workspace)?;
    let stage = root.join("stage");
    let report = stage_workspace(&workspace, &stage)?;
    if report.commit != sha || report.stripped_files != 1 {
        return Err(format!("unexpected stage report: {report:?}"));
    }
    let target = root.join("target");
    // The producer's own argument and package derivation, so a missing
    // `--allow-dirty` or path dependency shows up here as a Cargo refusal.
    let mut blobs = BTreeMap::new();
    for (path, body) in &files {
        blobs.insert((*path).to_string(), body.as_bytes().to_vec());
    }
    let specs = packaged_packages_in(&blobs, "crates/ripr/", "ripr", "0.11.0")?;
    let packages = specs
        .iter()
        .map(|package| package.name.clone())
        .collect::<Vec<_>>();
    if packages != ["ripr", "ripr-contract"] {
        return Err(format!("unexpected packaged packages: {packages:?}"));
    }
    let config = owned_cargo_config(root, "package", &target, None, &BTreeMap::new())?;
    // The admitted producer starts with a canonical owned root. Preserve the
    // config and target operands even when the staged manifest spelling changes.
    let config_arg = config.canonicalize().map_err(io)?;
    let manifest = stage.join("Cargo.toml").canonicalize().map_err(io)?;
    let target_arg = target.canonicalize().map_err(io)?;
    let args = package_args(&config_arg, &manifest, &target_arg, true, &packages, None);
    assert_eq!(args[1], config_arg.to_string_lossy());
    assert_eq!(args[7], target_arg.to_string_lossy());
    let checkout = package_args(&config_arg, &manifest, &target_arg, false, &packages, None);
    assert_eq!(checkout[5], manifest.to_string_lossy());
    qualified_command(
        Path::new("cargo"),
        &args,
        &stage,
        Duration::from_mins(5),
        "inventory fixture package",
    )?;
    let bytes = std::fs::read(target.join("package/ripr-0.11.0.crate")).map_err(io)?;
    let rules = ArchiveRules {
        package_name: "ripr",
        version: "0.11.0",
        source_sha: &sha,
        package_prefix: "crates/ripr/",
        blobs: &blobs,
    };
    let inventory = archive_inventory(&bytes, &rules)?;
    let lib = inventory
        .get("src/lib.rs")
        .ok_or("real archive lacks src/lib.rs")?;
    if lib.bytes != stripped(install_lib)?.as_bytes()
        || !inventory.contains_key(PUBLISH_STAGE_MARKER)
    {
        return Err("real archive is not the stripped publish stage".to_string());
    }

    let contract_bytes =
        std::fs::read(target.join("package/ripr-contract-0.11.0.crate")).map_err(io)?;
    let contract_rules = ArchiveRules {
        package_name: "ripr-contract",
        version: "0.11.0",
        source_sha: &sha,
        package_prefix: "crates/ripr-contract/",
        blobs: &blobs,
    };
    let contract_inventory = archive_inventory(&contract_bytes, &contract_rules)?;
    if contract_inventory
        .get("src/lib.rs")
        .is_none_or(|file| file.bytes != contract_lib.as_bytes())
    {
        return Err("contract archive is not the committed contract source".to_string());
    }

    let package_boundary = root.join("target/package");
    std::fs::create_dir_all(&package_boundary).map_err(io)?;
    let dependency_base = package_boundary.join("dependencies");
    std::fs::create_dir(&dependency_base).map_err(io)?;
    let product_extracted = extract_archive(&package_boundary.join("extracted"), &inventory)?;
    let contract_extracted = extract_archive(
        &dependency_base.join("ripr-contract-0.11.0"),
        &contract_inventory,
    )?;

    // Discriminating control: the pre-repair shape has no patch table, so the
    // exact same offline install cannot resolve the unpublished contract. Give
    // Cargo an empty home so a cached registry copy cannot weaken the control.
    let cargo_home = root.join("isolated-cargo-home");
    std::fs::create_dir(&cargo_home).map_err(io)?;
    let cargo_home = cargo_home
        .to_str()
        .ok_or_else(|| "isolated Cargo home is not UTF-8".to_string())?;
    let isolated_cargo = [("CARGO_HOME", cargo_home)];
    let no_patch_target = root.join("no-patch-target");
    let no_patch_config = owned_cargo_config(
        root,
        "no-patch-install",
        &no_patch_target,
        None,
        &BTreeMap::new(),
    )?;
    let no_patch_args = install_args(
        &no_patch_config,
        &product_extracted,
        &root.join("no-patch-root"),
        &no_patch_target,
        None,
    );
    match qualified_command_with_environment(
        Path::new("cargo"),
        &no_patch_args,
        &product_extracted,
        Duration::from_mins(2),
        "unpatched packaged install control",
        &isolated_cargo,
    ) {
        Err(error) if error.contains("no matching package named `ripr-contract` found") => {}
        result => {
            return Err(format!(
                "unpatched install did not fail on the missing contract: {:?}",
                result.map(|output| output.stdout.len())
            ));
        }
    }

    let mut patches = BTreeMap::new();
    patches.insert("ripr-contract".to_string(), contract_extracted.clone());
    let install_root = root.join("installed");
    let install_target = root.join("install-target");
    let install_config = owned_cargo_config(root, "install", &install_target, None, &patches)?;
    let args = install_args(
        &install_config,
        &product_extracted,
        &install_root,
        &install_target,
        None,
    );
    qualified_command_with_environment(
        Path::new("cargo"),
        &args,
        &product_extracted,
        Duration::from_mins(5),
        "patched packaged pair install",
        &isolated_cargo,
    )?;
    revalidate_extracted_files(&product_extracted, &inventory)?;
    revalidate_extracted_files(&contract_extracted, &contract_inventory)?;

    let binary = install_root
        .join("bin")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX));
    let output = qualified_command(
        &binary,
        &[],
        &product_extracted,
        Duration::from_secs(30),
        "installed packaged pair executable",
    )?;
    if output.stdout != b"1\n" {
        return Err(format!(
            "installed pair executable produced wrong output: {:?}",
            String::from_utf8_lossy(&output.stdout)
        ));
    }

    // A configured intermediate directory can override --target-dir. The
    // owned --config must override that inherited environment and retain
    // both compiler outputs and useful execution inside this second target.
    let inherited_target = root.join("inherited-install-target");
    let inherited_root = root.join("inherited-installed");
    let inherited_config =
        owned_cargo_config(root, "inherited-install", &inherited_target, None, &patches)?;
    let foreign_build = root.join("foreign-build-directory");
    let foreign_build_text = foreign_build
        .to_str()
        .ok_or_else(|| "foreign build control path is not UTF-8".to_string())?;
    let inherited_args = install_args(
        &inherited_config,
        &product_extracted,
        &inherited_root,
        &inherited_target,
        None,
    );
    let inherited = qualified_command_with_environment(
        Path::new("cargo"),
        &inherited_args,
        &product_extracted,
        Duration::from_mins(5),
        "packaged pair install with inherited build directory",
        &[
            ("CARGO_HOME", cargo_home),
            ("CARGO_BUILD_BUILD_DIR", foreign_build_text),
        ],
    )?;
    assert!(
        !foreign_build.exists(),
        "inherited build directory was used"
    );
    let inherited_target = inherited_target.canonicalize().map_err(io)?;
    let mut compiler_artifacts = 0;
    for line in inherited.stdout.split(|byte| *byte == b'\n') {
        let Ok(artifact) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if artifact["reason"] != "compiler-artifact" {
            continue;
        }
        compiler_artifacts += 1;
        let filenames = artifact["filenames"]
            .as_array()
            .ok_or_else(|| "compiler artifact has no filenames".to_string())?;
        assert!(!filenames.is_empty(), "empty compiler output evidence");
        for filename in filenames {
            let filename = filename
                .as_str()
                .ok_or_else(|| "compiler filename is not a path".to_string())?;
            assert!(
                Path::new(filename)
                    .canonicalize()
                    .map_err(io)?
                    .starts_with(&inherited_target),
                "compiler artifact escaped the owned target: {filename}"
            );
        }
    }
    assert!(
        compiler_artifacts >= 2,
        "paired compiler evidence is missing"
    );
    let inherited_binary = inherited_root
        .join("bin")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX));
    let inherited_output = qualified_command(
        &inherited_binary,
        &[],
        &product_extracted,
        Duration::from_secs(30),
        "installed pair with inherited build directory",
    )?;
    assert_eq!(inherited_output.stdout, b"1\n");
    revalidate_extracted_files(&product_extracted, &inventory)?;
    revalidate_extracted_files(&contract_extracted, &contract_inventory)?;

    std::fs::write(
        contract_extracted.join("src/lib.rs"),
        b"pub fn plain() -> u8 { 2 }\n",
    )
    .map_err(io)?;
    match revalidate_extracted_files(&contract_extracted, &contract_inventory) {
        Err(error) if error.contains("attributed extraction bytes changed during installation") => {
        }
        result => {
            return Err(format!(
                "changed contract extraction escaped custody: {result:?}"
            ));
        }
    }
    Ok(())
}
