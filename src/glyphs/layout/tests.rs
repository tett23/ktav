//! ADR 0086: fonts built from small manifests, shaped and read back.

use super::*;
use crate::font_data::{Face, sofel};
use crate::glyphs::variation::Space;
use crate::glyphs::{Manifest, build};
use crate::probe::{ShapeRequest, Target, shape, validate};
use sofel::jstf::{JstfModKind, JstfSide};
use std::fs;
use std::path::Path;

/// The glyphs of the tests in the order of their ids from 1. Every glyph
/// has the box [100, 80, 400, 680] but `tall`, whose box is
/// [100, -120, 400, 880]. The advance is 500, and 0 for the marks.
const GLYPHS: [(&str, &str); 18] = [
    ("a", "U+0061"),
    ("b", "U+0062"),
    ("c", "U+0063"),
    ("d", "U+0064"),
    ("f", "U+0066"),
    ("i", "U+0069"),
    ("ffi", "U+FB03"),
    ("a.sc", ""),
    ("b.sc", ""),
    ("a.alt1", ""),
    ("a.alt2", ""),
    ("f_i", ""),
    ("f_f_i", ""),
    ("tall", ""),
    ("grave", "U+0300"),
    ("acute", "U+0301"),
    ("below", "U+0323"),
    ("x", "U+0078"),
];

const FONT: &str = "[font]\nfamily = \"Test\"\nversion = \"1.000\"\n";

/// A sample, and the SHA-256 of its font and of its record.
const SAMPLES: [(&str, &str, &str); 5] = [
    (
        "color",
        "d77f3035af45746acb60baa1190decdbb0207d21ff2518b68899d7a26440026c",
        "15fedf2a460879600497d406e739b3aec6a982ebce93bc1877ea3a0b09726ad3",
    ),
    (
        "cursive",
        "91bd266290918ac9b3c8732a7e8f6e0e6bc27631ee10d5301e47f4913e73dc73",
        "78aa92595ce8f62898b0778dd147a286b2a9af0194bbe72d3dbe6f7fe62dc73e",
    ),
    (
        "gaiji",
        "daa27f78040ef0aa125709f56d9c54d2b439c1308be2fb2295a25837f60c81ae",
        "93a27c888731ca59ec5f725c97d146c92b16e7a2c7b80e4a28e7f817d50e8769",
    ),
    (
        "kotoba",
        "8f8cf2576d64878dfc4a05a4934a2b9ff298472a6db414137f5e8de787742a00",
        "a2255a4a2187eeb6f1842faadfdb13e91e417de7752abdea77ba8e93f4d85f60",
    ),
    (
        "private-use",
        "c1cc83c970adb859bf3ef75a13f8823566da967f4d4aaec7c6d840f52c573fea",
        "8e4798f2937d826a250f40d401f46c6f62c0adc440043937880216de1e49c1af",
    ),
];

fn fixed(default: i16) -> Value {
    Value {
        default,
        deltas: None,
    }
}

fn folder() -> crate::tempfile::TempDir {
    let dir = crate::tempfile::tempdir().unwrap();
    for (name, y, height) in [("box.svg", 200, 600), ("tall.svg", 0, 1000)] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 500 1000"><rect x="100" y="{y}" width="300" height="{height}"/></svg>"#
        );
        fs::write(dir.path().join(name), svg).unwrap();
    }
    dir
}

fn manifest(font: &str, body: &str, base: &Path) -> Result<Manifest> {
    let glyphs: String = GLYPHS
        .iter()
        .map(|(name, code)| {
            let svg = if *name == "tall" {
                "tall.svg"
            } else {
                "box.svg"
            };
            let mark = matches!(*name, "grave" | "acute" | "below");
            let code = match *code {
                "" => String::new(),
                code => format!("codepoint = \"{code}\"\n"),
            };
            let advance = if mark { "advance = 0\n" } else { "" };
            format!("[[glyph]]\nname = \"{name}\"\nsvg = \"{svg}\"\n{code}{advance}")
        })
        .collect();
    Manifest::parse(&format!("{FONT}{font}\n{glyphs}\n{body}"), base)
}

/// The font of a manifest with [`GLYPHS`], extra `[font]` keys and tables.
fn font_with(font: &str, body: &str) -> Vec<u8> {
    let dir = folder();
    let manifest = manifest(font, body, dir.path()).unwrap();
    let built = build(&manifest, &dir.path().join("out")).unwrap();
    fs::read(built.font).unwrap()
}

fn font(body: &str) -> Vec<u8> {
    font_with("", body)
}

/// The code of the error of a manifest, which must leave no output.
fn error(body: &str) -> String {
    let dir = folder();
    let error = manifest("", body, dir.path())
        .and_then(|manifest| build(&manifest, &dir.path().join("out")))
        .expect_err(body);
    let files = fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(files, 2, "an error left files: {body}");
    error.code.to_owned()
}

fn target(bytes: &[u8]) -> Target {
    Target {
        source: "test".to_owned(),
        bytes: bytes.to_vec(),
        face: None,
    }
}

/// The glyphs of shaped text as `name=advance@x,y`; the advance of 500 and
/// the offset of 0,0 are left out.
fn shaped_in(bytes: &[u8], text: &str, features: &str, language: Option<&str>) -> String {
    let request = ShapeRequest {
        text: text.to_owned(),
        features: Some(features.to_owned()),
        script: Some("Latn".to_owned()),
        language: language.map(str::to_owned),
        ..ShapeRequest::default()
    };
    let shaping = shape(&target(bytes), &request).unwrap();
    let glyphs: Vec<String> = shaping
        .glyphs
        .iter()
        .map(|glyph| {
            let name = match glyph.glyph_id {
                0 => ".notdef",
                id => GLYPHS[id as usize - 1].0,
            };
            let mut text = name.to_owned();
            if glyph.x_advance != 500 {
                text += &format!("={}", glyph.x_advance);
            }
            if (glyph.x_offset, glyph.y_offset) != (0, 0) {
                text += &format!("@{},{}", glyph.x_offset, glyph.y_offset);
            }
            text
        })
        .collect();
    glyphs.join(" ")
}

