//! An in-memory registry for rehearsing the transaction without crates.io (ripr#1649).
//!
//! A published version is immutable here as on the real registry: a second
//! upload of a name is refused. A fault makes one upload or the reads after
//! it misbehave so the driver's stop can be rehearsed.

use super::driver::Transport;
use super::plan::{
    CratesIoTransactionRequest, PackageObservation, RegistryInventory, RegistryObservation,
    registry_name,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fault {
    None,
    /// The first upload reports success and nothing is published.
    PublishLost,
    /// The first upload publishes and reports failure.
    PublishErrorAfterApply,
    /// The first upload publishes other bytes.
    PublishesOtherBytes,
    /// A published version cannot be read back on the next read.
    PropagationDelay,
}

impl Fault {
    pub(crate) fn parse(name: &str) -> Result<Self, String> {
        serde_json::from_value(serde_json::Value::String(name.to_string()))
            .map_err(|_error| format!("unknown fault `{name}`"))
    }
}

pub(crate) struct SimulatedRegistry {
    fault: Fault,
    /// Registry name (case and `-`/`_` folded, as crates.io does) to the
    /// SHA-256 of the archive the registry holds.
    published: BTreeMap<String, String>,
    attempted: BTreeSet<String>,
    /// Packages whose next read fails.
    propagating: BTreeSet<String>,
}

impl SimulatedRegistry {
    pub(crate) fn new(fault: Fault) -> Self {
        Self {
            fault,
            published: BTreeMap::new(),
            attempted: BTreeSet::new(),
            propagating: BTreeSet::new(),
        }
    }

    /// Start with the first `published` packages already public and exact,
    /// with no attempt recorded: a fresh authorization over a partial set.
    /// More than the set holds is refused: it is not a state of this request.
    pub(crate) fn partial(
        request: &CratesIoTransactionRequest,
        published: usize,
    ) -> Result<Self, String> {
        if published > request.packages.len() {
            return Err(format!(
                "cannot resume after {published} packages: the set has {}",
                request.packages.len()
            ));
        }
        let mut registry = Self::new(Fault::None);
        for package in request.packages.iter().take(published) {
            registry
                .published
                .insert(registry_name(&package.name), package.crate_sha256.clone());
        }
        Ok(registry)
    }

    pub(crate) fn published_count(&self) -> usize {
        self.published.len()
    }
}

impl Transport for SimulatedRegistry {
    fn observe(&mut self, request: &CratesIoTransactionRequest) -> RegistryInventory {
        let packages = request
            .packages
            .iter()
            .map(|package| {
                let registry = if self.propagating.remove(&package.name) {
                    RegistryObservation::Unavailable {
                        reason: "simulated: the index has not caught up".to_string(),
                    }
                } else {
                    match self.published.get(&registry_name(&package.name)) {
                        None => RegistryObservation::Absent,
                        Some(sha256) => RegistryObservation::Present {
                            yanked: false,
                            downloaded_sha256: Some(sha256.clone()),
                        },
                    }
                };
                PackageObservation {
                    name: package.name.clone(),
                    registry,
                }
            })
            .collect();
        RegistryInventory {
            request_id: request.request_id().unwrap_or_default(),
            packages,
            attempted: self.attempted.clone(),
        }
    }

    fn publish(&mut self, request: &CratesIoTransactionRequest, name: &str) -> Result<(), String> {
        let Some(package) = request.packages.iter().find(|p| p.name == name) else {
            return Err(format!("refused: `{name}` is not in the package set"));
        };
        if self.published.contains_key(&registry_name(name)) {
            return Err(format!(
                "refused: `{name}` is already published and is never replaced"
            ));
        }
        if package
            .requires
            .iter()
            .any(|dependency| !self.published.contains_key(&registry_name(dependency)))
        {
            return Err(format!(
                "refused: a dependency of `{name}` is not published"
            ));
        }
        // The fault applies to the first upload only.
        let fault = if self.attempted.is_empty() {
            self.fault
        } else {
            Fault::None
        };
        self.attempted.insert(name.to_string());
        if fault == Fault::PublishLost {
            return Ok(());
        }
        let sha256 = match fault {
            Fault::PublishesOtherBytes => "0".repeat(64),
            _ => package.crate_sha256.clone(),
        };
        self.published.insert(registry_name(name), sha256);
        match fault {
            Fault::PublishErrorAfterApply => Err("simulated: connection reset".to_string()),
            Fault::PropagationDelay => {
                self.propagating.insert(name.to_string());
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
