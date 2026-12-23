//! ADR 0087 with the layout tables of ADR 0086: values that vary in
//! lookups and carets, `[[substitution]]`, and the lookups, the glyphs and
//! the tables that a profile keeps.
#![cfg(any(target_vendor = "apple", target_os = "linux"))]

use super::variable_font::{
    build, code, feature_tags, folder, i16_at, sample, table, tags, target,
};
use ktav_fonts::probe::{self, ShapeRequest, Variations};
use std::collections::BTreeSet;

/// The glyphs after those of the sample: the name, the drawing and more.
const MORE: [(&str, &str, &str); 7] = [
    ("acute", "i", "codepoint = \"U+0301\"\nadvance = 0\n"),
    ("A.sc", "A.alt", ""),
    ("V.sc", "i", ""),
    ("A.heavy", "A.alt", ""),
    ("i.heavy", "V", ""),
    ("i.tall", "V", ""),
    ("i.top", "V", ""),
];

/// The names of all glyphs in the order of a whole font.
const WHOLE: [&str; 15] = [
    ".notdef",
    "space",
    "A",
    "V",
    "i",
    "A_V",
    "A.alt",
    "space.alt",
    "acute",
    "A.sc",
    "V.sc",
    "A.heavy",
    "i.heavy",
    "i.tall",
    "i.top",
];

const LOOKUPS: &str = r#"
[groups]
caps = ["A", "V"]
small = ["A.sc", "V.sc"]

[[lookup]]
name = "caps_to_small"
kind = "single"
map = { "@caps" = "@small" }

[[lookup]]
name = "heavy"
kind = "single"
map = { i = "i.heavy", "V.sc" = "i.heavy" }

[[lookup]]
name = "after_capital"
kind = "chain"
rules = [{ before = [["A", "A.sc"]], input = [["i"]], apply = [{ at = 0, lookup = "heavy" }] }]

[[lookup]]
name = "pairs"
kind = "pair"
pairs = [
  { left = ["i", "A.sc"], right = ["A", "V.sc"], first = { x_advance = { default = -30, black = -61, narrow = -10 } } },
  { left = ["i"], right = ["A"], first = { x_advance = -7 } },
  { left = ["i"], right = ["i"], first = { x_advance = { default = 0, black = 40 } } },
]

[[lookup]]
name = "tops"
kind = "mark_to_base"
marks = { acute = { class = "top", anchor = [{ default = 10, black = 21 }, 700] } }
bases = { A = { top = [{ default = 300, black = 331, narrow = 280 }, { default = 880, light = 870 }] }, "A.sc" = { top = [200, 600] } }

[[lookup]]
name = "loosen"
kind = "adjust"
values = { i = { x_advance = { default = 50, black = 70 } } }

[[lookup]]
name = "extend"
kind = "single"
map = { i = "i.tall" }

[[feature]]
tag = "smcp"
lookups = ["caps_to_small"]

[[feature]]
tag = "calt"
lookups = ["after_capital"]

[[feature]]
tag = "kern"
lookups = ["pairs"]

[[feature]]
tag = "mark"
lookups = ["tops"]

[gdef]
carets = { A_V = [{ default = 250, black = 281 }, { default = 500, black = 520 }] }
mark_sets = { above = ["acute"] }

[[justification]]
script = "latn"
extenders = ["i"]
priorities = [{ extend_enable = ["extend", "loosen"] }]

[math]
constants = { axisHeight = 250 }

[[math.glyph]]
name = "i"
italic_correction = 12
vertical = { variants = ["i", "i.top"] }

[[math.glyph]]
name = "V.sc"
italic_correction = 3
"#;

/// The whole sample with the lookups and `more` after it.
fn layout(more: &str) -> String {
    let glyphs: String = MORE
        .iter()
        .map(|(name, drawing, more)| {
            format!("[[glyph]]\nname = \"{name}\"\nsvg = \"glyphs/{drawing}.svg\"\n{more}")
        })
        .collect();
    let sample = sample("");
    let at = sample.find("\n[[ligature]]").unwrap();
    [&sample[..at], "\n", &glyphs, &sample[at..], LOOKUPS, more].concat()
}

/// The glyph, its advance and its offsets.
type Placed = (u32, i32, i32, i32);

