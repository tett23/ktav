//! ADR 0032: faces with color glyph tables, assembled as bytes.
#![allow(dead_code)]

pub fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

pub fn pack(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let selector = count.ilog2() as u16;
    let search = (1u16 << selector) * 16;
    let mut bytes = words(&[1, 0, count, search, selector, count * 16 - search]);
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        bytes.extend(tag);
        bytes.extend(0u32.to_be_bytes());
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    bytes
}

/// The tables of a font made by `pack`.
pub fn unpack(bytes: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    (0..count)
        .map(|index| {
            let record = &bytes[12 + index * 16..28 + index * 16];
            let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
            let length = u32::from_be_bytes(record[12..16].try_into().unwrap()) as usize;
            (
                record[..4].try_into().unwrap(),
                bytes[offset..offset + length].to_vec(),
            )
        })
        .collect()
}

/// Adds or replaces tables of a font.
pub fn with_tables(font: &[u8], tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut all: Vec<_> = unpack(font)
        .into_iter()
        .filter(|(tag, _)| !tables.iter().any(|(new, _)| new == tag))
        .collect();
    all.extend(tables.iter().cloned());
    pack(all)
}

/// A face whose glyph `n` is a box `widths[n]` wide and 200 high; 0 is an
/// empty glyph. Glyph 0 is `.notdef`.
#[derive(Clone)]
pub struct ColorFace {
    pub units: u16,
    pub widths: Vec<u16>,
    pub cmap: Vec<(u32, u16)>,
    /// Without `glyf` and `loca`, for bitmap faces.
    pub outlines: bool,
    pub family: String,
    pub tables: Vec<([u8; 4], Vec<u8>)>,
}

impl ColorFace {
    pub fn new(units: u16, widths: &[u16], cmap: &[(u32, u16)]) -> Self {
        Self {
            units,
            widths: widths.to_vec(),
            cmap: cmap.to_vec(),
            outlines: true,
            family: "Fixture Color".into(),
            tables: Vec::new(),
        }
    }

    pub fn without_outlines(mut self) -> Self {
        self.outlines = false;
        self
    }

    pub fn family(mut self, family: &str) -> Self {
        self.family = family.into();
        self
    }

    pub fn table(mut self, tag: &[u8; 4], data: Vec<u8>) -> Self {
        self.tables.push((*tag, data));
        self
    }

