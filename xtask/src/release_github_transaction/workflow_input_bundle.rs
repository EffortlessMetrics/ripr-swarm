//! Data-only input bundle capture through the retained origin/parser owners.

use std::collections::BTreeMap;

use crate::release_authority::publication_inputs::RetainedSource;

const MIB: usize = 1024 * 1024;
const MEMBERS: [&str; 4] = ["bindings.json", "ship.json", "catalog.json", "request.json"];

/// This returns ordinary data, never CapturedRetained or a live capability.
/// The invocation must subsequently construct the actual verified ship inputs.
pub(crate) fn capture_workflow_input_bundle(
    source: &RetainedSource,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let bytes = super::origin::artifact(&mut super::origin_http::OriginRead, source)?;
    read_bundle(&bytes)
}

fn read_bundle(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let members = super::origin_archive::read_with_limits(bytes, [8 * MIB, 4 * MIB, MIB, 4])?;
    if members.len() != MEMBERS.len() || MEMBERS.iter().any(|name| !members.contains_key(*name)) {
        return Err("workflow input archive must contain exactly the four fixed data files".into());
    }
    Ok(members)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn archive(members: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);
        for (name, bytes) in members {
            writer
                .start_file(*name, options)
                .map_err(|error| error.to_string())?;
            writer.write_all(bytes).map_err(|error| error.to_string())?;
        }
        writer
            .finish()
            .map(|cursor| cursor.into_inner())
            .map_err(|error| error.to_string())
    }

    #[test]
    fn workflow_bundle_captures_only_the_complete_bounded_data_set() -> Result<(), String> {
        let payload = br#"{"fixture":"retained data"}"#;
        let mut entries = MEMBERS
            .iter()
            .map(|name| (*name, payload.as_slice()))
            .collect::<Vec<_>>();
        let healthy = archive(&entries)?;
        let captured = read_bundle(&healthy)?;
        assert_eq!(captured.len(), 4);
        for name in MEMBERS {
            assert_eq!(
                captured.get(name).map(Vec::as_slice),
                Some(payload.as_slice())
            );
        }
        let Err(_error) = read_bundle(&archive(&entries[..3])?) else {
            return Err("expected incomplete workflow bundle refusal".into());
        };
        entries[0].0 = "execute.sh";
        let Err(_error) = read_bundle(&archive(&entries)?) else {
            return Err("expected unexpected member name refusal".into());
        };
        entries[0].0 = "bindings.json";
        entries.push(("extra.json", payload));
        let Err(_error) = read_bundle(&archive(&entries)?) else {
            return Err("expected extra workflow bundle member refusal".into());
        };
        entries.pop();
        let oversized = vec![b' '; MIB + 1];
        entries[0].1 = &oversized;
        let Err(_error) = read_bundle(&archive(&entries)?) else {
            return Err("expected oversized workflow bundle member refusal".into());
        };
        assert_eq!(read_bundle(&healthy)?, captured);
        Ok(())
    }
}
