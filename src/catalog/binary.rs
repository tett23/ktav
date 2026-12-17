use super::catalog_error;
use crate::{DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin, Result};
use std::path::{Path, PathBuf};

pub(super) const MAX_STR_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_COLLECTION_ITEMS: usize = 4 * 1024 * 1024;

pub(super) struct Decoder<'a> {
    bytes: &'a [u8],
}

impl<'a> Decoder<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn read_exact(&mut self, len: usize) -> std::result::Result<&'a [u8], &'static str> {
        if self.bytes.len() < len {
            return Err("unexpected end of binary cache");
        }
        let (head, tail) = self.bytes.split_at(len);
        self.bytes = tail;
        Ok(head)
    }

    pub(super) fn read_array<const N: usize>(
        &mut self,
    ) -> std::result::Result<[u8; N], &'static str> {
        let slice = self.read_exact(N)?;
        let mut array = [0u8; N];
        array.copy_from_slice(slice);
        Ok(array)
    }

    pub(super) fn read_u8(&mut self) -> std::result::Result<u8, &'static str> {
        Ok(self.read_exact(1)?[0])
    }

    pub(super) fn read_bool(&mut self) -> std::result::Result<bool, &'static str> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid boolean tag in binary cache"),
        }
    }

    pub(super) fn read_u32(&mut self) -> std::result::Result<u32, &'static str> {
        Ok(u32::from_le_bytes(self.read_array::<4>()?))
    }

    pub(super) fn read_str(&mut self, max_len: usize) -> std::result::Result<String, &'static str> {
        let len = self.read_u32()? as usize;
        if len > max_len {
            return Err("string length exceeds limit in binary cache");
        }
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid utf-8 string in binary cache")
    }

    pub(super) fn read_path(
        &mut self,
        max_len: usize,
    ) -> std::result::Result<PathBuf, &'static str> {
        self.read_str(max_len).map(PathBuf::from)
    }

    pub(super) fn read_option<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> std::result::Result<T, &'static str>,
    ) -> std::result::Result<Option<T>, &'static str> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(read(self)?)),
            _ => Err("invalid option tag in binary cache"),
        }
    }

    pub(super) fn read_vec<T>(
        &mut self,
        max_items: usize,
        min_item_bytes: usize,
        mut read: impl FnMut(&mut Self) -> std::result::Result<T, &'static str>,
    ) -> std::result::Result<Vec<T>, &'static str> {
        let count = self.read_u32()? as usize;
        if count > max_items {
            return Err("collection count exceeds limit in binary cache");
        }
        if count.saturating_mul(min_item_bytes) > self.remaining() {
            return Err("truncated collection in binary cache");
        }
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(read(self)?);
        }
        Ok(items)
    }

    pub(super) fn finish(self) -> std::result::Result<(), &'static str> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err("trailing bytes in binary cache")
        }
    }
}

pub(super) fn write_bool(out: &mut Vec<u8>, value: bool) {
    out.push(u8::from(value));
}

pub(super) fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn write_str(out: &mut Vec<u8>, value: &str) -> Result<()> {
    let len = u32::try_from(value.len())
        .map_err(|_| catalog_error("String exceeds binary cache length limit"))?;
    if len as usize > MAX_STR_BYTES {
        return Err(catalog_error("String exceeds binary cache length limit"));
    }
    write_u32(out, len);
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

pub(super) fn write_path(out: &mut Vec<u8>, value: &Path) -> Result<()> {
    let text = value
        .to_str()
        .ok_or_else(|| catalog_error("Non-UTF-8 path cannot be written to binary cache"))?;
    write_str(out, text)
}

pub(super) fn write_option<T>(
    out: &mut Vec<u8>,
    value: Option<&T>,
    write: impl FnOnce(&mut Vec<u8>, &T) -> Result<()>,
) -> Result<()> {
    match value {
        None => out.push(0),
        Some(inner) => {
            out.push(1);
            write(out, inner)?;
        }
    }
    Ok(())
}

pub(super) fn write_count(out: &mut Vec<u8>, count: usize) -> Result<()> {
    let count = u32::try_from(count)
        .map_err(|_| catalog_error("Collection exceeds binary cache length limit"))?;
    if count as usize > MAX_COLLECTION_ITEMS {
        return Err(catalog_error(
            "Collection exceeds binary cache length limit",
        ));
    }
    write_u32(out, count);
    Ok(())
}

fn encode_origin(origin: Origin) -> u8 {
    match origin {
        Origin::Catalog => 0,
        Origin::Local => 1,
        Origin::Import => 2,
        Origin::System => 3,
    }
}

fn decode_origin(tag: u8) -> std::result::Result<Origin, &'static str> {
    match tag {
        0 => Ok(Origin::Catalog),
        1 => Ok(Origin::Local),
        2 => Ok(Origin::Import),
        3 => Ok(Origin::System),
        _ => Err("invalid origin tag in binary cache"),
    }
}

fn encode_document_role(role: DocumentRole) -> u8 {
    match role {
        DocumentRole::License => 0,
        DocumentRole::Notice => 1,
        DocumentRole::Private => 2,
    }
}

