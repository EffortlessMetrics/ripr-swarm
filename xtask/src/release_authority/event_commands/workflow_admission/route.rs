//! Reviewed workflow routing data shared by admission and live execution.
//! This value names a route; it is not a grant, lease or credential.

use serde_json::{Value, json};

use crate::release_authority::release_authorization_packet::{
    Channel, Operation, Packet, Profile, TransactionKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PublicationRoute {
    channel: Channel,
    environment: &'static str,
    credential: &'static str,
}

impl PublicationRoute {
    pub(super) fn channel(self) -> Channel {
        self.channel
    }

    pub(super) fn environment(self) -> &'static str {
        self.environment
    }

    pub(super) fn credential(self) -> &'static str {
        self.credential
    }

    pub(super) fn check_environment(self, observed: &str) -> Result<(), String> {
        if observed != self.environment() {
            return Err(
                "the running publication environment differs from its reviewed route".into(),
            );
        }
        Ok(())
    }

    pub(super) fn diagnostic(self) -> Value {
        json!({
            "channel": self.channel().as_str(),
            "environment": self.environment(),
            "credential_identifier": self.credential(),
            "routing_data_only": true,
            "live_write_authority": false,
        })
    }
}

/// The fixed workflow bindings are checked against a previously parsed packet.
/// Live callers must still authenticate that packet and all selected inputs.
pub(super) fn for_packet(packet: &Packet) -> Result<PublicationRoute, String> {
    let (channel, environment, credential) = match (packet.profile, packet.transaction_kind) {
        (Profile::PublicRc, TransactionKind::Github) => (
            Channel::GithubPrerelease,
            "github-prerelease-publish",
            "RIPR_GITHUB_RELEASE_TOKEN",
        ),
        (Profile::StableCore, TransactionKind::Github) => (
            Channel::GithubRelease,
            "github-release-publish",
            "RIPR_GITHUB_RELEASE_TOKEN",
        ),
        (Profile::StableCore, TransactionKind::CratesIo) => (
            Channel::CratesIo,
            "crates-io-publish",
            "CARGO_REGISTRY_TOKEN",
        ),
        _ => return Err("this publication route does not support the selected transaction".into()),
    };
    if packet.supersedes.is_some() {
        return Err("successor execution needs independently verified predecessor history".into());
    }
    if !packet
        .allowed
        .contains(&Operation::RecordConsumptionReceipt)
        || !packet.allowed.contains(&Operation::RequestNamedEnvironment)
    {
        return Err("the route requires durable consumption and a named environment".into());
    }
    let mut channels = if packet.transaction_kind == TransactionKind::Github {
        vec![Channel::GitTag, channel]
    } else {
        vec![channel]
    };
    channels.sort();
    if packet.authorized_channels() != channels {
        return Err("the route does not have the exact selected publication channels".into());
    }
    let [selected] = packet.environments.as_slice() else {
        return Err("the route requires exactly one named publication environment".into());
    };
    let [named] = selected.credentials.as_slice() else {
        return Err("the route requires exactly one named publication credential".into());
    };
    let route = PublicationRoute {
        channel,
        environment,
        credential,
    };
    route.check_environment(&selected.name)?;
    if selected.channel != route.channel() || named != route.credential() {
        return Err("the publication channel or credential differs from its reviewed route".into());
    }
    Ok(route)
}

/// Scheduling data for one release identity, independent of a workflow run
/// or a particular grant. Only the live verifier emits this after admission;
/// the key itself cannot construct authority or prove scheduler exclusion.
pub(super) fn concurrency_key(packet: &Packet) -> Result<String, String> {
    for_packet(packet)?;
    let identity = json!({
        "domain": "ripr.release.publication_concurrency.v1",
        "repository_id": packet.repository_id,
        "repository_name": packet.repository_name,
        "version": packet.version,
        "event_ref": packet.event_ref,
        "candidate_commit": packet.source_commit,
        "candidate_tree": packet.source_tree,
        "profile": packet.profile.as_str(),
        "transaction_kind": packet.transaction_kind.as_str(),
    });
    Ok(crate::release_authority::sha256_hex(
        identity.to_string().as_bytes(),
    ))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod workflow_tests;