    pub fn bytes(&self) -> Vec<u8> {
        let count = self.widths.len() as u16;
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for &width in &self.widths {
            loca.extend((glyf.len() as u32).to_be_bytes());
            if width > 0 {
                glyf.extend(words(&[1, 0, 0, width, 200, 2, 0]));
                glyf.extend([0x31, 0x20, 1]);
                glyf.extend(words(&[width, 0u16.wrapping_sub(width), 200]));
                glyf.resize(glyf.len().next_multiple_of(2), 0);
            }
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        let units = self.units;
        let mut head = words(&[
            1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 1, units, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1000, 200, 0,
            8, 2, 1, 0,
        ]);
        head[20..28].copy_from_slice(&2_084_000_000u64.to_be_bytes());
        let ascender = units / 5 * 4;
        let hhea = words(&[
            1,
            0,
            ascender,
            0u16.wrapping_sub(units / 5),
            0,
            units,
            0,
            0,
            1000,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            count,
        ]);
        let hmtx = (0..count).flat_map(|_| words(&[units, 0])).collect();
        let mut maxp = words(&[1, 0, count, 3, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        maxp.truncate(32);
        let mut os2 = vec![0; 78];
        os2[4..8].copy_from_slice(&words(&[400, 5]));
        os2[62..78].copy_from_slice(&words(&[
            0x40,
            0x20,
            0xFFFF,
            ascender,
            0u16.wrapping_sub(units / 5),
            0,
            ascender,
            units / 5,
        ]));
        let mut mapping = self.cmap.clone();
        mapping.sort();
        let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
        cmap.extend((16 + 12 * mapping.len() as u32).to_be_bytes());
        cmap.extend(0u32.to_be_bytes());
        cmap.extend((mapping.len() as u32).to_be_bytes());
        for (character, glyph) in mapping {
            cmap.extend(character.to_be_bytes());
            cmap.extend(character.to_be_bytes());
            cmap.extend(u32::from(glyph).to_be_bytes());
        }
        let mut tables = vec![
            (*b"OS/2", os2),
            (*b"cmap", cmap),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"maxp", maxp),
            (*b"name", name(&[(1, &self.family), (2, "Regular")])),
            (
                *b"post",
                words(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            ),
        ];
        if self.outlines {
            tables.push((*b"glyf", glyf));
            tables.push((*b"loca", loca));
        }
        tables.extend(self.tables.iter().cloned());
        pack(tables)
    }
}

pub fn name(records: &[(u16, &str)]) -> Vec<u8> {
    let mut table = words(&[0, records.len() as u16, (6 + records.len() * 12) as u16]);
    let mut storage = Vec::new();
    for &(id, value) in records {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        table.extend(words(&[
            3,
            1,
            0x0409,
            id,
            encoded.len() as u16,
            storage.len() as u16,
        ]));
        storage.extend(encoded);
    }
    table.extend(storage);
    table
}

/// A `CPAL` table with one palette of `colors` colors.
pub fn cpal(colors: u16) -> Vec<u8> {
    let mut table = words(&[0, colors, 1, colors]);
    table.extend(14u32.to_be_bytes());
    table.extend(words(&[0]));
    for index in 0..colors {
        table.extend([index as u8, 0x40, 0x80, 0xFF]);
    }
    table
}

/// A `COLR` version 0 table: base glyphs and their (glyph, palette) layers.
pub fn colr_v0(bases: &[(u16, &[(u16, u16)])]) -> Vec<u8> {
    let mut records = Vec::new();
    let mut layers = Vec::new();
    for (glyph, base_layers) in bases {
        records.extend(words(&[
            *glyph,
            (layers.len() / 4) as u16,
            base_layers.len() as u16,
        ]));
        for (layer, palette) in *base_layers {
            layers.extend(words(&[*layer, *palette]));
        }
    }
    let mut table = words(&[0, bases.len() as u16]);
    table.extend(14u32.to_be_bytes());
    table.extend((14 + records.len() as u32).to_be_bytes());
    table.extend(words(&[(layers.len() / 4) as u16]));
    table.extend(records);
    table.extend(layers);
    table
}

/// A paint of `COLR` version 1.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Layers(u8, u32),
    Solid(u16),
    /// Format 3, a variable solid.
    VarSolid(u16),
    /// Format 4 with the palette indices of two stops and the coordinates.
    Linear([u16; 2], [i16; 6]),
    Glyph(u16, Box<Paint>),
    ColrGlyph(u16),
    /// Format 12 with the six Fixed values of the matrix.
    Transform([i32; 6], Box<Paint>),
    /// Format 14.
    Translate(i16, i16, Box<Paint>),
}

fn u24(value: usize) -> [u8; 3] {
    let bytes = (value as u32).to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

/// The paint followed by its children.
pub fn paint_bytes(paint: &Paint) -> Vec<u8> {
    match paint {
        Paint::Layers(count, first) => {
            let mut bytes = vec![1, *count];
            bytes.extend(first.to_be_bytes());
            bytes
        }
        Paint::Solid(palette) => {
            let mut bytes = vec![2];
            bytes.extend(words(&[*palette, 0x4000]));
            bytes
        }
        Paint::VarSolid(palette) => {
            let mut bytes = vec![3];
            bytes.extend(words(&[*palette, 0x4000]));
            bytes.extend(0u32.to_be_bytes());
            bytes
        }
        Paint::Linear(stops, coordinates) => {
            let mut bytes = vec![4];
            bytes.extend(u24(16));
            bytes.extend(coordinates.iter().flat_map(|value| value.to_be_bytes()));
            bytes.push(0);
            bytes.extend(words(&[2, 0, stops[0], 0x4000, 0x4000, stops[1], 0x4000]));
            bytes
        }
        Paint::Glyph(glyph, child) => {
            let mut bytes = vec![10];
            bytes.extend(u24(6));
            bytes.extend(glyph.to_be_bytes());
            bytes.extend(paint_bytes(child));
            bytes
        }
        Paint::ColrGlyph(glyph) => {
            let mut bytes = vec![11];
            bytes.extend(glyph.to_be_bytes());
            bytes
        }
        Paint::Transform(matrix, child) => {
            let mut bytes = vec![12];
            bytes.extend(u24(31));
            bytes.extend(u24(7));
            bytes.extend(matrix.iter().flat_map(|value| value.to_be_bytes()));
            bytes.extend(paint_bytes(child));
            bytes
        }
        Paint::Translate(dx, dy, child) => {
            let mut bytes = vec![14];
            bytes.extend(u24(8));
            bytes.extend(dx.to_be_bytes());
            bytes.extend(dy.to_be_bytes());
            bytes.extend(paint_bytes(child));
            bytes
        }
    }
}

/// A `COLR` version 1 table. `store` sets an ItemVariationStore offset.
pub fn colr_v1(
    bases: &[(u16, Paint)],
    layers: &[Paint],
    clips: &[(u16, [i16; 4])],
    store: bool,
) -> Vec<u8> {
    let base_list = 34;
    let base_size = 4 + bases.len() * 6;
    let layer_list = base_list + base_size;
    let layer_size = if layers.is_empty() {
        0
    } else {
        4 + layers.len() * 4
    };
    let clip_list = layer_list + layer_size;
    let clip_size = if clips.is_empty() {
        0
    } else {
        5 + clips.len() * 16
    };
    let mut paints = Vec::new();
    let paint_start = clip_list + clip_size;
    let mut base_offsets = Vec::new();
    for (_, paint) in bases {
        base_offsets.push(paint_start + paints.len() - base_list);
        paints.extend(paint_bytes(paint));
    }
    let mut layer_offsets = Vec::new();
    for paint in layers {
        layer_offsets.push(paint_start + paints.len() - layer_list);
        paints.extend(paint_bytes(paint));
    }
    let store_offset = paint_start + paints.len();
    let mut table = words(&[1, 0, 0, 0, 0, 0, 0]);
    for offset in [
        base_list,
        if layers.is_empty() { 0 } else { layer_list },
        if clips.is_empty() { 0 } else { clip_list },
        0,
        if store { store_offset } else { 0 },
    ] {
        table.extend((offset as u32).to_be_bytes());
    }
    table.extend((bases.len() as u32).to_be_bytes());
    for ((glyph, _), offset) in bases.iter().zip(base_offsets) {
        table.extend(glyph.to_be_bytes());
        table.extend((offset as u32).to_be_bytes());
    }
    if !layers.is_empty() {
        table.extend((layers.len() as u32).to_be_bytes());
        for offset in layer_offsets {
            table.extend((offset as u32).to_be_bytes());
        }
    }
    if !clips.is_empty() {
        table.push(1);
        table.extend((clips.len() as u32).to_be_bytes());
        for (index, (glyph, _)) in clips.iter().enumerate() {
            table.extend(words(&[*glyph, *glyph]));
            table.extend(u24(5 + clips.len() * 7 + index * 9));
        }
        for (_, clip) in clips {
            table.push(1);
            table.extend(clip.iter().flat_map(|value| value.to_be_bytes()));
        }
    }
    table.extend(paints);
    if store {
        table.extend(words(&[1, 0, 0, 0, 0, 0, 0, 0]));
    }
    table
}

/// An image of format 17 with small metrics and PNG-like bytes.
pub fn cbdt_image(seed: u8) -> Vec<u8> {
    let png = [0x89, b'P', b'N', b'G', seed, seed, seed];
    let mut image = vec![136, 128, 0, 101, 136];
    image.extend((png.len() as u32).to_be_bytes());
    image.extend(png);
    image
}

/// `CBLC` and `CBDT` with one strike of 109 ppem: (glyph, image) pairs in
/// one index subtable of format 1 over the range of the glyphs.
pub fn cbdt(images: &[(u16, Vec<u8>)]) -> (Vec<u8>, Vec<u8>) {
    let first = images.iter().map(|(glyph, _)| *glyph).min().unwrap();
    let last = images.iter().map(|(glyph, _)| *glyph).max().unwrap();
    let mut cbdt = vec![0, 3, 0, 0];
    let mut offsets = Vec::new();
    for glyph in first..=last {
        offsets.push((cbdt.len() - 4) as u32);
        if let Some((_, image)) = images.iter().find(|(id, _)| *id == glyph) {
            cbdt.extend(image);
        }
    }
    offsets.push((cbdt.len() - 4) as u32);
    let mut subtable = words(&[1, 17]);
    subtable.extend(4u32.to_be_bytes());
    subtable.extend(offsets.iter().flat_map(|offset| offset.to_be_bytes()));
    let array = 8 + 48;
    let mut cblc = words(&[3, 0]);
    cblc.extend(1u32.to_be_bytes());
    cblc.extend((array as u32).to_be_bytes());
    cblc.extend(((8 + subtable.len()) as u32).to_be_bytes());
    cblc.extend(1u32.to_be_bytes());
    cblc.extend(0u32.to_be_bytes());
    cblc.extend([102, 0xE6, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    cblc.extend([102, 0xE6, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    cblc.extend(words(&[first, last]));
    cblc.extend([109, 109, 32, 1]);
    cblc.extend(words(&[first, last]));
    cblc.extend(8u32.to_be_bytes());
    cblc.extend(subtable);
    (cblc, cbdt)
}

/// One glyph of an `sbix` strike: origin offsets, graphic type and data.
#[derive(Clone)]
pub struct SbixGlyph {
    pub origin: (i16, i16),
    pub kind: [u8; 4],
    pub data: Vec<u8>,
}

pub fn png(origin: (i16, i16), seed: u8) -> SbixGlyph {
    SbixGlyph {
        origin,
        kind: *b"png ",
        data: vec![0x89, b'P', b'N', b'G', seed],
    }
}

pub fn dupe(glyph: u16) -> SbixGlyph {
    SbixGlyph {
        origin: (0, 0),
        kind: *b"dupe",
        data: glyph.to_be_bytes().to_vec(),
    }
}

/// An `sbix` table with one strike of 160 ppem for a face of `count` glyphs.
pub fn sbix(count: u16, glyphs: &[(u16, SbixGlyph)]) -> Vec<u8> {
    let mut strike = words(&[160, 72]);
    let mut data = Vec::new();
    let base = 4 + (usize::from(count) + 1) * 4;
    for glyph in 0..count {
        strike.extend(((base + data.len()) as u32).to_be_bytes());
        if let Some((_, image)) = glyphs.iter().find(|(id, _)| *id == glyph) {
            data.extend(image.origin.0.to_be_bytes());
            data.extend(image.origin.1.to_be_bytes());
            data.extend(image.kind);
            data.extend(&image.data);
        }
    }
    strike.extend(((base + data.len()) as u32).to_be_bytes());
    strike.extend(data);
    let mut table = words(&[1, 1]);
    table.extend(1u32.to_be_bytes());
    table.extend(12u32.to_be_bytes());
    table.extend(strike);
    table
}

/// An `SVG ` table: documents and (start, end, document) records.
pub fn svg(documents: &[Vec<u8>], records: &[(u16, u16, usize)]) -> Vec<u8> {
    let list = 2 + records.len() * 12;
    let mut starts = Vec::new();
    let mut bodies = Vec::<u8>::new();
    for document in documents {
        starts.push(list + bodies.len());
        bodies.extend(document);
    }
    let mut table = words(&[0]);
    table.extend(10u32.to_be_bytes());
    table.extend(0u32.to_be_bytes());
    table.extend(words(&[records.len() as u16]));
    for &(start, end, document) in records {
        table.extend(words(&[start, end]));
        table.extend((starts[document] as u32).to_be_bytes());
        table.extend((documents[document].len() as u32).to_be_bytes());
    }
    table.extend(bodies);
    table
}

/// A gzip member that stores `data` in one uncompressed DEFLATE block.
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF];
    bytes.push(1);
    let length = data.len() as u16;
    bytes.extend(length.to_le_bytes());
    bytes.extend((!length).to_le_bytes());
    bytes.extend(data);
    bytes.extend(crc32(data).to_le_bytes());
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            }
        })
    })
}

