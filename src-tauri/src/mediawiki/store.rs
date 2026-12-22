//! The place of the metadata in the sidecar: the optional top-level key
//! `mediawiki`. It travels in `ImageMetadata::extra`, where RapidRAW keeps
//! every key it does not know, so the upstream struct needs no change and an
//! unmodified RapidRAW preserves the data as well.

use super::model::MediaWikiFields;
use crate::metadata::sidecar::ImageMetadata;

const KEY: &str = "mediawiki";

/// The metadata of an image, empty if it has none. An entry that cannot be
/// read is an error, so nobody overwrites or publishes without noticing.
pub fn read(metadata: &ImageMetadata) -> Result<MediaWikiFields, String> {
    match metadata.extra.get(KEY) {
        None | Some(serde_json::Value::Null) => Ok(MediaWikiFields::default()),
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| format!("The MediaWiki metadata in the sidecar is damaged: {e}")),
    }
}

pub fn write(metadata: &mut ImageMetadata, fields: &MediaWikiFields) -> Result<(), String> {
    if fields.is_empty() {
        metadata.extra.remove(KEY);
    } else {
        let value = serde_json::to_value(fields).map_err(|e| e.to_string())?;
        metadata.extra.insert(KEY.to_string(), value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::sidecar::parse_sidecar;

    #[test]
    fn survives_a_sidecar_round_trip() {
        // The shape written before the upstream merge.
        let mut metadata = parse_sidecar(
            r#"{"version":1,"rating":3,"adjustments":null,"mediawiki":{"author":"Harald"}}"#,
        )
        .unwrap();
        let mut fields = read(&metadata).unwrap();
        assert_eq!(fields.author, "Harald");

        fields.depicts = vec!["Q42".into()];
        write(&mut metadata, &fields).unwrap();
        let text = serde_json::to_string(&metadata).unwrap();
        assert!(text.contains(r#""mediawiki":{"#), "{text}");
        assert_eq!(read(&parse_sidecar(&text).unwrap()).unwrap(), fields);

        write(&mut metadata, &MediaWikiFields::default()).unwrap();
        assert!(!metadata.extra.contains_key(KEY));
    }

    #[test]
    fn a_damaged_entry_is_an_error() {
        let metadata = parse_sidecar(r#"{"version":1,"mediawiki":{"author":5}}"#).unwrap();
        assert!(read(&metadata).is_err());
    }
}
