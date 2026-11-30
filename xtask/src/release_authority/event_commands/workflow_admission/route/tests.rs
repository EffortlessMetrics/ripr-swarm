use super::*;
use crate::release_authority::release_authorization_packet::tests::{Kind, draft, parsed, sha};

fn packet(kind: Kind) -> Result<Packet, String> {
    let mut value = draft(kind);
    let (environment, credential) = match kind {
        Kind::PublicRc => ("github-prerelease-publish", "RIPR_GITHUB_RELEASE_TOKEN"),
        Kind::StableGithub => ("github-release-publish", "RIPR_GITHUB_RELEASE_TOKEN"),
        Kind::StableCrates => ("crates-io-publish", "CARGO_REGISTRY_TOKEN"),
        _ => return parsed(&value),
    };
    value["environments"][0]["name"] = json!(environment);
    value["environments"][0]["credentials"] = json!([credential]);
    parsed(&value)
}

#[test]
fn publication_route_binds_the_complete_profile_channel_and_environment() -> Result<(), String> {
    for (kind, channel, environment, credential) in [
        (
            Kind::PublicRc,
            Channel::GithubPrerelease,
            "github-prerelease-publish",
            "RIPR_GITHUB_RELEASE_TOKEN",
        ),
        (
            Kind::StableGithub,
            Channel::GithubRelease,
            "github-release-publish",
            "RIPR_GITHUB_RELEASE_TOKEN",
        ),
        (
            Kind::StableCrates,
            Channel::CratesIo,
            "crates-io-publish",
            "CARGO_REGISTRY_TOKEN",
        ),
    ] {
        let packet = packet(kind)?;
        let route = for_packet(&packet)?;
        assert_eq!(route.channel(), channel);
        assert_eq!(route.environment(), environment);
        assert_eq!(route.credential(), credential);
        route.check_environment(environment)?;
        assert!(route.check_environment("different-environment").is_err());
        route.check_environment(environment)?;
        let diagnostic = route.diagnostic();
        assert_eq!(diagnostic["channel"], channel.as_str());
        assert_eq!(diagnostic["environment"], environment);
        assert_eq!(diagnostic["credential_identifier"], credential);
        assert_eq!(diagnostic["routing_data_only"], true);
        assert_eq!(diagnostic["live_write_authority"], false);
    }
    for kind in [Kind::Probe, Kind::VsMarketplace, Kind::OpenVsx] {
        assert!(for_packet(&packet(kind)?).is_err());
    }
    Ok(())
}

#[test]
fn publication_route_refuses_changed_credentials_channels_and_successor_history()
-> Result<(), String> {
    let healthy = packet(Kind::StableGithub)?;
    let expected = for_packet(&healthy)?;
    for mutation in [
        "environment",
        "credential",
        "control_credential",
        "extra_credential",
        "missing_environment",
        "extra_environment",
        "channel",
        "environment_channel",
        "record_operation",
        "environment_operation",
        "successor",
    ] {
        // The route is a policy on already parsed typed data. These controls
        // challenge that policy directly, never constructing live authority.
        let mut changed = healthy.clone();
        match mutation {
            "environment" => changed.environments[0].name = "github-prerelease-publish".into(),
            "credential" => {
                changed.environments[0].credentials = vec!["CARGO_REGISTRY_TOKEN".into()]
            }
            "control_credential" => changed.environments[0].credentials = vec!["GH_TOKEN".into()],
            "extra_credential" => changed.environments[0]
                .credentials
                .push("EXTRA_TOKEN".into()),
            "missing_environment" => changed.environments.clear(),
            "extra_environment" => changed.environments.push(changed.environments[0].clone()),
            "channel" => {
                changed.channels.insert(Channel::GithubRelease, false);
                changed.channels.insert(Channel::GithubPrerelease, true);
            }
            "environment_channel" => {
                changed.environments[0].channel = Channel::GithubPrerelease;
            }
            "record_operation" => {
                changed.allowed.remove(&Operation::RecordConsumptionReceipt);
            }
            "environment_operation" => {
                changed.allowed.remove(&Operation::RequestNamedEnvironment);
            }
            "successor" => changed.supersedes = Some(sha('a')),
            _ => return Err("unknown route mutation".into()),
        }
        assert!(for_packet(&changed).is_err(), "{mutation}");
    }
    assert_eq!(for_packet(&healthy)?, expected);
    Ok(())
}