fn placed(bytes: &[u8], text: &str, features: &str, at: &str) -> Vec<Placed> {
    let request = ShapeRequest {
        text: text.into(),
        features: Some(features.into()),
        ..ShapeRequest::default()
    };
    probe::shape_at(&target(bytes), &request, &Variations::parse(at).unwrap())
        .unwrap()
        .glyphs
        .iter()
        .map(|glyph| {
            (
                glyph.glyph_id,
                glyph.x_advance,
                glyph.x_offset,
                glyph.y_offset,
            )
        })
        .collect()
}

fn glyph_ids(bytes: &[u8], text: &str, features: &str, at: &str) -> Vec<u32> {
    placed(bytes, text, features, at)
        .iter()
        .map(|glyph| glyph.0)
        .collect()
}

fn caret(bytes: &[u8]) -> i16 {
    let gdef = table(bytes, b"GDEF");
    let at = |from: usize, field: usize| from + i16_at(gdef, from + field) as usize;
    let ligature = at(at(0, 8), 4);
    i16_at(gdef, at(ligature, 2) + 2)
}

#[test]
fn adr0087_i2_values_of_lookups_and_carets_vary_with_the_masters() {
    let dir = folder();
    let font = build(dir.path(), &layout(""), None);
    for (at, class_pair, zero_pair, x, y) in [
        ("wght=400", -7, 0, 290, 180),
        ("wght=100", -7, 0, 290, 170),
        ("wght=900", -7, 40, 310, 180),
        ("wdth=75", -7, 0, 270, 180),
        // The deltas of the masters add up at the corner.
        ("wght=900,wdth=75", -7, 40, 290, 180),
    ] {
        let alone = |text: &str| placed(&font, text, "", at)[0].1;
        let moved = |text: &str| placed(&font, text, "", at)[0].1 - alone(&text[..1]);
        assert_eq!(moved("iA"), class_pair, "{at}");
        assert_eq!(moved("ii"), zero_pair, "{at}");
        let [base, mark] = placed(&font, "A\u{301}", "", at)[..] else {
            panic!("{at}");
        };
        assert_eq!((mark.2 + base.1, mark.3), (x, y), "{at}");
        // The class pair of the small capitals.
        let small = placed(&font, "AV", "smcp,-liga", at)[0].1;
        let expected = match at {
            "wght=400" | "wght=100" => -30,
            "wght=900" => -61,
            "wdth=75" => -10,
            _ => -41,
        };
        assert_eq!(
            small - placed(&font, "A", "smcp", at)[0].1,
            expected,
            "{at}"
        );
    }
    let gdef = table(&font, b"GDEF");
    assert_eq!([i16_at(gdef, 0), i16_at(gdef, 2)], [1, 3]);
    assert_eq!(caret(&font), 250);
}

#[test]
fn adr0087_i3_fixed_axes_settle_the_values_of_lookups_and_carets() {
    let dir = folder();
    let manifest = layout(
        r#"
[[profile]]
name = "black"
static = true
location = { wght = 900 }

[[profile]]
name = "wide"
location = { wdth = 100 }
"#,
    );
    let variable = build(dir.path(), &manifest, None);
    let black = build(dir.path(), &manifest, Some("black"));
    let wide = build(dir.path(), &manifest, Some("wide"));
    let gdef = table(&black, b"GDEF");
    assert_eq!([i16_at(gdef, 0), i16_at(gdef, 2)], [1, 2]);
    assert_eq!(caret(&black), 281);
    for text in ["iA", "ii", "A\u{301}", "AV", "VA"] {
        for features in ["", "smcp"] {
            assert_eq!(
                placed(&black, text, features, ""),
                placed(&variable, text, features, "wght=900"),
                "{text} {features}"
            );
            assert_eq!(
                placed(&wide, text, features, "wght=900"),
                placed(&variable, text, features, "wght=900"),
                "{text} {features}"
            );
        }
    }
}