fn decode_document_role(tag: u8) -> std::result::Result<DocumentRole, &'static str> {
    match tag {
        0 => Ok(DocumentRole::License),
        1 => Ok(DocumentRole::Notice),
        2 => Ok(DocumentRole::Private),
        _ => Err("invalid document role tag in binary cache"),
    }
}

fn encode_license_kind(kind: LicenseKind) -> u8 {
    match kind {
        LicenseKind::Ofl11 => 0,
        LicenseKind::Mit => 1,
        LicenseKind::Apache20 => 2,
        LicenseKind::Ipa10 => 3,
        LicenseKind::Other => 4,
        LicenseKind::CcBy40 => 5,
        LicenseKind::CcByNd40 => 6,
        LicenseKind::Cc010 => 7,
        LicenseKind::Bsd2Clause => 8,
        LicenseKind::Bsd3Clause => 9,
        LicenseKind::Mpl20 => 10,
        LicenseKind::Ufl10 => 11,
    }
}

fn decode_license_kind(tag: u8) -> std::result::Result<LicenseKind, &'static str> {
    match tag {
        0 => Ok(LicenseKind::Ofl11),
        1 => Ok(LicenseKind::Mit),
        2 => Ok(LicenseKind::Apache20),
        3 => Ok(LicenseKind::Ipa10),
        4 => Ok(LicenseKind::Other),
        5 => Ok(LicenseKind::CcBy40),
        6 => Ok(LicenseKind::CcByNd40),
        7 => Ok(LicenseKind::Cc010),
        8 => Ok(LicenseKind::Bsd2Clause),
        9 => Ok(LicenseKind::Bsd3Clause),
        10 => Ok(LicenseKind::Mpl20),
        11 => Ok(LicenseKind::Ufl10),
        _ => Err("invalid license kind tag in binary cache"),
    }
}

fn encode_license_document(out: &mut Vec<u8>, doc: &LicenseDocument) -> Result<()> {
    write_path(out, &doc.path)?;
    write_str(out, &doc.sha256)?;
    out.push(encode_document_role(doc.role));
    Ok(())
}

fn decode_license_document(
    decoder: &mut Decoder<'_>,
) -> std::result::Result<LicenseDocument, &'static str> {
    Ok(LicenseDocument {
        path: decoder.read_path(MAX_STR_BYTES)?,
        sha256: decoder.read_str(MAX_STR_BYTES)?,
        role: decode_document_role(decoder.read_u8()?)?,
    })
}

pub(super) fn encode_font_info(out: &mut Vec<u8>, font: &FontInfo) -> Result<()> {
    write_str(out, &font.id)?;
    out.push(encode_origin(font.origin));
    write_str(out, &font.family)?;
    write_str(out, &font.style)?;
    write_option(out, font.version.as_ref(), |buf, value| {
        write_str(buf, value)
    })?;
    write_option(out, font.source.as_ref(), |buf, value| {
        write_str(buf, value)
    })?;
    write_option(out, font.source_url.as_ref(), |buf, value| {
        write_str(buf, value)
    })?;
    write_path(out, &font.path)?;
    write_u32(out, font.face);
    write_str(out, &font.sha256)?;
    write_count(out, font.licenses.len())?;
    for doc in &font.licenses {
        encode_license_document(out, doc)?;
    }
    write_option(out, font.license_kind.as_ref(), |buf, kind| {
        buf.push(encode_license_kind(*kind));
        Ok(())
    })?;
    write_bool(out, font.license_unconfirmed);
    write_bool(out, font.available);
    Ok(())
}

pub(super) fn decode_font_info(
    decoder: &mut Decoder<'_>,
) -> std::result::Result<FontInfo, &'static str> {
    let id = decoder.read_str(MAX_STR_BYTES)?;
    let origin = decode_origin(decoder.read_u8()?)?;
    let family = decoder.read_str(MAX_STR_BYTES)?;
    let style = decoder.read_str(MAX_STR_BYTES)?;
    let version = decoder.read_option(|d| d.read_str(MAX_STR_BYTES))?;
    let source = decoder.read_option(|d| d.read_str(MAX_STR_BYTES))?;
    let source_url = decoder.read_option(|d| d.read_str(MAX_STR_BYTES))?;
    let path = decoder.read_path(MAX_STR_BYTES)?;
    let face = decoder.read_u32()?;
    let sha256 = decoder.read_str(MAX_STR_BYTES)?;
    let licenses = decoder.read_vec(MAX_COLLECTION_ITEMS, 9, decode_license_document)?;
    let license_kind = decoder.read_option(|d| decode_license_kind(d.read_u8()?))?;
    let license_unconfirmed = decoder.read_bool()?;
    let available = decoder.read_bool()?;
    Ok(FontInfo {
        id,
        origin,
        family,
        style,
        version,
        source,
        source_url,
        path,
        face,
        sha256,
        licenses,
        license_kind,
        license_unconfirmed,
        available,
    })
}

pub(super) fn decode_font_info_slice(bytes: &[u8]) -> std::result::Result<FontInfo, &'static str> {
    let mut decoder = Decoder::new(bytes);
    let font = decode_font_info(&mut decoder)?;
    decoder.finish()?;
    Ok(font)
}
