//! ADR 0047: the source faces of `ktav font edit`, assembled as bytes.
//!
//! [`Face::truetype`] is the TrueType fixture `tests/fixtures/adr0047/edit.ttf`
//! with simple and composite glyphs, `GSUB`, `GPOS`, `GDEF`, format 14 and
//! vertical metrics. The tests change its fields to make the boundary
//! inputs of ADR 0047's table, and change tables of the built bytes with
//! [`with_table`] and [`without_table`].
#![allow(dead_code)]

use crate::layout_faces::{self, Gdef, Obj, coverage, lang, lookup, pair1, script, words};
use sofel_font::read::post::MAC_GLYPH_NAMES;

/// A point of a simple glyph: x, y and whether it is on the curve.
pub type Point = (i16, i16, bool);

#[derive(Clone, Debug)]
pub struct Component {
    pub glyph: u16,
    /// The offset; with `point_matched`, the parent and child point numbers.
    pub args: (i16, i16),
    pub point_matched: bool,
    pub use_my_metrics: bool,
}

pub fn at(glyph: u16, dx: i16, dy: i16) -> Component {
    Component {
        glyph,
        args: (dx, dy),
        point_matched: false,
        use_my_metrics: false,
    }
}

#[derive(Clone, Debug)]
pub enum Outline {
    Empty,
    Simple {
        contours: Vec<Vec<Point>>,
        instructions: Vec<u8>,
    },
    Composite(Vec<Component>),
}

pub fn rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<Point> {
    vec![
        (x0, y0, true),
        (x0, y1, true),
        (x1, y1, true),
        (x1, y0, true),
    ]
}

pub fn simple(contours: Vec<Vec<Point>>) -> Outline {
    Outline::Simple {
        contours,
        instructions: Vec::new(),
    }
}

#[derive(Clone, Debug)]
pub struct FaceGlyph {
    pub name: String,
    pub outline: Outline,
    pub advance: u16,
    pub codepoint: Option<u32>,
}

fn glyph(name: &str, outline: Outline, advance: u16, codepoint: Option<u32>) -> FaceGlyph {
    FaceGlyph {
        name: name.to_owned(),
        outline,
        advance,
        codepoint,
    }
}

/// The glyph ids of the TrueType fixture.
pub const NOTDEF: u16 = 0;
pub const A: u16 = 1;
pub const B: u16 = 2;
/// A composite of `A` (with `USE_MY_METRICS`) and `B`.
pub const C: u16 = 3;
/// A composite of `B` alone.
pub const D: u16 = 4;
/// A composite of `F` and `G`, with `G` placed by point numbers.
pub const E: u16 = 5;
pub const F: u16 = 6;
pub const G: u16 = 7;
pub const SPACE: u16 = 8;
/// A contour of zero width at x = 100.
pub const I: u16 = 9;
pub const KUZU: u16 = 10;
pub const KUZU_ALT: u16 = 11;
pub const A_SS01: u16 = 12;
pub const H: u16 = 13;
pub const GLYPHS: u16 = 14;

#[derive(Clone, Debug)]
pub struct Face {
    pub family: String,
    /// Name ID 2.
    pub subfamily: String,
    /// Name ID 17, with name ID 16 as the family.
    pub typographic_subfamily: Option<String>,
    pub units_per_em: u16,
    pub glyphs: Vec<FaceGlyph>,
    /// 1, 2 or 3.
    pub post_version: u16,
    pub typo: (i16, i16),
    pub weight: u16,
    pub os2: bool,
    /// Without it, the `cmap` has only a Macintosh Roman format 0 subtable.
    pub unicode_cmap: bool,
    /// Writes the names of IDs 1, 2, 4 and 6 for platform 1 too.
    pub mac_names: bool,
    pub vertical: bool,
    pub sequences: Vec<(u32, u32, Option<u16>)>,
    pub gsub: Option<Vec<u8>>,
    pub gpos: Option<Vec<u8>>,
    pub gdef: Option<Vec<u8>>,
    pub extra: Vec<([u8; 4], Vec<u8>)>,
}

