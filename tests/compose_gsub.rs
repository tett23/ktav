//! ADR 0035: GSUB features of composite fonts. Every face is assembled in
//! the test.

#[path = "support/layout_faces.rs"]
mod layout_faces;
use ktav_fonts::tempfile;

#[path = "support/adr0040_export.rs"]
mod adr0040_export;
use adr0040_export::export;
use ktav_fonts::{
    DocumentRole, FontInfo, LicenseDocument, LicenseKind, Origin,
    compose::{Recipe, Source, SourceDocument},
    compose_ttf::allocate,
    sha256,
};
use layout_faces::{
    LayoutFace, Lookup, Obj, coverage, japanese_face, lang, latin_face, layout, lookup, script,
    table, words,
};
use read_fonts::{
    FontRef, TableProvider,
    tables::{
        glyf::Glyph,
        gsub::{SingleSubst, SubstitutionChainContext, SubstitutionSubtables},
        layout::CoverageTable,
    },
    types::GlyphId,
};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// GSUB assembly

/// The ligatures of one first glyph: the other components and the ligature.
type LigatureSet = Vec<(Vec<u16>, u16)>;

/// The features of a language system: (tag, lookups).
type FeatureList = Vec<([u8; 4], Vec<u16>)>;

/// One source lookup of a test face: its bytes and its rules for the closure.
#[derive(Clone)]
enum Sub {
    /// Single substitution format 2.
    Single(Vec<(u16, u16)>),
    /// Single substitution format 1 with a delta.
    Delta(Vec<u16>, i16),
    Multiple(Vec<(u16, Vec<u16>)>),
    Alternate(Vec<(u16, Vec<u16>)>),
    /// (first, [(rest, ligature)]).
    Ligature(Vec<(u16, LigatureSet)>),
    /// Context format 3: input coverages and (sequence, lookup) records.
    Context(Vec<Vec<u16>>, Vec<(u16, u16)>),
    /// Chained context format 3: backtrack, input, lookahead, records.
    Chain(Vec<Vec<u16>>, Vec<Vec<u16>>, Vec<Vec<u16>>, Vec<(u16, u16)>),
    /// Reverse chained single substitution: backtrack, lookahead, (from, to).
    Reverse(Vec<Vec<u16>>, Vec<Vec<u16>>, Vec<(u16, u16)>),
}

impl Sub {
    fn kind(&self) -> u16 {
        match self {
            Sub::Single(_) | Sub::Delta(..) => 1,
            Sub::Multiple(_) => 2,
            Sub::Alternate(_) => 3,
            Sub::Ligature(_) => 4,
            Sub::Context(..) => 5,
            Sub::Chain(..) => 6,
            Sub::Reverse(..) => 8,
        }
    }

    fn subtable(&self) -> Obj {
        match self {
            Sub::Single(rules) => {
                let mut sorted = rules.clone();
                sorted.sort_unstable();
                let from: Vec<u16> = sorted.iter().map(|(from, _)| *from).collect();
                let to: Vec<u16> = sorted.iter().map(|(_, to)| *to).collect();
                Obj::new()
                    .u16(2)
                    .link(Some(coverage(&from)))
                    .u16(to.len() as u16)
                    .bytes(&words(&to))
            }
            Sub::Delta(glyphs, delta) => Obj::new().u16(1).link(Some(coverage(glyphs))).i16(*delta),
            Sub::Multiple(rules) | Sub::Alternate(rules) => {
                let mut sorted = rules.clone();
                sorted.sort();
                let from: Vec<u16> = sorted.iter().map(|(from, _)| *from).collect();
                let mut obj = Obj::new()
                    .u16(1)
                    .link(Some(coverage(&from)))
                    .u16(sorted.len() as u16);
                for (_, to) in sorted {
                    obj = obj.link(Some(Obj::new().u16(to.len() as u16).bytes(&words(&to))));
                }
                obj
            }
            Sub::Ligature(sets) => {
                let mut sorted = sets.clone();
                sorted.sort_by_key(|(first, _)| *first);
                let firsts: Vec<u16> = sorted.iter().map(|(first, _)| *first).collect();
                let mut obj = Obj::new()
                    .u16(1)
                    .link(Some(coverage(&firsts)))
                    .u16(sorted.len() as u16);
                for (_, ligatures) in sorted {
                    let mut set = Obj::new().u16(ligatures.len() as u16);
                    for (rest, glyph) in ligatures {
                        set = set.link(Some(
                            Obj::new()
                                .u16(glyph)
                                .u16(rest.len() as u16 + 1)
                                .bytes(&words(&rest)),
                        ));
                    }
                    obj = obj.link(Some(set));
                }
                obj
            }
            Sub::Context(input, records) => {
                let mut obj = Obj::new()
                    .u16(3)
                    .u16(input.len() as u16)
                    .u16(records.len() as u16);
                for glyphs in input {
                    obj = obj.link(Some(coverage(glyphs)));
                }
                for (sequence, lookup) in records {
                    obj = obj.u16(*sequence).u16(*lookup);
                }
                obj
            }
            Sub::Chain(backtrack, input, lookahead, records) => {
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
            Sub::Reverse(backtrack, lookahead, rules) => {
                let mut sorted = rules.clone();
                sorted.sort_unstable();
                let from: Vec<u16> = sorted.iter().map(|(from, _)| *from).collect();
                let mut obj = Obj::new().u16(1).link(Some(coverage(&from)));
                for group in [backtrack, lookahead] {
                    obj = obj.u16(group.len() as u16);
                    for glyphs in group {
                        obj = obj.link(Some(coverage(glyphs)));
                    }
                }
                obj.u16(sorted.len() as u16).bytes(&words(
                    &sorted.iter().map(|(_, to)| *to).collect::<Vec<_>>(),
                ))
            }
        }
    }

    /// (inputs, outputs) of each rule, for the closure; contexts have none.
    fn rules(&self) -> Vec<(Vec<u16>, Vec<u16>)> {
        match self {
            Sub::Single(rules) => rules.iter().map(|(a, b)| (vec![*a], vec![*b])).collect(),
            Sub::Delta(glyphs, delta) => glyphs
                .iter()
                .map(|glyph| (vec![*glyph], vec![glyph.wrapping_add_signed(*delta)]))
                .collect(),
            Sub::Multiple(rules) | Sub::Alternate(rules) => rules
                .iter()
                .map(|(from, to)| (vec![*from], to.clone()))
                .collect(),
            Sub::Ligature(sets) => sets
                .iter()
                .flat_map(|(first, ligatures)| {
                    ligatures.iter().map(move |(rest, glyph)| {
                        (
                            std::iter::once(*first)
                                .chain(rest.iter().copied())
                                .collect(),
                            vec![*glyph],
                        )
                    })
                })
                .collect(),
            Sub::Reverse(_, _, rules) => rules.iter().map(|(a, b)| (vec![*a], vec![*b])).collect(),
            Sub::Context(..) | Sub::Chain(..) => Vec::new(),
        }
    }
}

/// A source lookup: subtables, flag, and whether it is wrapped in extensions.
#[derive(Clone)]
struct SubLookup {
    subs: Vec<Sub>,
    flag: u16,
    extension: bool,
}

fn sub(subs: Vec<Sub>) -> SubLookup {
    SubLookup {
        subs,
        flag: 0,
        extension: false,
    }
}

fn to_lookup(source: &SubLookup) -> Lookup {
    let kind = source.subs[0].kind();
    if source.extension {
        let subtables = source
            .subs
            .iter()
            .map(|sub| {
                Obj::new()
                    .u16(1)
                    .u16(kind)
                    .u32(8)
                    .bytes(&sub.subtable().build())
            })
            .collect();
        let mut wrapped = lookup(7, subtables);
        wrapped.flag = source.flag;
        return wrapped;
    }
    let mut out = lookup(kind, source.subs.iter().map(Sub::subtable).collect());
    out.flag = source.flag;
    out
}

/// A test face's GSUB: scripts, features and lookups.
struct SubFace {
    scripts: Vec<layout_faces::Script>,
    features: Vec<([u8; 4], Vec<u16>)>,
    lookups: Vec<SubLookup>,
}

impl SubFace {
    fn bytes(&self, variations: bool) -> Vec<u8> {
        let lookups: Vec<Lookup> = self.lookups.iter().map(to_lookup).collect();
        layout(&self.scripts, &self.features, &lookups, variations)
    }

