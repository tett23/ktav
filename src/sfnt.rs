use crate::{Error, Result};
use read_fonts::tables::name::{Name, NameId};
use read_fonts::{FileRef, FontRef, TableProvider};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FaceMetadata {
    pub face: u32,
    pub family: String,
    pub style: String,
    pub version: Option<String>,
}

/// Reads the names and versions of the faces in a TrueType or OpenType file.
pub fn read_faces(bytes: &[u8]) -> Result<Vec<FaceMetadata>> {
    let file = FileRef::new(bytes).map_err(invalid_font)?;
    if matches!(&file, FileRef::Collection(collection) if collection.is_empty()) {
        return Err(Error::new("invalid_font", "The font collection is empty"));
    }

    file.fonts()
        .enumerate()
        .map(|(index, font)| read_face(font.map_err(invalid_font)?, index as u32))
        .collect()
}

fn read_face(font: FontRef<'_>, face: u32) -> Result<FaceMetadata> {
    let names = font.name().map_err(invalid_font)?;
    let family = family_name(&names)
        .ok_or_else(|| Error::new("invalid_font", format!("Face {face} has no family name")))?;
    let style = style_name(&names)
        .ok_or_else(|| Error::new("invalid_font", format!("Face {face} has no style name")))?;

    Ok(FaceMetadata {
        face,
        family,
        style,
        version: name(&names, NameId::VERSION_STRING),
    })
}

/// Whether every face of a font file has a copyright notice (name ID 0).
#[cfg(not(target_os = "wasi"))]
pub(crate) fn has_copyright_notice(bytes: &[u8]) -> bool {
    FileRef::new(bytes).is_ok_and(|file| {
        file.fonts().all(|font| {
            font.ok()
                .and_then(|font| font.name().ok())
                .and_then(|names| name(&names, NameId::COPYRIGHT_NOTICE))
                .is_some_and(|notice| !notice.trim().is_empty())
        })
    })
}

/// The typographic family name, or the family name.
pub(crate) fn family_name(names: &Name<'_>) -> Option<String> {
    name(names, NameId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| name(names, NameId::FAMILY_NAME))
}

/// The typographic subfamily name, or the subfamily name.
pub(crate) fn style_name(names: &Name<'_>) -> Option<String> {
    name(names, NameId::TYPOGRAPHIC_SUBFAMILY_NAME).or_else(|| name(names, NameId::SUBFAMILY_NAME))
}

/// The preferred record with `id`: Windows English, Macintosh Roman, then other Unicode records.
pub(crate) fn name(names: &Name<'_>, id: NameId) -> Option<String> {
    names
        .name_record()
        .iter()
        .filter(|record| record.name_id() == id)
        .filter_map(|record| {
            let value = record.string(names.string_data()).ok()?.to_string();
            let trimmed = value.trim();
            let rank = match (record.platform_id(), record.language_id()) {
                (3, 0x0409) => 0,
                (1, 0) => 1,
                _ if record.is_unicode() => 2,
                _ => 3,
            };
            (!trimmed.is_empty() && !trimmed.contains(['\u{fffd}', '\0']))
                .then_some((rank, trimmed.to_owned()))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, value)| value)
}

fn invalid_font(error: read_fonts::ReadError) -> Error {
    Error::new("invalid_font", error.to_string())
}
