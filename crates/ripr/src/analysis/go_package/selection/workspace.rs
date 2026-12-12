use super::{PackageFacts, SelectionError, manifest, usable_module};
use std::collections::BTreeMap;

// Only root-relative literal members. Unsupported directives (including replace)
// or malformed siblings withhold this workspace route. Standalone mode is independent.
pub(super) struct Members {
    pub(super) manifests: BTreeMap<String, String>,
    pub(super) go_version: String,
}

pub(super) fn members(
    bytes: Option<&[u8]>,
    selected: &str,
    facts: &PackageFacts<'_>,
) -> Result<Members, SelectionError> {
    let err = SelectionError::Workspace;
    let text = bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .ok_or(SelectionError::Workspace)?;
    let mut members = BTreeMap::new();
    let mut block = false;
    let mut version = None;
    let mut found = false;
    for line in text.lines() {
        let code = match line.split_once("//") {
            Some((prefix, _)) if prefix.is_empty() || prefix.ends_with([' ', '\t']) => prefix,
            Some(_) => return Err(err),
            None => line,
        };
        let mut words = code.split([' ', '\t']).filter(|word| !word.is_empty());
        let Some(first) = words.next() else { continue };
        let second = words.next();
        if words.next().is_some() {
            return Err(err);
        }
        let member = match (block, first, second) {
            (false, "go", Some(v)) if version.is_none() && manifest::release_version(v) => {
                version = Some(v);
                continue;
            }
            (false, "use", Some("(")) => {
                block = true;
                continue;
            }
            (true, ")", None) => {
                block = false;
                continue;
            }
            (true, member, None) | (false, "use", Some(member)) => member,
            _ => return Err(err),
        };
        let path = if member == "." {
            "go.mod".to_owned()
        } else {
            let relative = member
                .strip_prefix("./")
                .filter(|p| manifest::portable_path(p))
                .ok_or(SelectionError::Workspace)?;
            format!("{relative}/go.mod")
        };
        let module = usable_module(facts, &path).ok_or(SelectionError::Workspace)?;
        found |= path == selected;
        if members.insert(module.to_owned(), path).is_some() {
            return Err(err);
        }
    }
    if found
        && !block
        && let Some(version) = version
    {
        Ok(Members {
            manifests: members,
            go_version: version.to_owned(),
        })
    } else {
        Err(err)
    }
}