impl Face {
    /// The TrueType fixture of ADR 0047.
    pub fn truetype() -> Face {
        let point_matched = Component {
            glyph: G,
            args: (0, 0),
            point_matched: true,
            use_my_metrics: false,
        };
        let a = Component {
            use_my_metrics: true,
            ..at(A, 0, 0)
        };
        Face {
            family: "Edit Fixture".into(),
            subfamily: "Regular".into(),
            typographic_subfamily: None,
            units_per_em: 1000,
            glyphs: vec![
                glyph(
                    ".notdef",
                    simple(vec![rect(50, 0, 450, 700), {
                        let mut inner = rect(100, 50, 400, 650);
                        inner.reverse();
                        inner
                    }]),
                    500,
                    None,
                ),
                glyph(
                    "A",
                    Outline::Simple {
                        contours: vec![vec![(50, 0, true), (550, 0, true), (300, 700, false)]],
                        // PUSHB[0] 1, POP.
                        instructions: vec![0xB0, 0x01, 0x21],
                    },
                    600,
                    Some(0x41),
                ),
                glyph("B", simple(vec![rect(100, 0, 500, 400)]), 600, Some(0x42)),
                glyph(
                    "C",
                    Outline::Composite(vec![a, at(B, 300, 0)]),
                    600,
                    Some(0x43),
                ),
                glyph(
                    "D",
                    Outline::Composite(vec![at(B, 0, 100)]),
                    700,
                    Some(0x44),
                ),
                glyph(
                    "E",
                    Outline::Composite(vec![at(F, 0, 0), point_matched]),
                    600,
                    Some(0x45),
                ),
                glyph("F", simple(vec![rect(100, 0, 300, 500)]), 400, Some(0x46)),
                glyph("G", simple(vec![rect(0, 0, 100, 100)]), 200, Some(0x47)),
                glyph("space", Outline::Empty, 250, Some(0x20)),
                glyph(
                    "I",
                    simple(vec![vec![(100, 0, true), (100, 700, true)]]),
                    300,
                    Some(0x49),
                ),
                glyph(
                    "uni845B",
                    simple(vec![rect(50, -100, 950, 750)]),
                    1000,
                    Some(0x845B),
                ),
                glyph(
                    "uni845B.alt",
                    simple(vec![rect(60, -100, 940, 750)]),
                    1000,
                    None,
                ),
                glyph("a.ss01", simple(vec![rect(50, 0, 550, 500)]), 600, None),
                glyph("H", simple(vec![rect(100, 0, 500, 700)]), 600, Some(0x48)),
            ],
            post_version: 2,
            typo: (800, -200),
            weight: 400,
            os2: true,
            unicode_cmap: true,
            mac_names: true,
            vertical: true,
            sequences: vec![(0x845B, 0xE0100, Some(KUZU_ALT)), (0x845B, 0xE0101, None)],
            gsub: Some(gsub(&Gsub::default())),
            gpos: Some(gpos()),
            gdef: Some(gdef()),
            extra: Vec::new(),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let points: Vec<Option<Vec<Point>>> = (0..self.glyphs.len())
            .map(|id| self.expanded(id as u16, 0))
            .collect();
        let bounds: Vec<Option<[i16; 4]>> = points
            .iter()
            .map(|points| points.as_ref().and_then(|points| bounds(points)))
            .collect();
        let mut glyf = Vec::new();
        let mut loca = vec![0u32];
        for (id, glyph) in self.glyphs.iter().enumerate() {
            glyf.extend(self.glyph_data(glyph, bounds[id]));
            glyf.resize(glyf.len().next_multiple_of(4), 0);
            loca.push(glyf.len() as u32);
        }
        let count = self.glyphs.len() as u16;
        let (ascender, descender) = self.typo;
        let mut hmtx = Vec::new();
        let mut vmtx = Vec::new();
        let mut horizontal: Option<[i32; 3]> = None;
        let mut vertical: Option<[i32; 3]> = None;
        for (glyph, bounds) in self.glyphs.iter().zip(&bounds) {
            let lsb = bounds.map_or(0, |b| b[0]);
            hmtx.extend(glyph.advance.to_be_bytes());
            hmtx.extend(lsb.to_be_bytes());
            let height = i32::from(ascender) - i32::from(descender);
            let tsb = bounds.map_or(0, |b| i32::from(ascender) - i32::from(b[3]));
            vmtx.extend((height as u16).to_be_bytes());
            vmtx.extend((tsb as i16).to_be_bytes());
            if let Some([x0, y0, x1, y1]) = bounds.map(|b| b.map(i32::from)) {
                let rsb = i32::from(glyph.advance) - x1;
                let [a, b, c] = horizontal.unwrap_or([x0, rsb, x1]);
                horizontal = Some([a.min(x0), b.min(rsb), c.max(x1)]);
                let bsb = height - tsb - (y1 - y0);
                let extent = tsb + (y1 - y0);
                let [d, e, f] = vertical.unwrap_or([tsb, bsb, extent]);
                vertical = Some([d.min(tsb), e.min(bsb), f.max(extent)]);
            }
        }
        let union = bounds
            .iter()
            .flatten()
            .fold(None, |all: Option<[i16; 4]>, b| {
                Some(match all {
                    None => *b,
                    Some(a) => [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ],
                })
            });
        let union = union.unwrap_or_default();

        let mut head = vec![0; 54];
        head[..4].copy_from_slice(&[0, 1, 0, 0]);
        head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        set(&mut head, 16, 3);
        set(&mut head, 18, self.units_per_em);
        for at in [20, 28] {
            head[at..at + 8].copy_from_slice(&2_084_000_000u64.to_be_bytes());
        }
        for (index, value) in union.iter().enumerate() {
            set(&mut head, 36 + 2 * index, *value as u16);
        }
        let (bold, italic) = self.style_bits();
        set(&mut head, 44, u16::from(bold) | (u16::from(italic) << 1));
        set(&mut head, 46, 8);
        set(&mut head, 48, 2);
        set(&mut head, 50, 1);

        let max_advance = self.glyphs.iter().map(|g| g.advance).max().unwrap_or(0);
        let mut hhea = vec![0; 36];
        set(&mut hhea, 0, 1);
        set(&mut hhea, 4, ascender as u16);
        set(&mut hhea, 6, descender as u16);
        set(&mut hhea, 10, max_advance);
        for (index, value) in horizontal.unwrap_or_default().iter().enumerate() {
            set(&mut hhea, 12 + 2 * index, *value as i16 as u16);
        }
        set(&mut hhea, 18, 1);
        set(&mut hhea, 34, count);

        let simple_stats = self.maxp_stats(&points);
        let mut maxp = words(&[1, 0, count]);
        maxp.extend(words(&simple_stats));

        let mut tables = vec![
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"maxp", maxp),
            (
                *b"loca",
                loca.iter().flat_map(|o| o.to_be_bytes()).collect(),
            ),
            (*b"glyf", glyf),
            (*b"cmap", self.cmap()),
            (*b"name", self.name()),
            (*b"post", self.post()),
        ];
        if self.os2 {
            tables.push((*b"OS/2", self.os2_table()));
        }
        if self.vertical {
            let height = (i32::from(ascender) - i32::from(descender)) as u16;
            let mut vhea = vec![0; 36];
            vhea[..4].copy_from_slice(&[0, 1, 0x10, 0]);
            set(&mut vhea, 4, self.units_per_em / 2);
            set(&mut vhea, 6, (-((self.units_per_em / 2) as i16)) as u16);
            set(&mut vhea, 10, height);
            for (index, value) in vertical.unwrap_or_default().iter().enumerate() {
                set(&mut vhea, 12 + 2 * index, *value as i16 as u16);
            }
            set(&mut vhea, 18, 1);
            set(&mut vhea, 34, count);
            tables.push((*b"vhea", vhea));
            tables.push((*b"vmtx", vmtx));
        }
        for (tag, table) in [
            (b"GSUB", &self.gsub),
            (b"GPOS", &self.gpos),
            (b"GDEF", &self.gdef),
        ] {
            if let Some(table) = table {
                tables.push((*tag, table.clone()));
            }
        }
        tables.extend(self.extra.iter().cloned());
        pack(*b"\0\x01\0\0", tables)
    }

