//! The hook into RapidRAW's export: images are exported into a temporary
//! folder, and each finished file is uploaded to Commons from there. Same
//! arrangement as the Immich export (`immich/uploads.rs`).

use once_cell::sync::Lazy;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};

use super::settings::CommonsSettings;
use super::{pipeline, session, wikitext};
use crate::mediawiki::model::MediaWikiFields;

static FOLDERS: Lazy<Mutex<HashSet<PathBuf>>> = Lazy::new(|| Mutex::new(HashSet::new()));

/// Uploads run one after the other: Wikimedia asks for serial writes, and two
/// files of the same name in flight could otherwise both pass the "already
/// exists" check.
static UPLOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How many problems a message lists before it only counts the rest.
const LISTED_PROBLEMS: usize = 5;

fn file_fields(source_path: &str) -> Result<MediaWikiFields, String> {
    let (_, sidecar) = crate::library::sidecars::parse_virtual_path(source_path);
    crate::mediawiki::store::read(&crate::metadata::sidecar::load_sidecar(&sidecar))
}

/// Every reason why this set of images must not be uploaded as it is.
fn check_images(
    settings: &CommonsSettings,
    images: &[(String, Result<MediaWikiFields, String>)],
    extension: &str,
) -> Result<(), String> {
    pipeline::check_format(extension)?;
    let mut problems = Vec::new();
    let mut names: HashMap<String, &str> = HashMap::new();
    for (image, fields) in images {
        let checked = fields.as_ref().map_err(String::clone).and_then(|fields| {
            pipeline::check_required(settings, fields)?;
            if fields.target_filename.trim().is_empty() {
                return Ok(());
            }
            let exported = format!("export.{extension}");
            let name = wikitext::commons_filename(&fields.target_filename, &exported)?;
            // Commons treats the first letter of a title as a capital.
            let mut letters = name.chars();
            let key: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect();
            match names.insert(key, image) {
                Some(other) => Err(format!("same target file name as {other}")),
                None => Ok(()),
            }
        });
        if let Err(problem) = checked {
            problems.push(format!("{image}: {problem}"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let more = problems.len().saturating_sub(LISTED_PROBLEMS);
    problems.truncate(LISTED_PROBLEMS);
    let mut message = format!("Nothing was uploaded. {}", problems.join("; "));
    if more > 0 {
        message.push_str(&format!("; and {more} more"));
    }
    Err(message)
}

/// A fresh folder to export into. Fails early, before any image is rendered,
/// when Commons is not set up, nobody is signed in or an image is not ready.
pub fn prepare(
    app_handle: &AppHandle,
    paths: &[String],
    extension: &str,
) -> Result<PathBuf, String> {
    session::client(app_handle)?;
    let images: Vec<_> = paths
        .iter()
        .map(|path| {
            let name = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            (name, file_fields(path))
        })
        .collect();
    check_images(&session::load_settings(app_handle), &images, extension)?;
    let root = app_handle
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("commons-exports");
    let mut folders = FOLDERS.lock().unwrap();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if !folders.contains(&entry.path()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let folder = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    folders.insert(folder.clone());
    Ok(folder)
}

/// Called for every exported file. Does nothing unless the file was exported
/// into a folder from [`prepare`].
pub fn on_exported(
    app_handle: &AppHandle,
    source_path: &str,
    output_path: &Path,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let is_ours = output_path
        .ancestors()
        .skip(1)
        .any(|folder| FOLDERS.lock().unwrap().contains(folder));
    if !is_ours {
        return Ok(());
    }
    let file_name = output_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let result =
        tauri::async_runtime::block_on(upload(app_handle, source_path, output_path, cancelled));
    let _ = std::fs::remove_file(output_path);
    match result {
        Ok(outcome) => {
            let _ = app_handle.emit(
                "commons-upload",
                json!({ "fileName": file_name, "commonsName": outcome.filename }),
            );
            match outcome.structured_data_error {
                None => Ok(()),
                Some(error) => Err(format!(
                    "{file_name} is on Commons as \"{}\", but its structured data could not be written: {error}",
                    outcome.filename
                )),
            }
        }
        Err(e) => Err(format!("Commons upload of {file_name} failed: {e}")),
    }
}

async fn upload(
    app_handle: &AppHandle,
    source_path: &str,
    output: &Path,
    cancelled: &AtomicBool,
) -> Result<pipeline::Outcome, String> {
    let _turn = UPLOADING.lock().await;
    if cancelled.load(Ordering::SeqCst) {
        return Err("Export cancelled".to_string());
    }
    let client = session::client(app_handle)?;
    let settings = session::load_settings(app_handle);

    let file_fields = file_fields(source_path)?;

    let bytes = std::fs::read(output).map_err(|e| format!("Cannot read the exported file: {e}"))?;
    let exported_name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let prepared = pipeline::prepare(
        &settings,
        &file_fields,
        &exported_name,
        exif_date(&bytes).as_deref(),
    )?;
    pipeline::publish(&client, &settings, &prepared, bytes).await
}

/// Capture date of the exported file, if it carries one.
fn exif_date(bytes: &[u8]) -> Option<String> {
    let exif = exif::Reader::new()
        .read_from_container(&mut std::io::Cursor::new(bytes))
        .ok()?;
    let field = exif.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)?;
    let exif::Value::Ascii(ref parts) = field.value else {
        return None;
    };
    let raw = String::from_utf8_lossy(parts.first()?).into_owned();
    pipeline::exif_datetime_to_commons(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> CommonsSettings {
        let mut settings = CommonsSettings::default();
        settings.defaults.author = "Harald".into();
        settings.defaults.source = "{{own}}".into();
        settings.defaults.license = "{{Cc-by-sa-4.0}}".into();
        settings.defaults.base_description = "{{en|1=Berlinale 2026}}".into();
        settings
    }

    fn image(name: &str, target: &str) -> (String, Result<MediaWikiFields, String>) {
        let fields = MediaWikiFields {
            target_filename: target.into(),
            ..Default::default()
        };
        (name.into(), Ok(fields))
    }

    #[test]
    fn a_complete_set_passes() {
        let images = [
            image("a.nef", "Anna 1"),
            image("b.nef", "Anna 2"),
            image("c.nef", ""),
        ];
        assert_eq!(check_images(&settings(), &images, "jpg"), Ok(()));
        assert!(check_images(&settings(), &images, "cube").is_err());
    }

    #[test]
    fn two_images_must_not_share_a_name() {
        let images = [
            image("a.nef", "Anna Meier.jpg"),
            image("b.nef", "anna_Meier"),
        ];
        let error = check_images(&settings(), &images, "jpg").unwrap_err();
        assert!(
            error.contains("b.nef: same target file name as a.nef"),
            "{error}"
        );
    }

    #[test]
    fn problems_are_listed_and_counted() {
        let images: Vec<_> = (0..8).map(|i| image(&format!("{i}.nef"), "")).collect();
        let error = check_images(&CommonsSettings::default(), &images, "jpg").unwrap_err();
        assert!(error.contains("0.nef: missing"), "{error}");
        assert!(error.ends_with("and 3 more"), "{error}");

        let damaged = [("x.nef".to_string(), Err("damaged".to_string()))];
        assert!(check_images(&settings(), &damaged, "jpg").is_err());
    }
}