fn shaped(bytes: &[u8], text: &str, features: &str) -> String {
    shaped_in(bytes, text, features, None)
}

/// One lookup named `rules` under the feature `test`.
fn tested(rules: &str) -> String {
    format!("{rules}\n[[feature]]\ntag = \"test\"\nlookups = [\"rules\"]\n")
}

const SMALL: &str =
    "[[lookup]]\nname = \"small\"\nkind = \"single\"\nmap = { a = \"a.sc\", b = \"b.sc\" }\n";
const RAISE: &str = "[[lookup]]\nname = \"raise\"\nkind = \"adjust\"\nvalues = { a = { y = 50 }, b = { y = 60 } }\n";

#[test]
fn adr0086_i1_manifests_without_the_new_keys_give_the_same_fonts() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/svg-fonts");
    // The SHA-256 of the outputs before ADR 0086, at 70584b8.
    for (name, font, record) in SAMPLES {
        let dir = crate::tempfile::tempdir().unwrap();
        let manifest = Manifest::from_path(&fixtures.join(name).join("font.toml")).unwrap();
        let built = build(&manifest, &dir.path().join("out")).unwrap();
        assert_eq!(
            crate::sha256(&fs::read(built.font).unwrap()),
            font,
            "{name}"
        );
        assert_eq!(
            crate::sha256(&fs::read(built.record).unwrap()),
            record,
            "{name}"
        );
    }
}

#[test]
fn adr0086_a1_substitutions_follow_their_rules() {
    let single = font(&tested(
        r#"[groups]
lower = ["a", "b"]
small = ["a.sc", "b.sc"]
[[lookup]]
name = "rules"
kind = "single"
map = { "@lower" = "@small", c = "d" }"#,
    ));
    assert_eq!(shaped(&single, "abcd", "test"), "a.sc b.sc d d");
    assert_eq!(shaped(&single, "abcd", ""), "a b c d");

    let multiple = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "multiple"
map = { ffi = ["f", "f", "i"] }"#,
    ));
    assert_eq!(shaped(&multiple, "a\u{FB03}", "test"), "a f f i");

    let alternate = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "alternate"
map = { a = ["a.alt1", "a.alt2"] }"#,
    ));
    assert_eq!(shaped(&alternate, "ab", "test=1"), "a.alt1 b");
    assert_eq!(shaped(&alternate, "ab", "test=2"), "a.alt2 b");

    // The rules apply in the order of the manifest, not by length.
    let ligature = |rules: &str| {
        font(&tested(&format!(
            "[[lookup]]\nname = \"rules\"\nkind = \"ligature\"\nrules = [{rules}]"
        )))
    };
    let (long, short) = (
        r#"{ components = ["f", "f", "i"], glyph = "f_f_i" }"#,
        r#"{ components = ["f", "f"], glyph = "d" }"#,
    );
    let long_first = ligature(&format!("{long}, {short}"));
    assert_eq!(shaped(&long_first, "ffiffa", "test"), "f_f_i d a");
    let short_first = ligature(&format!("{short}, {long}"));
    assert_eq!(shaped(&short_first, "ffiffa", "test"), "d i d a");
}

#[test]
fn adr0086_a1_context_substitutions_follow_their_rules() {
    // An empty apply matches and stops the later rules.
    let context = font(&format!(
        "{SMALL}{}",
        tested(
            r#"[[lookup]]
name = "rules"
kind = "context"
rules = [
  { input = [["a"], ["b"], ["c"]], apply = [] },
  { input = [["a", "c"], ["b"]], apply = [{ at = 1, lookup = "small" }] },
]"#
        )
    ));
    assert_eq!(
        shaped(&context, "abdcbabc", "test"),
        "a b.sc d c b.sc a b c"
    );

    // before and after are in reading order.
    let chain = font(&format!(
        "{SMALL}{}",
        tested(
            r#"[[lookup]]
name = "rules"
kind = "chain"
rules = [{ before = [["c"], ["d"]], input = [["a"]], after = [["f"], ["i"]], apply = [{ at = 0, lookup = "small" }] }]"#
        )
    ));
    assert_eq!(shaped(&chain, "cdafi", "test"), "c d a.sc f i");
    assert_eq!(shaped(&chain, "dcafi", "test"), "d c a f i");
    assert_eq!(shaped(&chain, "cdaif", "test"), "c d a i f");

    // The last a changes first, so each a sees the changed glyph after it.
    let reverse = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "reverse"
rules = [{ before = [["c"], ["a"]], map = { a = "a.sc" }, after = [["b", "a.sc"]] },
         { map = { a = "a.alt1" }, after = [["b", "a.sc"]] }]"#,
    ));
    assert_eq!(shaped(&reverse, "caab", "test"), "c a.alt1 a.sc b");
}

#[test]
fn adr0086_a1_adjustments_follow_their_rules() {
    let adjust = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "adjust"
values = { a = { x = 10, y = -20, x_advance = 30 }, b = { x_advance = -40 } }"#,
    ));
    assert_eq!(shaped(&adjust, "abc", "test"), "a=530@10,-20 b=460 c");

    let pair = font(&tested(
        r#"[groups]
round = ["b", "c"]
[[lookup]]
name = "rules"
kind = "pair"
pairs = [
  { left = ["a", "d"], right = ["@round"], first = { x_advance = -50 } },
  { left = ["a"], right = ["b"], first = { x_advance = 7 } },
  { left = ["f"], right = ["i"], first = { x_advance = 1 }, second = { y = 9 } },
  { left = ["a", "f"], right = ["f"], first = { x = 3 } },
  { left = ["d", "i"], right = ["d", "f"], first = { x_advance = -9 }, second = { x = -9 } },
]"#,
    ));
    // A pair of glyphs wins over a pair of classes.
    assert_eq!(shaped(&pair, "ab", "test"), "a=507 b");
    assert_eq!(shaped(&pair, "acdc", "test"), "a=450 c d=450 c");
    assert_eq!(shaped(&pair, "fiaf", "test"), "f=501 i@0,9 a@3,0 f");
    assert_eq!(shaped(&pair, "ddb", "test"), "d=491 d@-9,0 b");
    assert_eq!(shaped(&pair, "ffaa", "test"), "f@3,0 f a a");

    // Only a pair that moves its second glyph passes over it, also when
    // another pair of the same left class moves it.
    let mixed = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "pair"