#[test]
fn adr0087_i7_values_that_name_no_master_or_do_not_vary_are_refused() {
    let dir = folder();
    let whole = layout("[[profile]]\nname = \"p\"\ndrop_tables = [\"GDEF\"]\n");
    let replaced = |from: &str, to: &str| {
        assert!(whole.contains(from), "{from}");
        whole.replacen(from, to, 1)
    };
    let substitution = |text: &str| layout(&format!("[[substitution]]\n{text}\n"));
    for (index, case) in [
        replaced("black = -61", "bold = -61"),
        replaced("default = 300, ", ""),
        replaced(
            "{ default = 250, black = 281 }",
            "{ default = 250, thin = 1 }",
        ),
        // The carets of a master must ascend too.
        replaced(
            "{ default = 500, black = 520 }",
            "{ default = 500, black = 280 }",
        ),
        // So must those of a corner where one caret names no value.
        replaced(
            "{ default = 250, black = 281 }, { default = 500, black = 520 }",
            "{ default = 250, black = 550 }, { default = 500, black = 600, black-narrow = 500 }",
        ),
        // MATH does not vary.
        replaced(
            "italic_correction = 12",
            "italic_correction = { default = 12, black = 14 }",
        ),
        substitution("conditions = { opsz = [1, 2] }\nmap = { i = \"i.top\" }"),
        substitution("conditions = { wght = [700, 950] }\nmap = { i = \"i.top\" }"),
        substitution("conditions = { wght = [900, 700] }\nmap = { i = \"i.top\" }"),
        substitution("conditions = { wght = [700, 900] }\nmap = {}"),
        substitution("conditions = { wght = [700, 900] }\ntag = \"liga\"\nmap = { i = \"i.top\" }"),
        substitution("map = { i = \"i.top\" }"),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            code(dir.path(), case, None),
            "invalid_manifest",
            "case {index}"
        );
    }
    let missing = substitution("conditions = { wght = [700, 900] }\nmap = { i = \"none\" }");
    assert_eq!(code(dir.path(), &missing, None), "unknown_glyph");
    // The deltas of the lookups are in the GDEF.
    assert_eq!(code(dir.path(), &whole, Some("p")), "invalid_manifest");
    assert_eq!(code(dir.path(), &whole, Some("none")), "unknown_profile");
}

const SUBSTITUTIONS: &str = r#"
[[substitution]]
conditions = { wght = [700, 900], wdth = [75, 80] }
map = { A = "A.heavy" }

[[substitution]]
conditions = { wght = [600, 900] }
tag = "rclt"
map = { A = "A.sc", i = "i.top" }

[[substitution]]
conditions = { wdth = [75, 90] }
map = { i = "i.heavy" }
"#;

#[test]
fn adr0087_i8_a_substitution_switches_glyphs_in_its_range() {
    let dir = folder();
    let font = build(
        dir.path(),
        &sample(
            "[[substitution]]\nconditions = { wght = [700, 900] }\ntag = \"rvrn\"\nmap = { i = \"V\" }\n",
        ),
        None,
    );
    for (at, glyph) in [
        ("", 4),
        ("wght=699", 4),
        ("wght=700", 3),
        ("wght=701", 3),
        ("wght=900", 3),
        ("wght=100", 4),
    ] {
        assert_eq!(glyph_ids(&font, "i", "", at), [glyph], "{at}");
    }
    assert!(feature_tags(&font).contains("rvrn"));
}

#[test]
fn adr0087_i8_the_first_substitution_that_applies_is_the_only_one() {
    let dir = folder();
    let font = build(dir.path(), &layout(SUBSTITUTIONS), None);
    for (at, names) in [
        ("wght=700,wdth=80", ["A.heavy", "i"]),
        ("wght=700,wdth=81", ["A.sc", "i.top"]),
        ("wght=600,wdth=75", ["A.sc", "i.top"]),
        ("wght=599,wdth=90", ["A", "i.heavy"]),
        ("wght=599,wdth=91", ["A", "i"]),
    ] {
        let shaped: Vec<&str> = ["A", "i"]
            .iter()
            .map(|text| WHOLE[glyph_ids(&font, text, "", at)[0] as usize])
            .collect();
        assert_eq!(shaped, names, "{at}");
    }

    // Nothing after a substitution without conditions applies.
    let always = r#"
[[substitution]]
conditions = {}
tag = "rvrn"
map = { i = "i.top" }
[[substitution]]
conditions = { wght = [600, 900] }
tag = "rvrn"
map = { i = "i.heavy" }
"#;
    let font = build(dir.path(), &layout(always), None);
    for at in ["wght=400", "wght=700"] {
        let glyph = glyph_ids(&font, "i", "", at)[0] as usize;
        assert_eq!(WHOLE[glyph], "i.top", "{at}");
    }
}