    fn style_bits(&self) -> (bool, bool) {
        let style = self
            .typographic_subfamily
            .as_deref()
            .unwrap_or(&self.subfamily);
        (style.contains("Bold"), style.contains("Italic"))
    }

    /// The points of a glyph with its components placed, or `None` for an
    /// empty glyph.
    fn expanded(&self, id: u16, depth: usize) -> Option<Vec<Point>> {
        assert!(depth < 8, "component cycle");
        match &self.glyphs[usize::from(id)].outline {
            Outline::Empty => None,
            Outline::Simple { contours, .. } => Some(contours.concat()),
            Outline::Composite(components) => {
                let mut points: Vec<Point> = Vec::new();
                for component in components {
                    let child = self
                        .expanded(component.glyph, depth + 1)
                        .unwrap_or_default();
                    let (dx, dy) = if component.point_matched {
                        let parent = points[component.args.0 as usize];
                        let own = child[component.args.1 as usize];
                        (parent.0 - own.0, parent.1 - own.1)
                    } else {
                        component.args
                    };
                    points.extend(child.iter().map(|&(x, y, on)| (x + dx, y + dy, on)));
                }
                Some(points)
            }
        }
    }

    fn glyph_data(&self, glyph: &FaceGlyph, bounds: Option<[i16; 4]>) -> Vec<u8> {
        let header = |contours: i16| {
            let mut data = contours.to_be_bytes().to_vec();
            for value in bounds.unwrap_or_default() {
                data.extend(value.to_be_bytes());
            }
            data
        };
        match &glyph.outline {
            Outline::Empty => Vec::new(),
            Outline::Simple {
                contours,
                instructions,
            } => {
                let mut data = header(contours.len() as i16);
                let mut end = 0u16;
                for contour in contours {
                    end += contour.len() as u16;
                    data.extend((end - 1).to_be_bytes());
                }
                data.extend((instructions.len() as u16).to_be_bytes());
                data.extend(instructions);
                let all: Vec<Point> = contours.concat();
                data.extend(all.iter().map(|point| u8::from(point.2)));
                let mut previous = (0i16, 0i16);
                let mut xs = Vec::new();
                let mut ys = Vec::new();
                for &(x, y, _) in &all {
                    xs.extend((x - previous.0).to_be_bytes());
                    ys.extend((y - previous.1).to_be_bytes());
                    previous = (x, y);
                }
                data.extend(xs);
                data.extend(ys);
                data
            }
            Outline::Composite(components) => {
                let mut data = header(-1);
                for (index, component) in components.iter().enumerate() {
                    // ARG_1_AND_2_ARE_WORDS, and ARGS_ARE_XY_VALUES with
                    // ROUND_XY_TO_GRID unless the points match.
                    let mut flags = 0x0001u16;
                    if !component.point_matched {
                        flags |= 0x0002 | 0x0004;
                    }
                    if index + 1 < components.len() {
                        flags |= 0x0020;
                    }
                    if component.use_my_metrics {
                        flags |= 0x0200;
                    }
                    data.extend(words(&[flags, component.glyph]));
                    data.extend(component.args.0.to_be_bytes());
                    data.extend(component.args.1.to_be_bytes());
                }
                data
            }
        }
    }

