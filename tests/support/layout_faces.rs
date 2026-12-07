//! ADR 0034: faces with `GPOS`, `GDEF` and `BASE`, assembled as bytes.
#![allow(dead_code)]

pub fn words(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn signed(values: &[i16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// A table with offsets to child tables, laid out depth first.
#[derive(Clone, Default)]
pub struct Obj {
    pub data: Vec<u8>,
    links: Vec<(usize, Obj)>,
}

impl Obj {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u16(mut self, value: u16) -> Self {
        self.data.extend(value.to_be_bytes());
        self
    }

    pub fn i16(mut self, value: i16) -> Self {
        self.data.extend(value.to_be_bytes());
        self
    }

    pub fn u32(mut self, value: u32) -> Self {
        self.data.extend(value.to_be_bytes());
        self
    }

    pub fn tag(mut self, tag: &[u8; 4]) -> Self {
        self.data.extend(tag);
        self
    }

    pub fn bytes(mut self, bytes: &[u8]) -> Self {
        self.data.extend(bytes);
        self
    }

    /// A 16-bit offset to `child`; `None` writes a null offset.
    pub fn link(mut self, child: Option<Obj>) -> Self {
        if let Some(child) = child {
            self.links.push((self.data.len(), child));
        }
        self.data.extend([0, 0]);
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let mut out = self.data.clone();
        for (at, child) in &self.links {
            out.resize(out.len().next_multiple_of(2), 0);
            let offset = u16::try_from(out.len()).expect("test table offset");
            out[*at..*at + 2].copy_from_slice(&offset.to_be_bytes());
            out.extend(child.build());
        }
        out
    }
}

pub fn coverage(glyphs: &[u16]) -> Obj {
    let mut sorted = glyphs.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    Obj::new()
        .u16(1)
        .u16(sorted.len() as u16)
        .bytes(&words(&sorted))
}

/// A class definition of format 2 with one range per glyph.
pub fn class_def(classes: &[(u16, u16)]) -> Obj {
    let mut sorted = classes.to_vec();
    sorted.sort_unstable();
    let mut obj = Obj::new().u16(2).u16(sorted.len() as u16);
    for (glyph, class) in sorted {
        obj = obj.u16(glyph).u16(glyph).u16(class);
    }
    obj
}

/// A class definition of format 1 from `first`.
pub fn class_def1(first: u16, classes: &[u16]) -> Obj {
    Obj::new()
        .u16(1)
        .u16(first)
        .u16(classes.len() as u16)
        .bytes(&words(classes))
}

pub const XP: u16 = 1;
pub const YP: u16 = 2;
pub const XA: u16 = 4;
pub const YA: u16 = 8;
pub const XPD: u16 = 0x10;
pub const XAD: u16 = 0x40;

/// A value record: the values of the set bits among the low four, in order;
/// device bits get a device table (or a VariationIndex with `variation`).
pub fn value(obj: Obj, format: u16, values: &[i16], variation: bool) -> Obj {
    let mut obj = obj;
    let mut index = 0;
    for bit in [XP, YP, XA, YA] {
        if format & bit != 0 {
            obj = obj.i16(values[index]);
            index += 1;
        }
    }
    for bit in [0x10u16, 0x20, 0x40, 0x80] {
        if format & bit != 0 {
            obj = obj.link(Some(device(variation)));
        }
    }
    obj
}

pub fn device(variation: bool) -> Obj {
    if variation {
        Obj::new().u16(0).u16(0).u16(0x8000)
    } else {
        Obj::new().u16(12).u16(12).u16(1).u16(0x1000)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    F1(i16, i16),
    F2(i16, i16, u16),
    F3(i16, i16),
}

pub fn anchor(anchor: Anchor) -> Obj {
    match anchor {
        Anchor::F1(x, y) => Obj::new().u16(1).i16(x).i16(y),
        Anchor::F2(x, y, point) => Obj::new().u16(2).i16(x).i16(y).u16(point),
        Anchor::F3(x, y) => Obj::new()
            .u16(3)
            .i16(x)
            .i16(y)
            .link(Some(device(false)))
            .link(None),
    }
}

pub fn single1(glyphs: &[u16], format: u16, values: &[i16]) -> Obj {
    let obj = Obj::new().u16(1).link(Some(coverage(glyphs))).u16(format);
    value(obj, format, values, false)
}

pub fn single2(format: u16, rules: &[(u16, &[i16])]) -> Obj {
    single2_with(format, rules, false)
}

pub fn single2_with(format: u16, rules: &[(u16, &[i16])], variation: bool) -> Obj {
    let mut sorted = rules.to_vec();
    sorted.sort_by_key(|(glyph, _)| *glyph);
    let glyphs: Vec<u16> = sorted.iter().map(|(glyph, _)| *glyph).collect();
    let mut obj = Obj::new()
        .u16(2)
        .link(Some(coverage(&glyphs)))
        .u16(format)
        .u16(sorted.len() as u16);
    for (_, values) in sorted {
        obj = value(obj, format, values, variation);
    }
    obj
}

/// Pair positioning format 1: (first, [(second, values1, values2)]).
pub type PairSet<'a> = (u16, Vec<(u16, &'a [i16], &'a [i16])>);

pub fn pair1(format1: u16, format2: u16, sets: &[PairSet<'_>]) -> Obj {
    let mut sorted = sets.to_vec();
    sorted.sort_by_key(|(first, _)| *first);
    let firsts: Vec<u16> = sorted.iter().map(|(first, _)| *first).collect();
    let mut obj = Obj::new()
        .u16(1)
        .link(Some(coverage(&firsts)))
        .u16(format1)
        .u16(format2)
        .u16(sorted.len() as u16);
    for (_, pairs) in sorted {
        let mut set = Obj::new().u16(pairs.len() as u16);
        let mut pairs = pairs.clone();
        pairs.sort_by_key(|(second, _, _)| *second);
        for (second, one, two) in pairs {
            set = set.u16(second);
            set = value(set, format1, one, false);
            set = value(set, format2, two, false);
        }
        obj = obj.link(Some(set));
    }
    obj
}

/// Pair positioning format 2 with the X advance of the first glyph.
pub fn pair2(
    covered: &[u16],
    class1: &[(u16, u16)],
    class2: &[(u16, u16)],
    records: &[Vec<i16>],
) -> Obj {
    let count2 = records[0].len() as u16;
    let mut obj = Obj::new()
        .u16(2)
        .link(Some(coverage(covered)))
        .u16(XA)
        .u16(0)
        .link(Some(class_def(class1)))
        .link(Some(class_def(class2)))
        .u16(records.len() as u16)
        .u16(count2);
    for row in records {
        for value in row {
            obj = obj.i16(*value);
        }
    }
    obj
}

pub fn cursive(records: &[(u16, Option<Anchor>, Option<Anchor>)]) -> Obj {
    let glyphs: Vec<u16> = records.iter().map(|(glyph, _, _)| *glyph).collect();
    let mut obj = Obj::new()
        .u16(1)
        .link(Some(coverage(&glyphs)))
        .u16(records.len() as u16);
    for (_, entry, exit) in records {
        obj = obj.link(entry.map(anchor)).link(exit.map(anchor));
    }
    obj
}

fn mark_array(marks: &[(u16, u16, Anchor)]) -> Obj {
    let mut obj = Obj::new().u16(marks.len() as u16);
    for (_, class, point) in marks {
        obj = obj.u16(*class).link(Some(anchor(*point)));
    }
    obj
}

/// Mark-to-base (type 4) or mark-to-mark (type 6) positioning; the marks
/// and the bases ascend by glyph.
pub fn mark_base(marks: &[(u16, u16, Anchor)], bases: &[(u16, Vec<Option<Anchor>>)]) -> Obj {
    let classes = bases.first().map_or(0, |(_, anchors)| anchors.len()) as u16;
    let mark_glyphs: Vec<u16> = marks.iter().map(|(glyph, _, _)| *glyph).collect();
    let base_glyphs: Vec<u16> = bases.iter().map(|(glyph, _)| *glyph).collect();
    let mut array = Obj::new().u16(bases.len() as u16);
    for (_, anchors) in bases {
        for point in anchors {
            array = array.link(point.map(anchor));
        }
    }
    Obj::new()
        .u16(1)
        .link(Some(coverage(&mark_glyphs)))
        .link(Some(coverage(&base_glyphs)))
        .u16(classes)
        .link(Some(mark_array(marks)))
        .link(Some(array))
}

/// Mark-to-ligature positioning with one ligature.
pub fn mark_lig(
    marks: &[(u16, u16, Anchor)],
    ligature: u16,
    components: &[Vec<Option<Anchor>>],
) -> Obj {
    let classes = components[0].len() as u16;
    let mark_glyphs: Vec<u16> = marks.iter().map(|(glyph, _, _)| *glyph).collect();
    let mut attach = Obj::new().u16(components.len() as u16);
    for anchors in components {
        for point in anchors {
            attach = attach.link(point.map(anchor));
        }
    }
    Obj::new()
        .u16(1)
        .link(Some(coverage(&mark_glyphs)))
        .link(Some(coverage(&[ligature])))
        .u16(classes)
        .link(Some(mark_array(marks)))
        .link(Some(Obj::new().u16(1).link(Some(attach))))
}

/// Chained context positioning format 3.
pub fn chain3(
    backtrack: &[&[u16]],
    input: &[&[u16]],
    lookahead: &[&[u16]],
    records: &[(u16, u16)],
) -> Obj {
    let mut obj = Obj::new().u16(3);
    for group in [backtrack, input, lookahead] {
        obj = obj.u16(group.len() as u16);
        for glyphs in group {
            obj = obj.link(Some(coverage(glyphs)));
        }
    }
    obj = obj.u16(records.len() as u16);
    for (sequence, lookup) in records {
        obj = obj.u16(*sequence).u16(*lookup);
    }
    obj
}

/// Context positioning format 2 with one rule of input classes.
pub fn context2(covered: &[u16], classes: &[(u16, u16)], input: &[u16], lookup: u16) -> Obj {
    let first = input[0];
    let count = classes.iter().map(|(_, class)| *class).max().unwrap_or(0) + 1;
    let mut obj = Obj::new()
        .u16(2)
        .link(Some(coverage(covered)))
        .link(Some(class_def(classes)))
        .u16(count);
    for class in 0..count {
        if class == first {
            let rule = Obj::new()
                .u16(input.len() as u16)
                .u16(1)
                .bytes(&words(&input[1..]))
                .u16(0)
                .u16(lookup);
            obj = obj.link(Some(Obj::new().u16(1).link(Some(rule))));
        } else {
            obj = obj.link(None);
        }
    }
    obj
}

#[derive(Clone, Default)]
pub struct LangSys {
    pub required: Option<u16>,
    pub features: Vec<u16>,
}

pub fn lang(features: &[u16]) -> LangSys {
    LangSys {
        required: None,
        features: features.to_vec(),
    }
}

#[derive(Clone)]
pub struct Script {
    pub tag: [u8; 4],
    pub default: Option<LangSys>,
    pub languages: Vec<([u8; 4], LangSys)>,
}

pub fn script(tag: &[u8; 4], default: Option<LangSys>, languages: &[([u8; 4], LangSys)]) -> Script {
    Script {
        tag: *tag,
        default,
        languages: languages.to_vec(),
    }
}

#[derive(Clone)]
pub struct Lookup {
    pub kind: u16,
    pub flag: u16,
    pub subtables: Vec<Obj>,
    pub mark_set: Option<u16>,
    /// Wraps every subtable in an extension subtable.
    pub extension: bool,
}

pub fn lookup(kind: u16, subtables: Vec<Obj>) -> Lookup {
    Lookup {
        kind,
        flag: 0,
        subtables,
        mark_set: None,
        extension: false,
    }
}

fn lang_sys(lang: &LangSys) -> Obj {
    Obj::new()
        .u16(0)
        .u16(lang.required.unwrap_or(0xFFFF))
        .u16(lang.features.len() as u16)
        .bytes(&words(&lang.features))
}

/// A `GPOS` or `GSUB` table of version 1.0, or 1.1 with feature variations.
pub fn layout(
    scripts: &[Script],
    features: &[([u8; 4], Vec<u16>)],
    lookups: &[Lookup],
    variations: bool,
) -> Vec<u8> {
    let mut script_list = Obj::new().u16(scripts.len() as u16);
    for script in scripts {
        let mut table = Obj::new()
            .link(script.default.as_ref().map(lang_sys))
            .u16(script.languages.len() as u16);
        for (tag, lang) in &script.languages {
            table = table.tag(tag).link(Some(lang_sys(lang)));
        }
        script_list = script_list.tag(&script.tag).link(Some(table));
    }
    let mut feature_list = Obj::new().u16(features.len() as u16);
    for (tag, indices) in features {
        feature_list = feature_list.tag(tag).link(Some(
            Obj::new()
                .u16(0)
                .u16(indices.len() as u16)
                .bytes(&words(indices)),
        ));
    }
    let mut lookup_list = Obj::new().u16(lookups.len() as u16);
    for lookup in lookups {
        let extension_kind = if lookup.kind <= 8 { 9 } else { 7 };
        let mut table = Obj::new()
            .u16(if lookup.extension {
                extension_kind
            } else {
                lookup.kind
            })
            .u16(lookup.flag)
            .u16(lookup.subtables.len() as u16);
        for subtable in &lookup.subtables {
            table = if lookup.extension {
                let data = subtable.build();
                table.link(Some(Obj::new().u16(1).u16(lookup.kind).u32(8).bytes(&data)))
            } else {
                table.link(Some(subtable.clone()))
            };
        }
        if let Some(set) = lookup.mark_set {
            table = table.u16(set);
        }
        lookup_list = lookup_list.link(Some(table));
    }
    let mut header = Obj::new()
        .u16(1)
        .u16(u16::from(variations))
        .link(Some(script_list))
        .link(Some(feature_list))
        .link(Some(lookup_list));
    if variations {
        header = header.u32(0);
    }
    let mut bytes = header.build();
    if variations {
        // A FeatureVariations table with no records after the header.
        let at = bytes.len();
        bytes[10..14].copy_from_slice(&(at as u32).to_be_bytes());
        bytes.extend(words(&[1, 0, 0, 0]));
    }
    bytes
}

/// A `GSUB` with one `vert` single substitution.
pub fn vert(rules: &[(u16, u16)]) -> Vec<u8> {
    let mut sorted = rules.to_vec();
    sorted.sort_unstable();
    let from: Vec<u16> = sorted.iter().map(|(from, _)| *from).collect();
    let to: Vec<u16> = sorted.iter().map(|(_, to)| *to).collect();
    let subtable = Obj::new()
        .u16(2)
        .link(Some(coverage(&from)))
        .u16(to.len() as u16)
        .bytes(&words(&to));
    layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"vert", vec![0])],
        &[lookup(1, vec![subtable])],
        false,
    )
}

/// A `GDEF` of version 1.2.
pub struct Gdef {
    pub classes: Vec<(u16, u16)>,
    pub mark_attach: Vec<(u16, u16)>,
    pub mark_sets: Vec<Vec<u16>>,
    /// (ligature, carets): `Ok(x)` for format 1, `Err(point)` for format 2.
    pub carets: Vec<(u16, Vec<Result<i16, u16>>)>,
    /// Writes version 1.3 with an ItemVariationStore.
    pub store: bool,
}

impl Gdef {
    pub fn new(classes: &[(u16, u16)]) -> Self {
        Self {
            classes: classes.to_vec(),
            mark_attach: Vec::new(),
            mark_sets: Vec::new(),
            carets: Vec::new(),
            store: false,
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let carets = (!self.carets.is_empty()).then(|| {
            let glyphs: Vec<u16> = self.carets.iter().map(|(glyph, _)| *glyph).collect();
            let mut list = Obj::new()
                .link(Some(coverage(&glyphs)))
                .u16(self.carets.len() as u16);
            for (_, values) in &self.carets {
                let mut glyph = Obj::new().u16(values.len() as u16);
                for caret in values {
                    glyph = glyph.link(Some(match caret {
                        Ok(x) => Obj::new().u16(1).i16(*x),
                        Err(point) => Obj::new().u16(2).u16(*point),
                    }));
                }
                list = list.link(Some(glyph));
            }
            list
        });
        let sets = (!self.mark_sets.is_empty()).then(|| {
            let mut table = Obj::new().u16(1).u16(self.mark_sets.len() as u16);
            for _ in &self.mark_sets {
                table = table.u32(0);
            }
            table
        });
        let mut header = Obj::new()
            .u16(1)
            .u16(if self.store { 3 } else { 2 })
            .link((!self.classes.is_empty()).then(|| class_def(&self.classes)))
            .link(None)
            .link(carets)
            .link((!self.mark_attach.is_empty()).then(|| class_def(&self.mark_attach)))
            .link(sets.clone());
        if self.store {
            header = header.u32(0);
        }
        let mut bytes = header.build();
        // MarkGlyphSetsDef has 32-bit offsets; lay its coverages out by hand.
        if !self.mark_sets.is_empty() {
            let at = usize::from(u16::from_be_bytes([bytes[12], bytes[13]]));
            for (index, set) in self.mark_sets.iter().enumerate() {
                let offset = (bytes.len() - at) as u32;
                let field = at + 4 + index * 4;
                bytes[field..field + 4].copy_from_slice(&offset.to_be_bytes());
                bytes.extend(coverage(set).build());
            }
        }
        if self.store {
            let at = bytes.len();
            bytes[14..18].copy_from_slice(&(at as u32).to_be_bytes());
            bytes.extend(words(&[1, 0, 0, 0, 0, 0, 0, 0]));
        }
        bytes
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Coord {
    F1(i16),
    F2(i16, u16, u16),
    F3(i16),
}

fn base_coord(coord: Coord) -> Obj {
    match coord {
        Coord::F1(value) => Obj::new().u16(1).i16(value),
        Coord::F2(value, glyph, point) => Obj::new().u16(2).i16(value).u16(glyph).u16(point),
        Coord::F3(value) => Obj::new().u16(3).i16(value).link(Some(device(false))),
    }
}

/// One script of a `BASE` axis: the tag, the default baseline index, the
/// coordinates in the order of the tag list, and whether it has MinMax.
pub type BaseScript = ([u8; 4], u16, Vec<Coord>, bool);

pub fn base_axis(tags: &[[u8; 4]], scripts: &[BaseScript]) -> Obj {
    let mut tag_list = Obj::new().u16(tags.len() as u16);
    for tag in tags {
        tag_list = tag_list.tag(tag);
    }
    let mut script_list = Obj::new().u16(scripts.len() as u16);
    for (tag, default, coords, min_max) in scripts {
        let mut values = Obj::new().u16(*default).u16(coords.len() as u16);
        for coord in coords {
            values = values.link(Some(base_coord(*coord)));
        }
        let extent = || {
            Obj::new()
                .link(Some(base_coord(Coord::F1(-200))))
                .link(Some(base_coord(Coord::F1(900))))
                .u16(0)
        };
        let mut script = Obj::new()
            .link(Some(values))
            .link(min_max.then(extent))
            .u16(u16::from(*min_max));
        if *min_max {
            script = script.tag(b"JAN ").link(Some(extent()));
        }
        script_list = script_list.tag(tag).link(Some(script));
    }
    Obj::new().link(Some(tag_list)).link(Some(script_list))
}

pub fn base(horizontal: Option<Obj>, vertical: Option<Obj>, store: bool) -> Vec<u8> {
    let mut header = Obj::new()
        .u16(1)
        .u16(u16::from(store))
        .link(horizontal)
        .link(vertical);
    if store {
        header = header.u32(0);
    }
    let mut bytes = header.build();
    if store {
        let at = bytes.len();
        bytes[8..12].copy_from_slice(&(at as u32).to_be_bytes());
        bytes.extend(words(&[1, 0, 0, 0, 0, 0, 0, 0]));
    }
    bytes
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

pub fn table(font: &[u8], tag: &[u8; 4]) -> Option<Vec<u8>> {
    unpack(font)
        .into_iter()
        .find(|(name, _)| name == tag)
        .map(|(_, data)| data)
}

fn name(records: &[(u16, &str)]) -> Vec<u8> {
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

/// A face whose glyph `n` has the advance `advances[n]` and a triangle
/// 100 units wide and 200 high from the origin. Glyph 0 is `.notdef`.
#[derive(Clone)]
pub struct LayoutFace {
    pub units: u16,
    pub advances: Vec<u16>,
    pub cmap: Vec<(u32, u16)>,
    pub family: String,
    pub tables: Vec<([u8; 4], Vec<u8>)>,
}

impl LayoutFace {
    pub fn new(units: u16, advances: &[u16], cmap: &[(u32, u16)]) -> Self {
        Self {
            units,
            advances: advances.to_vec(),
            cmap: cmap.to_vec(),
            family: "Fixture Layout".into(),
            tables: Vec::new(),
        }
    }

    pub fn family(mut self, family: &str) -> Self {
        self.family = family.into();
        self
    }

    pub fn table(mut self, tag: &[u8; 4], data: Vec<u8>) -> Self {
        self.tables.retain(|(name, _)| name != tag);
        self.tables.push((*tag, data));
        self
    }

    pub fn without(mut self, tag: &[u8; 4]) -> Self {
        self.tables.retain(|(name, _)| name != tag);
        self
    }

    pub fn bytes(&self) -> Vec<u8> {
        let count = self.advances.len() as u16;
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for index in 0..count {
            loca.extend((glyf.len() as u32).to_be_bytes());
            if index > 0 {
                glyf.extend(words(&[1, 0, 0, 100, 200, 2, 0]));
                glyf.extend([0x31, 0x20, 1]);
                glyf.extend(words(&[100, 0u16.wrapping_sub(100), 200]));
                glyf.resize(glyf.len().next_multiple_of(2), 0);
            }
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        let units = self.units;
        let mut head = words(&[
            1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 1, units, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100, 200, 0,
            8, 2, 1, 0,
        ]);
        head[20..28].copy_from_slice(&2_084_000_000u64.to_be_bytes());
        let ascender = units / 5 * 4;
        let max_advance = self.advances.iter().copied().max().unwrap_or(0);
        let hhea = words(&[
            1,
            0,
            ascender,
            0u16.wrapping_sub(units / 5),
            0,
            max_advance,
            0,
            0,
            100,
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
        let hmtx = self
            .advances
            .iter()
            .flat_map(|advance| words(&[*advance, 0]))
            .collect();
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
            (*b"glyf", glyf),
            (*b"loca", loca),
        ];
        // Vertical metrics: an advance of one em and the origin at the
        // ascender, so that every shaper reads the same vertical origin.
        let vmtx = (0..count)
            .flat_map(|index| words(&[units, if index == 0 { ascender } else { ascender - 200 }]))
            .collect();
        let mut vhea = words(&[1, 0x1000, units / 2, 0u16.wrapping_sub(units / 2), 0, units]);
        vhea.extend(words(&[0, 0, 200, 1, 0, 0, 0, 0, 0, 0, 0, count]));
        tables.push((*b"vhea", vhea));
        tables.push((*b"vmtx", vmtx));
        tables.extend(self.tables.iter().cloned());
        pack(tables)
    }
}

// ---------------------------------------------------------------------------
// The faces of ADR 0034's test design.

/// The latin face: 2000 units per em.
/// Glyphs: 1 A, 2 V, 3 T, 4 o, 5 x, 6 U+0301 (mark), 7 U+0308 (mark).
pub const LATIN: [(u32, u16); 7] = [
    (0x41, 1),
    (0x56, 2),
    (0x54, 3),
    (0x6F, 4),
    (0x78, 5),
    (0x301, 6),
    (0x308, 7),
];

/// Lookups: 0 kern pairs (format 1), 1 kern classes (format 2), 2 mark to
/// base, 3 chained context, 4 the single adjustment it calls, 5 the `JAN `
/// kern, 6 mark to mark, 7 cursive.
pub fn latin_gpos() -> Vec<u8> {
    let kern_pairs = pair1(XA, 0, &[(1, vec![(2, &[-160][..], &[][..])])]);
    let kern_classes = pair2(
        &[3],
        &[(3, 1)],
        &[(4, 1), (5, 2)],
        &[vec![0, 0, 0], vec![0, -100, -60]],
    );
    let marks = mark_base(
        &[(6, 0, Anchor::F1(60, 300)), (7, 0, Anchor::F3(40, 320))],
        &[
            (1, vec![Some(Anchor::F2(600, 1500, 1))]),
            (4, vec![Some(Anchor::F1(500, 1000))]),
        ],
    );
    let context = chain3(&[], &[&[5], &[5]], &[], &[(0, 4)]);
    let single = single1(&[5], XA, &[40]);
    let japanese = pair1(XA, 0, &[(1, vec![(2, &[-240][..], &[][..])])]);
    let mkmk = mark_base(
        &[(7, 0, Anchor::F1(40, 0))],
        &[(6, vec![Some(Anchor::F1(60, 400))])],
    );
    let curs = cursive(&[(5, Some(Anchor::F1(0, 100)), Some(Anchor::F1(900, 200)))]);
    let mut kern_classes_lookup = lookup(2, vec![kern_classes]);
    kern_classes_lookup.extension = true;
    let mut mark_lookup = lookup(4, vec![marks]);
    mark_lookup.flag = 0x0100;
    let mut mkmk_lookup = lookup(6, vec![mkmk]);
    mkmk_lookup.flag = 0x0010;
    mkmk_lookup.mark_set = Some(0);
    layout(
        &[
            script(
                b"DFLT",
                Some(lang(&[0, 2, 3, 4])),
                &[(*b"JAN ", lang(&[1, 2, 3]))],
            ),
            script(b"latn", Some(lang(&[0, 2, 3, 4])), &[]),
        ],
        &[
            (*b"kern", vec![0, 1, 3]),
            (*b"kern", vec![5]),
            (*b"mark", vec![2]),
            (*b"mkmk", vec![6]),
            (*b"curs", vec![7]),
        ],
        &[
            lookup(2, vec![kern_pairs]),
            kern_classes_lookup,
            mark_lookup,
            lookup(8, vec![context]),
            lookup(1, vec![single]),
            lookup(2, vec![japanese]),
            mkmk_lookup,
            lookup(3, vec![curs]),
        ],
        false,
    )
}

pub fn latin_gdef() -> Gdef {
    let mut gdef = Gdef::new(&[(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 3), (7, 3)]);
    gdef.mark_attach = vec![(6, 1), (7, 2)];
    gdef.mark_sets = vec![vec![6, 7]];
    gdef
}

pub fn latin_base() -> Vec<u8> {
    let tags = [*b"icfb", *b"icft", *b"ideo", *b"romn"];
    let coords = vec![
        Coord::F1(-140),
        Coord::F1(1660),
        Coord::F1(-240),
        Coord::F1(0),
    ];
    base(
        Some(base_axis(&tags, &[(*b"latn", 3, coords, false)])),
        None,
        false,
    )
}

pub fn latin_face() -> LayoutFace {
    LayoutFace::new(2000, &[0, 1200, 1200, 1100, 1000, 900, 0, 0], &LATIN)
        .family("Fixture Latin")
        .table(b"GPOS", latin_gpos())
        .table(b"GDEF", latin_gdef().bytes())
        .table(b"BASE", latin_base())
}

/// The Japanese face: 1000 units per em.
/// Glyphs: 1 一, 2 あ, 3 い, 4 、, 5 vertical 、, 6 U+3099 (mark).
pub const JAPANESE: [(u32, u16); 5] = [
    (0x4E00, 1),
    (0x3042, 2),
    (0x3044, 3),
    (0x3001, 4),
    (0x3099, 6),
];

/// Lookups: 0 kern (あ い, 一 あ), 1 palt, 2 vpal, 3 vkrn, 4 halt.
pub fn japanese_gpos() -> Vec<u8> {
    let kern = pair1(
        XA,
        0,
        &[
            (1, vec![(2, &[-50][..], &[][..])]),
            (2, vec![(3, &[-40][..], &[][..])]),
        ],
    );
    let palt = single2(
        XP | XA,
        &[(2, &[-60, -120]), (3, &[-30, -80]), (4, &[0, -500])],
    );
    let vpal = single2(YP | YA, &[(2, &[-40, -100]), (5, &[0, -500])]);
    let vkrn = pair1(YA, 0, &[(2, vec![(3, &[-30][..], &[][..])])]);
    let halt = single1(&[4], XA, &[-500]);
    let features = [
        (*b"halt", vec![4]),
        (*b"kern", vec![0]),
        (*b"palt", vec![1]),
        (*b"vkrn", vec![3]),
        (*b"vpal", vec![2]),
    ];
    let all = lang(&[0, 1, 2, 3, 4]);
    layout(
        &[
            script(b"hani", Some(all.clone()), &[]),
            script(b"kana", Some(all), &[]),
        ],
        &features,
        &[
            lookup(2, vec![kern]),
            lookup(1, vec![palt]),
            lookup(1, vec![vpal]),
            lookup(2, vec![vkrn]),
            lookup(1, vec![halt]),
        ],
        false,
    )
}

pub fn japanese_gdef() -> Gdef {
    let mut gdef = Gdef::new(&[(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 3)]);
    gdef.mark_attach = vec![(6, 1)];
    gdef
}

pub fn japanese_base() -> Vec<u8> {
    let tags = [*b"icfb", *b"icft", *b"ideo", *b"romn"];
    let horizontal = vec![
        Coord::F1(-70),
        Coord::F2(830, 1, 0),
        Coord::F1(-120),
        Coord::F3(0),
    ];
    let vertical = vec![Coord::F1(50), Coord::F1(950), Coord::F1(0), Coord::F1(120)];
    base(
        Some(base_axis(
            &tags,
            &[
                (*b"hani", 2, horizontal.clone(), true),
                (*b"latn", 3, horizontal, false),
            ],
        )),
        Some(base_axis(&tags, &[(*b"hani", 2, vertical, false)])),
        false,
    )
}

pub fn japanese_face() -> LayoutFace {
    LayoutFace::new(1000, &[0, 1000, 1000, 1000, 1000, 1000, 0], &JAPANESE)
        .family("Fixture Japanese")
        .table(b"GSUB", vert(&[(4, 5)]))
        .table(b"GPOS", japanese_gpos())
        .table(b"GDEF", japanese_gdef().bytes())
        .table(b"BASE", japanese_base())
}

/// The plain face: no `GDEF` and no `GPOS`, with U+3099 and U+309A.
pub fn plain_face() -> LayoutFace {
    LayoutFace::new(1000, &[0, 1000, 0, 0], &[(0x3099, 2), (0x309A, 3)]).family("Fixture Plain")
}
