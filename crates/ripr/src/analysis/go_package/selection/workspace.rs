use super::{PackageFacts, SelectionError, manifest, usable_module};
use std::collections::BTreeMap;

// Only root-relative literal members. Unsupported directives (including replace),
// malformed siblings, or a member that requires a newer `go` (1.21 or later) than
// the workspace declares withhold this workspace route. Standalone mode is independent.
pub(super) fn members(
    bytes: Option<&[u8]>,
    selected: &str,
    facts: &PackageFacts<'_>,
) -> Result<BTreeMap<String, String>, SelectionError> {
    let err = SelectionError::Workspace;
    let text = bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .ok_or(SelectionError::Workspace)?;
    let mut members = BTreeMap::new();
    let mut block = false;
    let mut version = None;
    let mut newest_member = None;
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
                version = Some(release(v));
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
        newest_member = newest_member.max(go_version(facts, &path).map(release));
        if members.insert(module.to_owned(), path).is_some() {
            return Err(err);
        }
    }
    // Go refuses a member newer than go.work only from 1.21 on; older members and
    // members without a `go` line impose no requirement.
    let too_new = newest_member > version && newest_member >= Some(release("1.21"));
    if found && version.is_some() && !too_new && !block {
        Ok(members)
    } else {
        Err(err)
    }
}

fn go_version<'a>(facts: &PackageFacts<'a>, manifest_path: &str) -> Option<&'a str> {
    facts.modules.get(manifest_path)?.as_ref().ok()?.go_version
}

/// Go's ordering over the release shapes `release_version` admits, as used from
/// 1.21: a missing patch sorts below `.0`. Components have no leading zero, so
/// length then text orders them without integer overflow.
fn release(version: &str) -> [Option<(usize, &str)>; 3] {
    let mut parts = version.split('.').map(|part| (part.len(), part));
    [parts.next(), parts.next(), parts.next()]
}