    /// maxPoints, maxContours, maxCompositePoints, maxCompositeContours,
    /// maxZones, maxTwilightPoints, maxStorage, maxFunctionDefs,
    /// maxInstructionDefs, maxStackElements, maxSizeOfInstructions,
    /// maxComponentElements and maxComponentDepth.
    fn maxp_stats(&self, points: &[Option<Vec<Point>>]) -> [u16; 13] {
        let mut stats = [0u16; 13];
        stats[4] = 2;
        stats[9] = 8;
        for (glyph, points) in self.glyphs.iter().zip(points) {
            let count = points.as_ref().map_or(0, Vec::len) as u16;
            match &glyph.outline {
                Outline::Simple {
                    contours,
                    instructions,
                } => {
                    stats[0] = stats[0].max(count);
                    stats[1] = stats[1].max(contours.len() as u16);
                    stats[10] = stats[10].max(instructions.len() as u16);
                }
                Outline::Composite(components) => {
                    stats[2] = stats[2].max(count);
                    stats[3] = stats[3].max(components.len() as u16 * 2);
                    stats[11] = stats[11].max(components.len() as u16);
                    stats[12] = stats[12].max(1);
                }
                Outline::Empty => {}
            }
        }
        stats
    }

    fn mapping(&self) -> Vec<(u32, u16)> {
        let mut mapping: Vec<(u32, u16)> = self
            .glyphs
            .iter()
            .enumerate()
            .filter_map(|(id, glyph)| glyph.codepoint.map(|code| (code, id as u16)))
            .collect();
        mapping.sort_unstable();
        mapping
    }

