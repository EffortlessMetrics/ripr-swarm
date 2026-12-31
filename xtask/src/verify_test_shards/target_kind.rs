//! Shards divided by kind of test target (#20418).
//!
//! A hash partition makes both jobs compile the whole workspace, among it the
//! `ripr` library test that needs most of a runner's memory. By target kind each
//! job compiles only what it runs: shard 1 the library, program and example unit
//! tests, shard 2 the integration tests. The integration tests of `xtask` and the
//! programs in `FIRST_SHARD_PROGRAMS` belong to shard 1, so that both jobs take
//! about the same time.
//!
//! No job then builds everything, so none can list every test. Conservation
//! moves from tests to programs: the retained `cargo metadata` names every test
//! target of the workspace, each one belongs to exactly one shard, and that
//! shard must have built exactly its own. Inside a program nothing is divided:
//! the verifier already requires the shard's JUnit to equal the list of all
//! tests its programs hold. A target of a new kind has no shard and is refused.

use super::{BTreeMap, BTreeSet, LIST_BYTES, Path, read_named};
use serde::Deserialize;

/// Integration tests of `ripr` that shard 1 runs. `rust-test-shards.yml` names
/// the same programs; the tests compare its selection with this one.
pub(super) const FIRST_SHARD_PROGRAMS: [&str; 3] =
    ["cli_smoke", "suite_python", "suite_typescript"];

const METADATA_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    test: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Built {
    rust_binaries: BTreeMap<String, serde::de::IgnoredAny>,
}

/// One shard's Cargo target arguments and the nextest binary ids they select.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Selection {
    pub(super) arguments: Vec<String>,
    pub(super) programs: BTreeSet<String>,
}

/// What the shards built, accumulated for the summary.
#[derive(Default)]
pub(super) struct Cover {
    metadata: Option<String>,
    programs: usize,
    without_tests: Vec<String>,
}

pub(super) fn name(shard: u32) -> &'static str {
    if shard == 1 {
        "unit-and-named-integration"
    } else {
        "other-integration"
    }
}

fn in_first_shard(package: &str, target: &str) -> bool {
    package == "xtask" || (package == "ripr" && FIRST_SHARD_PROGRAMS.contains(&target))
}

/// The selection `rust-test-shards.yml` must have made for this shard.
pub(super) fn selection(metadata: &str, shard: u32) -> Result<Selection, String> {
    let metadata: Metadata =
        serde_json::from_str(metadata).map_err(|err| format!("invalid cargo metadata: {err}"))?;
    let mut selected = Selection::default();
    if shard == 1 {
        selected
            .arguments
            .extend(["--lib", "--bins"].map(str::to_string));
    }
    for package in &metadata.packages {
        for target in package.targets.iter().filter(|target| target.test) {
            let (owner, flag, program) = match target.kind.as_slice() {
                [kind] if kind == "lib" => (1, None, package.name.clone()),
                [kind] if kind == "bin" => {
                    (1, None, format!("{}::bin/{}", package.name, target.name))
                }
                [kind] if kind == "example" => (
                    1,
                    Some("--example"),
                    format!("{}::example/{}", package.name, target.name),
                ),
                [kind] if kind == "test" => (
                    if in_first_shard(&package.name, &target.name) {
                        1
                    } else {
                        2
                    },
                    Some("--test"),
                    format!("{}::{}", package.name, target.name),
                ),
                kind => {
                    return Err(format!(
                        "test target `{}` of `{}` has kind {kind:?}, which no shard runs",
                        target.name, package.name
                    ));
                }
            };
            if owner != shard {
                continue;
            }
            if let Some(flag) = flag {
                selected
                    .arguments
                    .extend([flag.to_string(), target.name.clone()]);
            }
            if !selected.programs.insert(program.clone()) {
                return Err(format!("cargo metadata names program `{program}` twice"));
            }
        }
    }
    if selected.programs.is_empty() {
        return Err(format!("no {} test target in cargo metadata", name(shard)));
    }
    Ok(selected)
}

impl Cover {
    /// Checks one shard's programs and returns the arguments its native calls
    /// must have carried, or `None` when its metadata was refused.
    pub(super) fn read_shard(
        &mut self,
        dir: &Path,
        shard: u32,
        tag: &str,
        listed: &BTreeSet<String>,
        problems: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        let metadata = read_named(dir, "cargo-metadata.json", METADATA_BYTES, tag, problems)?;
        match &self.metadata {
            Some(first) if *first != metadata => {
                problems.push(format!(
                    "{tag}: cargo metadata differs from the first shard"
                ));
            }
            Some(_) => {}
            None => self.metadata = Some(metadata.clone()),
        }
        let selected = match selection(&metadata, shard) {
            Ok(selected) => selected,
            Err(why) => {
                problems.push(format!("{tag}: {why}"));
                return None;
            }
        };
        let name = format!("binaries-{shard}.json");
        let built = match read_named(dir, &name, LIST_BYTES, tag, problems)
            .map(|text| serde_json::from_str::<Built>(&text))
        {
            Some(Ok(built)) => built.rust_binaries.into_keys().collect(),
            Some(Err(why)) => {
                problems.push(format!("{tag}: invalid {name}: {why}"));
                BTreeSet::new()
            }
            None => BTreeSet::new(),
        };
        let running: BTreeSet<String> = listed
            .iter()
            .filter_map(|line| line.split_once(' '))
            .map(|(program, _)| program.to_string())
            .collect();
        for (what, programs) in [
            ("missing from", selected.programs.difference(&built)),
            ("not expected in", built.difference(&selected.programs)),
            ("listed but not built by", running.difference(&built)),
        ] {
            let programs: Vec<_> = programs.collect();
            if let Some(first) = programs.first() {
                problems.push(format!(
                    "{tag}: {} test program(s) {what} this shard, e.g. `{first}`",
                    programs.len()
                ));
            }
        }
        self.programs += built.len();
        self.without_tests
            .extend(built.difference(&running).cloned());
        Some(selected.arguments)
    }

    pub(super) fn summary(&self) -> String {
        let mut summary = format!("test programs built: {}\n", self.programs);
        if !self.without_tests.is_empty() {
            summary.push_str(&format!(
                "programs without a test: {}\n",
                self.without_tests.join(", ")
            ));
        }
        summary
    }
}

#[cfg(test)]
mod tests;