#[test]
fn adr0087_i8_a_substitution_applies_in_a_script_with_features_for_one_language() {
    let dir = folder();
    let manifest = r#"
[[feature]]
tag = "ss01"
lookups = ["caps_to_small"]
scripts = ["cyrl"]
languages = ["SRB"]
[[substitution]]
conditions = { wght = [600, 900] }
tag = "rvrn"
map = { i = "i.heavy" }
"#;
    let font = build(dir.path(), &layout(manifest), None);
    for language in [None, Some("sr".to_owned())] {
        let request = ShapeRequest {
            text: "i".into(),
            script: Some("Cyrl".into()),
            language,
            ..ShapeRequest::default()
        };
        let at = Variations::parse("wght=700").unwrap();
        let glyphs = probe::shape_at(&target(&font), &request, &at)
            .unwrap()
            .glyphs;
        assert_eq!(WHOLE[glyphs[0].glyph_id as usize], "i.heavy");
    }
}

#[test]
fn adr0087_i8_a_fixed_profile_shapes_as_the_variable_font_there() {
    let dir = folder();
    // The end of a condition, inside and outside of one, for one axis and
    // for both.
    let places: [(&str, &[&str]); 7] = [
        ("wght = 700", &["wdth=75", "wdth=80", "wdth=81", "wdth=100"]),
        ("wght = 650", &["wdth=75", "wdth=80", "wdth=95"]),
        ("wght = 400", &["wdth=75", "wdth=90", "wdth=91"]),
        (
            "wdth = 75",
            &["wght=599", "wght=600", "wght=699", "wght=700"],
        ),
        ("wdth = 100", &["wght=100", "wght=600", "wght=900"]),
        ("wght = 700, wdth = 80", &[""]),
        ("wght = 599, wdth = 91", &[""]),
    ];
    for (location, free) in places {
        // `features` does not have to name rvrn and rclt.
        for features in ["", "features = [\"kern\", \"calt\", \"smcp\"]\n"] {
            let manifest = layout(&format!(
                "{SUBSTITUTIONS}\n[[profile]]\nname = \"p\"\nlocation = {{ {location} }}\n{features}"
            ));
            let variable = build(dir.path(), &manifest, None);
            let font = build(dir.path(), &manifest, Some("p"));
            let order = order(&manifest, dir.path());
            for free in free {
                let at = format!("{},{free}", location.replace(' ', ""));
                for text in ["A", "i", "Ai", "iA"] {
                    for request in ["-liga,-aalt,-ss01", "smcp,-liga,-aalt,-ss01"] {
                        let own: Vec<&str> = glyph_ids(&font, text, request, free)
                            .iter()
                            .map(|glyph| order[*glyph as usize].as_str())
                            .collect();
                        let whole: Vec<&str> = glyph_ids(&variable, text, request, &at)
                            .iter()
                            .map(|glyph| WHOLE[*glyph as usize])
                            .collect();
                        assert_eq!(own, whole, "{at} {features} {text} {request}");
                    }
                }
            }
        }
    }
}

#[test]
fn adr0087_i8_substitutions_outside_the_place_are_not_written() {
    let dir = folder();
    let manifest = |location: &str, more: &str| {
        layout(&format!(
            "{SUBSTITUTIONS}\n[[profile]]\nname = \"p\"\nlocation = {{ {location} }}\n{more}"
        ))
    };
    let tags = |location: &str, more: &str| -> BTreeSet<String> {
        feature_tags(&build(dir.path(), &manifest(location, more), Some("p")))
            .into_iter()
            .filter(|tag| tag == "rvrn" || tag == "rclt")
            .collect()
    };
    let set = |tags: &[&str]| tags.iter().map(|tag| (*tag).to_owned()).collect();
    assert_eq!(tags("wght = 599, wdth = 91", ""), set(&[]));
    assert_eq!(tags("wght = 700, wdth = 80", ""), set(&["rvrn"]));
    assert_eq!(tags("wght = 700, wdth = 90", ""), set(&["rclt"]));
    assert_eq!(
        tags("wght = 700", "features = []\n"),
        set(&["rvrn", "rclt"])
    );
    assert_eq!(
        tags("wght = 700", "drop_features = [\"rclt\"]\n"),
        set(&["rvrn"])
    );
    // A dropped substitution still stands before the later ones.
    let manifest = manifest("wdth = 75", "drop_features = [\"rvrn\"]\n");
    let font = build(dir.path(), &manifest, Some("p"));
    let order = order(&manifest, dir.path());
    let glyph = |at: &str| order[glyph_ids(&font, "i", "", at)[0] as usize].clone();
    assert_eq!(glyph("wght=650"), "i.top");
    assert_eq!(glyph("wght=700"), "i");
}