pairs = [
  { left = ["a", "d"], right = ["b"], first = { x_advance = -10 } },
  { left = ["b", "c"], right = ["i"], first = { x_advance = -20 } },
  { left = ["a", "d"], right = ["i", "c"], first = { x_advance = -30 }, second = { x = 9 } },
  { left = ["d"], right = ["i"], first = { x_advance = -40 } },
]"#,
    ));
    assert_eq!(shaped(&mixed, "abi", "test"), "a=490 b=480 i");
    assert_eq!(shaped(&mixed, "aci", "test"), "a=470 c@9,0 i");
    assert_eq!(shaped(&mixed, "di", "test"), "d=460 i");

    let cursive = font(&tested(
        r#"[[lookup]]
name = "rules"
kind = "cursive"
anchors = { a = { exit = [400, 100] }, b = { entry = [20, 30], exit = [480, 0] }, c = { entry = [0, 5] } }"#,
    ));
    // a ends at its exit, and b moves so that its entry meets it.
    assert_eq!(shaped(&cursive, "abc", "test"), "a=400 b=460@-20,70 c@0,65");
}

#[test]
fn adr0086_a1_attachments_follow_their_rules() {
    let marks = r#"marks = { grave = { class = "top", anchor = [100, 500] }, below = { class = "bottom", anchor = [90, 80] } }"#;
    let base = font(&tested(&format!(
        "[[lookup]]\nname = \"rules\"\nkind = \"mark_to_base\"\n{marks}\nbases = {{ a = {{ top = [250, 700], bottom = [240, 0] }}, b = {{ top = [260, 710] }} }}"
    )));
    // The offset is the base's anchor less the mark's anchor and the
    // advance of 500.
    assert_eq!(
        shaped(&base, "a\u{323}\u{300}", "test"),
        "a below=0@-350,-80 grave=0@-350,200"
    );
    assert_eq!(shaped(&base, "b\u{300}", "test"), "b grave=0@-340,210");

    // The second component of the ligature has the second mark.
    let ligature = font(&tested(&format!(
        r#"[[lookup]]
name = "join"
kind = "ligature"
rules = [{{ components = ["f", "i"], glyph = "f_i" }}]
ignore = ["marks"]
[[feature]]
tag = "liga"
lookups = ["join"]
[[lookup]]
name = "rules"
kind = "mark_to_ligature"
{marks}
ligatures = {{ f_i = [{{ top = [110, 700] }}, {{ top = [410, 690] }}] }}"#
    )));
    assert_eq!(
        shaped(&ligature, "f\u{300}i\u{300}", "test"),
        "f_i grave=0@-490,200 grave=0@-190,190"
    );

    let mark = font(&tested(&format!(
        "[[lookup]]\nname = \"rules\"\nkind = \"mark_to_mark\"\n{marks}\nbases = {{ acute = {{ top = [120, 900] }} }}\n[gdef]\nmarks = [\"acute\"]"
    )));
    assert_eq!(
        shaped(&mark, "a\u{301}\u{300}", "test"),
        "a acute=0 grave=0@20,400"
    );
}

#[test]
fn adr0086_a1_context_positions_follow_their_rules() {
    let context = font(&format!(
        "{RAISE}{}",
        tested(
            r#"[[lookup]]
name = "rules"
kind = "position_context"
rules = [{ input = [["a"], ["b"]], apply = [{ at = 1, lookup = "raise" }, { at = 0, lookup = "raise" }] }]"#
        )
    ));
    assert_eq!(shaped(&context, "abba", "test"), "a@0,50 b@0,60 b a");

    let chain = font(&format!(
        "{RAISE}{}",
        tested(
            r#"[[lookup]]
name = "rules"
kind = "position_chain"
rules = [{ before = [["c"], ["d"]], input = [["a", "b"]], after = [["f"], ["i"]], apply = [{ at = 0, lookup = "raise" }] }]"#
        )
    ));
    assert_eq!(shaped(&chain, "cdbfi", "test"), "c d b@0,60 f i");
    assert_eq!(shaped(&chain, "dcbfi", "test"), "d c b f i");
}

#[test]
fn adr0086_i2_lookup_flags_choose_the_glyphs_to_skip() {
    let rule = r#"rules = [{ components = ["f", "i"], glyph = "f_i" }]"#;
    let flagged = |flag: &str| {
        font(&format!(
            "{}\n[gdef]\nmarks = [\"grave\", \"acute\", \"below\"]\nmark_classes = {{ high = [\"grave\", \"acute\"], low = [\"below\"] }}\nmark_sets = {{ under = [\"below\"], only = [\"grave\"] }}",
            tested(&format!(
                "[[lookup]]\nname = \"rules\"\nkind = \"ligature\"\n{rule}\n{flag}"
            ))
        ))
    };
    let (acute, below) = ("f\u{301}i", "f\u{323}i");
    let joined = |flag: &str| {
        let font = flagged(flag);
        [acute, below].map(|text| shaped(&font, text, "test").starts_with("f_i"))
    };
    assert_eq!(joined(""), [false, false]);
    assert_eq!(joined("ignore = [\"marks\"]"), [true, true]);
    // The marks outside the class or the set are skipped.
    assert_eq!(joined("mark_class = \"high\""), [false, true]);
    assert_eq!(joined("mark_set = \"only\""), [true, true]);
    assert_eq!(joined("mark_set = \"under\""), [true, false]);
}

/// A layout of one lookup, to write without glyphs.
fn alone(rules: Rules) -> Layout {
    Layout {
        lookups: vec![plain(rules)],
        ..Layout::default()
    }
}

/// Writes a layout, checks that its only lookup has more than one subtable,
/// and checks that it reads back the same.
fn assert_divided(layout: &Layout, table: Table) {
    let tag = match table {
        Table::Gsub => *b"GSUB",
        Table::Gpos => *b"GPOS",
    };
    let data = write(layout, table).unwrap();
    let bytes = crate::compose_ttf::sfnt([0, 1, 0, 0], vec![(tag, data.clone())]).unwrap();
    let list = sofel::layout::LayoutTable::new(&data)
        .unwrap()
        .lookup_list()
        .unwrap()
        .unwrap();
    assert!(list.lookup(0).unwrap().unwrap().num_subtables() > 1);
    let face = Face::new(&bytes).unwrap();
    assert!(read(&face, table).unwrap().as_ref() == Some(layout));
}