    /// The glyph set of the ADR's procedure: every lookup reachable from a
    /// feature of a language system, with the lookups contexts call.
    fn closure(&self, initial: &[u16]) -> BTreeSet<u16> {
        let mut features = BTreeSet::new();
        for script in &self.scripts {
            for lang in script
                .default
                .iter()
                .chain(script.languages.iter().map(|(_, lang)| lang))
            {
                features.extend(lang.required);
                features.extend(lang.features.iter().copied());
            }
        }
        let mut reachable: BTreeSet<u16> = features
            .iter()
            .flat_map(|feature| self.features[usize::from(*feature)].1.clone())
            .collect();
        loop {
            let called: BTreeSet<u16> = reachable
                .iter()
                .flat_map(|index| &self.lookups[usize::from(*index)].subs)
                .flat_map(|sub| match sub {
                    Sub::Context(_, records) | Sub::Chain(_, _, _, records) => {
                        records.iter().map(|(_, lookup)| *lookup).collect()
                    }
                    _ => Vec::new(),
                })
                .collect();
            if called.is_subset(&reachable) {
                break;
            }
            reachable.extend(called);
        }
        let rules: Vec<(Vec<u16>, Vec<u16>)> = reachable
            .iter()
            .flat_map(|index| &self.lookups[usize::from(*index)].subs)
            .flat_map(Sub::rules)
            .collect();
        let mut set: BTreeSet<u16> = initial.iter().copied().collect();
        loop {
            let before = set.len();
            for (inputs, outputs) in &rules {
                if inputs.iter().all(|glyph| set.contains(glyph)) {
                    set.extend(outputs.iter().copied());
                }
            }
            if set.len() == before {
                return set;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The faces of the test design

const IGNORE_LIGATURES: u16 = 0x0004;
const IGNORE_MARKS: u16 = 0x0008;

/// The latin face: 1000 units per em, glyph `g` advances 500 + 10 g.
/// 1 f, 2 i, 3 a, 4 b, 5 c, 6 U+0301, 7 f_i, 8 a.smcp, 9 d.alt1, 10 d.alt2,
/// 11 and 12 the parts of c, 13 a.locl, 14 b.vert, 15 a.calt, 16 b.ss01,
/// 17 a.ss02, 18 a glyph no rule reaches, 19 a component without a
/// character, 20 the ligature of f and 19, 21 d.
const LATIN_BASE: u16 = 500;
const LATIN_CMAP: [(u32, u16); 7] = [
    (0x66, 1),
    (0x69, 2),
    (0x61, 3),
    (0x62, 4),
    (0x63, 5),
    (0x301, 6),
    (0x64, 21),
];

fn latin_sub() -> SubFace {
    let mut liga = sub(vec![Sub::Ligature(vec![(
        1,
        vec![(vec![2], 7), (vec![19], 20)],
    )])]);
    liga.flag = IGNORE_MARKS;
    let mut vert = sub(vec![Sub::Single(vec![(4, 14)])]);
    vert.extension = true;
    let lookups = vec![
        liga,                                               // 0 liga
        sub(vec![Sub::Delta(vec![3], 5)]),                  // 1 smcp
        sub(vec![Sub::Alternate(vec![(21, vec![9, 10])])]), // 2 salt
        sub(vec![Sub::Multiple(vec![(5, vec![11, 12])])]),  // 3 ccmp
        sub(vec![Sub::Single(vec![(3, 13)])]),              // 4 locl
        vert,                                               // 5 vert, aalt
        sub(vec![Sub::Chain(
            vec![],
            vec![vec![3]],
            vec![vec![4]],
            vec![(0, 7)],
        )]), // 6 calt
        sub(vec![Sub::Single(vec![(3, 15)])]),              // 7 called
        sub(vec![Sub::Context(vec![vec![4], vec![5]], vec![(0, 9)])]), // 8 ss01
        sub(vec![Sub::Single(vec![(4, 16)])]),              // 9 called
        sub(vec![Sub::Reverse(vec![], vec![vec![2]], vec![(3, 17)])]), // 10 ss02
        sub(vec![Sub::Chain(
            vec![],
            vec![vec![18]],
            vec![],
            vec![(0, 7)],
        )]), // 11 calt
    ];
    let features = vec![
        (*b"aalt", vec![5]),
        (*b"calt", vec![6, 11]),
        (*b"ccmp", vec![3]),
        (*b"liga", vec![0]),
        (*b"locl", vec![4]),
        (*b"salt", vec![2]),
        (*b"smcp", vec![1]),
        (*b"ss01", vec![8]),
        (*b"ss02", vec![10]),
        (*b"vert", vec![5]),
    ];
    let common = [0, 1, 2, 3, 5, 6, 7, 8, 9];
    let turkish = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
    SubFace {
        scripts: vec![
            script(b"DFLT", Some(lang(&common)), &[]),
            script(b"latn", Some(lang(&common)), &[(*b"TRK ", lang(&turkish))]),
        ],
        features,
        lookups,
    }
}

fn advances(base: u16, count: u16) -> Vec<u16> {
    (0..count)
        .map(|glyph| if glyph == 0 { 0 } else { base + 10 * glyph })
        .collect()
}

fn latin_gdef() -> layout_faces::Gdef {
    let mut classes: Vec<(u16, u16)> = (1..=21).map(|glyph| (glyph, 1)).collect();
    classes[5] = (6, 3);
    classes[6] = (7, 2);
    classes[19] = (20, 2);
    layout_faces::Gdef::new(&classes)
}

fn latin_gsub_face(gsub: Vec<u8>) -> LayoutFace {
    LayoutFace::new(1000, &advances(LATIN_BASE, 22), &LATIN_CMAP)
        .family("Fixture Sub Latin")
        .table(b"GSUB", gsub)
        .table(b"GDEF", latin_gdef().bytes())
}

fn latin() -> LayoutFace {
    latin_gsub_face(latin_sub().bytes(false))
}

/// The Japanese face: `DFLT` only and no `GDEF`; glyph `g` advances
/// 1000 + 10 g. 1 一, 2 漢, 3 あ, 4 い, 5 、, 6 漢.jp78, 7 あ.hwid,
/// 8 い.hwid, 9 、.vert, 10 あ.vkna.
const JP_BASE: u16 = 1000;
const JP_CMAP: [(u32, u16); 5] = [
    (0x4E00, 1),
    (0x6F22, 2),
    (0x3042, 3),
    (0x3044, 4),
    (0x3001, 5),
];

fn jp_sub() -> SubFace {
    SubFace {
        scripts: vec![script(b"DFLT", Some(lang(&[0, 1, 2, 3])), &[])],
        features: vec![
            (*b"hwid", vec![1]),
            (*b"jp78", vec![0]),
            (*b"vert", vec![2]),
            (*b"vkna", vec![3]),
        ],
        lookups: vec![
            sub(vec![Sub::Single(vec![(2, 6)])]),
            sub(vec![Sub::Single(vec![(3, 7), (4, 8)])]),
            sub(vec![Sub::Single(vec![(5, 9)])]),
            sub(vec![Sub::Single(vec![(3, 10)])]),
        ],
    }
}

fn jp() -> LayoutFace {
    LayoutFace::new(1000, &advances(JP_BASE, 11), &JP_CMAP)
        .family("Fixture Sub Japanese")
        .table(b"GSUB", jp_sub().bytes(false))
}

/// The face without GlyphClassDef: glyph `g` advances 2000 + 10 g.
/// 1 か, 2 U+3099, 3 き, 4 く, 5 the replaced mark, 6 き with the mark,
/// 7 か く, 8 and 9 its parts, 10 to 12 the ligatures of the flag probes.
const PLAIN_BASE: u16 = 2000;
const PLAIN_CMAP: [(u32, u16); 4] = [(0x304B, 1), (0x3099, 2), (0x304D, 3), (0x304F, 4)];

fn plain_sub() -> SubFace {
    let mut skip_marks = sub(vec![Sub::Ligature(vec![(1, vec![(vec![3], 10)])])]);
    skip_marks.flag = IGNORE_MARKS;
    let mut after_parts = sub(vec![Sub::Ligature(vec![(9, vec![(vec![3], 11)])])]);
    after_parts.flag = IGNORE_LIGATURES;
    let mut after_mark = sub(vec![Sub::Ligature(vec![(6, vec![(vec![1], 12)])])]);
    after_mark.flag = IGNORE_LIGATURES;
    SubFace {
        scripts: vec![script(b"DFLT", Some(lang(&[0, 1])), &[])],
        features: vec![(*b"ccmp", vec![0, 1, 2, 3]), (*b"liga", vec![4, 5, 6])],
        lookups: vec![
            sub(vec![Sub::Single(vec![(2, 5)])]),
            sub(vec![Sub::Ligature(vec![(3, vec![(vec![5], 6)])])]),
            sub(vec![Sub::Ligature(vec![(1, vec![(vec![4], 7)])])]),
            sub(vec![Sub::Multiple(vec![(7, vec![8, 9])])]),
            skip_marks,
            after_parts,
            after_mark,
        ],
    }
}

fn plain() -> LayoutFace {
    LayoutFace::new(1000, &advances(PLAIN_BASE, 13), &PLAIN_CMAP)
        .family("Fixture Sub Plain")
        .table(b"GSUB", plain_sub().bytes(false))
}

// ---------------------------------------------------------------------------
// Sources and recipes

const NOTICE: &[u8] = b"Copyright Fixture Authors. MIT permission notice.";

fn metadata(id: &str, bytes: &[u8]) -> FontInfo {
    FontInfo {
        id: id.into(),
        origin: Origin::Catalog,
        family: id.into(),
        style: "Regular".into(),
        version: Some("1.0".into()),
        source: Some("Test fonts".into()),
        path: format!("{id}.ttf").into(),
        face: 0,
        sha256: sha256(bytes),
        license_kind: Some(LicenseKind::Mit),
        license_unconfirmed: false,
        available: true,
        licenses: vec![LicenseDocument {
            path: "LICENSE.txt".into(),
            sha256: sha256(NOTICE),
            role: DocumentRole::License,
        }],
    }
}

fn with_faces<T>(faces: &[(&str, Vec<u8>)], check: impl FnOnce(&[Source<'_>]) -> T) -> T {
    let fonts: Vec<_> = faces
        .iter()
        .map(|(id, bytes)| metadata(id, bytes))
        .collect();
    let documents: Vec<_> = fonts
        .iter()
        .map(|font| {
            [SourceDocument {
                path: &font.licenses[0].path,
                bytes: NOTICE,
            }]
        })
        .collect();
    let sources: Vec<_> = faces
        .iter()
        .zip(&fonts)
        .zip(&documents)
        .map(|(((_, bytes), font), documents)| Source {
            font,
            bytes,
            documents,
            reserved_font_names: None,
        })
        .collect();
    check(&sources)
}

/// Composes and returns the font and `composition.json`.
fn compose_both(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> (Vec<u8>, Vec<u8>) {
    with_faces(faces, |sources| {
        let allocations = allocate(recipe, sources).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let report = export(recipe, sources, &allocations, &out).unwrap();
        (
            std::fs::read(report.font).unwrap(),
            std::fs::read(report.composition).unwrap(),
        )
    })
}

fn compose(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> Vec<u8> {
    compose_both(recipe, faces).0
}

fn compose_error(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> ktav_fonts::Error {
    with_faces(faces, |sources| {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        let error = allocate(recipe, sources)
            .and_then(|allocations| export(recipe, sources, &allocations, &out))
            .unwrap_err();
        assert!(!out.exists());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
        error
    })
}

/// A recipe from the six classes, then extra lines.
fn recipe(six: [&str; 6], tail: &str) -> Recipe {
    let names = [
        "kanji",
        "kana",
        "fullwidth-punctuation",
        "fullwidth-symbols",
        "halfwidth-latin",
        "halfwidth-digits",
    ];
    let mut text = String::from("family = \"Sub Composite\"\n");
    for (name, adjustment) in names.into_iter().zip(six) {
        text.push_str(&format!("{name} = {{ {adjustment} }}\n"));
    }
    text.push_str(tail);
    Recipe::parse(&text).unwrap()
}

const JP_KANJI: &str = "font = \"jp\"";
const JP_KANA: &str = "font = \"jp\", baseline = 10";
const LATIN_SHIFTED: &str = "font = \"latin\", baseline = 10";
const MARK_TAIL: &str = "[[special]]\ncharacters = \"\u{301}\"\nfont = \"latin\"\nbaseline = 10\n";

/// Kanji and punctuation from `jp`, kana from `jp` 10% higher, latin 10%
/// higher.
fn main_recipe() -> Recipe {
    recipe(
        [
            JP_KANJI,
            JP_KANA,
            JP_KANJI,
            JP_KANJI,
            LATIN_SHIFTED,
            LATIN_SHIFTED,
        ],
        MARK_TAIL,
    )
}

fn main_faces() -> Vec<(&'static str, Vec<u8>)> {
    vec![("latin", latin().bytes()), ("jp", jp().bytes())]
}

fn main_output() -> Vec<u8> {
    compose(&main_recipe(), &main_faces())
}

// ---------------------------------------------------------------------------
// Output inspection

fn glyph_count(font: &[u8]) -> u16 {
    FontRef::new(font).unwrap().maxp().unwrap().num_glyphs()
}

/// The output glyphs by (advance, x minimum, y minimum).
fn copies(font: &[u8]) -> BTreeMap<(u16, i16, i16), u16> {
    let font = FontRef::new(font).unwrap();
    let glyf = font.glyf().unwrap();
    let loca = font.loca(None).unwrap();
    let hmtx = font.hmtx().unwrap();
    let mut map = BTreeMap::new();
    for glyph in 1..font.maxp().unwrap().num_glyphs() {
        let id = GlyphId::new(u32::from(glyph));
        let Some(Glyph::Simple(outline)) = loca.get_glyf(id, &glyf).unwrap() else {
            continue;
        };
        let key = (hmtx.advance(id).unwrap(), outline.x_min(), outline.y_min());
        assert!(map.insert(key, glyph).is_none(), "two copies of {key:?}");
    }
    map
}

/// A region of an output: the advance base of its face and whether its
/// glyphs are 10% higher, with vertical copies.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Region {
    base: u16,
    shifted: bool,
}

const LATIN_REGION: Region = Region {
    base: LATIN_BASE,
    shifted: true,
};
const KANJI_REGION: Region = Region {
    base: JP_BASE,
    shifted: false,
};
const KANA_REGION: Region = Region {
    base: JP_BASE,
    shifted: true,
};
const PLAIN_REGION: Region = Region {
    base: PLAIN_BASE,
    shifted: false,
};

/// The output copy of a source glyph in a region and orientation.
fn copy_of(
    copies: &BTreeMap<(u16, i16, i16), u16>,
    region: Region,
    vertical: bool,
    source: u16,
) -> u16 {
    let offset = match (region.shifted, vertical) {
        (false, _) => (0, 0),
        (true, false) => (0, 100),
        (true, true) => (100, 0),
    };
    *copies
        .get(&(region.base + 10 * source, offset.0, offset.1))
        .unwrap_or_else(|| panic!("no copy of {source} in {region:?} vertical {vertical}"))
}

/// The region, orientation and source glyph of an output glyph.
fn source_of(font: &[u8]) -> BTreeMap<u16, (Region, bool, u16)> {
    copies(font)
        .into_iter()
        .filter_map(|((advance, x, y), glyph)| {
            let base = [PLAIN_BASE, JP_BASE, LATIN_BASE]
                .into_iter()
                .find(|base| advance > *base && advance < base + 500)?;
            let (shifted, vertical) = match (x, y) {
                (0, 0) => (false, false),
                (0, 100) => (true, false),
                (100, 0) => (true, true),
                _ => return None,
            };
            Some((
                glyph,
                (Region { base, shifted }, vertical, (advance - base) / 10),
            ))
        })
        .collect()
}

fn covered(table: &CoverageTable<'_>) -> Vec<u16> {
    table.iter().map(|glyph| glyph.to_u32() as u16).collect()
}

/// The glyphs each output lookup refers to, through its extensions.
fn lookup_glyphs(font: &[u8]) -> Vec<BTreeSet<u16>> {
    let font = FontRef::new(font).unwrap();
    let gsub = font.gsub().unwrap();
    gsub.lookup_list()
        .unwrap()
        .lookups()
        .iter()
        .map(|lookup| {
            let lookup = lookup.unwrap();
            let mut glyphs = BTreeSet::new();
            match lookup.subtables().unwrap() {
                SubstitutionSubtables::Single(tables) => {
                    for table in tables.iter() {
                        let SingleSubst::Format2(table) = table.unwrap() else {
                            panic!("single format 2");
                        };
                        glyphs.extend(covered(&table.coverage().unwrap()));
                        glyphs.extend(
                            table
                                .substitute_glyph_ids()
                                .iter()
                                .map(|g| g.get().to_u16()),
                        );
                    }
                }
                SubstitutionSubtables::Multiple(tables) => {
                    for table in tables.iter() {
                        let read_fonts::tables::gsub::MultipleSubst::Format1(table) =
                            table.unwrap()
                        else {
                            panic!("format 1");
                        };
                        glyphs.extend(covered(&table.coverage().unwrap()));
                        for sequence in table.sequences().iter() {
                            glyphs.extend(
                                sequence
                                    .unwrap()
                                    .substitute_glyph_ids()
                                    .iter()
                                    .map(|g| g.get().to_u16()),
                            );
                        }
                    }
                }
                SubstitutionSubtables::Alternate(tables) => {
                    for table in tables.iter() {
                        let read_fonts::tables::gsub::AlternateSubst::Format1(table) =
                            table.unwrap()
                        else {
                            panic!("format 1");
                        };
                        glyphs.extend(covered(&table.coverage().unwrap()));
                        for set in table.alternate_sets().iter() {
                            glyphs.extend(
                                set.unwrap()
                                    .alternate_glyph_ids()
                                    .iter()
                                    .map(|g| g.get().to_u16()),
                            );
                        }
                    }
                }
                SubstitutionSubtables::Ligature(tables) => {
                    for table in tables.iter() {
                        let read_fonts::tables::gsub::LigatureSubst::Format1(table) =
                            table.unwrap()
                        else {
                            panic!("format 1");
                        };
                        glyphs.extend(covered(&table.coverage().unwrap()));
                        for set in table.ligature_sets().iter() {
                            for ligature in set.unwrap().ligatures().iter() {
                                let ligature = ligature.unwrap();
                                glyphs.insert(ligature.ligature_glyph().to_u16());
                                glyphs.extend(
                                    ligature
                                        .component_glyph_ids()
                                        .iter()
                                        .map(|g| g.get().to_u16()),
                                );
                            }
                        }
                    }
                }
                SubstitutionSubtables::ChainContextual(tables) => {
                    for table in tables.iter() {
                        let SubstitutionChainContext::Format3(table) = table.unwrap() else {
                            panic!("chained format 3");
                        };
                        for coverages in [
                            table.backtrack_coverages(),
                            table.input_coverages(),
                            table.lookahead_coverages(),
                        ] {
                            for coverage in coverages.iter() {
                                glyphs.extend(covered(&coverage.unwrap()));
                            }
                        }
                    }
                }
                SubstitutionSubtables::Reverse(tables) => {
                    for table in tables.iter() {
                        let read_fonts::tables::gsub::ReverseChainSingleSubst::Format1(table) =
                            table.unwrap()
                        else {
                            panic!("format 1");
                        };
                        glyphs.extend(covered(&table.coverage().unwrap()));
                        glyphs.extend(
                            table
                                .substitute_glyph_ids()
                                .iter()
                                .map(|g| g.get().to_u16()),
                        );
                        for coverages in [table.backtrack_coverages(), table.lookahead_coverages()]
                        {
                            for coverage in coverages.iter() {
                                glyphs.extend(covered(&coverage.unwrap()));
                            }
                        }
                    }
                }
                _ => panic!("unexpected output lookup type"),
            }
            glyphs
        })
        .collect()
}

/// Every output lookup is an extension lookup.
fn assert_extensions(font: &[u8]) {
    let gsub = table(font, b"GSUB").unwrap();
    let list = usize::from(u16::from_be_bytes([gsub[8], gsub[9]]));
    let count = usize::from(u16::from_be_bytes([gsub[list], gsub[list + 1]]));
    for index in 0..count {
        let at = list + 2 + index * 2;
        let lookup = list + usize::from(u16::from_be_bytes([gsub[at], gsub[at + 1]]));
        assert_eq!(u16::from_be_bytes([gsub[lookup], gsub[lookup + 1]]), 7);
    }
}

/// The features of the output: (script, language) to [(tag, lookups)].
fn features(font: &[u8]) -> BTreeMap<([u8; 4], Option<[u8; 4]>), FeatureList> {
    let font = FontRef::new(font).unwrap();
    let gsub = font.gsub().unwrap();
    let list = gsub.feature_list().unwrap();
    let records = list.feature_records();
    let feature = |index: u16| {
        let record = &records[usize::from(index)];
        let lookups = record
            .feature(list.offset_data())
            .unwrap()
            .lookup_list_indices()
            .iter()
            .map(|index| index.get())
            .collect();
        (record.feature_tag().to_be_bytes(), lookups)
    };
    let scripts = gsub.script_list().unwrap();
    let mut result = BTreeMap::new();
    for record in scripts.script_records() {
        let script = record.script(scripts.offset_data()).unwrap();
        let tag = record.script_tag().to_be_bytes();
        if let Some(default) = script.default_lang_sys() {
            let default = default.unwrap();
            result.insert(
                (tag, None),
                default
                    .feature_indices()
                    .iter()
                    .map(|index| feature(index.get()))
                    .collect(),
            );
        }
        for lang in script.lang_sys_records() {
            let sys = lang.lang_sys(script.offset_data()).unwrap();
            result.insert(
                (tag, Some(lang.lang_sys_tag().to_be_bytes())),
                sys.feature_indices()
                    .iter()
                    .map(|index| feature(index.get()))
                    .collect(),
            );
        }
    }
    result
}

/// The glyph classes of the output `GDEF`.
fn glyph_classes(font: &[u8]) -> BTreeMap<u16, u16> {
    let font = FontRef::new(font).unwrap();
    let gdef = font.gdef().unwrap();
    let classes = gdef.glyph_class_def().unwrap().unwrap();
    (0..font.maxp().unwrap().num_glyphs())
        .map(|glyph| (glyph, classes.get(GlyphId::new(u32::from(glyph))) as u16))
        .filter(|(_, class)| *class != 0)
        .collect()
}

// ---------------------------------------------------------------------------
// Shaping

#[derive(Clone, Copy)]
struct Props<'a> {
    vertical: bool,
    script: Option<&'a [u8; 4]>,
    language: Option<&'a str>,
}

const LATN: Props = Props {
    vertical: false,
    script: Some(b"Latn"),
    language: None,
};

const LATN_TTB: Props = Props {
    vertical: true,
    script: Some(b"Latn"),
    language: None,
};

const HANI: Props = Props {
    vertical: false,
    script: Some(b"Hani"),
    language: None,
};

const HANI_TTB: Props = Props {
    vertical: true,
    script: Some(b"Hani"),
    language: None,
};

fn shape(bytes: &[u8], text: &str, props: Props<'_>, features: &[(&[u8; 4], u32)]) -> Vec<u16> {
    use sofel_font::{Font, HbScale, read::Tag};
    use sofel_shape::{
        Direction, Feature, Language, Scale, Script, SegmentProperties, ShapePlan, UnicodeBuffer,
        shape as sofel,
    };
    let face = Font::new(bytes, 0).unwrap();
    let mut buffer = UnicodeBuffer::new();
    let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
    buffer.push_codepoints(&codepoints, 0, None);
    let segment = SegmentProperties {
        direction: Some(if props.vertical {
            Direction::Ttb
        } else {
            Direction::Ltr
        }),
        script: props.script.map(|tag| Script::from_iso15924(tag).unwrap()),
        language: props
            .language
            .map(|tag| Language::new(tag.as_bytes()).unwrap()),
    };
    let resolved = segment.guess(&buffer, None);
    let features: Vec<Feature> = features
        .iter()
        .map(|(tag, value)| Feature::new(Tag(**tag), *value))
        .collect();
    let plan = ShapePlan::new(face.default_instance(), resolved, &features);
    let scale = Scale::new(HbScale::unscaled(&face), 0, 0);
    let result = sofel(face.default_instance(), &scale, &plan, buffer);
    result
        .glyph_infos()
        .iter()
        .map(|info| info.glyph as u16)
        .collect()
}

/// Shapes `text` with the output and the source face, and checks that the
/// output glyphs are the copies of the source glyphs.
fn assert_shapes_like_source(
    output: &[u8],
    source: &[u8],
    region: Region,
    text: &str,
    props: Props<'_>,
    features: &[(&[u8; 4], u32)],
) -> Vec<u16> {
    let copies = copies(output);
    let expected: Vec<u16> = shape(source, text, props, features)
        .into_iter()
        .map(|glyph| copy_of(&copies, region, props.vertical && region.shifted, glyph))
        .collect();
    let shaped = shape(output, text, props, features);
    assert_eq!(
        shaped,
        expected,
        "{text:?} vertical {} features {:?}",
        props.vertical,
        features
            .iter()
            .map(|(tag, value)| (String::from_utf8_lossy(&tag[..]).into_owned(), *value))
            .collect::<Vec<_>>()
    );
    shaped
}

// ---------------------------------------------------------------------------
// I1, I2, I4

#[test]
fn adr0035_i1_gsub_refers_to_existing_glyphs() {
    let font = main_output();
    let count = glyph_count(&font);
    let all = lookup_glyphs(&font);
    assert!(!all.is_empty());
    assert!(all.iter().flatten().all(|glyph| *glyph < count));
    assert_extensions(&font);
    // The output GDEF covers only existing glyphs too.
    assert!(glyph_classes(&font).keys().all(|glyph| *glyph < count));
}

#[test]
fn adr0035_i2_each_lookup_stays_in_one_region() {
    let font = main_output();
    let sources = source_of(&font);
    for (index, glyphs) in lookup_glyphs(&font).iter().enumerate() {
        let regions: BTreeSet<Region> = glyphs
            .iter()
            .map(|glyph| sources.get(glyph).expect("a glyph of a region").0)
            .collect();
        assert!(regions.len() <= 1, "lookup {index}: {regions:?}");
    }
}

#[test]
fn adr0035_i4_copies_are_the_closure_of_each_region() {
    let font = main_output();
    let mut found: BTreeMap<Region, BTreeSet<u16>> = BTreeMap::new();
    let mut vertical: BTreeMap<Region, BTreeSet<u16>> = BTreeMap::new();
    for (region, is_vertical, source) in source_of(&font).into_values() {
        found.entry(region).or_default().insert(source);
        if is_vertical {
            vertical.entry(region).or_default().insert(source);
        }
    }
    let latin = latin_sub().closure(&[1, 2, 3, 4, 5, 6, 21]);
    let kanji = jp_sub().closure(&[1, 2, 5]);
    let kana = jp_sub().closure(&[3, 4]);
    // The ligature of f and the glyph without a character is left out.
    assert!(!latin.contains(&19) && !latin.contains(&20) && !latin.contains(&18));
    // The alternates of d are in.
    assert!(latin.contains(&9) && latin.contains(&10));
    assert_eq!(found[&LATIN_REGION], latin);
    assert_eq!(found[&KANJI_REGION], kanji);
    assert_eq!(found[&KANA_REGION], kana);
    // Regions 10% higher get a vertical copy of every glyph; others one copy.
    assert_eq!(vertical[&LATIN_REGION], latin);
    assert_eq!(vertical[&KANA_REGION], kana);
    assert!(!vertical.contains_key(&KANJI_REGION));
}

#[test]
fn adr0035_i1_i4_drops_rules_outside_the_glyph_set() {
    let font = main_output();
    let sources = source_of(&font);
    let copies = copies(&font);
    // Lookup 11 of the latin face only has a context of glyph 18; the
    // ligature of f and 19 is left out of lookup 0.
    let latin: Vec<BTreeSet<u16>> = lookup_glyphs(&font)
        .into_iter()
        .filter(|glyphs| {
            glyphs.iter().all(|glyph| {
                sources
                    .get(glyph)
                    .is_some_and(|(r, _, _)| *r == LATIN_REGION)
            })
        })
        .collect();
    assert!(latin.iter().any(BTreeSet::is_empty));
    let f = copy_of(&copies, LATIN_REGION, false, 1);
    let ligature = copy_of(&copies, LATIN_REGION, false, 7);
    assert!(
        latin
            .iter()
            .any(|glyphs| glyphs.contains(&f) && glyphs.contains(&ligature))
    );
}

// ---------------------------------------------------------------------------
// I3

#[test]
fn adr0035_i3_kanji_take_the_old_forms_of_jp78() {
    let font = main_output();
    let source = jp().bytes();
    let shaped =
        assert_shapes_like_source(&font, &source, KANJI_REGION, "一漢", HANI, &[(b"jp78", 1)]);
    assert_eq!(shaped[1], copy_of(&copies(&font), KANJI_REGION, false, 6));
    assert_shapes_like_source(&font, &source, KANJI_REGION, "一漢、", HANI, &[]);
    assert_shapes_like_source(&font, &source, KANJI_REGION, "漢、", HANI_TTB, &[]);
    assert_shapes_like_source(
        &font,
        &source,
        KANJI_REGION,
        "漢、",
        HANI_TTB,
        &[(b"jp78", 1)],
    );
}

#[test]
fn adr0035_i3_halfwidth_kana_get_vertical_copies() {
    let font = main_output();
    let source = jp().bytes();
    let shaped = assert_shapes_like_source(
        &font,
        &source,
        KANA_REGION,
        "あい",
        HANI_TTB,
        &[(b"hwid", 1)],
    );
    let copies = copies(&font);
    assert_eq!(
        shaped,
        vec![
            copy_of(&copies, KANA_REGION, true, 7),
            copy_of(&copies, KANA_REGION, true, 8)
        ]
    );
    for (props, features) in [
        (HANI, &[][..]),
        (HANI, &[(b"hwid", 1)][..]),
        (HANI_TTB, &[][..]),
        (HANI_TTB, &[(b"vkna", 1)][..]),
        (HANI, &[(b"vkna", 1)][..]),
    ] {
        assert_shapes_like_source(&font, &source, KANA_REGION, "あい", props, features);
    }
}

#[test]
fn adr0035_i3_a_lookup_shared_by_vert_and_aalt_keeps_each_orientation() {
    let font = main_output();
    let source = latin().bytes();
    let copies = copies(&font);
    let horizontal =
        assert_shapes_like_source(&font, &source, LATIN_REGION, "b", LATN, &[(b"aalt", 1)]);
    assert_eq!(horizontal, vec![copy_of(&copies, LATIN_REGION, false, 14)]);
    let vertical = assert_shapes_like_source(&font, &source, LATIN_REGION, "b", LATN_TTB, &[]);
    assert_eq!(vertical, vec![copy_of(&copies, LATIN_REGION, true, 14)]);
}

#[test]
fn adr0035_i3_every_feature_of_one_region_shapes_like_the_face() {
    let font = main_output();
    let source = latin().bytes();
    let feature_sets: [&[(&[u8; 4], u32)]; 9] = [
        &[],
        &[(b"liga", 0)],
        &[(b"smcp", 1)],
        &[(b"salt", 1)],
        &[(b"aalt", 1)],
        &[(b"ss01", 1)],
        &[(b"ss02", 1)],
        &[(b"calt", 0)],
        &[(b"ccmp", 0)],
    ];
    for text in [
        "fi",
        "ab",
        "bc",
        "abc",
        "ai",
        "d",
        "fa\u{301}i",
        "f\u{301}i",
    ] {
        for features in feature_sets {
            for props in [LATN, LATN_TTB] {
                assert_shapes_like_source(&font, &source, LATIN_REGION, text, props, features);
            }
        }
    }
    // f and i in one region form the ligature, as in the face.
    let shaped = assert_shapes_like_source(&font, &source, LATIN_REGION, "fi", LATN, &[]);
    assert_eq!(
        shaped,
        vec![copy_of(&copies(&font), LATIN_REGION, false, 7)]
    );
}

#[test]
fn adr0035_i3_language_systems_select_like_each_face() {
    let font = main_output();
    let latin_source = latin().bytes();
    let jp_source = jp().bytes();
    let turkish = Props {
        vertical: false,
        script: Some(b"Latn"),
        language: Some("tr"),
    };
    let copies = copies(&font);
    let shaped = assert_shapes_like_source(&font, &latin_source, LATIN_REGION, "a", turkish, &[]);
    assert_eq!(shaped, vec![copy_of(&copies, LATIN_REGION, false, 13)]);
    assert_shapes_like_source(&font, &latin_source, LATIN_REGION, "a", LATN, &[]);
    // The face with only DFLT keeps its features under latn.
    for props in [turkish, LATN] {
        assert_shapes_like_source(
            &font,
            &jp_source,
            KANJI_REGION,
            "漢",
            props,
            &[(b"jp78", 1)],
        );
        assert_shapes_like_source(&font, &jp_source, KANA_REGION, "あ", props, &[(b"hwid", 1)]);
    }
    // Every language system has the vertical forms of every region.
    for ((script, language), list) in features(&font) {
        let tags: BTreeSet<[u8; 4]> = list.iter().map(|(tag, _)| *tag).collect();
        assert!(
            tags.contains(b"vert") && tags.contains(b"vrt2"),
            "{script:?} {language:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// I2, I5

#[test]
fn adr0035_i2_i5_no_ligature_between_regions() {
    let split = recipe(
        [
            JP_KANJI,
            JP_KANA,
            JP_KANJI,
            JP_KANJI,
            LATIN_SHIFTED,
            LATIN_SHIFTED,
        ],
        &format!("{MARK_TAIL}[[special]]\ncharacters = \"i\"\nfont = \"latin\"\nbaseline = 5\n"),
    );
    let font = compose(&split, &main_faces());
    let shaped = shape(&font, "fi", LATN, &[]);
    assert_eq!(shaped.len(), 2);
    let sources = source_of(&font);
    assert_eq!(sources[&shaped[0]].2, 1);
    assert_eq!(shaped[1], {
        let font = FontRef::new(&font).unwrap();
        font.cmap()
            .unwrap()
            .map_codepoint('i' as u32)
            .unwrap()
            .to_u32() as u16
    });
    let parts: Vec<u16> = ["f", "i"]
        .iter()
        .flat_map(|run| shape(&font, run, LATN, &[]))
        .collect();
    assert_eq!(shaped, parts);
}

#[test]
fn adr0035_i5_mixed_runs_shape_like_separate_runs() {
    let font = main_output();
    for (props, runs, features) in [
        (LATN, vec!["ab", "一", "fi", "あい", "c", "漢"], &[][..]),
        (
            LATN,
            vec!["d", "漢", "ai"],
            &[(b"jp78", 1), (b"salt", 1)][..],
        ),
        (HANI, vec!["あい", "ab", "、", "い"], &[(b"hwid", 1)][..]),
        (HANI_TTB, vec!["一", "あい", "、", "ab", "あ"], &[][..]),
        (HANI_TTB, vec!["漢", "あい", "bc"], &[(b"vkna", 1)][..]),
    ] {
        let whole = shape(&font, &runs.concat(), props, features);
        let parts: Vec<u16> = runs
            .iter()
            .flat_map(|run| shape(&font, run, props, features))
            .collect();
        assert_eq!(whole, parts, "{runs:?}");
    }
}

// ---------------------------------------------------------------------------
// I2 with the lookups of ADR 0031

/// An emoji face: 1 `0`, 2 U+20E3, 3 U+1F600, 4 the keycap ligature.
fn keycap_emoji() -> LayoutFace {
    let gsub = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"ccmp", vec![0])],
        &[to_lookup(&sub(vec![Sub::Ligature(vec![(
            1,
            vec![(vec![2], 4)],
        )])]))],
        false,
    );
    LayoutFace::new(
        1000,
        &advances(4000, 5),
        &[(0x30, 1), (0x20E3, 2), (0x1F600, 3)],
    )
    .family("Fixture Sub Emoji")
    .table(b"GSUB", gsub)
}

fn keycap_recipe() -> Recipe {
    let latin = "font = \"latin\"";
    recipe(
        [
            latin,
            latin,
            latin,
            latin,
            latin,
            "font = \"digits\", baseline = 10",
        ],
        "emoji = { font = \"emoji\" }\n[[special]]\ncharacters = \"\u{301}\"\nfont = \"latin\"\n",
    )
}

#[test]
fn adr0035_i2_keycaps_reach_the_emoji_glyph_in_vertical_text() {
    let digits = LayoutFace::new(1000, &advances(3000, 2), &[(0x30, 1)]).family("Fixture Digits");
    let faces = vec![
        ("latin", latin().bytes()),
        ("digits", digits.bytes()),
        ("emoji", keycap_emoji().bytes()),
    ];
    let font = compose(&keycap_recipe(), &faces);
    let keycap = copies(&font)
        .into_iter()
        .find(|((advance, _, _), _)| *advance == 4040)
        .map(|(_, glyph)| glyph)
        .expect("the keycap ligature");
    for props in [
        Props {
            vertical: true,
            script: None,
            language: None,
        },
        Props {
            vertical: false,
            script: None,
            language: None,
        },
    ] {
        assert_eq!(shape(&font, "0\u{20E3}", props, &[]), vec![keycap]);
    }
    // The digit alone stays in its region, and vertical text uses its
    // vertical copy.
    let digit = shape(
        &font,
        "0",
        Props {
            vertical: true,
            script: None,
            language: None,
        },
        &[],
    );
    let copies = copies(&font);
    assert_eq!(digit, vec![copies[&(3010, 100, 0)]]);
    // Only the two lookups of ADR 0031 span regions.
    let regions = |glyph: &u16| -> u16 {
        copies
            .iter()
            .find(|(_, output)| *output == glyph)
            .map(|((advance, _, _), _)| advance / 1000)
            .unwrap()
    };
    let all = lookup_glyphs(&font);
    for (index, glyphs) in all.iter().enumerate().skip(2) {
        let touched: BTreeSet<u16> = glyphs.iter().map(regions).collect();
        assert!(touched.len() <= 1, "lookup {index}: {touched:?}");
    }
    let made: BTreeSet<u16> = all[0].iter().map(regions).collect();
    assert_eq!(made, BTreeSet::from([3, 4]));
    // ccmp lists the made chained lookup first.
    for list in features(&font).values() {
        let ccmp = list.iter().find(|(tag, _)| tag == b"ccmp").unwrap();
        assert_eq!(ccmp.1[0], 0);
    }
}

// ---------------------------------------------------------------------------
// I7

fn plain_recipe() -> Recipe {
    let latin = "font = \"latin\"";
    recipe(
        [latin, "font = \"plain\"", latin, latin, latin, latin],
        "[[special]]\ncharacters = \"\u{301}\"\nfont = \"latin\"\n\
         [[special]]\ncharacters = \"\u{3099}\"\nfont = \"plain\"\n",
    )
}

#[test]
fn adr0035_i7_synthesized_classes_follow_the_shaper() {
    let faces = vec![("latin", latin().bytes()), ("plain", plain().bytes())];
    let font = compose(&plain_recipe(), &faces);
    let source = plain().bytes();
    let kana = Props {
        vertical: false,
        script: Some(b"Kana"),
        language: None,
    };
    // Each text forms a ligature whose lookup flag skips by class.
    for (text, expected) in [
        ("か\u{3099}き", &[10, 5][..]),
        ("かくき", &[8, 11][..]),
        ("き\u{3099}か", &[12][..]),
    ] {
        let shaped = assert_shapes_like_source(&font, &source, PLAIN_REGION, text, kana, &[]);
        let copies = copies(&font);
        let expected: Vec<u16> = expected
            .iter()
            .map(|glyph| copy_of(&copies, PLAIN_REGION, false, *glyph))
            .collect();
        assert_eq!(shaped, expected, "{text}");
    }
    let copies = copies(&font);
    let classes = glyph_classes(&font);
    for (glyph, class) in [
        (1, 1),
        (2, 3),
        (3, 1),
        (4, 1),
        (5, 3),
        (6, 1),
        (7, 2),
        (8, 1),
        (9, 1),
        (10, 2),
        (11, 2),
        (12, 2),
    ] {
        assert_eq!(
            classes.get(&copy_of(&copies, PLAIN_REGION, false, glyph)),
            Some(&class),
            "glyph {glyph}"
        );
    }
    // The face with GlyphClassDef keeps its classes.
    let latin_copies = |glyph: u16| {
        copies
            .iter()
            .find(|((advance, _, _), _)| *advance == LATIN_BASE + 10 * glyph)
            .map(|(_, output)| *output)
            .unwrap()
    };
    assert_eq!(classes.get(&latin_copies(7)), Some(&2));
    assert_eq!(classes.get(&latin_copies(6)), Some(&3));
    assert_eq!(classes.get(&latin_copies(11)), Some(&1));
}

// ---------------------------------------------------------------------------
// ADR 0036 I6, I7

/// The allocations of a composition: each character and its class.
fn allocations(recipe: &Recipe, faces: &[(&str, Vec<u8>)]) -> Vec<String> {
    with_faces(faces, |sources| {
        allocate(recipe, sources)
            .unwrap()
            .iter()
            .map(|allocation| format!("{:?} {:?}", allocation.character, allocation.class))
            .collect()
    })
}

const COLOR_TABLES: [&[u8; 4]; 6] = [b"COLR", b"CPAL", b"CBDT", b"CBLC", b"sbix", b"SVG "];

/// The output has no color glyph tables, and `composition.json` has no
/// `color` (ADR 0036 I7).
fn assert_no_color(font: &[u8], composition: &serde_json::Value) {
    for tag in COLOR_TABLES {
        assert!(
            table(font, tag).is_none(),
            "{}",
            String::from_utf8_lossy(tag)
        );
    }
    assert!(composition.get("color").is_none(), "{composition}");
}

/// The compositions of ADR 0035 I6: the allocations stay as before
/// ADR 0036, and the outputs have no emoji or color records.
#[test]
fn adr0036_i6_i7_allocations_stay_without_emoji_or_color_records() {
    // ADR 0034's faces: GPOS, GDEF, BASE and a single vert.
    let text = "family = \"Layout Composite\"\n\
         kanji = { font = \"jp\", size = 90 }\n\
         kana = { font = \"jp\", size = 95, scale-from-center = true }\n\
         fullwidth-punctuation = { font = \"jp\", size = 90 }\n\
         fullwidth-symbols = { font = \"jp\", size = 90 }\n\
         halfwidth-latin = { font = \"latin\", size = 90, baseline = -10 }\n\
         halfwidth-digits = { font = \"latin\", size = 90, baseline = -10 }\n\
         [[special]]\ncharacters = \"\u{301}\u{308}\"\nfont = \"latin\"\nsize = 90\nbaseline = -10\n";
    let layout_recipe = Recipe::parse(text).unwrap();
    let layout_faces = [
        ("latin", latin_face().bytes()),
        ("jp", japanese_face().bytes()),
    ];
    assert_eq!(
        allocations(&layout_recipe, &layout_faces),
        I6_LAYOUT_ALLOCATIONS
    );
    let (font, composition) = compose_both(&layout_recipe, &layout_faces);
    let composition: serde_json::Value = serde_json::from_slice(&composition).unwrap();
    assert!(composition.get("emoji_unicode_version").is_none());
    assert_no_color(&font, &composition);
    // An emoji face with ccmp, and text faces with vert and vrt2 only.
    let vertical = layout(
        &[script(b"DFLT", Some(lang(&[0, 1])), &[])],
        &[(*b"vert", vec![0]), (*b"vrt2", vec![0])],
        &[to_lookup(&sub(vec![Sub::Single(vec![(5, 9)])]))],
        false,
    );
    let jp_vertical = LayoutFace::new(1000, &advances(JP_BASE, 11), &JP_CMAP)
        .family("Fixture Sub Japanese")
        .table(b"GSUB", vertical);
    let digits = LayoutFace::new(1000, &advances(3000, 2), &[(0x30, 1)]).family("Fixture Digits");
    let jp = "font = \"jp\"";
    let emoji_recipe = recipe(
        [
            jp,
            "font = \"jp\", baseline = 10",
            jp,
            jp,
            jp,
            "font = \"digits\", baseline = 10",
        ],
        "emoji = { font = \"emoji\" }\n",
    );
    let emoji_faces = [
        ("jp", jp_vertical.bytes()),
        ("digits", digits.bytes()),
        ("emoji", keycap_emoji().bytes()),
    ];
    assert_eq!(
        allocations(&emoji_recipe, &emoji_faces),
        I6_EMOJI_ALLOCATIONS
    );
    let (font, composition) = compose_both(&emoji_recipe, &emoji_faces);
    assert_no_color(&font, &serde_json::from_slice(&composition).unwrap());
}

// Recorded from the composer before ADR 0036 (commit 029a6de).
const I6_LAYOUT_ALLOCATIONS: [&str; 12] = [
    "'A' HalfwidthLatin",
    "'T' HalfwidthLatin",
    "'V' HalfwidthLatin",
    "'o' HalfwidthLatin",
    "'x' HalfwidthLatin",
    "'\\u{301}' Kanji",
    "'\\u{308}' Kanji",
    "'、' FullwidthPunctuation",
    "'あ' Kana",
    "'い' Kana",
    "'\\u{3099}' Kanji",
    "'一' Kanji",
];
const I6_EMOJI_ALLOCATIONS: [&str; 8] = [
    "'0' HalfwidthDigits",
    "'\\u{20e3}' Emoji",
    "'、' FullwidthPunctuation",
    "'あ' Kana",
    "'い' Kana",
    "'一' Kanji",
    "'漢' Kanji",
    "'😀' Emoji",
];

// ---------------------------------------------------------------------------
// ADR 0036 I1 to I5, I8

/// A face with `vert` only, in `DFLT` and `latn`: glyph `g` advances
/// 1000 + 10 g. 1 一, 2 あ, 3 、, 4 、.vert, 5 あ.vert.
const VJ_CMAP: [(u32, u16); 3] = [(0x4E00, 1), (0x3042, 2), (0x3001, 3)];

fn vj() -> LayoutFace {
    let gsub = layout(
        &[
            script(b"DFLT", Some(lang(&[0])), &[]),
            script(b"latn", Some(lang(&[0])), &[]),
        ],
        &[(*b"vert", vec![0])],
        &[to_lookup(&sub(vec![Sub::Single(vec![(2, 5), (3, 4)])]))],
        false,
    );
    LayoutFace::new(1000, &advances(JP_BASE, 6), &VJ_CMAP)
        .family("Fixture Vertical Japanese")
        .table(b"GSUB", gsub)
}

/// The same glyphs without `GSUB`.
fn bare() -> LayoutFace {
    vj().family("Fixture Bare Japanese").without(b"GSUB")
}

const VJ: &str = "font = \"vj\"";
const VJ_SHIFTED: &str = "font = \"vj\", baseline = 10";

/// Kanji and punctuation as they are, kana 10% higher.
fn vj_recipe() -> Recipe {
    recipe([VJ, VJ_SHIFTED, VJ, VJ, VJ, VJ], "")
}

/// No region moves its baseline or scales from the center. The size keeps
/// the composition from passing the face through whole.
fn vj_flat_recipe() -> Recipe {
    recipe(["font = \"vj\", size = 90"; 6], "")
}

/// The rules of the single substitution of an output lookup.
fn single_rules(font: &[u8], index: u16) -> BTreeMap<u16, u16> {
    let font = FontRef::new(font).unwrap();
    let lookup = font
        .gsub()
        .unwrap()
        .lookup_list()
        .unwrap()
        .lookups()
        .get(usize::from(index))
        .unwrap();
    let SubstitutionSubtables::Single(tables) = lookup.subtables().unwrap() else {
        panic!("lookup {index} is not a single substitution");
    };
    let mut rules = BTreeMap::new();
    for table in tables.iter() {
        let SingleSubst::Format2(table) = table.unwrap() else {
            panic!("single format 2");
        };
        for (from, to) in covered(&table.coverage().unwrap())
            .into_iter()
            .zip(table.substitute_glyph_ids())
        {
            rules.insert(from, to.get().to_u16());
        }
    }
    rules
}

fn tags(font: &[u8]) -> BTreeSet<[u8; 4]> {
    layout_faces::unpack(font)
        .into_iter()
        .map(|(tag, _)| tag)
        .collect()
}

#[test]
fn adr0036_i1_vertical_only_faces_keep_their_scripts() {
    let font = compose(&vj_recipe(), &[("vj", vj().bytes())]);
    let all = features(&font);
    let scripts: BTreeSet<[u8; 4]> = all.keys().map(|(script, _)| *script).collect();
    assert_eq!(scripts, BTreeSet::from([*b"DFLT", *b"latn"]));
    for (system, list) in &all {
        for tag in [b"vert", b"vrt2"] {
            assert!(
                list.iter().any(|(feature, _)| feature == tag),
                "{system:?} {}",
                String::from_utf8_lossy(tag)
            );
        }
    }
}

#[test]
fn adr0036_i1_i4_faces_without_gsub_get_orientation_lookups() {
    let font = compose(&vj_recipe(), &[("vj", bare().bytes())]);
    let all = features(&font);
    assert_eq!(
        all.keys().copied().collect::<Vec<_>>(),
        vec![(*b"DFLT", None)]
    );
    let list = &all[&(*b"DFLT", None)];
    let lookups_of = |tag: &[u8; 4]| -> Vec<u16> {
        list.iter()
            .find(|(feature, _)| feature == tag)
            .map(|(_, lookups)| lookups.clone())
            .unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(tag)))
    };
    assert_eq!(lookups_of(b"vert"), lookups_of(b"vrt2"));
    let lookups = lookups_of(b"vert");
    assert_eq!(lookups.len(), 1);
    let copies = copies(&font);
    assert_eq!(
        single_rules(&font, lookups[0]),
        BTreeMap::from([(
            copy_of(&copies, KANA_REGION, false, 2),
            copy_of(&copies, KANA_REGION, true, 2)
        )])
    );
}

#[test]
fn adr0036_i4_no_gsub_without_lookups() {
    let font = compose(&vj_flat_recipe(), &[("vj", bare().bytes())]);
    assert!(table(&font, b"GSUB").is_none());
    assert!(table(&font, b"GDEF").is_none());
}

#[test]
fn adr0036_i3_i4_gdef_alone_makes_no_gsub_or_gdef() {
    let face = bare().table(
        b"GDEF",
        layout_faces::Gdef::new(&[(1, 1), (2, 1), (3, 1)]).bytes(),
    );
    let font = compose(&vj_flat_recipe(), &[("vj", face.bytes())]);
    assert!(table(&font, b"GSUB").is_none());
    assert!(table(&font, b"GDEF").is_none());
    assert!(table(&font, b"GPOS").is_none());
}

#[test]
fn adr0036_i3_gpos_without_gdef_makes_no_gdef() {
    let face = japanese_face().without(b"GDEF").without(b"BASE");
    let font = compose(&vj_recipe(), &[("vj", face.bytes())]);
    assert!(table(&font, b"GPOS").is_some());
    assert!(table(&font, b"GSUB").is_some());
    assert!(table(&font, b"GDEF").is_none());
}

#[test]
fn adr0036_i5_vertical_only_faces_shape_like_the_source() {
    let font = compose(&vj_recipe(), &[("vj", vj().bytes())]);
    let source = vj().bytes();
    let vert = [(b"vert", 1)];
    // Baseline 0%: kanji and punctuation.
    let shaped = assert_shapes_like_source(&font, &source, KANJI_REGION, "一、", HANI_TTB, &vert);
    let copies = copies(&font);
    assert_eq!(shaped[1], copy_of(&copies, KANJI_REGION, false, 4));
    // Baseline 10%: kana, with vertical copies.
    let shaped = assert_shapes_like_source(&font, &source, KANA_REGION, "あ", HANI_TTB, &vert);
    assert_eq!(shaped, vec![copy_of(&copies, KANA_REGION, true, 5)]);
}

#[test]
fn adr0036_i8_no_base_or_gpos_without_them_in_the_sources() {
    for face in [vj(), bare()] {
        let font = compose(&vj_recipe(), &[("vj", face.bytes())]);
        let tags = tags(&font);
        assert!(!tags.contains(b"BASE"), "{tags:?}");
        assert!(!tags.contains(b"GPOS"), "{tags:?}");
    }
}

// ---------------------------------------------------------------------------
// ADR 0036 refusals

#[test]
fn adr0036_stops_on_a_gdef_with_a_variation_store_without_gpos() {
    let mut gdef = layout_faces::Gdef::new(&[(1, 1), (2, 1), (3, 1)]);
    gdef.store = true;
    let face = vj().table(b"GDEF", gdef.bytes());
    assert_refused(
        &vj_recipe(),
        &[("vj", face.bytes())],
        &["vj", "ItemVariationStore"],
    );
}

#[test]
fn adr0036_stops_on_a_lookup_outside_vert_it_cannot_carry() {
    let format3 = Obj::new().u16(3).bytes(&words(&[0, 0, 0]));
    let gsub = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"vert", vec![0])],
        &[
            to_lookup(&sub(vec![Sub::Single(vec![(2, 5), (3, 4)])])),
            lookup(1, vec![format3]),
        ],
        false,
    );
    let face = vj().table(b"GSUB", gsub);
    assert_refused(&vj_recipe(), &[("vj", face.bytes())], &["vj"]);
}

#[test]
fn adr0036_stops_on_an_unreadable_gsub() {
    let face = vj().table(b"GSUB", words(&[1, 0, 0xFFF0]));
    assert_refused(&vj_recipe(), &[("vj", face.bytes())], &["vj"]);
}

// ---------------------------------------------------------------------------
// Refusals

fn assert_refused(recipe: &Recipe, faces: &[(&str, Vec<u8>)], needles: &[&str]) {
    let error = compose_error(recipe, faces);
    assert_eq!(
        error.code, "unsupported_composite_font",
        "{}",
        error.message
    );
    for needle in needles {
        assert!(
            error.message.contains(needle),
            "{needle:?} not in {:?}",
            error.message
        );
    }
}

#[test]
fn adr0035_stops_on_more_than_65535_glyphs() {
    // Glyph 1 has 32,998 alternates; the latin region 10% higher needs
    // two copies of each.
    let count = 33_000u16;
    let gsub = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"salt", vec![0])],
        &[to_lookup(&sub(vec![Sub::Alternate(vec![(
            1,
            (2..count).collect(),
        )])]))],
        false,
    );
    let face = LayoutFace::new(1000, &vec![500; usize::from(count)], &[(0x61, 1)])
        .family("Fixture Large")
        .table(b"GSUB", gsub);
    let large = "font = \"large\", baseline = 10";
    let recipe = recipe([large, large, large, large, large, large], "");
    assert_refused(&recipe, &[("large", face.bytes())], &["65999", "65535"]);
}