/// The glyph names of the profile `p` in the order of its font.
fn order(manifest: &str, dir: &std::path::Path) -> Vec<String> {
    let manifest = ktav_fonts::glyphs::Manifest::parse(manifest, dir)
        .unwrap()
        .profile("p")
        .unwrap();
    std::iter::once(".notdef".to_owned())
        .chain(manifest.glyphs.into_iter().map(|glyph| glyph.name))
        .collect()
}

#[test]
fn adr0087_i4_i5_a_profile_keeps_the_lookups_that_its_features_reach() {
    let dir = folder();
    type Names = &'static [&'static str];
    let cases: [(&str, Names, Names, Names); 7] = [
        // The features to keep, the tables to drop, the glyphs that are
        // left out, and the features of the output.
        (
            "features = []",
            &["JSTF", "MATH"],
            &[
                "A_V", "A.alt", "A.sc", "V.sc", "A.heavy", "i.heavy", "i.tall", "i.top",
            ],
            &[],
        ),
        // `calt` keeps the lookup that it applies.
        (
            "features = [\"calt\"]",
            &["JSTF", "MATH"],
            &["A_V", "A.alt", "A.sc", "V.sc", "A.heavy", "i.tall", "i.top"],
            &["calt"],
        ),
        // MATH and JSTF keep what they reach.
        (
            "features = [\"kern\"]",
            &["JSTF"],
            &[
                "A_V", "A.alt", "A.sc", "V.sc", "A.heavy", "i.heavy", "i.tall",
            ],
            &["kern"],
        ),
        (
            "features = [\"mark\"]",
            &["MATH"],
            &[
                "A_V", "A.alt", "A.sc", "V.sc", "A.heavy", "i.heavy", "i.top",
            ],
            &["mark"],
        ),
        (
            "features = [\"smcp\", \"kern\", \"calt\"]",
            &["JSTF", "MATH"],
            &["A_V", "A.alt", "A.heavy", "i.tall", "i.top"],
            &["calt", "kern", "smcp"],
        ),
        (
            "drop_features = [\"smcp\"]",
            &[],
            &["A.sc", "V.sc", "A.heavy"],
            &["aalt", "calt", "kern", "liga", "mark", "salt", "ss01"],
        ),
        // A profile that drops no feature keeps every glyph.
        (
            "",
            &["JSTF"],
            &[],
            &[
                "aalt", "calt", "kern", "liga", "mark", "salt", "smcp", "ss01",
            ],
        ),
    ];
    // Without `mark`, HarfBuzz places the marks itself when the font has no
    // GPOS, so only the glyphs and the advances of marks are compared.
    let texts = ["Ai", "iA", "ii", "AV", "A\u{301}i", "V\u{301}A", " A i"];
    for (features, dropped, absent, kept) in cases {
        let manifest = layout(&format!(
            "[[profile]]\nname = \"p\"\n{features}\ndrop_tables = {dropped:?}\n"
        ));
        let variable = build(dir.path(), &manifest, None);
        let font = build(dir.path(), &manifest, Some("p"));
        let order = order(&manifest, dir.path());
        let expected: Vec<&str> = WHOLE
            .iter()
            .copied()
            .filter(|name| !absent.contains(name))
            .collect();
        assert_eq!(order, expected, "{features}");
        let expected = kept.iter().map(|tag| (*tag).to_owned()).collect();
        assert_eq!(feature_tags(&font), expected, "{features}");
        for table in ["JSTF", "MATH"] {
            assert_eq!(tags(&font).contains(table), !dropped.contains(&table));
        }
        let request: Vec<String> = [
            "aalt", "calt", "kern", "liga", "mark", "salt", "smcp", "ss01",
        ]
        .iter()
        .map(|tag| format!("{}{tag}", if kept.contains(tag) { "+" } else { "-" }))
        .collect();
        for off in ["", ",-smcp", ",-aalt", ",-aalt,-smcp,-ss01"] {
            let request = request.join(",") + off;
            for text in texts {
                for at in ["", "wght=900", "wght=250,wdth=80"] {
                    let seen = |dx, dy| kept.contains(&"mark").then_some((dx, dy));
                    let own: Vec<_> = placed(&font, text, &request, at)
                        .into_iter()
                        .map(|(glyph, x, dx, dy)| (order[glyph as usize].as_str(), x, seen(dx, dy)))
                        .collect();
                    let whole: Vec<_> = placed(&variable, text, &request, at)
                        .into_iter()
                        .map(|(glyph, x, dx, dy)| (WHOLE[glyph as usize], x, seen(dx, dy)))
                        .collect();
                    assert_eq!(own, whole, "{features} {request} {text:?} {at}");
                }
            }
        }
    }
}