fn advance(value: i16) -> PairValue {
    let first = Adjustment {
        x_advance: fixed(value),
        ..Adjustment::default()
    };
    (first, Adjustment::default())
}

#[test]
fn adr0086_i2_pairs_that_overflow_a_subtable_are_divided() {
    let glyphs = (1..=200).flat_map(|left| {
        (1..=200).map(move |right| ((left, right), advance((left * 3 + right) as i16)))
    });
    let pairs = Pairs {
        glyphs: glyphs.collect(),
        classes: ClassPairs::new(),
    };
    assert_divided(&alone(Rules::Pair(pairs)), Table::Gpos);

    // 200 first classes of 2 glyphs with 200 second glyphs of other values.
    let classes = (0..200u16).map(|left| {
        let rights = (0..200u16).map(|right| {
            let value = advance((left * 7 + right * 11) as i16 + 1);
            (value, BTreeSet::from([right + 1]))
        });
        let mut row: BTreeMap<PairValue, BTreeSet<u16>> = BTreeMap::new();
        for (value, glyphs) in rights {
            row.entry(value).or_default().extend(glyphs);
        }
        (BTreeSet::from([2 * left + 1, 2 * left + 2]), row)
    });
    let pairs = Pairs {
        glyphs: BTreeMap::new(),
        classes: classes.collect(),
    };
    assert_divided(&alone(Rules::Pair(pairs)), Table::Gpos);
}

#[test]
fn adr0086_i2_attachments_that_overflow_a_subtable_are_divided() {
    let point = |glyph: u16| value::Point(fixed(glyph as i16), fixed(-5));
    let attachment = |marks: u16, targets: u16| Attachment {
        classes: 2,
        marks: (1..=marks)
            .map(|mark| (mark, (mark % 2, point(mark))))
            .collect(),
        targets: (20001..=20000 + targets)
            .map(|glyph| (glyph, vec![Some(point(glyph)), None]))
            .collect(),
    };
    // Many targets, and then many marks.
    for (marks, targets) in [(10, 9000), (9000, 10)] {
        let rules = Rules::MarkToBase(attachment(marks, targets));
        assert_divided(&alone(rules), Table::Gpos);
    }
}

/// The feature tags of a language system with the lookups of each.
fn registered(bytes: &[u8], table: Table, script: &[u8; 4], language: &[u8; 4]) -> String {
    let layout = read(&Face::new(bytes).unwrap(), table).unwrap().unwrap();
    let Some(system) = layout
        .scripts
        .get(&Tag(*script))
        .and_then(|l| l.get(&Tag(*language)))
    else {
        return "none".to_owned();
    };
    let text = |feature: &Feature| {
        let lookups: Vec<String> = feature.lookups.iter().map(u16::to_string).collect();
        format!(
            "{}:{}",
            String::from_utf8_lossy(&feature.tag.0),
            lookups.join("+")
        )
    };
    let required = system
        .required
        .iter()
        .map(|feature| format!("!{}", text(feature)));
    let features: Vec<String> = required.chain(system.features.iter().map(text)).collect();
    features.join(" ")
}

#[test]
fn adr0086_i3_languages_inherit_the_features_of_the_default() {
    let bytes = font(&format!(
        r#"{SMALL}{RAISE}
[[lookup]]
name = "other"
kind = "single"
map = {{ a = "a.alt1" }}
[[feature]]
tag = "smcp"
lookups = ["small"]
[[feature]]
tag = "locl"
lookups = ["small"]
[[feature]]
tag = "mark"
lookups = ["raise"]
[[feature]]
tag = "locl"
lookups = ["other", "raise"]
scripts = ["latn"]
languages = ["TRK ", "AZE "]
[[feature]]
tag = "mark"
scripts = ["latn"]
languages = ["AZE "]
"#
    ));
    let gsub = |script, language| registered(&bytes, Table::Gsub, script, language);
    let gpos = |script, language| registered(&bytes, Table::Gpos, script, language);
    assert_eq!(gsub(b"latn", b"dflt"), "locl:0 smcp:0");
    assert_eq!(gsub(b"DFLT", b"dflt"), "locl:0 smcp:0");
    assert_eq!(gsub(b"latn", b"TRK "), "locl:1 smcp:0");
    assert_eq!(gpos(b"latn", b"TRK "), "locl:0 mark:0");
    // A feature without lookups takes the place of the default's.
    assert_eq!(gsub(b"latn", b"AZE "), "locl:1 mark: smcp:0");
    assert_eq!(gpos(b"latn", b"AZE "), "locl:0");
    assert_eq!(gsub(b"cyrl", b"dflt"), "none");
    assert_eq!(shaped_in(&bytes, "a", "", Some("tr")), "a.alt1");
    assert_eq!(shaped_in(&bytes, "b", "", Some("tr")), "b@0,60");
    assert_eq!(shaped_in(&bytes, "a", "", Some("en")), "a.sc");
}

#[test]
fn adr0086_i3_older_tables_and_features_with_one_tag_are_one_feature() {
    let bytes = font(&format!(
        r#"{SMALL}{RAISE}
[[ligature]]
components = ["f", "i"]
glyph = "f_i"
[[kerning]]
left = "c"
right = "d"
value = -40
[[alternate]]
glyph = "c"
alternate = "d"
feature = "ss01"
[[feature]]
tag = "liga"
lookups = ["small"]
[[feature]]
tag = "kern"
lookups = ["raise"]
required = true
[[feature]]
tag = "ss01"
label = "Other c"
"#
    ));
    // 0 to 2 are the ligature, aalt and ss01.
    assert_eq!(
        registered(&bytes, Table::Gsub, b"latn", b"dflt"),
        "aalt:1 liga:0+3 ss01:2"
    );
    assert_eq!(
        registered(&bytes, Table::Gpos, b"latn", b"dflt"),
        "!kern:0+1"
    );
    assert_eq!(shaped(&bytes, "afi", ""), "a.sc f_i");
    assert_eq!(shaped(&bytes, "cd", "liga=0"), "c=460 d");
    assert_eq!(name(&bytes, 256).as_deref(), Some("Other c"));
}

