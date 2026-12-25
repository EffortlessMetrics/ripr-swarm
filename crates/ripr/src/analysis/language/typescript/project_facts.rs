//! Package, source and environment projection (#6435). The caller supplies
//! its bounded inventory, including any runner config paths. No directory
//! walk, package installation or test selection happens here.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use super::{
    DomainLanguageId, LanguageAdapter, PackageDiscovery, TsPackageLimitation, TypeScriptAdapter,
    bounded_read, is_detectable_excluded_typescript_path, is_detectable_generated_typescript_path,
    is_test_file, is_typescript_declaration_file, normalized_path, output_language_for,
    resolve_package_discovery,
};
use crate::analysis::workspace::project_facts_digest::seal_project_facts;
use crate::config::{
    bytes_fingerprint, is_typescript_non_product_path, is_typescript_tool_config_path,
};
use crate::domain::{
    CanonicalSourceRole as Role, FactCurrentnessV1, PROJECT_FACTS_SCHEMA_VERSION, ProjectFactsV1,
    SourceUnitFactV1, TestEnvironmentFactV1,
};

/// One record per concrete language in the input. In particular, a JS test
/// beside a TS implementation does not supply a TS test environment.
pub(crate) fn project_typescript_facts(
    root: &Path,
    files: &[PathBuf],
) -> Result<Vec<ProjectFactsV1>, String> {
    let mut by_language = BTreeMap::<_, Projection>::new();
    let mut inputs = BTreeMap::new();
    let mut discovery = BTreeMap::new();
    let mut configs = BTreeMap::<_, BTreeSet<_>>::new();
    let mut sources = BTreeSet::new();
    // Materialize canonical component spelling before ordering/deduplication.
    // Path equality ignores interior dot components and extra separators.
    let canonical: Vec<PathBuf> = files
        .iter()
        .map(|file| file.components().collect())
        .collect();
    for file in &canonical {
        if !TypeScriptAdapter.accepts_path(file) && !is_typescript_tool_config_path(file) {
            continue;
        }
        let dir = checked_parent(root, file)?;
        if is_typescript_tool_config_path(file) {
            configs.entry(dir).or_default().insert(file);
        }
        if TypeScriptAdapter.accepts_path(file) {
            sources.insert(file);
        }
    }
    for file in sources {
        let language = match output_language_for(file) {
            DomainLanguageId::JavaScript => "javascript",
            _ => "typescript",
        };
        let projection = by_language.entry(language).or_default();
        let dir = file.parent().unwrap_or(Path::new(""));
        let mut context = Inputs::default();
        for ancestor in dir.ancestors() {
            if !inputs.contains_key(ancestor) {
                let mut local = Inputs::default();
                for name in [
                    "package.json",
                    "pnpm-workspace.yaml",
                    "package-lock.json",
                    "yarn.lock",
                    "pnpm-lock.yaml",
                    "bun.lock",
                    "bun.lockb",
                    "tsconfig.json",
                    "jsconfig.json",
                ] {
                    local.observe(root, &ancestor.join(name))?;
                }
                for config in configs.get(ancestor).into_iter().flatten() {
                    local.observe(root, config)?;
                }
                inputs.insert(ancestor, local);
            }
            context.include(&inputs[ancestor]);
        }
        // PackageDiscovery walks from the parent directory. Its manifest
        // evidence, including runner ambiguity, is identical for siblings.
        let package = discovery
            .entry(dir)
            .or_insert_with(|| resolve_package_discovery(file, root));
        projection.record(file, package, context);
    }
    let layout = by_language
        .values()
        .flat_map(|projection| &projection.packages)
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let repository_identity = format!(
        "layout:{}",
        bytes_fingerprint(layout.into_iter().collect::<Vec<_>>().join("\0").as_bytes())
    );
    by_language
        .into_iter()
        .map(|(language, data)| data.finish(language, &repository_identity))
        .collect()
}

/// Reject unportable and traversing names before package discovery can walk
/// ancestors. A linked directory would move all reads outside the inventory.
fn checked_parent<'a>(root: &Path, file: &'a Path) -> Result<&'a Path, String> {
    if file.to_str().is_none()
        || file
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || (!cfg!(windows) && file.to_string_lossy().contains('\\'))
    {
        return Err(format!(
            "invalid project path {file:?}. Supply a repository-relative file"
        ));
    }
    let parent = file
        .parent()
        .ok_or_else(|| "supply a repository-relative file".to_string())?;
    let mut directory = root.to_path_buf();
    for part in parent {
        directory.push(part);
        if !directory.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(format!(
                "cannot inspect project directory for {file:?}. Supply a real directory"
            ));
        }
    }
    Ok(parent)
}

