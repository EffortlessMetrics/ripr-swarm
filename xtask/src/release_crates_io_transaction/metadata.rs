//! Cargo registry metadata derived only from the captured normalized manifest.

use super::{CratesIoTransactionRequest, PackageNode, registry_name};
use crate::source_package_contents::ClosedCrate;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use toml::Table;

fn text<'a>(table: &'a Table, key: &str) -> Result<Option<&'a str>, String> {
    table
        .get(key)
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| format!("retained manifest {key} must be a string"))
        })
        .transpose()
}

fn strings(table: &Table, key: &str) -> Result<Vec<String>, String> {
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(value) => value
            .as_array()
            .ok_or_else(|| format!("retained manifest {key} must be an array"))?
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("retained manifest {key} must contain strings"))
            })
            .collect(),
    }
}

fn boolean(table: &Table, key: &str, default: bool) -> Result<bool, String> {
    table
        .get(key)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| format!("retained manifest {key} must be boolean"))
        })
        .transpose()
        .map(|value| value.unwrap_or(default))
}

fn member_text(closed: &ClosedCrate, path: &str) -> Result<String, String> {
    let bytes = closed
        .members
        .get(path)
        .ok_or("retained manifest refers to a missing package member")?;
    String::from_utf8(bytes.clone())
        .map_err(|_error| "retained package metadata member is not UTF-8".into())
}

pub(super) fn derive(
    request: &CratesIoTransactionRequest,
    node: &PackageNode,
    closed: &ClosedCrate,
) -> Result<Vec<u8>, String> {
    let manifest: Table = member_text(closed, "Cargo.toml")?
        .parse()
        .map_err(|error| format!("retained Cargo.toml: {error}"))?;
    let package = manifest
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or("retained normalized manifest has no package")?;
    if text(package, "name")? != Some(node.name.as_str())
        || text(package, "version")? != Some(node.version.as_str())
    {
        return Err("retained normalized manifest has another package name/version".into());
    }
    if let Some(publish) = package.get("publish") {
        let crates_io_only = publish
            .as_array()
            .is_some_and(|items| items.len() == 1 && items[0].as_str() == Some("crates-io"));
        if publish.as_bool() != Some(true) && !crates_io_only {
            return Err("retained manifest does not admit crates.io publication".into());
        }
    }
    let mut dependencies = Vec::new();
    let mut first_party = BTreeSet::new();
    collect_dependencies(
        request,
        &manifest,
        None,
        &mut dependencies,
        &mut first_party,
    )?;
    if let Some(targets) = manifest.get("target") {
        for (target, table) in targets
            .as_table()
            .ok_or("retained target dependencies must be a table")?
        {
            collect_dependencies(
                request,
                table.as_table().ok_or("retained target must be a table")?,
                Some(target),
                &mut dependencies,
                &mut first_party,
            )?;
        }
    }
    if first_party != node.requires.iter().cloned().collect() {
        return Err(
            "retained dependency edges differ from the ordered authorized package set".into(),
        );
    }
    let features = match manifest.get("features") {
        None => json!({}),
        Some(features) => {
            let table = features
                .as_table()
                .ok_or("retained features must be a table")?;
            let mut out = serde_json::Map::new();
            for name in table.keys() {
                out.insert(name.clone(), json!(strings(table, name)?));
            }
            Value::Object(out)
        }
    };
    let readme_file = match package.get("readme") {
        None | Some(toml::Value::Boolean(false)) => None,
        Some(toml::Value::String(path)) => Some(path.as_str()),
        _ => return Err("retained readme must be a normalized path or false".into()),
    };
    let readme = readme_file
        .map(|path| member_text(closed, path))
        .transpose()?;
    let license_file = text(package, "license-file")?;
    if let Some(path) = license_file {
        if !closed.members.contains_key(path) {
            return Err("retained license-file is missing".into());
        }
    }
    let badges = match manifest.get("badges") {
        None => json!({}),
        Some(badges) => {
            let badges = badges.as_table().ok_or("retained badges must be a table")?;
            for badge in badges.values() {
                if !badge
                    .as_table()
                    .is_some_and(|values| values.values().all(toml::Value::is_str))
                {
                    return Err("retained badge fields must be strings".into());
                }
            }
            serde_json::to_value(badges).map_err(|error| error.to_string())?
        }
    };
    let metadata = json!({
        "name": node.name, "vers": node.version, "deps": dependencies, "features": features,
        "authors": strings(package, "authors")?, "description": text(package, "description")?,
        "documentation": text(package, "documentation")?, "homepage": text(package, "homepage")?,
        "readme": readme, "readme_file": readme_file, "keywords": strings(package, "keywords")?,
        "categories": strings(package, "categories")?, "license": text(package, "license")?,
        "license_file": license_file, "repository": text(package, "repository")?, "badges": badges,
        "links": text(package, "links")?, "rust_version": text(package, "rust-version")?
    });
    serde_json::to_vec(&metadata).map_err(|error| error.to_string())
}

fn collect_dependencies(
    request: &CratesIoTransactionRequest,
    parent: &Table,
    target: Option<&str>,
    output: &mut Vec<Value>,
    first_party: &mut BTreeSet<String>,
) -> Result<(), String> {
    for (section, kind) in [
        ("dependencies", "normal"),
        ("build-dependencies", "build"),
        ("dev-dependencies", "dev"),
    ] {
        let Some(dependencies) = parent.get(section) else {
            continue;
        };
        for (alias, value) in dependencies
            .as_table()
            .ok_or("retained dependencies must be a table")?
        {
            let plain;
            let dependency = match value {
                toml::Value::String(version) => {
                    plain = Table::from_iter([(
                        "version".to_string(),
                        toml::Value::String(version.clone()),
                    )]);
                    &plain
                }
                toml::Value::Table(table) => table,
                _ => return Err("retained dependency must be a normalized table or version".into()),
            };
            if dependency.keys().any(|key| {
                ![
                    "version",
                    "package",
                    "features",
                    "optional",
                    "default-features",
                ]
                .contains(&key.as_str())
            }) {
                return Err(
                    "retained dependency has an unsupported registry/path/git/inherited field"
                        .into(),
                );
            }
            let name = text(dependency, "package")?.unwrap_or(alias);
            let version = text(dependency, "version")?
                .ok_or("retained dependency lacks a registry version")?;
            let optional = boolean(dependency, "optional", false)?;
            if let Some(node) = request
                .packages
                .iter()
                .find(|node| registry_name(&node.name) == registry_name(name))
            {
                if name != node.name
                    || version != format!("={}", node.version)
                    || optional
                    || target.is_some()
                    || kind == "build"
                {
                    return Err("selected first-party dependency must be an unconditional exact normal or development registry edge".into());
                }
                first_party.insert(name.to_string());
            }
            output.push(json!({
                "name": name, "version_req": version, "features": strings(dependency, "features")?,
                "optional": optional, "default_features": boolean(dependency, "default-features", true)?,
                "target": target, "kind": kind, "registry": null,
                "explicit_name_in_toml": if name == alias { None } else { Some(alias) }
            }));
        }
    }
    Ok(())
}
