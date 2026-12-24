use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|err| {
        format!(
            "read artifact {} failed: {err}; check the path exists and is readable",
            path.display(),
            err = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut rendered = String::from("sha256:");
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    Ok(rendered)
}

#[cfg(test)]
mod tests;
