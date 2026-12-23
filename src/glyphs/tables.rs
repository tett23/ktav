//! The fixed tables of a built font (ADR 0045, 出力の形 to cmap).

use super::manifest::{Font, round};
use super::{coordinate_out_of_range, invalid_manifest};
use crate::Result;

fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn set(data: &mut [u8], at: usize, value: u16) {
    data[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

/// The metrics of one output glyph.
pub(crate) struct Metrics {
    pub(crate) advance: u16,
    /// The rounded box `[xMin, yMin, xMax, yMax]` of a glyph with an outline.
    pub(crate) bounds: Option<[i16; 4]>,
}

fn int16(value: i32, what: &str) -> Result<i16> {
    i16::try_from(value).map_err(|_| {
        coordinate_out_of_range(format!("The {what} {value} is outside -32768 to 32767."))
    })
}

/// The values of `hmtx`, `hhea`, `vmtx`, `vhea` and the `head` box.
pub(crate) struct Layout {
    pub(crate) hmtx: Vec<u8>,
    pub(crate) hhea: Vec<u8>,
    pub(crate) vmtx: Vec<u8>,
    pub(crate) vhea: Vec<u8>,
    pub(crate) bounds: [i16; 4],
}

pub(crate) fn metrics(font: &Font, glyphs: &[Metrics]) -> Result<Layout> {
    let ascender = i32::from(font.ascender);
    let height = ascender - i32::from(font.descender);
    let mut hmtx = Vec::new();
    let mut vmtx = Vec::new();
    let mut box_: Option<[i16; 4]> = None;
    let mut horizontal: Option<[i32; 3]> = None;
    let mut vertical: Option<[i32; 3]> = None;
    for glyph in glyphs {
        let advance = i32::from(glyph.advance);
        let (lsb, tsb) = match glyph.bounds {
            None => (0, 0),
            Some([x_min, y_min, x_max, y_max]) => {
                let (x_min, y_min, x_max, y_max) = (
                    i32::from(x_min),
                    i32::from(y_min),
                    i32::from(x_max),
                    i32::from(y_max),
                );
                let rsb = int16(advance - x_max, "right side bearing")?;
                let tsb = int16(ascender - y_max, "top side bearing")?;
                let bsb = int16(height - (ascender - y_min), "bottom side bearing")?;
                let extent = int16(ascender - y_min, "vertical extent")?;
                let [a, b, c] = horizontal.unwrap_or([x_min, i32::from(rsb), x_max]);
                horizontal = Some([a.min(x_min), b.min(i32::from(rsb)), c.max(x_max)]);
                let [d, e, f] =
                    vertical.unwrap_or([i32::from(tsb), i32::from(bsb), i32::from(extent)]);
                vertical = Some([
                    d.min(i32::from(tsb)),
                    e.min(i32::from(bsb)),
                    f.max(i32::from(extent)),
                ]);
                let bounds = glyph.bounds.unwrap();
                box_ = Some(match box_ {
                    None => bounds,
                    Some(b) => [
                        b[0].min(bounds[0]),
                        b[1].min(bounds[1]),
                        b[2].max(bounds[2]),
                        b[3].max(bounds[3]),
                    ],
                });
                (x_min as i16, tsb)
            }
        };
        hmtx.extend(glyph.advance.to_be_bytes());
        hmtx.extend(lsb.to_be_bytes());
        vmtx.extend((height as u16).to_be_bytes());
        vmtx.extend(tsb.to_be_bytes());
    }
    let count = glyphs.len() as u16;
    let mut hhea = vec![0; 36];
    set(&mut hhea, 0, 1);
    set(&mut hhea, 4, font.ascender as u16);
    set(&mut hhea, 6, font.descender as u16);
    set(
        &mut hhea,
        10,
        glyphs.iter().map(|glyph| glyph.advance).max().unwrap_or(0),
    );
    for (i, value) in horizontal.unwrap_or_default().into_iter().enumerate() {
        set(
            &mut hhea,
            12 + 2 * i,
            int16(value, "horizontal metric")? as u16,
        );
    }
    let (rise, run) = caret_slope(font);
    set(&mut hhea, 18, rise as u16);
    set(&mut hhea, 20, run as u16);
    set(&mut hhea, 34, count);

    let half = font.units_per_em / 2;
    let mut vhea = vec![0; 36];
    vhea[..4].copy_from_slice(&[0, 1, 0x10, 0]);
    set(&mut vhea, 4, half);
    set(&mut vhea, 6, (-(half as i16)) as u16);
    set(&mut vhea, 10, height as u16);
    for (i, value) in vertical.unwrap_or_default().into_iter().enumerate() {
        set(&mut vhea, 12 + 2 * i, value as i16 as u16);
    }
    set(&mut vhea, 20, 1);
    set(&mut vhea, 34, count);
    Ok(Layout {
        hmtx,
        hhea,
        vmtx,
        vhea,
        bounds: box_.unwrap_or_default(),
    })
}

/// `caretSlopeRise` and `caretSlopeRun`: (1, 0) for an upright font, and
/// otherwise the slope of `italic_angle` (counterclockwise from the
/// vertical) whose longer side is the em.
fn caret_slope(font: &Font) -> (i16, i16) {
    let angle = font.face.italic_angle();
    if angle == 0.0 {
        return (1, 0);
    }
    let (sine, cosine) = angle.to_radians().sin_cos();
    let scale = f64::from(font.units_per_em) / sine.abs().max(cosine);
    let side = |value: f64| round(value * scale) as i16;
    (side(cosine), side(-sine))
}

/// `fontRevision`: the version rounded to the nearest 1/65536.
fn revision(version: &str) -> u32 {
    let value: f64 = version.parse().unwrap_or(0.0);
    (value * 65536.0).round() as u32
}

pub(crate) fn head(font: &Font, bounds: [i16; 4]) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[4..8].copy_from_slice(&revision(&font.version).to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
    set(&mut head, 16, 1);
    set(&mut head, 18, font.units_per_em);
    for at in [20, 28] {
        head[at..at + 8].copy_from_slice(&2_084_000_000u64.to_be_bytes());
    }
    for (i, value) in bounds.iter().enumerate() {
        set(&mut head, 36 + 2 * i, *value as u16);
    }
    let mac_style = u16::from(font.face.is_bold()) | u16::from(font.face.is_italic()) << 1;
    set(&mut head, 44, mac_style);
    set(&mut head, 46, 8);
    set(&mut head, 48, 2);
    head
}

pub(crate) fn maxp(count: u16) -> Vec<u8> {
    words(&[0, 0x5000, count])
}

pub(crate) fn post(font: &Font) -> Vec<u8> {
    let em = f64::from(font.units_per_em);
    let mut post = vec![0; 32];
    set(&mut post, 0, 3);
    let face = &font.face;
    let angle = round(face.italic_angle() * 65536.0) as i32;
    post[4..8].copy_from_slice(&angle.to_be_bytes());
    let position = face
        .underline_position
        .unwrap_or((-round(em * 0.075)) as i16);
    set(&mut post, 8, position as u16);
    let thickness = face.underline_thickness.unwrap_or(round(em * 0.05) as i16);
    set(&mut post, 10, thickness as u16);
    set(&mut post, 14, u16::from(face.fixed_pitch == Some(true)));
    post
}

pub(crate) fn vorg(font: &Font) -> Vec<u8> {
    words(&[1, 0, font.ascender as u16, 0])
}

/// The PostScript name: the family's, whose style is `Regular`, or the same
/// family with the style without its spaces. A style that a PostScript name
/// cannot hold gives a hash of both.
pub(crate) fn postscript_name(font: &Font) -> String {
    let regular = crate::compose_ttf::postscript_name(&font.family);
    let style = font.face.style();
    if style == "Regular" {
        return regular;
    }
    let family = regular.strip_suffix("Regular").unwrap_or(&regular);
    let name = format!("{family}{}", style.replace(' ', ""));
    let valid = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    if name.len() <= 63 && name.len() > family.len() && name.bytes().all(valid) {
        name
    } else {
        let both = format!("{}\0{style}", font.family);
        format!("Ktav-{}", &crate::sha256(both.as_bytes())[..24])
    }
}

/// The `name` table. `strings` are those of the features and the axes, which
/// have the name IDs from 256.
pub(crate) fn name(font: &Font, postscript: &str, strings: &[String]) -> Result<Vec<u8>> {
    let style = font.face.style();
    let full = if style == "Regular" {
        font.family.clone()
    } else {
        format!("{} {style}", font.family)
    };
    let unique = format!("{};{postscript}", font.version);
    let version = format!("Version {}", font.version);
    let mut names: Vec<(u16, &str)> = vec![
        (1, &font.family),
        (2, style),
        (3, &unique),
        (4, &full),
        (5, &version),
        (6, postscript),
    ];
    for (id, value) in [
        (0, &font.copyright),
        (13, &font.license),
        (14, &font.license_url),
        (16, &font.face.typographic_family),
        (17, &font.face.typographic_style),
    ] {
        if let Some(value) = value {
            names.push((id, value));
        }
    }
    names.extend((256..).zip(strings.iter().map(String::as_str)));
    names.sort_by_key(|(id, _)| *id);
    let length: usize = names
        .iter()
        .map(|(_, value)| 2 * value.encode_utf16().count())
        .sum();
    if length.max(6 + 12 * names.len()) > usize::from(u16::MAX) {
        return Err(invalid_manifest(
            "The names of the font are longer than a name table holds.",
        ));
    }
    let mut bytes = words(&[0, names.len() as u16, 6 + names.len() as u16 * 12]);
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        bytes.extend(words(&[
            3,
            1,
            0x0409,
            id,
            encoded.len() as u16,
            strings.len() as u16,
        ]));
        strings.extend(encoded);
    }
    bytes.extend(strings);
    Ok(bytes)
}

/// The `ulUnicodeRange` bits of OpenType's OS/2 table: (bit, first, last).
pub(crate) const UNICODE_RANGES: &[(u8, u32, u32)] = &[
    (0, 0x0000, 0x007F),
    (1, 0x0080, 0x00FF),
    (2, 0x0100, 0x017F),
    (3, 0x0180, 0x024F),
    (4, 0x0250, 0x02AF),
    (4, 0x1D00, 0x1DBF),
    (5, 0x02B0, 0x02FF),
    (5, 0xA700, 0xA71F),
    (6, 0x0300, 0x036F),
    (6, 0x1DC0, 0x1DFF),
    (7, 0x0370, 0x03FF),
    (8, 0x2C80, 0x2CFF),
    (9, 0x0400, 0x052F),
    (9, 0x2DE0, 0x2DFF),
    (9, 0xA640, 0xA69F),
    (10, 0x0530, 0x058F),
    (11, 0x0590, 0x05FF),
    (12, 0xA500, 0xA63F),
    (13, 0x0600, 0x06FF),
    (13, 0x0750, 0x077F),
    (14, 0x07C0, 0x07FF),
    (15, 0x0900, 0x097F),
    (16, 0x0980, 0x09FF),
    (17, 0x0A00, 0x0A7F),
    (18, 0x0A80, 0x0AFF),
    (19, 0x0B00, 0x0B7F),
    (20, 0x0B80, 0x0BFF),
    (21, 0x0C00, 0x0C7F),
    (22, 0x0C80, 0x0CFF),
    (23, 0x0D00, 0x0D7F),
    (24, 0x0E00, 0x0E7F),
    (25, 0x0E80, 0x0EFF),
    (26, 0x10A0, 0x10FF),
    (26, 0x2D00, 0x2D2F),
    (27, 0x1B00, 0x1B7F),
    (28, 0x1100, 0x11FF),
    (29, 0x1E00, 0x1EFF),
    (29, 0x2C60, 0x2C7F),
    (29, 0xA720, 0xA7FF),
    (30, 0x1F00, 0x1FFF),
    (31, 0x2000, 0x206F),
    (31, 0x2E00, 0x2E7F),
    (32, 0x2070, 0x209F),
    (33, 0x20A0, 0x20CF),
    (34, 0x20D0, 0x20FF),
    (35, 0x2100, 0x214F),
    (36, 0x2150, 0x218F),
    (37, 0x2190, 0x21FF),
    (37, 0x27F0, 0x27FF),
    (37, 0x2900, 0x297F),
    (37, 0x2B00, 0x2BFF),
    (38, 0x2200, 0x22FF),
    (38, 0x2A00, 0x2AFF),
    (38, 0x27C0, 0x27EF),
    (38, 0x2980, 0x29FF),
    (39, 0x2300, 0x23FF),
    (40, 0x2400, 0x243F),
    (41, 0x2440, 0x245F),
    (42, 0x2460, 0x24FF),
    (43, 0x2500, 0x257F),
    (44, 0x2580, 0x259F),
    (45, 0x25A0, 0x25FF),
    (46, 0x2600, 0x26FF),
    (47, 0x2700, 0x27BF),
    (48, 0x3000, 0x303F),
    (49, 0x3040, 0x309F),
    (50, 0x30A0, 0x30FF),
    (50, 0x31F0, 0x31FF),
    (51, 0x3100, 0x312F),
    (51, 0x31A0, 0x31BF),
    (52, 0x3130, 0x318F),
    (53, 0xA840, 0xA87F),
    (54, 0x3200, 0x32FF),
    (55, 0x3300, 0x33FF),
    (56, 0xAC00, 0xD7AF),
    (57, 0x1_0000, 0x10_FFFF),
    (58, 0x1_0900, 0x1_091F),
    (59, 0x4E00, 0x9FFF),
    (59, 0x2E80, 0x2FDF),
    (59, 0x2FF0, 0x2FFF),
    (59, 0x3400, 0x4DBF),
    (59, 0x2_0000, 0x2_A6DF),
    (59, 0x3190, 0x319F),
    (60, 0xE000, 0xF8FF),
    (61, 0x31C0, 0x31EF),
    (61, 0xF900, 0xFAFF),
    (61, 0x2_F800, 0x2_FA1F),
    (62, 0xFB00, 0xFB4F),
    (63, 0xFB50, 0xFDFF),
    (64, 0xFE20, 0xFE2F),
    (65, 0xFE10, 0xFE1F),
    (65, 0xFE30, 0xFE4F),
    (66, 0xFE50, 0xFE6F),
    (67, 0xFE70, 0xFEFF),
    (68, 0xFF00, 0xFFEF),
    (69, 0xFFF0, 0xFFFF),
    (70, 0x0F00, 0x0FFF),
    (71, 0x0700, 0x074F),
    (72, 0x0780, 0x07BF),
    (73, 0x0D80, 0x0DFF),
    (74, 0x1000, 0x109F),
    (75, 0x1200, 0x139F),
    (75, 0x2D80, 0x2DDF),
    (76, 0x13A0, 0x13FF),
    (77, 0x1400, 0x167F),
    (78, 0x1680, 0x169F),
    (79, 0x16A0, 0x16FF),
    (80, 0x1780, 0x17FF),
    (80, 0x19E0, 0x19FF),
    (81, 0x1800, 0x18AF),
    (82, 0x2800, 0x28FF),
    (83, 0xA000, 0xA4CF),
    (84, 0x1700, 0x177F),
    (85, 0x1_0300, 0x1_032F),
    (86, 0x1_0330, 0x1_034F),
    (87, 0x1_0400, 0x1_044F),
    (88, 0x1_D000, 0x1_D24F),
    (89, 0x1_D400, 0x1_D7FF),
    (90, 0xF_0000, 0x10_FFFD),
    (91, 0xFE00, 0xFE0F),
    (91, 0xE_0100, 0xE_01EF),
    (92, 0xE_0000, 0xE_007F),
    (93, 0x1900, 0x194F),
    (94, 0x1950, 0x197F),
    (95, 0x1980, 0x19DF),
    (96, 0x1A00, 0x1A1F),
    (97, 0x2C00, 0x2C5F),
    (98, 0x2D30, 0x2D7F),
    (99, 0x4DC0, 0x4DFF),
    (100, 0xA800, 0xA82F),
    (101, 0x1_0000, 0x1_013F),
    (102, 0x1_0140, 0x1_018F),
    (103, 0x1_0380, 0x1_039F),
    (104, 0x1_03A0, 0x1_03DF),
    (105, 0x1_0450, 0x1_047F),
    (106, 0x1_0480, 0x1_04AF),
    (107, 0x1_0800, 0x1_083F),
    (108, 0x1_0A00, 0x1_0A5F),
    (109, 0x1_D300, 0x1_D35F),
    (110, 0x1_2000, 0x1_247F),
    (111, 0x1_D360, 0x1_D37F),
    (112, 0x1B80, 0x1BBF),
    (113, 0x1C00, 0x1C4F),
    (114, 0x1C50, 0x1C7F),
    (115, 0xA880, 0xA8DF),
    (116, 0xA900, 0xA92F),
    (117, 0xA930, 0xA95F),
    (118, 0xAA00, 0xAA5F),
    (119, 0x1_0190, 0x1_01CF),
    (120, 0x1_01D0, 0x1_01FF),
    (121, 0x1_0280, 0x1_02DF),
    (121, 0x1_0920, 0x1_093F),
    (122, 0x1_F000, 0x1_F09F),
];

pub(crate) fn os2(font: &Font, codepoints: &[u32], advances: &[u16], max_context: u16) -> Vec<u8> {
    let em = f64::from(font.units_per_em);
    let scaled = |factor: f64| round(em * factor) as i16 as u16;
    let mut os2 = vec![0; 96];
    set(&mut os2, 0, 4);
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
    set(&mut os2, 2, average as u16);
    let face = &font.face;
    set(&mut os2, 4, face.weight.unwrap_or(400));
    set(&mut os2, 6, face.width.unwrap_or(5));
    for at in [10, 18] {
        set(&mut os2, at, scaled(0.65));
    }
    for at in [12, 20] {
        set(&mut os2, at, scaled(0.6));
    }
    set(&mut os2, 16, scaled(0.075));
    set(&mut os2, 24, scaled(0.35));
    set(&mut os2, 26, scaled(0.05));
    set(&mut os2, 28, scaled(0.22));
    os2[32..42].copy_from_slice(&face.panose.unwrap_or_default());
    let mut ranges = [0u32; 4];
    for codepoint in codepoints {
        for (bit, first, last) in UNICODE_RANGES {
            if (*first..=*last).contains(codepoint) {
                ranges[usize::from(*bit / 32)] |= 1 << (bit % 32);
            }
        }
    }
    for (i, range) in ranges.iter().enumerate() {
        os2[42 + 4 * i..46 + 4 * i].copy_from_slice(&range.to_be_bytes());
    }
    os2[58..62].copy_from_slice(b"    ");
    // USE_TYPO_METRICS, and the style. REGULAR excludes the others.
    let (bold, italic) = (face.is_bold(), face.is_italic());
    let regular = face.style() == "Regular" && !italic;
    set(
        &mut os2,
        62,
        0x0080 | u16::from(regular) << 6 | u16::from(bold) << 5 | u16::from(italic),
    );
    let bmp = |value: Option<&u32>| value.map_or(0xFFFF, |v| (*v).min(0xFFFF) as u16);
    set(&mut os2, 64, bmp(codepoints.iter().min()));
    set(&mut os2, 66, bmp(codepoints.iter().max()));
    set(&mut os2, 68, font.ascender as u16);
    set(&mut os2, 70, font.descender as u16);
    set(&mut os2, 74, font.ascender as u16);
    set(&mut os2, 76, (-i32::from(font.descender)) as u16);
    set(&mut os2, 86, face.x_height.unwrap_or(0) as u16);
    set(&mut os2, 88, face.cap_height.unwrap_or(0) as u16);
    set(&mut os2, 92, 0x20);
    set(&mut os2, 94, max_context);
    os2
}

/// A format 4 subtable of `mapping` (ascending codepoints below U+10000).
fn format4(mapping: &[(u32, u16)]) -> Vec<u8> {
    // Runs of consecutive codepoints.
    let mut runs: Vec<Vec<(u32, u16)>> = Vec::new();
    for &(code, glyph) in mapping {
        match runs.last_mut() {
            Some(run) if run.last().unwrap().0 + 1 == code => run.push((code, glyph)),
            _ => runs.push(vec![(code, glyph)]),
        }
    }
    if runs
        .last()
        .is_none_or(|run| run.last().unwrap().0 != 0xFFFF)
    {
        runs.push(Vec::new());
    }
    let count = runs.len();
    let (mut ends, mut starts, mut deltas, mut offsets) = (vec![], vec![], vec![], vec![]);
    let mut glyph_ids: Vec<u16> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        if run.is_empty() {
            ends.push(0xFFFF);
            starts.push(0xFFFF);
            deltas.push(1);
            offsets.push(0);
            continue;
        }
        let (start, end) = (run[0].0 as u16, run.last().unwrap().0 as u16);
        ends.push(end);
        starts.push(start);
        let delta = run[0].1.wrapping_sub(start);
        if run
            .iter()
            .all(|(code, glyph)| glyph.wrapping_sub(*code as u16) == delta)
        {
            deltas.push(delta);
            offsets.push(0);
        } else {
            deltas.push(0);
            offsets.push((2 * (count - index + glyph_ids.len())) as u16);
            glyph_ids.extend(run.iter().map(|(_, glyph)| *glyph));
        }
    }
    let selector = (count as u16).ilog2() as u16;
    let search = 2 * (1u16 << selector);
    let length = 16 + 8 * count + 2 * glyph_ids.len();
    let mut bytes = words(&[
        4,
        length as u16,
        0,
        2 * count as u16,
        search,
        selector,
        2 * count as u16 - search,
    ]);
    bytes.extend(words(&ends));
    bytes.extend([0, 0]);
    bytes.extend(words(&starts));
    bytes.extend(words(&deltas));
    bytes.extend(words(&offsets));
    bytes.extend(words(&glyph_ids));
    bytes
}

