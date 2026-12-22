use super::model::MediaWikiFields;
use super::store;
use crate::library::sidecars::parse_virtual_path;
use crate::metadata::sidecar;

/// The MediaWiki metadata of each path, in the order given. An image without
/// any returns an empty record.
#[tauri::command]
pub fn mediawiki_get_metadata(paths: Vec<String>) -> Result<Vec<MediaWikiFields>, String> {
    paths
        .iter()
        .map(|path| {
            let (_source, sidecar_path) = parse_virtual_path(path);
            store::read(&sidecar::load_sidecar(&sidecar_path)).map_err(|e| format!("{path}: {e}"))
        })
        .collect()
}

/// Apply `patch` to every path. Only the fields named in the patch change;
/// `null`, `""`, `[]` and `{}` clear a field. The patch is checked once
/// against an empty record, so a bad value stops the whole call before any
/// sidecar is touched.
#[tauri::command]
pub fn mediawiki_set_metadata(paths: Vec<String>, patch: serde_json::Value) -> Result<(), String> {
    MediaWikiFields::default()
        .apply_patch(&patch)
        .map_err(|errors| errors.join("; "))?;

    let mut failures = Vec::new();
    for path in &paths {
        let (source, sidecar_path) = parse_virtual_path(path);
        let mut patched = Ok(());
        let written = sidecar::update_sidecar(&sidecar_path, &source, |metadata| {
            patched = store::read(metadata).and_then(|mut fields| {
                fields
                    .apply_patch(&patch)
                    .map_err(|errors| errors.join("; "))?;
                store::write(metadata, &fields)
            });
        });
        if let Err(error) = written.map_err(|e| e.to_string()).and(patched) {
            failures.push(format!("{path}: {error}"));
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}