#[derive(Default)]
struct Inputs {
    keys: BTreeSet<String>,
    limitations: BTreeSet<String>,
    managers: BTreeSet<String>,
}

impl Inputs {
    fn include(&mut self, other: &Self) {
        self.keys.extend(other.keys.iter().cloned());
        self.limitations.extend(other.limitations.iter().cloned());
        self.managers.extend(other.managers.iter().cloned());
    }

    fn observe(&mut self, root: &Path, relative: &Path) -> Result<(), String> {
        let path = root.join(relative);
        let name = normalized_path(relative);
        let metadata = match path.symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(metadata) if metadata.is_file() => metadata,
            _ => {
                return Err(format!(
                    "invalid project input {name}. Supply a regular file"
                ));
            }
        };
        // Include binary bun.lockb. Reuse the adapter's bounded, no-follow
        // open instead of decoding a package manager lock as source text.
        let limit = bounded_read::ts_file_read_limit();
        let mut bytes = Vec::new();
        if metadata.len() > limit
            || !bounded_read::open_source_read_no_follow(&path).is_ok_and(|file| {
                file.take(limit.saturating_add(1))
                    .read_to_end(&mut bytes)
                    .is_ok()
                    && bytes.len() as u64 <= limit
            })
        {
            return Err(format!(
                "cannot fingerprint {name}. Supply a readable input within the TypeScript byte limit"
            ));
        }
        self.keys
            .insert(format!("{name}:{}", bytes_fingerprint(&bytes)));
        match relative.file_name().and_then(|n| n.to_str()) {
            Some("package.json") => self.manifest(&name, &bytes),
            Some("bun.lock" | "bun.lockb") => {
                self.managers.insert("bun".into());
            }
            Some("pnpm-lock.yaml") => {
                self.managers.insert("pnpm".into());
            }
            Some("package-lock.json") => {
                self.managers.insert("npm".into());
            }
            Some("yarn.lock") => {
                self.managers.insert("yarn".into());
            }
            _ => {}
        }
        Ok(())
    }

    fn manifest(&mut self, name: &str, bytes: &[u8]) {
        let Ok(serde_json::Value::Object(object)) = serde_json::from_slice(bytes) else {
            self.limitations.insert(format!("invalid_manifest:{name}"));
            return;
        };
        if let Some(kind @ ("module" | "commonjs")) = object.get("type").and_then(|v| v.as_str()) {
            self.keys.insert(format!("{name}:type:{kind}"));
        }
        if object.contains_key("exports") {
            self.keys.insert(format!("{name}:exports"));
        }
        if let Some((manager @ ("npm" | "pnpm" | "yarn" | "bun"), _)) = object
            .get("packageManager")
            .and_then(|v| v.as_str())
            .and_then(|v| v.split_once('@'))
        {
            self.keys.insert(format!("{name}:packageManager:{manager}"));
            self.managers.insert(manager.into());
        }
    }
}

#[derive(Default)]
struct Projection {
    packages: BTreeSet<String>,
    units: Vec<SourceUnitFactV1>,
    environments: BTreeMap<String, TestEnvironmentFactV1>,
    keys: BTreeSet<String>,
}

impl Projection {
    fn record(&mut self, file: &Path, package: &PackageDiscovery, mut inputs: Inputs) {
        let owner = package.package_root.as_deref().map(normalized_path);
        if let Some(id) = &owner {
            self.packages.insert(id.clone());
        }
        if let Some(workspace) = &package.workspace_root {
            inputs
                .keys
                .insert(format!("workspace_root:{}", normalized_path(workspace)));
        }
        let (role, basis) = source_role(file);
        if role == Role::Test {
            inputs
                .limitations
                .extend(package.limitations.iter().map(|l| l.as_str().to_string()));
            if let Some(hint) = package.runner_hint {
                inputs.managers.insert(hint.as_str().to_string());
            }
            if inputs.managers.len() > 1 {
                inputs
                    .limitations
                    .insert("package_manager_ambiguous".into());
            }
            if let Some(id) = &owner {
                self.register_candidate(id, package, &inputs);
            }
        }
        if owner.is_none() {
            inputs
                .limitations
                .insert("typescript_package_root_unresolved".into());
        }
        self.keys.extend(inputs.keys.iter().cloned());
        self.units.push(SourceUnitFactV1 {
            path: normalized_path(file),
            package_id: owner.unwrap_or_default(),
            role,
            native_role: None,
            basis: basis.to_string(),
            currentness: FactCurrentnessV1 {
                input_keys: inputs.keys,
            },
            limitations: inputs.limitations.into_iter().collect(),
        });
    }