#[test]
fn adr0086_i3_a_lookup_without_a_feature_is_written_alone() {
    let bytes = font(SMALL);
    let layout = read(&Face::new(&bytes).unwrap(), Table::Gsub)
        .unwrap()
        .unwrap();
    assert_eq!(layout.lookups.len(), 1);
    assert!(layout.scripts.is_empty());
    assert!(
        read(&Face::new(&bytes).unwrap(), Table::Gpos)
            .unwrap()
            .is_none()
    );
}

fn name(bytes: &[u8], id: u16) -> Option<String> {
    let names = Face::new(bytes).unwrap().name().unwrap();
    names
        .records()
        .find(|record| record.name_id == id)
        .map(|record| names.string(&record).unwrap())
}

#[test]
fn adr0086_i2_feature_parameters_have_their_strings() {
    let bytes = font(&format!(
        r#"{SMALL}
[[feature]]
tag = "cv07"
lookups = ["small"]
label = "L"
tooltip = "T"
sample = "S"
parameters = ["P1", "P2"]
characters = ["U+0061", "U+1F600"]
[[feature]]
tag = "size"
size = {{ design = 10, subfamily = 1, name = "Text", from = 8, to = 14.5 }}
"#
    ));
    let face = Face::new(&bytes).unwrap();
    let feature = |table| {
        let layout = read(&face, table).unwrap().unwrap();
        let features = &layout.scripts[&Tag(*b"latn")][&DEFAULT_LANGUAGE].features;
        assert_eq!(features.len(), 1);
        features.first().unwrap().params.clone().unwrap()
    };
    let variant = Params::CharacterVariant {
        label: 256,
        tooltip: 257,
        sample: 258,
        parameters: (259, 2),
        characters: vec![0x61, 0x1F600],
    };
    assert_eq!(feature(Table::Gsub), variant);
    assert_eq!(feature(Table::Gpos), Params::Size([100, 1, 261, 80, 145]));
    let strings: Vec<_> = (256..=262).map(|id| name(&bytes, id)).collect();
    let expected = ["L", "T", "S", "P1", "P2", "Text"].map(|text| Some(text.to_owned()));
    assert_eq!(strings[..6], expected);
    assert_eq!(strings[6], None);
}

/// Every table of ADR 0086 in one manifest.
const FULL: &str = r#"
[groups]
marks = ["grave", "acute"]
[[lookup]]
name = "small"
kind = "single"
map = { a = "a.sc" }
[[lookup]]
name = "top"
kind = "mark_to_base"
marks = { grave = { class = "top", anchor = [1, 2] } }
bases = { a = { top = [3, 4] } }
[[lookup]]
name = "join"
kind = "ligature"
rules = [{ components = ["f", "i"], glyph = "f_i" }]
[[feature]]
tag = "smcp"
lookups = ["small"]
[gdef]
components = ["x"]
mark_classes = { high = ["@marks"], low = ["below"] }
mark_sets = { one = ["below"], two = ["@marks"] }
carets = { f_i = [120, 240] }
attach_points = { a = [0, 3] }
[[baseline]]
axis = "horizontal"
script = "latn"
default = "romn"
values = { romn = 0, ideo = -120 }
min = -200
max = 900
[[baseline]]
axis = "horizontal"
script = "kana"
default = "ideo"
values = { ideo = -121 }
[[baseline]]
axis = "vertical"
script = "latn"
default = "romn"
values = { romn = 5 }
[[justification]]
script = "arab"
extenders = ["b", "a"]
priorities = [{ shrink_enable = ["small", "top"], extend_disable = ["join"] }, {}]
[[justification]]
script = "arab"
language = "URD "
priorities = [{ extend_enable = ["top"] }]
[math]
min_connector_overlap = 20
constants = { scriptPercentScaleDown = 70, displayOperatorMinHeight = 40000, mathLeading = 1, axisHeight = 250, radicalKernAfterDegree = -300, radicalDegreeBottomRaisePercent = 60 }
[[math.glyph]]
name = "f"
italic_correction = 30
accent = -7
extended = true
kern = { top_right = { heights = [100, 200], values = [-1, -2, -3] }, bottom_left = { heights = [], values = [9] } }
vertical = { variants = ["f", "tall"], assembly = [{ glyph = "box", start = 0, end = 50, extender = false }, { glyph = "tall", start = 60, end = 70, extender = true }] }
[[math.glyph]]
name = "a"
horizontal = { variants = ["a", "tall"] }
"#;

fn full() -> Vec<u8> {
    font(&FULL.replace("\"box\"", "\"b\""))
}

#[test]
fn adr0086_a2_gdef_has_the_values_of_the_manifest() {
    let bytes = full();
    let face = Face::new(&bytes).unwrap();
    let gdef = sofel::gdef::Gdef::new(face.table_data(b"GDEF").unwrap()).unwrap();
    let classes = gdef.glyph_class_def().unwrap().unwrap();
    let id = |name: &str| {
        let index = GLYPHS.iter().position(|(glyph, _)| *glyph == name);
        sofel::GlyphId(index.unwrap() as u32 + 1)
    };
    assert_eq!(classes.get(sofel::GlyphId(0)), 0);
    // `acute` is in no list of glyph classes, so it is a base.
    let expected = [("a", 1), ("acute", 1), ("f_i", 2), ("grave", 3), ("x", 4)];
    for (name, class) in expected {
        assert_eq!(classes.get(id(name)), class, "{name}");
    }
    let marks = gdef.mark_attach_class_def().unwrap().unwrap();
    assert_eq!(
        ["acute", "below", "a"].map(|name| marks.get(id(name))),
        [1, 2, 0]
    );
    let sets = gdef.mark_glyph_sets().unwrap().unwrap();
    assert!(sets.covers(0, id("below")) && !sets.covers(0, id("grave")));
    assert!(sets.covers(1, id("grave")) && sets.covers(1, id("acute")));
    let points = gdef.attach_list().unwrap().unwrap();
    let points = points.points_of(id("a")).unwrap().unwrap();
    assert_eq!((points.len(), points.get(1)), (2, Some(3)));
    let carets = gdef
        .lig_caret_list()
        .unwrap()
        .unwrap()
        .lig_glyph(0)
        .unwrap()
        .unwrap();
    assert_eq!(carets.len(), 2);
    assert!(matches!(
        carets.caret(1).unwrap().unwrap(),
        sofel::gdef::CaretValue::Coordinate(240)
    ));
}