#[test]
fn adr0035_stops_on_gsub_feature_variations() {
    let faces = vec![
        ("latin", latin_gsub_face(latin_sub().bytes(true)).bytes()),
        ("jp", jp().bytes()),
    ];
    assert_refused(&main_recipe(), &faces, &["FeatureVariations"]);
}

#[test]
fn adr0035_stops_on_lookup_types_it_cannot_carry() {
    let mut source = latin_sub();
    let gsub = {
        let mut lookups: Vec<Lookup> = source.lookups.iter().map(to_lookup).collect();
        lookups.push(lookup(9, vec![Obj::new().u16(1).u16(0)]));
        source.features.push((*b"ss03", vec![12]));
        source.scripts[0]
            .default
            .as_mut()
            .unwrap()
            .features
            .push(10);
        layout(&source.scripts, &source.features, &lookups, false)
    };
    let faces = vec![
        ("latin", latin_gsub_face(gsub).bytes()),
        ("jp", jp().bytes()),
    ];
    assert_refused(&main_recipe(), &faces, &["lookup type 9"]);
}

#[test]
fn adr0035_stops_on_an_emoji_face_with_liga() {
    let gsub = layout(
        &[script(b"DFLT", Some(lang(&[0])), &[])],
        &[(*b"liga", vec![0])],
        &[to_lookup(&sub(vec![Sub::Ligature(vec![(
            1,
            vec![(vec![2], 4)],
        )])]))],
        false,
    );
    let emoji = keycap_emoji().table(b"GSUB", gsub);
    let digits = LayoutFace::new(1000, &advances(3000, 2), &[(0x30, 1)]).family("Fixture Digits");
    let faces = vec![
        ("latin", latin().bytes()),
        ("digits", digits.bytes()),
        ("emoji", emoji.bytes()),
    ];
    assert_refused(&keycap_recipe(), &faces, &["liga"]);
}

// ---------------------------------------------------------------------------
// A1

#[test]
fn adr0035_a1_api_writes_gsub_with_every_feature() {
    let font = main_output();
    let tags: BTreeSet<[u8; 4]> = features(&font)
        .into_values()
        .flatten()
        .map(|(tag, _)| tag)
        .collect();
    for tag in [
        b"aalt", b"calt", b"ccmp", b"hwid", b"jp78", b"liga", b"locl", b"salt", b"smcp", b"ss01",
        b"ss02", b"vert", b"vkna", b"vrt2",
    ] {
        assert!(tags.contains(tag), "{}", String::from_utf8_lossy(tag));
    }
    // locl stays in the Turkish language system only.
    let all = features(&font);
    assert!(
        all[&(*b"latn", Some(*b"TRK "))]
            .iter()
            .any(|(tag, _)| tag == b"locl")
    );
    assert!(!all[&(*b"latn", None)].iter().any(|(tag, _)| tag == b"locl"));
    assert!(!all[&(*b"DFLT", None)].iter().any(|(tag, _)| tag == b"locl"));
    assert!(table(&font, b"GDEF").is_some());
    assert!(table(&font, b"GPOS").is_none());
}