    fn register_candidate(&mut self, id: &str, package: &PackageDiscovery, inputs: &Inputs) {
        let Some(framework) = package.framework_hint else {
            return;
        };
        if package
            .limitations
            .contains(&TsPackageLimitation::FrameworkAmbiguous)
            || inputs
                .limitations
                .iter()
                .any(|reason| reason.starts_with("invalid_manifest:"))
        {
            return;
        }
        let framework = framework.as_str();
        let runner = if inputs.managers.len() > 1 {
            "unknown"
        } else {
            package.runner_hint.map_or("unknown", |hint| hint.as_str())
        };
        let mut limits = inputs.limitations.clone();
        limits.insert("candidate_only:installation_and_activation_unverified".into());
        limits.insert("requires_package_relative_test_path".into());
        if package.test_script_rejects_file_arg {
            limits.insert("test_script_rejects_file_arg".into());
        }
        let key = format!("{framework}:{id}");
        let row = self
            .environments
            .entry(key.clone())
            .or_insert_with(|| TestEnvironmentFactV1 {
                environment_id: key,
                framework: framework.into(),
                runner: runner.into(),
                package_root: id.into(),
                required_cwd: id.into(),
                runtime_class: if framework == "bun" { "bun" } else { "node" }.into(),
                config_input_keys: BTreeSet::new(),
                limitations: Vec::new(),
            });
        // An ambiguous runner on a later file also limits this shared row.
        if row.runner != runner {
            row.runner = "unknown".into();
        }
        row.config_input_keys.extend(inputs.keys.iter().cloned());
        limits.extend(row.limitations.iter().cloned());
        row.limitations = limits.into_iter().collect();
    }

    fn finish(self, language: &str, repository_identity: &str) -> Result<ProjectFactsV1, String> {
        let packages: Vec<_> = self.packages.into_iter().collect();
        seal_project_facts(ProjectFactsV1 {
            schema_version: PROJECT_FACTS_SCHEMA_VERSION.into(),
            language: language.into(),
            repository_identity: repository_identity.into(),
            repository_root_cwd: ".".into(),
            package_ids: packages,
            source_units: self.units,
            test_environments: self.environments.into_values().collect(),
            config_input_keys: self.keys.clone(),
            currentness: FactCurrentnessV1 {
                input_keys: self.keys,
            },
            limitations: Vec::new(),
            semantic_digest: String::new(),
        })
    }
}

fn source_role(file: &Path) -> (Role, &'static str) {
    let under = |names: &[&str]| {
        file.iter()
            .any(|part| part.to_str().is_some_and(|n| names.contains(&n)))
    };
    if under(&["node_modules", "vendor"]) {
        (Role::Vendor, "vendor_directory")
    } else if is_detectable_generated_typescript_path(file)
        || under(&["__generated__", "dist", "build", "out", "coverage"])
    {
        (Role::Generated, "generated_source")
    } else if is_detectable_excluded_typescript_path(file) {
        (Role::Unknown, "excluded_directory")
    } else if is_typescript_tool_config_path(file) {
        (Role::Config, "tool_config")
    } else if under(&["fixtures", "__fixtures__", "__snapshots__"]) {
        (Role::Fixture, "fixture_directory")
    } else if is_typescript_declaration_file(file) {
        (Role::Unknown, "type_declaration")
    } else if is_test_file(file) {
        if under(&["helpers", "support", "__mocks__"]) {
            (Role::TestHelper, "test_support_directory")
        } else {
            (Role::Test, "test_path_convention")
        }
    } else if under(&["examples"]) {
        (Role::Example, "example_directory")
    } else if is_typescript_non_product_path(file) {
        (Role::Unknown, "non_product")
    } else {
        (Role::Production, "routed_source")
    }
}

#[cfg(test)]
mod tests;