#[test]
fn adr0086_a2_base_and_jstf_have_the_values_of_the_manifest() {
    let bytes = full();
    let face = Face::new(&bytes).unwrap();
    let base = sofel::base::Base::new(face.table_data(b"BASE").unwrap()).unwrap();
    let axis = base.horiz_axis().unwrap().unwrap();
    let tags = axis.base_tag_list().unwrap().unwrap();
    assert_eq!([0, 1].map(|i| tags.tag(i).unwrap().0), [*b"ideo", *b"romn"]);
    let scripts = axis.base_script_list().unwrap().unwrap();
    let values = |script: &[u8; 4]| {
        let index = scripts.find(sofel::Tag(*script)).unwrap();
        let script = scripts.script(index).unwrap().unwrap();
        let values = script.base_values().unwrap().unwrap();
        let coords: Vec<_> = (0..values.len())
            .map(|i| values.coord(i).unwrap().map(|coord| coord.coordinate()))
            .collect();
        (values.default_baseline_index(), coords)
    };
    assert_eq!(values(b"latn"), (1, vec![Some(-120), Some(0)]));
    assert_eq!(values(b"kana"), (0, vec![Some(-121), None]));
    let latin = scripts.find(sofel::Tag(*b"latn")).unwrap();
    let extent = scripts
        .script(latin)
        .unwrap()
        .unwrap()
        .default_min_max()
        .unwrap()
        .unwrap();
    assert_eq!(extent.min_coord().unwrap().unwrap().coordinate(), -200);
    assert_eq!(extent.max_coord().unwrap().unwrap().coordinate(), 900);
    assert!(base.vert_axis().unwrap().is_some());

    let jstf = sofel::jstf::Jstf::new(face.table_data(b"JSTF").unwrap()).unwrap();
    let script = jstf.script(0).unwrap().unwrap();
    let extenders = script.extender_glyphs().unwrap().unwrap();
    assert_eq!([0, 1].map(|i| extenders.get(i).unwrap().0), [1, 2]);
    let default = script.default_lang_sys().unwrap().unwrap();
    assert_eq!(default.len(), 2);
    let priority = default.priority(0).unwrap().unwrap();
    let first = |priority: &sofel::jstf::JstfPriority<'_>, side, kind| {
        let list = priority.mod_list(side, kind).unwrap()?;
        assert_eq!(list.len(), 1);
        list.get(0)
    };
    // The GSUB has small 0 and join 1, and the GPOS has top 0.
    assert_eq!(
        first(&priority, JstfSide::Shrinkage, JstfModKind::EnableGsub),
        Some(0)
    );
    assert_eq!(
        first(&priority, JstfSide::Shrinkage, JstfModKind::EnableGpos),
        Some(0)
    );
    assert_eq!(
        first(&priority, JstfSide::Shrinkage, JstfModKind::DisableGsub),
        None
    );
    assert_eq!(
        first(&priority, JstfSide::Extension, JstfModKind::DisableGsub),
        Some(1)
    );
    let urdu = script
        .lang_sys(0)
        .unwrap()
        .unwrap()
        .priority(0)
        .unwrap()
        .unwrap();
    assert_eq!(
        first(&urdu, JstfSide::Extension, JstfModKind::EnableGpos),
        Some(0)
    );
}

#[test]
fn adr0086_a2_math_has_the_values_of_the_manifest() {
    let bytes = full();
    let face = Face::new(&bytes).unwrap();
    let math = sofel::math::Math::new(face.table_data(b"MATH").unwrap()).unwrap();
    let constants = math.constants().unwrap().unwrap();
    assert_eq!(constants.script_percent_scale_down(), 70);
    assert_eq!(constants.script_script_percent_scale_down(), 0);
    assert_eq!(constants.display_operator_min_height(), 40000);
    let values = [0, 1, 2, 50].map(|index| constants.value(index).unwrap().value());
    assert_eq!(values, [1, 250, 0, -300]);
    assert_eq!(constants.radical_degree_bottom_raise_percent(), 60);

    let (a, f) = (sofel::GlyphId(1), sofel::GlyphId(5));
    let info = math.glyph_info().unwrap().unwrap();
    let italics = info.italics_correction().unwrap().unwrap();
    assert_eq!(italics.get(f).unwrap().value(), 30);
    assert!(italics.get(a).is_none());
    let accents = info.top_accent_attachment().unwrap().unwrap();
    assert_eq!(accents.get(f).unwrap().value(), -7);
    assert!(
        info.extended_shape_coverage()
            .unwrap()
            .unwrap()
            .get(f)
            .is_some()
    );
    let kerns = info.kern_info().unwrap().unwrap();
    let kern = kerns
        .kern(0, sofel::math::Corner::TopRight)
        .unwrap()
        .unwrap();
    assert_eq!(kern.height_count(), 2);
    assert_eq!(kern.correction_height(1).unwrap().value(), 200);
    assert_eq!(kern.kern_value(2).unwrap().value(), -3);
    assert!(
        kerns
            .kern(0, sofel::math::Corner::TopLeft)
            .unwrap()
            .is_none()
    );

    // The boxes of the glyphs are 300 wide, and 600 or 1000 high.
    let variants = math.variants().unwrap().unwrap();
    assert_eq!(variants.min_connector_overlap(), 20);
    let vertical = variants.vert_construction(0).unwrap().unwrap();
    assert_eq!(vertical.variant(0), Some((f, 600)));
    assert_eq!(vertical.variant(1), Some((sofel::GlyphId(14), 1000)));
    let part = vertical.glyph_assembly().unwrap().unwrap().part(1).unwrap();
    assert_eq!(
        (
            part.start_connector_length,
            part.end_connector_length,
            part.full_advance,
            part.flags
        ),
        (60, 70, 1000, 1)
    );
    let horizontal = variants.horiz_construction(0).unwrap().unwrap();
    assert_eq!(horizontal.variant(1), Some((sofel::GlyphId(14), 300)));
}

