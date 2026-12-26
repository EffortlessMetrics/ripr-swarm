//! Spec addenda: one file per change under `docs/specs/RIPR-SPEC-NNNN.d/`
//! (#20594).
//!
//! A long rule spec that many pull requests extend is a shared file: each
//! change appends to the same numbered rule, so two independent pull requests
//! conflict on its tail. An addendum carries the new rule text in a file of
//! its own beside the spec. This module owns the shape check that
//! `check-spec-format` applies to those files.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// Directory suffix of a spec's addenda directory: `RIPR-SPEC-NNNN.d`.
pub(crate) const SPEC_ADDENDA_DIR_SUFFIX: &str = ".d";

/// Violations in the addenda directories under `<root>/docs/specs`.
///
/// Only directories are read here; the spec files directly under
/// `docs/specs` keep their own format check.
pub(crate) fn spec_addenda_violations(root: &Path) -> Result<Vec<String>, String> {
    let spec_dir = root.join("docs/specs");
    let mut violations = Vec::new();
    if !spec_dir.exists() {
        return Ok(violations);
    }
    let mut spec_ids = BTreeSet::new();
    let mut directories = Vec::new();
    for entry in read_dir_sorted(&spec_dir)? {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            directories.push(name);
        } else if name.ends_with(".md")
            && let Some(id) = super::spec_id_from_file_name(&name)
        {
            spec_ids.insert(id);
        }
    }
    for directory in directories {
        let shown = format!("docs/specs/{directory}");
        let Some(spec_id) = addenda_dir_spec_id(&directory) else {
            violations.push(format!(
                "{shown} is not an addenda directory; name it `RIPR-SPEC-NNNN{SPEC_ADDENDA_DIR_SUFFIX}` after the spec it extends"
            ));
            continue;
        };
        if !spec_ids.contains(&spec_id) {
            violations.push(format!(
                "{shown} extends `{spec_id}`, which has no spec file in docs/specs"
            ));
        }
        for entry in read_dir_sorted(&spec_dir.join(&directory))? {
            let name = entry.file_name().to_string_lossy().into_owned();
            let shown_file = format!("{shown}/{name}");
            if entry.path().is_dir() {
                violations.push(format!(
                    "{shown_file} is a directory; addenda are files directly under {shown}"
                ));
                continue;
            }
            if !is_addendum_file_name(&name) {
                violations.push(format!(
                    "{shown_file} must be named `<pr-or-issue>-<slug>.md` in lowercase letters, digits and hyphens"
                ));
                continue;
            }
            let text = fs::read_to_string(entry.path())
                .map_err(|err| format!("failed to read {shown_file}: {err}"))?;
            let title = format!("# {spec_id} addendum: ");
            let mut lines = text.lines();
            let first_line = lines.next().unwrap_or_default();
            if !first_line.starts_with(&title)
                || first_line.trim_end().len() <= title.trim_end().len()
            {
                violations.push(format!(
                    "{shown_file}:1 title must start with `{title}` and name the change"
                ));
            }
            let body = lines.collect::<Vec<_>>();
            if let Some(index) = body.iter().position(|line| line.starts_with("Status:")) {
                violations.push(format!(
                    "{shown_file}:{} an addendum has no `Status:` line; it takes the status of {spec_id}",
                    index + 2
                ));
            }
            if !has_visible_text(&body.join("\n")) {
                violations.push(format!("{shown_file} has a title and no rule text"));
            }
        }
    }
    Ok(violations)
}

/// Whether Markdown shows any text once `<!-- ... -->` comments are removed.
/// An unclosed comment hides the rest of the file.
fn has_visible_text(text: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        if !rest[..start].trim().is_empty() {
            return true;
        }
        let Some(end) = rest[start..].find("-->") else {
            return false;
        };
        rest = &rest[start + end + 3..];
    }
    !rest.trim().is_empty()
}

