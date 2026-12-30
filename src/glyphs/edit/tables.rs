//! The tables that an edit writes again (ADR 0047, 書き直す表と写す表 and
//! OS/2): metrics, `maxp`, `head`, `OS/2`, `post` and `VORG`.

use super::super::manifest::round;
use super::super::tables::UNICODE_RANGES;
use super::{AddedGlyph, OutGlyph, int16, u16_at, u32_at, unsupported_source};
use crate::Result;
use crate::font_data::sofel::post::MAC_GLYPH_NAMES;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

fn set(data: &mut [u8], at: usize, value: u16) {
    data[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

/// `hmtx` with a long metric for every glyph, and `hhea` with its values
/// computed again.
pub(crate) fn horizontal(hhea: &[u8], glyphs: &[OutGlyph]) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut hmtx = Vec::with_capacity(glyphs.len() * 4);
    let mut extents: Option<[i32; 3]> = None;
    for glyph in glyphs {
        hmtx.extend(glyph.advance.to_be_bytes());
        hmtx.extend(glyph.lsb.to_be_bytes());
        if let Some([x_min, _, x_max, _]) = glyph.bounds {
            let lsb = i32::from(glyph.lsb);
            let width = i32::from(x_max) - i32::from(x_min);
            let rsb = i32::from(glyph.advance) - (lsb + width);
            let extent = lsb + width;
            let [a, b, c] = extents.unwrap_or([lsb, rsb, extent]);
            extents = Some([a.min(lsb), b.min(rsb), c.max(extent)]);
        }
    }
    let mut out = hhea
        .get(..36)
        .ok_or_else(|| unsupported_source("The hhea table is truncated."))?
        .to_vec();
    set(
        &mut out,
        10,
        glyphs.iter().map(|glyph| glyph.advance).max().unwrap_or(0),
    );
    let names = [
        "minimum left side bearing",
        "minimum right side bearing",
        "x extent",
    ];
    for (index, value) in extents.unwrap_or_default().iter().enumerate() {
        set(
            &mut out,
            12 + index * 2,
            int16(*value, names[index])? as u16,
        );
    }
    set(&mut out, 34, glyphs.len() as u16);
    Ok((hmtx, out))
}

/// `vmtx` with a long metric for every glyph, and `vhea` with its values
/// computed again.
pub(crate) fn vertical(vhea: &[u8], glyphs: &[OutGlyph]) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut vmtx = Vec::with_capacity(glyphs.len() * 4);
    let mut extents: Option<[i32; 3]> = None;
    for glyph in glyphs {
        let (advance, tsb) = glyph.vertical.unwrap_or_default();
        vmtx.extend(advance.to_be_bytes());
        vmtx.extend(tsb.to_be_bytes());
        if let Some([_, y_min, _, y_max]) = glyph.bounds {
            let tsb = i32::from(tsb);
            let height = i32::from(y_max) - i32::from(y_min);
            let bsb = i32::from(advance) - tsb - height;
            let extent = tsb + height;
            let [a, b, c] = extents.unwrap_or([tsb, bsb, extent]);
            extents = Some([a.min(tsb), b.min(bsb), c.max(extent)]);
        }
    }
    let mut out = vhea
        .get(..36)
        .ok_or_else(|| unsupported_source("The vhea table is truncated."))?
        .to_vec();
    set(
        &mut out,
        10,
        glyphs
            .iter()
            .map(|glyph| glyph.vertical.unwrap_or_default().0)
            .max()
            .unwrap_or(0),
    );
    let names = [
        "minimum top side bearing",
        "minimum bottom side bearing",
        "y extent",
    ];
    for (index, value) in extents.unwrap_or_default().iter().enumerate() {
        set(
            &mut out,
            12 + index * 2,
            int16(*value, names[index])? as u16,
        );
    }
    set(&mut out, 34, glyphs.len() as u16);
    Ok((vmtx, out))
}

/// `VORG` with the vertical origin `ascender` for `fresh` glyphs.
pub(crate) fn vorg(data: &[u8], total: u16, fresh: &[u16], ascender: i16) -> Result<Vec<u8>> {
    let default = u16_at(data, 4)? as i16;
    let mut origins: BTreeMap<u16, i16> = BTreeMap::new();
    for index in 0..usize::from(u16_at(data, 6)?) {
        let at = 8 + index * 4;
        let glyph = u16_at(data, at)?;
        if glyph < total {
            origins.insert(glyph, u16_at(data, at + 2)? as i16);
        }
    }
    for glyph in fresh {
        if ascender == default {
            origins.remove(glyph);
        } else {
            origins.insert(*glyph, ascender);
        }
    }
    let mut out = data
        .get(..6)
        .ok_or_else(|| unsupported_source("The VORG table is truncated."))?
        .to_vec();
    out.extend((origins.len() as u16).to_be_bytes());
    for (glyph, origin) in origins {
        out.extend(glyph.to_be_bytes());
        out.extend(origin.to_be_bytes());
    }
    Ok(out)
}