#[test]
fn adr0086_i2_font_keys_set_the_face_values() {
    let plain = font_with("", "");
    let styled = font_with(
        "style = \"Bold Italic\"\ntypographic_family = \"Test Family\"\ntypographic_style = \"Heavy\"\nweight = 850\nwidth = 7\nitalic_angle = -45\nfixed_pitch = true\npanose = [2, 0, 5, 3, 0, 0, 0, 0, 0, 255]\nx_height = 520\ncap_height = 700\nunderline_position = -90\nunderline_thickness = 44",
        "",
    );
    let word = |bytes: &[u8], tag: &[u8; 4], at: usize| {
        let table = Face::new(bytes).unwrap().table_data(tag).unwrap();
        i16::from_be_bytes([table[at], table[at + 1]])
    };
    // The class, the style bits, the heights, the angle, the pitch, the
    // underline and the caret.
    let fields: [(&[u8; 4], usize, i16, i16); 14] = [
        (b"OS/2", 4, 400, 850),
        (b"OS/2", 6, 5, 7),
        (b"OS/2", 40, 0, 255),
        (b"OS/2", 62, 0xC0, 0xA1),
        (b"OS/2", 86, 0, 520),
        (b"OS/2", 88, 0, 700),
        (b"head", 44, 0, 3),
        (b"post", 4, 0, -45),
        (b"post", 8, -75, -90),
        (b"post", 10, 50, 44),
        (b"post", 14, 0, 1),
        (b"hhea", 18, 1, 1000),
        (b"hhea", 20, 0, 1000),
        (b"hhea", 22, 0, 0),
    ];
    for (tag, at, before, after) in fields {
        let read = (word(&plain, tag, at), word(&styled, tag, at));
        assert_eq!(
            read,
            (before, after),
            "{} {at}",
            String::from_utf8_lossy(tag)
        );
    }
    let names = |bytes: &[u8]| [1, 2, 4, 6, 16, 17].map(|id| name(bytes, id).unwrap_or_default());
    assert_eq!(
        names(&plain),
        ["Test", "Regular", "Test", "Test-Regular", "", ""]
    );
    let styled_names = [
        "Test",
        "Bold Italic",
        "Test Bold Italic",
        "Test-BoldItalic",
        "Test Family",
        "Heavy",
    ];
    assert_eq!(names(&styled), styled_names);

    // Another style has no style bit, and an angle alone means italic.
    let light = font_with("style = \"Light\"", "");
    let slanted = font_with("italic_angle = 9.5", "");
    assert_eq!(
        [&light, &slanted].map(|bytes| word(bytes, b"OS/2", 62)),
        [0x80, 0x81]
    );
    assert_eq!(
        [&light, &slanted].map(|bytes| word(bytes, b"head", 44)),
        [0, 2]
    );
}

#[test]
fn adr0086_i2_max_context_counts_the_lookups() {
    let max_context = |body: &str| {
        let bytes = font(body);
        let table = Face::new(&bytes).unwrap().table_data(b"OS/2").unwrap();
        u16::from_be_bytes([table[94], table[95]])
    };
    assert_eq!(max_context(SMALL), 1);
    let rules = |kind: &str, rules: &str| {
        max_context(&format!(
            "[[lookup]]\nname = \"rules\"\nkind = \"{kind}\"\n{rules}"
        ))
    };
    let after = r#"before = [["a"], ["a"]], after = [["b"], ["b"], ["c"]]"#;
    assert_eq!(
        rules(
            "reverse",
            &format!("rules = [{{ {after}, map = {{ a = \"b\" }} }}]")
        ),
        4
    );
    let chain = format!("rules = [{{ {after}, input = [[\"a\"], [\"b\"]] }}]");
    assert_eq!(rules("position_chain", &chain), 5);
    assert_eq!(
        rules("context", "rules = [{ input = [[\"a\"], [\"b\"]] }]"),
        2
    );
    let cursive = "anchors = { a = { exit = [0, 0] } }";
    assert_eq!(rules("cursive", cursive), 0);
}

#[test]
fn adr0086_i4_the_output_has_no_findings() {
    for outline in ["cff", "glyf"] {
        let body = FULL.replace("\"box\"", "\"b\"");
        let bytes = font_with(&format!("outline = \"{outline}\""), &body);
        let validation = validate(&target(&bytes));
        assert!(validation.findings.is_empty(), "{:?}", validation.findings);
    }
}

