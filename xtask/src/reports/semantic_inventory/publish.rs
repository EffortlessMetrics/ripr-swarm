//! Publish both views of one inventory, keeping backups until both renames work.
use super::{Checked, Path, fs};
use crate::reports::verdict_corpus::{CORPUS_DIR, refuse_any_expected_out};

const FILES: [&str; 2] = ["inventory.json", "inventory.md"];

pub(super) fn reports(out: &Path, json: &[u8], markdown: &str) -> Checked<()> {
    with_install(out, json, markdown, |from, to| fs::rename(from, to))
}

pub(super) fn with_install(
    out: &Path,
    json: &[u8],
    markdown: &str,
    mut install: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Checked<()> {
    refuse_any_expected_out(out, Path::new(CORPUS_DIR))?;
    fs::create_dir_all(out).map_err(|e| format!("create {}: {e}", out.display()))?;
    // A fixed exclusive stage also prevents simultaneous inventory writers.
    let stage = out.join(".inventory-stage");
    fs::create_dir(&stage).map_err(|e| format!("create {}: {e}", stage.display()))?;
    let mut saved = Vec::new();
    let mut installed = Vec::new();
    let mut replace = || -> std::io::Result<()> {
        fs::write(stage.join("inventory.json"), json)?;
        fs::write(stage.join("inventory.md"), markdown)?;
        for name in FILES {
            let path = out.join(name);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_file() && !metadata.permissions().readonly() => {
                    fs::rename(path, stage.join(format!("{name}.bak")))?;
                    saved.push(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
                Ok(_) => {
                    return Err(std::io::Error::other(format!(
                        "refusing to replace {}",
                        path.display()
                    )));
                }
            }
        }
        for name in FILES {
            install(&stage.join(name), &out.join(name))?;
            installed.push(name);
        }
        Ok(())
    };
    if let Err(error) = replace() {
        let restore = || -> std::io::Result<()> {
            for name in installed {
                fs::remove_file(out.join(name))?;
            }
            for name in saved {
                fs::rename(stage.join(format!("{name}.bak")), out.join(name))?;
            }
            fs::remove_dir_all(&stage)
        };
        if let Err(rollback) = restore() {
            return Err(format!(
                "publish inventory: {error}; recovery failed: {rollback}; inspect {}",
                stage.display()
            ));
        }
        return Err(format!("publish inventory in {}: {error}", out.display()));
    }
    fs::remove_dir_all(&stage).map_err(|e| format!("clean {}: {e}", stage.display()))
}
