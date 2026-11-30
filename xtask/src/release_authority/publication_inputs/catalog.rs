//! Complete retained-member metadata, separate from actual byte custody.

use std::collections::{BTreeMap, BTreeSet};

use super::model::{Catalog, Projection};
use super::{CatalogChannel, RetainedMember, RetainedRole, RetainedSource};
use crate::release_crates_io_transaction::package_set_sha256;
use crate::release_github_transaction::model::{is_hex, subject_inventory_sha256};

pub(super) fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && path.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_' | b'+')
        })
}

pub(super) fn validate(catalog: &Catalog, projection: &Projection) -> Result<(), String> {
    if catalog.schema != "ripr.release.retained_catalog.v1"
        || catalog.members.is_empty()
        || catalog.members.len() > 256
        || (projection.github.is_none() && projection.crates_io.is_none())
    {
        return Err("catalog needs its supported schema and a bounded nonempty selection".into());
    }
    let mut expected = BTreeMap::new();
    if let Some(github) = &projection.github {
        if github.subjects.is_empty()
            || !is_hex(&github.body_sha256, 64)
            || subject_inventory_sha256(&github.subjects)? != github.subject_inventory_sha256
        {
            return Err("GitHub selection has no exact body and subject inventory".into());
        }
        for subject in &github.subjects {
            let key = (CatalogChannel::Github, subject.name.clone());
            if expected
                .insert(
                    key,
                    (
                        RetainedRole::PublicSubject,
                        subject.size,
                        subject.sha256.as_str(),
                    ),
                )
                .is_some()
            {
                return Err("GitHub selection repeats a subject".into());
            }
        }
    }
    if let Some(crates) = &projection.crates_io {
        if crates.packages.is_empty()
            || package_set_sha256(&crates.packages)? != crates.package_set_sha256
        {
            return Err("crates.io selection has no exact package inventory".into());
        }
        for package in &crates.packages {
            let key = (
                CatalogChannel::CratesIo,
                format!("{}-{}.crate", package.name, package.version),
            );
            if expected
                .insert(
                    key,
                    (
                        RetainedRole::PackageArchive,
                        package.size,
                        package.crate_sha256.as_str(),
                    ),
                )
                .is_some()
            {
                return Err("crates.io selection repeats an archive".into());
            }
        }
    }

    let mut names = BTreeSet::new();
    let mut sources = Sources::default();
    let mut bodies = 0;
    for member in &catalog.members {
        if !safe_path(member.name())
            || member.size() == 0
            || !is_hex(member.sha256(), 64)
            || !names.insert(member.name().to_ascii_lowercase())
        {
            return Err(
                "catalog member name/size/digest is invalid, duplicated or case-aliased".into(),
            );
        }
        match member.channel() {
            CatalogChannel::Github if projection.github.is_none() => {
                return Err("GitHub catalog member has no selected channel inventory".into());
            }
            CatalogChannel::CratesIo if projection.crates_io.is_none() => {
                return Err("crates.io catalog member has no selected channel inventory".into());
            }
            _ => {}
        }
        sources.check(member, projection)?;
        match member.role() {
            RetainedRole::ReleaseBody => {
                bodies += 1;
                if member.channel() != CatalogChannel::Github
                    || !projection
                        .github
                        .as_ref()
                        .is_some_and(|github| github.body_sha256 == member.sha256())
                {
                    return Err("release body does not match the selected GitHub body".into());
                }
            }
            RetainedRole::RetainedControl => {
                // This member participates in complete artifact custody but
                // is deliberately absent from the upload inventory.
                if expected.contains_key(&(member.channel(), member.name().to_string())) {
                    return Err("a public subject cannot be relabelled as retained control".into());
                }
            }
            RetainedRole::PublicSubject | RetainedRole::PackageArchive => {
                let identity = expected.remove(&(member.channel(), member.name().to_string()));
                if identity != Some((member.role(), member.size(), member.sha256())) {
                    return Err(
                        "catalog public member differs from the complete selected inventory".into(),
                    );
                }
            }
        }
    }
    if !expected.is_empty() || bodies != usize::from(projection.github.is_some()) {
        return Err("catalog is missing selected members or has an ambiguous release body".into());
    }
    Ok(())
}

#[derive(Default)]
struct Sources<'a> {
    members: BTreeSet<String>,
    artifacts: BTreeMap<u64, (u64, &'a str, &'a str)>,
}

impl<'a> Sources<'a> {
    fn check(&mut self, member: &'a RetainedMember, projection: &Projection) -> Result<(), String> {
        let (repository, repository_id, key) = match member.source() {
            RetainedSource::GitBlob {
                repository,
                repository_id,
                commit,
                path,
                blob,
            } => {
                if !is_hex(commit, 40) || !is_hex(blob, 40) || !safe_path(path) {
                    return Err("Git catalog source needs exact commit/path/blob identities".into());
                }
                (
                    repository,
                    *repository_id,
                    format!("git:{commit}:{}", path.to_ascii_lowercase()),
                )
            }
            RetainedSource::GithubActionsArtifact {
                repository,
                repository_id,
                run_id,
                artifact_id,
                head_sha,
                artifact_sha256,
                member,
            } => {
                if *run_id == 0
                    || *artifact_id == 0
                    || !is_hex(head_sha, 40)
                    || !is_hex(artifact_sha256, 64)
                    || !safe_path(member)
                {
                    return Err(
                        "Actions catalog source needs exact run/artifact/head/archive/member identities"
                            .into(),
                    );
                }
                let identity = (*run_id, head_sha.as_str(), artifact_sha256.as_str());
                if self
                    .artifacts
                    .insert(*artifact_id, identity)
                    .is_some_and(|old| old != identity)
                {
                    return Err("one artifact id is rebound to different origin facts".into());
                }
                (
                    repository,
                    *repository_id,
                    format!("artifact:{artifact_id}:{}", member.to_ascii_lowercase()),
                )
            }
        };
        if repository != &projection.repository.name || repository_id != projection.repository.id {
            return Err("catalog source belongs to another repository identity".into());
        }
        if !self.members.insert(key) {
            return Err(
                "one physical retained member is reused under multiple catalog roles or names"
                    .into(),
            );
        }
        Ok(())
    }
}