#[test]
fn adr0087_i5_a_script_without_kept_features_does_not_fall_back_to_the_default() {
    let dir = folder();
    let manifest = layout(
        "[[feature]]\ntag = \"zero\"\nlookups = [\"heavy\"]\nscripts = [\"cyrl\"]\n\n[[feature]]\ntag = \"case\"\nlookups = [\"heavy\"]\n\n[[profile]]\nname = \"p\"\nfeatures = [\"case\"]\ndrop_tables = [\"JSTF\", \"MATH\"]\n",
    );
    let cyrillic = |bytes: &[u8]| {
        let request = ShapeRequest {
            text: "i".into(),
            features: Some("case".into()),
            script: Some("Cyrl".into()),
            ..ShapeRequest::default()
        };
        let shaped = probe::shape_at(&target(bytes), &request, &Variations::default());
        shaped.unwrap().glyphs[0].glyph_id
    };
    let variable = build(dir.path(), &manifest, None);
    let font = build(dir.path(), &manifest, Some("p"));
    assert_eq!(cyrillic(&variable), 4);
    assert_eq!(cyrillic(&font), 4);
}

#[test]
fn adr0087_the_face_of_a_profile_starts_from_the_font() {
    let dir = folder();
    let manifest = sample(
        "[[profile]]\nname = \"plain\"\n\n[[profile]]\nname = \"named\"\nstyle = \"Bold\"\nlocation = { wght = 700 }\n",
    )
    .replacen(
        "outline = \"glyf\"\n",
        "outline = \"glyf\"\nstyle = \"Light\"\ntypographic_family = \"T\"\ntypographic_style = \"L\"\nweight = 300\nwidth = 4\nx_height = 500\n",
        1,
    );
    let variable = build(dir.path(), &manifest, None);
    assert_eq!(i16_at(table(&variable, b"OS/2"), 86), 500);
    let plain = build(dir.path(), &manifest, Some("plain"));
    let named = build(dir.path(), &manifest, Some("named"));
    for (font, style, weight, height) in [(&plain, "L", 300, 500), (&named, "Bold", 700, 511)] {
        let face = &probe::inspect(&target(font)).unwrap().faces[0];
        assert_eq!(face.style.as_deref(), Some(style));
        let os2 = table(font, b"OS/2");
        assert_eq!([i16_at(os2, 4), i16_at(os2, 6)], [weight, 4]);
        if height == 500 {
            assert_eq!(i16_at(os2, 86), height);
        } else {
            assert!((501..520).contains(&i16_at(os2, 86)));
        }
    }
}

#[test]
fn adr0087_i5_glyphs_keep_their_classes_without_the_lookups_that_gave_them() {
    let dir = folder();
    // `join` skips the marks, which only `tops` declares.
    let manifest = layout(
        r#"
[[lookup]]
name = "join"
kind = "ligature"
ignore = ["marks"]
rules = [{ components = ["i", "i"], glyph = "i.tall" }]

[[feature]]
tag = "rlig"
lookups = ["join"]

[[profile]]
name = "p"
features = ["rlig"]
drop_tables = ["JSTF", "MATH"]
"#,
    );
    let variable = build(dir.path(), &manifest, None);
    let font = build(dir.path(), &manifest, Some("p"));
    let order = order(&manifest, dir.path());
    let request = "-mark,-kern,-calt,-liga";
    let whole = placed(&variable, "i\u{301}i", request, "");
    let own = placed(&font, "i\u{301}i", request, "");
    let whole: Vec<_> = whole.iter().map(|g| (WHOLE[g.0 as usize], g.1)).collect();
    let own: Vec<_> = own
        .iter()
        .map(|g| (order[g.0 as usize].as_str(), g.1))
        .collect();
    assert_eq!(whole, [("i.tall", 600), ("acute", 0)]);
    assert_eq!(own, whole);
}