fn format4_size(mapping: &[(u32, u16)]) -> usize {
    let mut count = 0;
    let mut array = 0;
    let mut i = 0;
    while i < mapping.len() {
        let mut j = i + 1;
        while j < mapping.len() && mapping[j].0 == mapping[j - 1].0 + 1 {
            j += 1;
        }
        count += 1;
        let delta = mapping[i].1.wrapping_sub(mapping[i].0 as u16);
        if !mapping[i..j]
            .iter()
            .all(|(code, glyph)| glyph.wrapping_sub(*code as u16) == delta)
        {
            array += j - i;
        }
        i = j;
    }
    if mapping.last().is_none_or(|(code, _)| *code != 0xFFFF) {
        count += 1;
    }
    16 + 8 * count + 2 * array
}

/// The `cmap` of ADR 0045: format 4 with the smallest BMP codepoints that
/// fit, format 12 with every mapping, and format 14 when there are
/// variation sequences.
pub(crate) fn cmap(mapping: &[(u32, u16)], sequences: &[crate::compose_ttf::Sequence]) -> Vec<u8> {
    let bmp: Vec<(u32, u16)> = mapping
        .iter()
        .copied()
        .filter(|(code, _)| *code <= 0xFFFF)
        .collect();
    // The size only grows with the prefix, so search the longest one.
    let (mut low, mut high) = (0, bmp.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        if format4_size(&bmp[..middle]) <= 65535 {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let four = format4(&bmp[..low]);
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for &(code, glyph) in mapping {
        match groups.last_mut() {
            Some((start, end, first))
                if *end + 1 == code && *first + (code - *start) == u32::from(glyph) =>
            {
                *end = code;
            }
            _ => groups.push((code, code, u32::from(glyph))),
        }
    }
    let mut twelve = words(&[12, 0]);
    twelve.extend((16 + 12 * groups.len() as u32).to_be_bytes());
    twelve.extend(0u32.to_be_bytes());
    twelve.extend((groups.len() as u32).to_be_bytes());
    for (start, end, glyph) in groups {
        twelve.extend(start.to_be_bytes());
        twelve.extend(end.to_be_bytes());
        twelve.extend(glyph.to_be_bytes());
    }
    let mut subtables: Vec<((u16, u16), Vec<u8>)> = Vec::new();
    if !sequences.is_empty() {
        subtables.push(((0, 5), crate::compose_ttf::format14(sequences)));
    }
    subtables.push(((3, 1), four));
    subtables.push(((3, 10), twelve));
    let mut bytes = words(&[0, subtables.len() as u16]);
    let mut offset = 4 + 8 * subtables.len();
    for ((platform, encoding), data) in &subtables {
        bytes.extend(words(&[*platform, *encoding]));
        bytes.extend((offset as u32).to_be_bytes());
        offset += data.len();
    }
    for (_, data) in subtables {
        bytes.extend(data);
    }
    bytes
}
