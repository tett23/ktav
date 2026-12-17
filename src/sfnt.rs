use crate::font_data::{Face, FontError, FontFile, Names};
use crate::{Error, Result};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FaceMetadata {
    pub face: u32,
    pub family: String,
    pub style: String,
    pub version: Option<String>,
}

/// Reads the names and versions of the faces in a TrueType or OpenType file.
pub fn read_faces(bytes: &[u8]) -> Result<Vec<FaceMetadata>> {
    let file = FontFile::new(bytes).map_err(invalid_font)?;
    if matches!(&file, FontFile::Collection(..)) && file.len() == 0 {
        return Err(Error::new("invalid_font", "The font collection is empty"));
    }

    file.faces()
        .enumerate()
        .map(|(index, font)| read_face(font.map_err(invalid_font)?, index as u32))
        .collect()
}

fn read_face(font: Face<'_>, face: u32) -> Result<FaceMetadata> {
    let names = font.name().map_err(invalid_font)?;
    let family = family_name(&names)
        .ok_or_else(|| Error::new("invalid_font", format!("Face {face} has no family name")))?;
    let style = style_name(&names)
        .ok_or_else(|| Error::new("invalid_font", format!("Face {face} has no style name")))?;

    Ok(FaceMetadata {
        face,
        family,
        style,
        version: name(&names, VERSION_STRING),
    })
}

/// Whether every face of a font file has a copyright notice (name ID 0).
#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub(crate) fn has_copyright_notice(bytes: &[u8]) -> bool {
    FontFile::new(bytes).is_ok_and(|file| {
        file.faces().all(|font| {
            font.ok()
                .and_then(|font| font.name().ok())
                .and_then(|names| name(&names, COPYRIGHT_NOTICE))
                .is_some_and(|notice| !notice.trim().is_empty())
        })
    })
}

/// The typographic family name, or the family name.
pub(crate) fn family_name(names: &Names<'_>) -> Option<String> {
    name(names, 16).or_else(|| name(names, 1))
}

/// The typographic subfamily name, or the subfamily name.
pub(crate) fn style_name(names: &Names<'_>) -> Option<String> {
    name(names, 17).or_else(|| name(names, 2))
}

/// The preferred record with `id`: Windows English, Macintosh Roman, then other Unicode records.
pub(crate) fn name(names: &Names<'_>, id: u16) -> Option<String> {
    names
        .records()
        .filter(|record| record.name_id == id)
        .filter_map(|record| {
            let value = names.string(&record).ok()?;
            let trimmed = value.trim();
            let unicode = record.platform_id == 0
                || (record.platform_id == 3 && matches!(record.encoding_id, 0 | 1 | 10));
            let rank = match (record.platform_id, record.language_id) {
                (3, 0x0409) => 0,
                (1, 0) => 1,
                _ if unicode => 2,
                _ => 3,
            };
            (!trimmed.is_empty() && !trimmed.contains(['\u{fffd}', '\0']))
                .then_some((rank, trimmed.to_owned()))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, value)| value)
}

/// The name IDs that ktav reads.
#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub(crate) const COPYRIGHT_NOTICE: u16 = 0;
pub(crate) const VERSION_STRING: u16 = 5;
pub(crate) const POSTSCRIPT_NAME: u16 = 6;

fn invalid_font(error: FontError) -> Error {
    Error::new("invalid_font", error.to_string())
}