#[test]
fn adr0086_i5_errors_leave_no_output() {
    let lookup = |rest: &str| format!("[[lookup]]\nname = \"rules\"\n{rest}");
    let feature = |rest: &str| format!("{SMALL}[[feature]]\n{rest}");
    let mark = r#"marks = { grave = { class = "top", anchor = [0, 0] } }"#;
    let invalid = [
        lookup("kind = \"single\"\nmap = {}"),
        lookup("kind = \"single\"\nmap = { a = \"b\" }\nrules = []"),
        lookup("kind = \"single\"\nmap = { a = \"@none\" }"),
        lookup("kind = \"unknown\"\nmap = { a = \"b\" }"),
        lookup("kind = \"multiple\"\nmap = { a = [] }"),
        lookup("kind = \"ligature\"\nrules = []"),
        lookup("kind = \"adjust\"\nvalues = { a = { x = 40000 } }"),
        lookup("kind = \"cursive\"\nanchors = { a = {} }"),
        lookup("kind = \"cursive\"\nanchors = { a = { entry = [1] } }"),
        lookup(&format!("kind = \"mark_to_base\"\n{mark}\nbases = {{ a = {{ low = [0, 0] }} }}")),
        lookup("kind = \"context\"\nrules = [{ input = [] }]"),
        lookup("kind = \"context\"\nrules = [{ input = [[]] }]"),
        // A position past the input, and a lookup of the other table.
        format!(
            "{SMALL}{}",
            lookup("kind = \"context\"\nrules = [{ input = [[\"a\"]], apply = [{ at = 1, lookup = \"small\" }] }]")
        ),
        format!(
            "{SMALL}{}",
            lookup("kind = \"position_context\"\nrules = [{ input = [[\"a\"]], apply = [{ at = 0, lookup = \"small\" }] }]")
        ),
        // Pairs of classes that share the pair a b.
        lookup("kind = \"pair\"\npairs = [{ left = [\"a\", \"c\"], right = [\"b\"], first = { x = 1 } }, { left = [\"a\"], right = [\"b\", \"d\"], first = { x = 2 } }]"),
        lookup("kind = \"pair\"\npairs = [{ left = [\"a\", \"b\"], right = [\"b\"] }]"),
        lookup("kind = \"single\"\nmap = { a = \"b\" }\nmark_class = \"none\""),
        format!("{}\n[gdef]\nmark_classes = {{ m = [\"grave\"] }}\nmark_sets = {{ m = [\"grave\"] }}", lookup("kind = \"single\"\nmap = { a = \"b\" }\nmark_class = \"m\"\nmark_set = \"m\"")),
        "[groups]\none = [\"@two\"]\ntwo = [\"a\", \"@one\"]".to_owned(),
        "[groups]\nthree = [\"a\", \"b\", \"c\"]\ntwo = [\"d\", \"f\"]\n[[lookup]]\nname = \"rules\"\nkind = \"single\"\nmap = { \"@three\" = \"@two\" }".to_owned(),
        feature("tag = \"abcde\"\nlookups = [\"small\"]"),
        feature("tag = \"smcp\"\nlookups = [\"small\"]\nlabel = \"x\""),
        feature("tag = \"ss21\"\nlookups = [\"small\"]\nlabel = \"x\""),
        feature("tag = \"size\""),
        feature("tag = \"aaaa\"\nlookups = [\"small\"]\nrequired = true\n[[feature]]\ntag = \"bbbb\"\nlookups = [\"small\"]\nrequired = true"),
        "[gdef]\nbases = [\"a\"]\nmarks = [\"a\"]".to_owned(),
        "[gdef]\ncarets = { a = [20, 10] }".to_owned(),
        "[[baseline]]\naxis = \"horizontal\"\nscript = \"latn\"\ndefault = \"romn\"\nvalues = { ideo = 0 }".to_owned(),
        "[math]\nconstants = { AxisHeight = 1 }".to_owned(),
        "[[math.glyph]]\nname = \"a\"\nkern = { top_left = { heights = [1], values = [1] } }".to_owned(),
    ];
    for body in &invalid {
        assert_eq!(error(body), "invalid_manifest", "{body}");
    }
    let unknown_lookup = [
        feature("tag = \"smcp\"\nlookups = [\"none\"]"),
        lookup(
            "kind = \"context\"\nrules = [{ input = [[\"a\"]], apply = [{ at = 0, lookup = \"none\" }] }]",
        ),
        "[[justification]]\nscript = \"arab\"\npriorities = [{ extend_enable = [\"none\"] }]"
            .to_owned(),
    ];
    for body in &unknown_lookup {
        assert_eq!(error(body), "unknown_lookup", "{body}");
    }
    assert_eq!(error(&format!("{SMALL}{SMALL}")), "duplicate_lookup");
    let smcp = "[[feature]]\ntag = \"smcp\"\nlookups = [\"small\"]\n";
    assert_eq!(
        error(&format!("{SMALL}{smcp}{smcp}scripts = [\"latn\"]")),
        "duplicate_feature"
    );
    assert_eq!(error("[groups]\nunused = [\"none\"]"), "unknown_glyph");
    assert_eq!(
        error("[math]\n[[math.glyph]]\nname = \"none\""),
        "unknown_glyph"
    );
}

#[test]
fn adr0086_i6_one_manifest_gives_the_same_bytes() {
    assert!(full() == full());
}

#[test]
fn adr0086_i2_a_table_with_other_values_does_not_pass_the_readback() {
    let dir = folder();
    let body = FULL.replace("\"box\"", "\"b\"");
    let resolved = |body: &str| {
        let manifest = manifest("", body, dir.path()).unwrap();
        let bounds = |_| Some([100, 80, 400, 680]);
        let space = Space::new(&manifest.variation, &Default::default()).unwrap();
        let values = Values::new(&space, &[]);
        super::super::opentype::resolve(&manifest, Older::default(), &values, 19, &bounds).unwrap()
    };
    let written = resolved(&body);
    let mut tables = written.write().unwrap();
    tables.push((*b"name", vec![0, 0, 0, 0, 0, 6]));
    let bytes = crate::compose_ttf::sfnt([0, 1, 0, 0], tables).unwrap();
    written.check(&bytes, &written.strings).unwrap();
    for (from, to) in [
        ("a = \"a.sc\"", "a = \"b.sc\""),
        ("anchor = [1, 2]", "anchor = [1, 3]"),
        (
            "carets = { f_i = [120, 240] }",
            "carets = { f_i = [120, 241] }",
        ),
        ("ideo = -121", "ideo = -122"),
        (
            "extend_disable = [\"join\"]",
            "extend_disable = [\"small\"]",
        ),
        ("axisHeight = 250", "axisHeight = 251"),
    ] {
        assert!(body.contains(from));
        let other = resolved(&body.replace(from, to));
        let error = other.check(&bytes, &other.strings).unwrap_err();
        assert_eq!(error.code, "invalid_output", "{to}");
    }
}

#[test]
fn adr0086_i3_a_short_tag_is_padded_with_spaces() {
    let body = |tag: &str, language: &str| {
        format!(
            "{SMALL}[[feature]]\ntag = \"{tag}\"\nlookups = [\"small\"]\nlanguages = [\"{language}\"]\n"
        )
    };
    assert!(font(&body("ab", "TRK")) == font(&body("ab  ", "TRK ")));
    for tag in ["", "abcde", "\u{e9}"] {
        assert_eq!(error(&body(tag, "TRK")), "invalid_manifest", "{tag:?}");
    }
}