/// `maxp` 0.5 of a `CFF ` font.
pub(crate) fn maxp_cff(_source: &[u8], total: u16) -> Vec<u8> {
    let mut out = 0x0000_5000u32.to_be_bytes().to_vec();
    out.extend(total.to_be_bytes());
    out
}

/// `maxp` 1.0 of a `glyf` font: `stats` computed again, the instruction
/// limits copied from the source.
pub(crate) fn maxp_glyf(source: &[u8], total: u16, stats: &[u16; 6]) -> Vec<u8> {
    let mut out = vec![0; 32];
    out[..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    set(&mut out, 4, total);
    for (index, value) in stats[..4].iter().enumerate() {
        set(&mut out, 6 + index * 2, *value);
    }
    if source.len() >= 32 && source[..4] == [0, 1, 0, 0] {
        out[14..28].copy_from_slice(&source[14..28]);
    } else {
        set(&mut out, 14, 2);
    }
    set(&mut out, 28, stats[4]);
    set(&mut out, 30, stats[5]);
    out
}

/// `head` with the box of all glyphs, `indexToLocFormat` and the revision
/// of `[font] version`.
pub(crate) fn head(
    source: &[u8],
    bounds: [i16; 4],
    loca_format: Option<u16>,
    version: Option<&str>,
) -> Vec<u8> {
    let mut out = source.to_vec();
    out[8..12].copy_from_slice(&[0; 4]);
    for (index, value) in bounds.iter().enumerate() {
        set(&mut out, 36 + index * 2, *value as u16);
    }
    if let Some(format) = loca_format {
        set(&mut out, 50, format);
    }
    if let Some(version) = version {
        let value: f64 = version.parse().unwrap_or(0.0);
        out[4..8].copy_from_slice(&((value * 65536.0).round() as u32).to_be_bytes());
    }
    out
}

/// `OS/2` with the values of ADR 0047's table.
pub(crate) fn os2(
    source: &[u8],
    codepoints: &[u32],
    advances: &[u16],
    bounds: [i16; 4],
    max_context: Option<u16>,
) -> Result<Vec<u8>> {
    if source.len() < 78 {
        return Err(unsupported_source("The OS/2 table is truncated."));
    }
    let mut out = source.to_vec();
    let nonzero: Vec<f64> = advances
        .iter()
        .filter(|advance| **advance != 0)
        .map(|advance| f64::from(*advance))
        .collect();
    let average = if nonzero.is_empty() {
        0
    } else {
        round(nonzero.iter().sum::<f64>() / nonzero.len() as f64)
    };
    set(&mut out, 2, average.clamp(0, 65535) as u16);
    let mut ranges = [0u32; 4];
    for codepoint in codepoints {
        for (bit, first, last) in UNICODE_RANGES {
            if (*first..=*last).contains(codepoint) {
                ranges[usize::from(*bit / 32)] |= 1 << (bit % 32);
            }
        }
    }
    for (index, range) in ranges.iter().enumerate() {
        out[42 + 4 * index..46 + 4 * index].copy_from_slice(&range.to_be_bytes());
    }
    let bmp = |value: Option<&u32>| value.map_or(0xFFFF, |v| (*v).min(0xFFFF) as u16);
    set(&mut out, 64, bmp(codepoints.iter().min()));
    set(&mut out, 66, bmp(codepoints.iter().max()));
    let ascent = u16_at(source, 74)?.max(bounds[3].max(0) as u16);
    let descent = u16_at(source, 76)?.max((-i32::from(bounds[1])).clamp(0, 65535) as u16);
    set(&mut out, 74, ascent);
    set(&mut out, 76, descent);
    if u16_at(source, 0)? >= 2 && out.len() >= 96 {
        let context = u16_at(source, 94)?.max(max_context.unwrap_or(0));
        set(&mut out, 94, context);
    }
    Ok(out)
}

/// The glyph names of `post` versions 1 and 2, read in place.
pub(crate) struct PostNames<'a> {
    /// The glyphs that the table covers.
    count: usize,
    /// The name indices of version 2; version 1 has the standard order.
    indices: Option<&'a [u8]>,
    /// The strings of version 2, in order.
    strings: Vec<&'a [u8]>,
}