    fn cmap(&self) -> Vec<u8> {
        let mapping = self.mapping();
        let mut subtables: Vec<((u16, u16), Vec<u8>)> = Vec::new();
        if self.unicode_cmap {
            if !self.sequences.is_empty() {
                subtables.push(((0, 5), format14(&self.sequences)));
            }
            subtables.push(((3, 1), format4(&mapping)));
            subtables.push(((3, 10), format12(&mapping)));
        } else {
            let mut table = words(&[0, 262, 0]);
            let mut ids = [0u8; 256];
            for (code, glyph) in &mapping {
                if *code < 128 {
                    ids[*code as usize] = *glyph as u8;
                }
            }
            table.extend(ids);
            subtables.push(((1, 0), table));
        }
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

    fn name(&self) -> Vec<u8> {
        let postscript = format!(
            "{}-{}",
            self.family.replace(' ', ""),
            self.subfamily.replace(' ', "")
        );
        let full = if self.subfamily == "Regular" {
            self.family.clone()
        } else {
            format!("{} {}", self.family, self.subfamily)
        };
        let mut records: Vec<(u16, u16, u16, u16, String)> = Vec::new();
        let mut windows = vec![
            (0, "Copyright 2026 The Edit Fixture Authors".to_owned()),
            (1, self.family.clone()),
            (2, self.subfamily.clone()),
            (3, format!("1.000;{postscript}")),
            (4, full.clone()),
            (5, "Version 1.000".to_owned()),
            (6, postscript.clone()),
            (
                13,
                "This Font Software is licensed under the SIL Open Font License, Version 1.1."
                    .to_owned(),
            ),
            (18, format!("{} compatible", self.family)),
        ];
        if let Some(typographic) = &self.typographic_subfamily {
            windows.push((16, self.family.clone()));
            windows.push((17, typographic.clone()));
        }
        for (id, value) in windows {
            records.push((3, 1, 0x409, id, value));
        }
        if self.mac_names {
            for (id, value) in [
                (1, self.family.clone()),
                (2, self.subfamily.clone()),
                (4, full),
                (6, postscript),
            ] {
                records.push((1, 0, 0, id, value));
            }
        }
        records.sort();
        let mut table = words(&[0, records.len() as u16, (6 + records.len() * 12) as u16]);
        let mut storage = Vec::new();
        for (platform, encoding, language, id, value) in records {
            let encoded: Vec<u8> = if platform == 1 {
                value.bytes().collect()
            } else {
                value.encode_utf16().flat_map(u16::to_be_bytes).collect()
            };
            table.extend(words(&[
                platform,
                encoding,
                language,
                id,
                encoded.len() as u16,
                storage.len() as u16,
            ]));
            storage.extend(encoded);
        }
        table.extend(storage);
        table
    }

    fn post(&self) -> Vec<u8> {
        let mut post = vec![0; 32];
        let version: u32 = match self.post_version {
            1 => 0x0001_0000,
            2 => 0x0002_0000,
            _ => 0x0003_0000,
        };
        post[..4].copy_from_slice(&version.to_be_bytes());
        set(&mut post, 8, (-75i16) as u16);
        set(&mut post, 10, 50);
        if self.post_version == 2 {
            post.extend((self.glyphs.len() as u16).to_be_bytes());
            let mut strings = Vec::new();
            let mut custom = 0u16;
            for glyph in &self.glyphs {
                match MAC_GLYPH_NAMES.iter().position(|name| *name == glyph.name) {
                    Some(index) => post.extend((index as u16).to_be_bytes()),
                    None => {
                        post.extend((258 + custom).to_be_bytes());
                        custom += 1;
                        strings.push(glyph.name.len() as u8);
                        strings.extend(glyph.name.bytes());
                    }
                }
            }
            post.extend(strings);
        }
        post
    }

    fn os2_table(&self) -> Vec<u8> {
        let mut os2 = vec![0; 96];
        set(&mut os2, 0, 4);
        let advances: Vec<u32> = self
            .glyphs
            .iter()
            .map(|g| u32::from(g.advance))
            .filter(|a| *a != 0)
            .collect();
        let average = advances.iter().sum::<u32>() / advances.len().max(1) as u32;
        set(&mut os2, 2, average as u16);
        set(&mut os2, 4, self.weight);
        set(&mut os2, 6, 5);
        let (bold, italic) = self.style_bits();
        let selection = if bold || italic {
            u16::from(italic) | (u16::from(bold) << 5)
        } else {
            0x40
        };
        os2[58..62].copy_from_slice(b"TEST");
        set(&mut os2, 62, selection | 0x80);
        let mapping = self.mapping();
        let first = mapping
            .first()
            .map_or(0xFFFF, |(c, _)| (*c).min(0xFFFF) as u16);
        let last = mapping.last().map_or(0, |(c, _)| (*c).min(0xFFFF) as u16);
        set(&mut os2, 64, first);
        set(&mut os2, 66, last);
        set(&mut os2, 68, self.typo.0 as u16);
        set(&mut os2, 70, self.typo.1 as u16);
        set(&mut os2, 74, self.typo.0.max(0) as u16);
        set(&mut os2, 76, (-i32::from(self.typo.1)).max(0) as u16);
        set(&mut os2, 86, 500);
        set(&mut os2, 88, 700);
        set(&mut os2, 92, 0x20);
        set(&mut os2, 94, 2);
        os2
    }
}

fn set(data: &mut [u8], at: usize, value: u16) {
    data[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn bounds(points: &[Point]) -> Option<[i16; 4]> {
    points.iter().fold(None, |b: Option<[i16; 4]>, &(x, y, _)| {
        Some(match b {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        })
    })
}

fn format4(mapping: &[(u32, u16)]) -> Vec<u8> {
    let bmp: Vec<&(u32, u16)> = mapping.iter().filter(|(c, _)| *c < 0xFFFF).collect();
    let count = bmp.len() + 1;
    let mut ends = Vec::new();
    let mut starts = Vec::new();
    let mut deltas = Vec::new();
    for (code, glyph) in &bmp {
        ends.push(*code as u16);
        starts.push(*code as u16);
        deltas.push(glyph.wrapping_sub(*code as u16));
    }
    ends.push(0xFFFF);
    starts.push(0xFFFF);
    deltas.push(1);
    let selector = (count as u16).ilog2() as u16;
    let search = 2 * (1u16 << selector);
    let mut bytes = words(&[
        4,
        (16 + 8 * count) as u16,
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
    bytes.extend(words(&vec![0; count]));
    bytes
}

fn format12(mapping: &[(u32, u16)]) -> Vec<u8> {
    let mut bytes = words(&[12, 0]);
    bytes.extend((16 + 12 * mapping.len() as u32).to_be_bytes());
    bytes.extend(0u32.to_be_bytes());
    bytes.extend((mapping.len() as u32).to_be_bytes());
    for (code, glyph) in mapping {
        bytes.extend(code.to_be_bytes());
        bytes.extend(code.to_be_bytes());
        bytes.extend(u32::from(*glyph).to_be_bytes());
    }
    bytes
}

fn format14(sequences: &[(u32, u32, Option<u16>)]) -> Vec<u8> {
    let mut selectors: Vec<u32> = sequences.iter().map(|(_, s, _)| *s).collect();
    selectors.sort_unstable();
    selectors.dedup();
    let u24 = |value: u32| value.to_be_bytes()[1..].to_vec();
    let header = 10 + 11 * selectors.len() as u32;
    let mut records = Vec::new();
    let mut tables = Vec::new();
    for selector in selectors {
        let mut defaults: Vec<u32> = Vec::new();
        let mut mapped: Vec<(u32, u16)> = Vec::new();
        for &(base, s, glyph) in sequences {
            if s == selector {
                match glyph {
                    None => defaults.push(base),
                    Some(glyph) => mapped.push((base, glyph)),
                }
            }
        }
        defaults.sort_unstable();
        mapped.sort_unstable();
        records.extend(u24(selector));
        if defaults.is_empty() {
            records.extend(0u32.to_be_bytes());
        } else {
            records.extend((header + tables.len() as u32).to_be_bytes());
            tables.extend((defaults.len() as u32).to_be_bytes());
            for base in defaults {
                tables.extend(u24(base));
                tables.push(0);
            }
        }
        if mapped.is_empty() {
            records.extend(0u32.to_be_bytes());
        } else {
            records.extend((header + tables.len() as u32).to_be_bytes());
            tables.extend((mapped.len() as u32).to_be_bytes());
            for (base, glyph) in mapped {
                tables.extend(u24(base));
                tables.extend(glyph.to_be_bytes());
            }
        }
    }
    let mut bytes = words(&[14]);
    bytes.extend((header + tables.len() as u32).to_be_bytes());
    bytes.extend(((records.len() / 11) as u32).to_be_bytes());
    bytes.extend(records);
    bytes.extend(tables);
    bytes
}

/// The variants of the fixture `GSUB`.
#[derive(Clone, Debug, Default)]
pub struct Gsub {
    /// `ss01` has `FeatureParams` (a UI name ID).
    pub params: bool,
    /// An `aalt` feature with an alternate substitution of `uni845B`.
    pub aalt: bool,
    /// `ss01` also uses the chained context lookup, whose first input
    /// coverage is `B`.
    pub ss01_chain: bool,
    /// Version 1.1 with a FeatureVariations table.
    pub variations: bool,
}

/// The fixture `GSUB`. Lookups: 0 replaces `A` with `a.ss01`, 1 makes the
/// ligature `F G` of `H`, 2 calls lookup 3 on `B` before `C` (type 6
/// format 3), 3 replaces `B` with `H`, and 4 (with `aalt`) lists
/// `uni845B.alt` for `uni845B`. Features: `calt` (2), `liga` (1), `ss01`
/// (0) and `aalt` (4). `DFLT` and `latn` have every feature in the default
/// language system; `latn` `TRK ` has only `liga`.
pub fn gsub(options: &Gsub) -> Vec<u8> {
    let single2 = Obj::new()
        .u16(2)
        .link(Some(coverage(&[A])))
        .u16(1)
        .u16(A_SS01);
    let ligature = Obj::new()
        .u16(1)
        .link(Some(coverage(&[F])))
        .u16(1)
        .link(Some(
            Obj::new()
                .u16(1)
                .link(Some(Obj::new().u16(H).u16(2).u16(G))),
        ));
    let chain = layout_faces::chain3(&[], &[&[B]], &[&[C]], &[(0, 3)]);
    let single1 = Obj::new()
        .u16(1)
        .link(Some(coverage(&[B])))
        .i16((H - B) as i16);
    let mut lookups = vec![
        lookup(1, vec![single2]),
        lookup(4, vec![ligature]),
        lookup(6, vec![chain]),
        lookup(1, vec![single1]),
    ];
    let mut features: Vec<([u8; 4], Vec<u16>, bool)> = Vec::new();
    if options.aalt {
        let alternate = Obj::new()
            .u16(1)
            .link(Some(coverage(&[KUZU])))
            .u16(1)
            .link(Some(Obj::new().u16(1).u16(KUZU_ALT)));
        lookups.push(lookup(3, vec![alternate]));
        features.push((*b"aalt", vec![4], false));
    }
    features.push((*b"calt", vec![2], false));
    features.push((*b"liga", vec![1], false));
    features.push((
        *b"ss01",
        if options.ss01_chain {
            vec![0, 2]
        } else {
            vec![0]
        },
        options.params,
    ));
    let all: Vec<u16> = (0..features.len() as u16).collect();
    let liga = features
        .iter()
        .position(|(tag, _, _)| tag == b"liga")
        .unwrap() as u16;
    let scripts = [
        script(b"DFLT", Some(lang(&all)), &[]),
        script(b"latn", Some(lang(&all)), &[(*b"TRK ", lang(&[liga]))]),
    ];
    layout_with_params(&scripts, &features, &lookups, options.variations)
}

/// [`layout_faces::layout`] with `FeatureParams` for the features that ask
/// for them.
fn layout_with_params(
    scripts: &[layout_faces::Script],
    features: &[([u8; 4], Vec<u16>, bool)],
    lookups: &[layout_faces::Lookup],
    variations: bool,
) -> Vec<u8> {
    let plain: Vec<([u8; 4], Vec<u16>)> = features
        .iter()
        .map(|(tag, lookups, _)| (*tag, lookups.clone()))
        .collect();
    let mut bytes = layout_faces::layout(scripts, &plain, lookups, variations);
    // Each FeatureParams is a version 0 with UI name ID 256, appended at
    // the end and linked from its feature table.
    let feature_list = usize::from(u16::from_be_bytes([bytes[6], bytes[7]]));
    for (index, (_, _, params)) in features.iter().enumerate() {
        if !*params {
            continue;
        }
        bytes.resize(bytes.len().next_multiple_of(2), 0);
        let record = feature_list + 2 + index * 6;
        let feature =
            feature_list + usize::from(u16::from_be_bytes([bytes[record + 4], bytes[record + 5]]));
        let offset = (bytes.len() - feature) as u16;
        bytes[feature..feature + 2].copy_from_slice(&offset.to_be_bytes());
        bytes.extend(words(&[0, 256]));
    }
    bytes
}

/// The fixture `GPOS`: `kern` moves `B` after `A` by -50.
pub fn gpos() -> Vec<u8> {
    let kerning: &[i16] = &[-50];
    let pair = pair1(4, 0, &[(A, vec![(B, kerning, &[])])]);
    layout_faces::layout(
        &[
            script(b"DFLT", Some(lang(&[0])), &[]),
            script(b"latn", Some(lang(&[0])), &[]),
        ],
        &[(*b"kern", vec![0])],
        &[lookup(2, vec![pair])],
        false,
    )
}

/// The fixture `GDEF`: base glyphs.
pub fn gdef() -> Vec<u8> {
    let classes: Vec<(u16, u16)> = (1..GLYPHS)
        .filter(|g| *g != SPACE)
        .map(|g| (g, 1))
        .collect();
    Gdef::new(&classes).bytes()
}

/// The glyph ids of the CFF fixture.
pub const CFF_A: u16 = 1;
pub const CFF_B: u16 = 2;
pub const CFF_KUZU: u16 = 3;
pub const CFF_KUZU_ALT: u16 = 4;
pub const CFF_A_SS01: u16 = 5;
pub const CFF_GLYPHS: u16 = 6;

const CFF_MANIFEST: &str = r#"
[font]
family = "Edit Fixture CFF"
version = "1.000"
copyright = "Copyright 2026 The Edit Fixture Authors"
license = "This Font Software is licensed under the SIL Open Font License, Version 1.1."

[[glyph]]
name = "A"
svg = "a.svg"
codepoint = "U+0041"

[[glyph]]
name = "B"
svg = "b.svg"
codepoint = "U+0042"

[[glyph]]
name = "uni845B"
svg = "kuzu.svg"
codepoint = "U+845B"

[[glyph]]
name = "uni845B.alt"
svg = "b.svg"

[[glyph]]
name = "a.ss01"
svg = "a.svg"

[[variation_sequence]]
base = "U+845B"
selector = "U+E0100"
glyph = "uni845B.alt"

[[alternate]]
glyph = "A"
alternate = "a.ss01"
feature = "ss01"
"#;

/// The CFF fixture of ADR 0047, `tests/fixtures/adr0047/edit.otf`: a font
/// that `ktav font build` makes, with the `GPOS` and a `GDEF` of the
/// TrueType fixture's kerning added.
pub fn cff() -> Vec<u8> {
    let dir = ktav_fonts::tempfile::tempdir().unwrap();
    let svg = |body: &str| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000">{body}</svg>"#)
    };
    for (name, body) in [
        (
            "a.svg",
            svg(r#"<path d="M100 900 C100 100 900 100 900 900 Z"/>"#),
        ),
        ("b.svg", svg(r#"<path d="M100 500 H500 V900 H100 Z"/>"#)),
        ("kuzu.svg", svg(r#"<path d="M50 950 H950 V50 H50 Z"/>"#)),
    ] {
        std::fs::write(dir.path().join(name), body).unwrap();
    }
    let manifest = ktav_fonts::glyphs::Manifest::parse(CFF_MANIFEST, dir.path()).unwrap();
    let out = dir.path().join("out");
    ktav_fonts::glyphs::build(&manifest, &out).unwrap();
    let built = std::fs::read(out.join("font.otf")).unwrap();
    let classes: Vec<(u16, u16)> = (1..CFF_GLYPHS).map(|g| (g, 1)).collect();
    let with_gpos = with_table(&built, b"GPOS", gpos());
    with_table(&with_gpos, b"GDEF", Gdef::new(&classes).bytes())
}

/// A minimal `sbix` with one strike in which `glyphs` have PNG data.
pub fn sbix(count: u16, glyphs: &[u16]) -> Vec<u8> {
    let mut strike = words(&[16, 72]);
    let data_start = 4 + 4 * (usize::from(count) + 1);
    let mut offsets = Vec::new();
    let mut data = Vec::new();
    for glyph in 0..count {
        offsets.push((data_start + data.len()) as u32);
        if glyphs.contains(&glyph) {
            data.extend(words(&[0, 0]));
            data.extend(b"png ");
            data.extend(b"\x89PNG\r\n\x1a\n");
        }
    }
    offsets.push((data_start + data.len()) as u32);
    for offset in offsets {
        strike.extend(offset.to_be_bytes());
    }
    strike.extend(data);
    let mut table = words(&[1, 1]);
    table.extend(1u32.to_be_bytes());
    table.extend(12u32.to_be_bytes());
    table.extend(strike);
    table
}

/// `EBLC` and `EBDT` with one strike that has a 1×1 bitmap of `glyph`.
pub fn embedded_bitmap(glyph: u16) -> (Vec<u8>, Vec<u8>) {
    let mut eblc = 0x0002_0000u32.to_be_bytes().to_vec();
    eblc.extend(1u32.to_be_bytes());
    let array = 8 + 48;
    // BitmapSize: the index subtable array, its size and count, colorRef.
    eblc.extend((array as u32).to_be_bytes());
    eblc.extend(24u32.to_be_bytes());
    eblc.extend(1u32.to_be_bytes());
    eblc.extend(0u32.to_be_bytes());
    // hori and vert SbitLineMetrics.
    for _ in 0..2 {
        eblc.extend([1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    eblc.extend(words(&[glyph, glyph]));
    eblc.extend([16, 16, 1, 1]);
    // IndexSubTableArray: first, last, offset of the subtable.
    eblc.extend(words(&[glyph, glyph]));
    eblc.extend(8u32.to_be_bytes());
    // IndexSubTable format 1, image format 1, data at 4 in EBDT, offsets.
    eblc.extend(words(&[1, 1]));
    eblc.extend(4u32.to_be_bytes());
    eblc.extend(0u32.to_be_bytes());
    eblc.extend(6u32.to_be_bytes());
    let mut ebdt = 0x0002_0000u32.to_be_bytes().to_vec();
    // SmallGlyphMetrics (height, width, bearingX, bearingY, advance) and
    // one byte of bits.
    ebdt.extend([1, 1, 0, 1, 1, 0x80]);
    (eblc, ebdt)
}

/// A `COLR` version 0 in which `glyph` is a color glyph of one layer, and
/// its `CPAL`.
pub fn colr(glyph: u16) -> Vec<([u8; 4], Vec<u8>)> {
    let mut colr = words(&[0, 1]);
    colr.extend(14u32.to_be_bytes());
    colr.extend(20u32.to_be_bytes());
    colr.extend(words(&[1, glyph, 0, 1, glyph, 0]));
    let mut cpal = words(&[0, 1, 1, 1]);
    cpal.extend(14u32.to_be_bytes());
    cpal.extend(words(&[0]));
    cpal.extend([0, 0, 255, 255]);
    vec![(*b"COLR", colr), (*b"CPAL", cpal)]
}

/// An sfnt of `tables` with correct checksums and `checkSumAdjustment`.
pub fn pack(version: [u8; 4], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    for (tag, data) in &mut tables {
        if tag == b"head" {
            data[8..12].copy_from_slice(&[0; 4]);
        }
    }
    let count = tables.len() as u16;
    let selector = count.ilog2() as u16;
    let search = (1u16 << selector) * 16;
    let mut bytes = version.to_vec();
    bytes.extend(words(&[count, search, selector, count * 16 - search]));
    let mut offset = 12 + 16 * tables.len();
    let mut head = None;
    for (tag, data) in &tables {
        if tag == b"head" {
            head = Some(offset);
        }
        bytes.extend(tag);
        bytes.extend(checksum(data).to_be_bytes());
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    if let Some(head) = head {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&bytes));
        bytes[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    bytes
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut padded = [0; 4];
        padded[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(padded))
    })
}

/// The tag and bytes of each table.
pub type Tables = Vec<([u8; 4], Vec<u8>)>;

/// The sfnt version and the tables of a font.
pub fn tables(bytes: &[u8]) -> ([u8; 4], Tables) {
    (bytes[..4].try_into().unwrap(), layout_faces::unpack(bytes))
}

/// The font with `tag` replaced by `data` or added.
pub fn with_table(bytes: &[u8], tag: &[u8; 4], data: Vec<u8>) -> Vec<u8> {
    let (version, mut all) = tables(bytes);
    all.retain(|(name, _)| name != tag);
    all.push((*tag, data));
    pack(version, all)
}

/// The font without `tag`.
pub fn without_table(bytes: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let (version, mut all) = tables(bytes);
    all.retain(|(name, _)| name != tag);
    pack(version, all)
}

pub fn table(bytes: &[u8], tag: &[u8; 4]) -> Option<Vec<u8>> {
    layout_faces::table(bytes, tag)
}