/// The five color faces of ADR 0032 A1, each mapping U+1F600 to glyph 1.
pub fn each_format() -> Vec<(&'static str, Vec<u8>, &'static [&'static str])> {
    let colr0 = ColorFace::new(1000, &[0, 900, 300], &[(0x1F600, 1)])
        .table(b"COLR", colr_v0(&[(1, &[(2, 0)])]))
        .table(b"CPAL", cpal(1));
    let colr1 = ColorFace::new(1000, &[0, 0, 300], &[(0x1F600, 1)])
        .table(
            b"COLR",
            colr_v1(
                &[(1, Paint::Glyph(2, Box::new(Paint::Solid(0))))],
                &[],
                &[],
                false,
            ),
        )
        .table(b"CPAL", cpal(1));
    let (cblc, cbdt_table) = cbdt(&[(1, cbdt_image(1))]);
    let bitmap = ColorFace::new(1000, &[0, 0], &[(0x1F600, 1)])
        .without_outlines()
        .table(b"CBLC", cblc)
        .table(b"CBDT", cbdt_table);
    let images = ColorFace::new(1000, &[0, 0], &[(0x1F600, 1)])
        .without_outlines()
        .table(b"sbix", sbix(2, &[(1, png((0, 0), 1))]));
    let documents = ColorFace::new(1000, &[0, 900], &[(0x1F600, 1)]).table(
        b"SVG ",
        svg(
            &[b"<svg xmlns=\"http://www.w3.org/2000/svg\"><path id=\"glyph1\" d=\"M0 0h900v-200z\"/></svg>".to_vec()],
            &[(1, 1, 0)],
        ),
    );
    vec![
        (
            "COLR version 0",
            colr0.family("Fixture COLR Zero").bytes(),
            &["COLR", "CPAL"],
        ),
        (
            "COLR version 1",
            colr1.family("Fixture COLR One").bytes(),
            &["COLR", "CPAL"],
        ),
        (
            "CBDT",
            bitmap.family("Fixture CBDT").bytes(),
            &["CBLC", "CBDT"],
        ),
        ("sbix", images.family("Fixture Sbix").bytes(), &["sbix"]),
        ("SVG", documents.family("Fixture SVG").bytes(), &["SVG "]),
    ]
}