fn read_dir_sorted(dir: &Path) -> Result<Vec<fs::DirEntry>, String> {
    let mut entries = fs::read_dir(dir)
        .map_err(|err| format!("failed to read {}: {err}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| format!("failed to read {}: {err}", dir.display()))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

/// The bytes a review of the spec at `spec_path` covers: the spec file, then
/// each addendum in file-name order behind a marker line that names it.
///
/// A spec with no addenda yields exactly its own bytes, so a digest taken
/// before addenda existed still matches. Adding, changing or removing an
/// addendum changes the result, which reopens a closed review of the spec.
pub(crate) fn contract_bytes(spec_path: &Path, spec_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = spec_bytes.to_vec();
    let Some(spec_id) = spec_path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(super::spec_id_from_file_name)
    else {
        return Ok(bytes);
    };
    let directory = spec_path.with_file_name(format!("{spec_id}{SPEC_ADDENDA_DIR_SUFFIX}"));
    if !directory.is_dir() {
        return Ok(bytes);
    }
    for entry in read_dir_sorted(&directory)? {
        let path = entry.path();
        if path.is_dir() || path.extension().and_then(|value| value.to_str()) != Some("md") {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        bytes.extend_from_slice(format!("\n<!-- addendum: {name} -->\n").as_bytes());
        bytes.extend(
            fs::read(&path).map_err(|err| format!("failed to read {}: {err}", path.display()))?,
        );
    }
    Ok(bytes)
}

/// Whether `path` is a file directly inside a spec's addenda directory. Such a
/// file is not a spec and has no row of its own in the spec index.
pub(crate) fn is_addendum_path(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| addenda_dir_spec_id(name).is_some())
}

/// `RIPR-SPEC-0238.d` names `RIPR-SPEC-0238`; anything else names nothing.
fn addenda_dir_spec_id(directory: &str) -> Option<String> {
    let stem = directory.strip_suffix(SPEC_ADDENDA_DIR_SUFFIX)?;
    let number = stem.strip_prefix("RIPR-SPEC-")?;
    (number.len() == 4 && number.chars().all(|value| value.is_ascii_digit()))
        .then(|| stem.to_string())
}

/// `<pr-or-issue>-<slug>.md`: leading digits, a hyphen, then a slug.
fn is_addendum_file_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".md") else {
        return false;
    };
    let Some((number, slug)) = stem.split_once('-') else {
        return false;
    };
    !number.is_empty()
        && number.chars().all(|value| value.is_ascii_digit())
        && !slug.is_empty()
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .chars()
            .all(|value| value.is_ascii_lowercase() || value.is_ascii_digit() || value == '-')
}

#[cfg(test)]
mod tests {
    use super::{
        addenda_dir_spec_id, contract_bytes, is_addendum_file_name, is_addendum_path,
        spec_addenda_violations,
    };
    use std::fs;
    use std::path::{Path, PathBuf};

    fn scratch_root(label: &str) -> Result<PathBuf, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-spec-addenda-{label}-{}",
            crate::tests::unique_temp_suffix()
        ));
        fs::create_dir_all(root.join("docs/specs")).map_err(|err| err.to_string())?;
        fs::write(
            root.join("docs/specs/RIPR-SPEC-0238-python-oracle-and-reach-rules.md"),
            "# RIPR-SPEC-0238: Python oracle and reach rules\n",
        )
        .map_err(|err| err.to_string())?;
        Ok(root)
    }

    fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(path, text).map_err(|err| err.to_string())
    }

    #[test]
    fn a_well_formed_addendum_and_a_tree_without_addenda_both_pass() -> Result<(), String> {
        let root = scratch_root("clean")?;
        assert_eq!(spec_addenda_violations(&root)?, Vec::<String>::new());
        write(
            &root,
            "docs/specs/RIPR-SPEC-0238.d/20594-closure-argument.md",
            "# RIPR-SPEC-0238 addendum: closure argument\n\nExtends rule 35.\n",
        )?;
        assert_eq!(spec_addenda_violations(&root)?, Vec::<String>::new());
        fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    #[test]
    fn each_malformed_addendum_is_named() -> Result<(), String> {
        let root = scratch_root("refused")?;
        write(&root, "docs/specs/notes/x.md", "# x\n\nbody\n")?;
        write(
            &root,
            "docs/specs/RIPR-SPEC-0999.d/1-orphan.md",
            "# RIPR-SPEC-0999 addendum: orphan\n\nbody\n",
        )?;
        let dir = "docs/specs/RIPR-SPEC-0238.d";
        write(
            &root,
            &format!("{dir}/Closure.md"),
            "# RIPR-SPEC-0238 addendum: a\n\nbody\n",
        )?;
        write(
            &root,
            &format!("{dir}/2-wrong-title.md"),
            "# RIPR-SPEC-0243 addendum: a\n\nbody\n",
        )?;
        write(
            &root,
            &format!("{dir}/3-no-name.md"),
            "# RIPR-SPEC-0238 addendum: \n\nbody\n",
        )?;
        write(
            &root,
            &format!("{dir}/4-no-text.md"),
            "# RIPR-SPEC-0238 addendum: a\n\n",
        )?;
        write(
            &root,
            &format!("{dir}/6-comment-only.md"),
            "# RIPR-SPEC-0238 addendum: a\n\n<!-- to do:\nwrite the rule -->\n<!-- open\n",
        )?;
        write(
            &root,
            &format!("{dir}/7-own-status.md"),
            "# RIPR-SPEC-0238 addendum: a\n\nStatus: deprecated\n\nbody <!-- note -->\n",
        )?;
        write(
            &root,
            &format!("{dir}/nested/5-deep.md"),
            "# RIPR-SPEC-0238 addendum: a\n\nbody\n",
        )?;
        let violations = spec_addenda_violations(&root)?;
        let expected = [
            "docs/specs/RIPR-SPEC-0238.d/2-wrong-title.md:1 title must start with",
            "docs/specs/RIPR-SPEC-0238.d/3-no-name.md:1 title must start with",
            "docs/specs/RIPR-SPEC-0238.d/4-no-text.md has a title and no rule text",
            "docs/specs/RIPR-SPEC-0238.d/6-comment-only.md has a title and no rule text",
            "docs/specs/RIPR-SPEC-0238.d/7-own-status.md:3 an addendum has no `Status:` line",
            "docs/specs/RIPR-SPEC-0238.d/Closure.md must be named",
            "docs/specs/RIPR-SPEC-0238.d/nested is a directory",
            "docs/specs/RIPR-SPEC-0999.d extends `RIPR-SPEC-0999`, which has no spec file",
            "docs/specs/notes is not an addenda directory",
        ];
        assert_eq!(violations.len(), expected.len(), "{violations:#?}");
        for (violation, prefix) in violations.iter().zip(expected) {
            assert!(violation.starts_with(prefix), "{violation} vs {prefix}");
        }
        fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    #[test]
    fn review_bytes_are_the_spec_alone_until_an_addendum_exists() -> Result<(), String> {
        let root = scratch_root("contract")?;
        let spec = root.join("docs/specs/RIPR-SPEC-0238-python-oracle-and-reach-rules.md");
        let spec_bytes = fs::read(&spec).map_err(|err| err.to_string())?;
        assert_eq!(contract_bytes(&spec, &spec_bytes)?, spec_bytes);

        let dir = "docs/specs/RIPR-SPEC-0238.d";
        write(
            &root,
            &format!("{dir}/2-b.md"),
            "# RIPR-SPEC-0238 addendum: b\n\nsecond\n",
        )?;
        write(
            &root,
            &format!("{dir}/1-a.md"),
            "# RIPR-SPEC-0238 addendum: a\n\nfirst\n",
        )?;
        let with_two = contract_bytes(&spec, &spec_bytes)?;
        let text = String::from_utf8(with_two.clone()).map_err(|err| err.to_string())?;
        assert_eq!(
            text,
            "# RIPR-SPEC-0238: Python oracle and reach rules\n\
             \n<!-- addendum: 1-a.md -->\n# RIPR-SPEC-0238 addendum: a\n\nfirst\n\
             \n<!-- addendum: 2-b.md -->\n# RIPR-SPEC-0238 addendum: b\n\nsecond\n"
        );

        write(
            &root,
            &format!("{dir}/1-a.md"),
            "# RIPR-SPEC-0238 addendum: a\n\nedited\n",
        )?;
        assert_ne!(contract_bytes(&spec, &spec_bytes)?, with_two);
        fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    #[test]
    fn directory_and_file_names_are_read_strictly() {
        assert_eq!(
            addenda_dir_spec_id("RIPR-SPEC-0238.d").as_deref(),
            Some("RIPR-SPEC-0238")
        );
        for refused in [
            "RIPR-SPEC-238.d",
            "RIPR-SPEC-0238",
            "RIPR-SPEC-0238-rules.d",
            "spec.d",
        ] {
            assert_eq!(addenda_dir_spec_id(refused), None, "{refused}");
        }
        assert!(is_addendum_path(Path::new(
            "docs/specs/RIPR-SPEC-0238.d/20594-closure-argument.md"
        )));
        for spec in [
            "docs/specs/RIPR-SPEC-0238-python-oracle-and-reach-rules.md",
            "docs/specs/notes/20594-closure-argument.md",
            "docs/specs/RIPR-SPEC-0238.d/nested/20594-closure-argument.md",
        ] {
            assert!(!is_addendum_path(Path::new(spec)), "{spec}");
        }
        assert!(is_addendum_file_name("20594-closure-argument.md"));
        for refused in [
            "closure.md",
            "20594.md",
            "20594-.md",
            "20594-Closure.md",
            "20594-a.txt",
            "-a.md",
        ] {
            assert!(!is_addendum_file_name(refused), "{refused}");
        }
    }
}