impl<'a> PostNames<'a> {
    /// `None` for a version without names.
    pub(crate) fn read(data: &'a [u8], count: u16) -> Result<Option<Self>> {
        match u32_at(data, 0)? {
            0x0001_0000 => Ok(Some(Self {
                count: usize::from(count),
                indices: None,
                strings: Vec::new(),
            })),
            0x0002_0000 => {
                let count = usize::from(u16_at(data, 32)?);
                let mut at = 34 + count * 2;
                let indices = data
                    .get(34..at)
                    .ok_or_else(|| unsupported_source("A post name index is truncated."))?;
                let mut strings = Vec::new();
                while at < data.len() {
                    let length = usize::from(data[at]);
                    strings
                        .push(data.get(at + 1..at + 1 + length).ok_or_else(|| {
                            unsupported_source("A post glyph name is truncated.")
                        })?);
                    at += 1 + length;
                }
                Ok(Some(Self {
                    count,
                    indices: Some(indices),
                    strings,
                }))
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn name(&self, id: usize) -> Option<Cow<'a, str>> {
        let index = match self.indices {
            Some(indices) => usize::from(u16_at(indices, id * 2).ok()?),
            None => id,
        };
        match (index.checked_sub(MAC_GLYPH_NAMES.len()), self.indices) {
            (Some(custom), Some(_)) => self
                .strings
                .get(custom)
                .map(|bytes| String::from_utf8_lossy(bytes)),
            _ => MAC_GLYPH_NAMES.get(index).copied().map(Cow::Borrowed),
        }
    }
}

/// The `post` table of the source and its glyph names.
pub(crate) struct Post {
    data: Vec<u8>,
    version: u32,
    /// The names of the source glyphs (versions 1 and 2).
    names: Option<Vec<Option<String>>>,
    /// The name indices of version 2.
    indices: Vec<u16>,
    /// The strings of version 2, in order.
    strings: Vec<Vec<u8>>,
}

impl Post {
    pub(crate) fn read(data: &[u8], count: u16) -> Result<Post> {
        let version = u32_at(data, 0)?;
        let mut post = Post {
            data: data.to_vec(),
            version,
            names: None,
            indices: Vec::new(),
            strings: Vec::new(),
        };
        match version {
            0x0001_0000 => post.indices = (0..count.min(258)).collect(),
            0x0002_0000 => {
                let glyphs = usize::from(u16_at(data, 32)?);
                post.indices = (0..glyphs)
                    .map(|id| u16_at(data, 34 + id * 2))
                    .collect::<Result<_>>()?;
            }
            _ => {}
        }
        if let Some(names) = PostNames::read(data, count)? {
            post.names = Some(
                (0..names.count)
                    .map(|id| names.name(id).map(Cow::into_owned))
                    .collect(),
            );
            post.strings = names.strings.iter().map(|string| string.to_vec()).collect();
        }
        Ok(post)
    }

    pub(crate) fn name(&self, id: u16) -> Option<&str> {
        self.names
            .as_ref()
            .and_then(|names| names.get(usize::from(id)))
            .and_then(Option::as_deref)
    }

    pub(crate) fn has_names(&self) -> bool {
        self.names.is_some()
    }

    /// The names that an added name must not repeat: the names of the
    /// source glyphs in version 2, the 258 standard names in version 1.
    pub(crate) fn reserved_names(&self) -> BTreeSet<String> {
        if self.version == 0x0001_0000 {
            MAC_GLYPH_NAMES
                .iter()
                .map(|name| (*name).to_owned())
                .collect()
        } else {
            self.names.iter().flatten().flatten().cloned().collect()
        }
    }

    /// The output `post`: version 2 with the added names after the source
    /// names when the edit adds glyphs to a font of version 1 or 2, else
    /// the source table.
    pub(crate) fn edited(&self, glyphs: &[AddedGlyph], layers: &[String], total: u16) -> Vec<u8> {
        if !self.has_names() || (glyphs.is_empty() && layers.is_empty()) {
            return self.data.clone();
        }
        let mut out = self.data[..32].to_vec();
        out[..4].copy_from_slice(&0x0002_0000u32.to_be_bytes());
        out.extend(total.to_be_bytes());
        let mut indices = self.indices.clone();
        let mut strings = self.strings.clone();
        for name in glyphs.iter().map(|glyph| &glyph.name).chain(layers) {
            match MAC_GLYPH_NAMES.iter().position(|standard| standard == name) {
                Some(index) => indices.push(index as u16),
                None => {
                    indices.push(258 + strings.len() as u16);
                    strings.push(name.as_bytes().to_vec());
                }
            }
        }
        for index in indices {
            out.extend(index.to_be_bytes());
        }
        for string in strings {
            out.push(string.len() as u8);
            out.extend(string);
        }
        out
    }
}
