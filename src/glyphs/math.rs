//! `[math]` and the `MATH` of a built font (ADR 0086).

use super::layout::{Names, present, unexpected, unreadable};
use super::manifest::ranged;
use super::value::{Scalar, math_value, read_scalar};
use super::{invalid_manifest, layout_overflow_of};
use crate::Result;
use crate::compose_layout::{Obj, coverage};
use crate::font_data::{Face, coverage_glyphs, sofel};
use serde::{Deserialize, Serialize};
use sofel::math::{Corner, MathGlyphConstruction, MathValue, MathValueTable};
use std::collections::{BTreeMap, BTreeSet};

/// `[math]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Math {
    /// The values of MathConstants by the names of the specification.
    pub constants: BTreeMap<String, i64>,
    pub min_connector_overlap: u16,
    #[serde(rename = "glyph", skip_serializing_if = "Vec::is_empty")]
    pub glyphs: Vec<MathGlyph>,
}

/// One `[[math.glyph]]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MathGlyph {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic_correction: Option<Scalar>,
    /// The x coordinate where an accent attaches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Scalar>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extended: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kern: Option<MathKerns>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical: Option<Stretch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<Stretch>,
}

/// The kerning of each corner.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MathKerns {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_right: Option<MathKern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_left: Option<MathKern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_right: Option<MathKern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_left: Option<MathKern>,
}

/// Ascending heights and one more value than there are heights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MathKern {
    pub heights: Vec<Scalar>,
    pub values: Vec<Scalar>,
}

/// The larger glyphs of a glyph and the parts that build any size.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stretch {
    pub variants: Vec<String>,
    pub assembly: Vec<AssemblyPart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssemblyPart {
    pub glyph: String,
    /// The lengths of the straight ends that may overlap another part.
    #[serde(default)]
    pub start: u16,
    #[serde(default)]
    pub end: u16,
    /// Whether the part may be repeated or left out.
    #[serde(default)]
    pub extender: bool,
}

/// The constants before the MathValueRecords, and the range of each.
const HEAD: [(&str, std::ops::RangeInclusive<i64>); 4] = [
    ("scriptPercentScaleDown", -32768..=32767),
    ("scriptScriptPercentScaleDown", -32768..=32767),
    ("delimitedSubFormulaMinHeight", 0..=65535),
    ("displayOperatorMinHeight", 0..=65535),
];

/// The constants that are MathValueRecords, in the order of the table.
const VALUES: [&str; 51] = [
    "mathLeading",
    "axisHeight",
    "accentBaseHeight",
    "flattenedAccentBaseHeight",
    "subscriptShiftDown",
    "subscriptTopMax",
    "subscriptBaselineDropMin",
    "superscriptShiftUp",
    "superscriptShiftUpCramped",
    "superscriptBottomMin",
    "superscriptBaselineDropMax",
    "subSuperscriptGapMin",
    "superscriptBottomMaxWithSubscript",
    "spaceAfterScript",
    "upperLimitGapMin",
    "upperLimitBaselineRiseMin",
    "lowerLimitGapMin",
    "lowerLimitBaselineDropMin",
    "stackTopShiftUp",
    "stackTopDisplayStyleShiftUp",
    "stackBottomShiftDown",
    "stackBottomDisplayStyleShiftDown",
    "stackGapMin",
    "stackDisplayStyleGapMin",
    "stretchStackTopShiftUp",
    "stretchStackBottomShiftDown",
    "stretchStackGapAboveMin",
    "stretchStackGapBelowMin",
    "fractionNumeratorShiftUp",
    "fractionNumeratorDisplayStyleShiftUp",
    "fractionDenominatorShiftDown",
    "fractionDenominatorDisplayStyleShiftDown",
    "fractionNumeratorGapMin",
    "fractionNumDisplayStyleGapMin",
    "fractionRuleThickness",
    "fractionDenominatorGapMin",
    "fractionDenomDisplayStyleGapMin",
    "skewedFractionHorizontalGap",
    "skewedFractionVerticalGap",
    "overbarVerticalGap",
    "overbarRuleThickness",
    "overbarExtraAscender",
    "underbarVerticalGap",
    "underbarRuleThickness",
    "underbarExtraDescender",
    "radicalVerticalGap",
    "radicalDisplayStyleVerticalGap",
    "radicalRuleThickness",
    "radicalExtraAscender",
    "radicalKernBeforeDegree",
    "radicalKernAfterDegree",
];

const DEGREE_RAISE: &str = "radicalDegreeBottomRaisePercent";

/// A `MATH` with glyph ids and measured sizes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Resolved {
    /// The bits of the constants of [`HEAD`].
    head: [u16; 4],
    values: Vec<Scalar>,
    degree_raise: i16,
    italics: BTreeMap<u16, Scalar>,
    accents: BTreeMap<u16, Scalar>,
    extended: BTreeSet<u16>,
    /// Top right, top left, bottom right and bottom left, as in the table.
    kerns: BTreeMap<u16, [Option<MathKern>; 4]>,
    min_connector_overlap: u16,
    vertical: BTreeMap<u16, Construction>,
    horizontal: BTreeMap<u16, Construction>,
}

#[derive(Debug, PartialEq, Eq)]
struct Construction {
    /// The glyphs and their sizes along the axis.
    variants: Vec<(u16, u16)>,
    assembly: Vec<Part>,
}

#[derive(Debug, PartialEq, Eq)]
struct Part {
    glyph: u16,
    start: u16,
    end: u16,
    size: u16,
    extender: bool,
}

/// The box `[xMin, yMin, xMax, yMax]` of a glyph with an outline.
pub(super) type Bounds<'a> = &'a dyn Fn(u16) -> Option<[i16; 4]>;

pub(super) fn resolve(names: &Names<'_>, math: &Math, bounds: Bounds<'_>) -> Result<Resolved> {
    let known = |name: &str| {
        name == DEGREE_RAISE || VALUES.contains(&name) || HEAD.iter().any(|(key, _)| *key == name)
    };
    if let Some(name) = math.constants.keys().find(|name| !known(name)) {
        return Err(invalid_manifest(format!(
            "There is no MATH constant {name:?}."
        )));
    }
    let constant =
        |name: &str, range| ranged(name, math.constants.get(name).copied().unwrap_or(0), range);
    let int16 = |name: &str| constant(name, -32768..=32767).map(|value| value as i16);
    let mut head = [0; 4];
    for (slot, (name, range)) in head.iter_mut().zip(HEAD) {
        *slot = constant(name, range)? as u16;
    }
    let mut resolved = Resolved {
        head,
        values: VALUES
            .iter()
            .map(|name| int16(name).map(Scalar::Fixed))
            .collect::<Result<_>>()?,
        degree_raise: int16(DEGREE_RAISE)?,
        italics: BTreeMap::new(),
        accents: BTreeMap::new(),
        extended: BTreeSet::new(),
        kerns: BTreeMap::new(),
        min_connector_overlap: math.min_connector_overlap,
        vertical: BTreeMap::new(),
        horizontal: BTreeMap::new(),
    };
    let mut seen = BTreeSet::new();
    for entry in &math.glyphs {
        let glyph = names.glyph(&entry.name)?;
        if !seen.insert(glyph) {
            return Err(invalid_manifest(format!(
                "Two [[math.glyph]] have the name {:?}.",
                entry.name
            )));
        }
        resolved
            .italics
            .extend(entry.italic_correction.map(|value| (glyph, value)));
        resolved
            .accents
            .extend(entry.accent.map(|value| (glyph, value)));
        resolved.extended.extend(entry.extended.then_some(glyph));
        if let Some(kerns) = &entry.kern {
            let corners = [
                &kerns.top_right,
                &kerns.top_left,
                &kerns.bottom_right,
                &kerns.bottom_left,
            ];
            if let Some(kern) = corners.into_iter().flatten().find(|kern| {
                kern.values.len() != kern.heights.len() + 1
                    || !kern.heights.is_sorted_by(|a, b| a < b)
            }) {
                return Err(invalid_manifest(format!(
                    "The math kern of {:?} needs ascending heights and one more value than heights, not {} heights and {} values.",
                    entry.name,
                    kern.heights.len(),
                    kern.values.len()
                )));
            }
            resolved.kerns.insert(glyph, corners.map(Clone::clone));
        }
        for (stretch, axis, constructions) in [
            (&entry.vertical, 1, &mut resolved.vertical),
            (&entry.horizontal, 0, &mut resolved.horizontal),
        ] {
            if let Some(stretch) = stretch {
                constructions.insert(glyph, construction(names, stretch, axis, bounds)?);
            }
        }
    }
    Ok(resolved)
}

/// `axis` is 0 for the width of the glyph boxes and 1 for their height.
fn construction(
    names: &Names<'_>,
    stretch: &Stretch,
    axis: usize,
    bounds: Bounds<'_>,
) -> Result<Construction> {
    let size = |glyph: u16| {
        bounds(glyph).map_or(0, |bounds| {
            (i32::from(bounds[axis + 2]) - i32::from(bounds[axis])) as u16
        })
    };
    Ok(Construction {
        variants: names
            .list(&stretch.variants)?
            .into_iter()
            .map(|glyph| (glyph, size(glyph)))
            .collect(),
        assembly: stretch
            .assembly
            .iter()
            .map(|part| {
                let glyph = names.glyph(&part.glyph)?;
                Ok(Part {
                    glyph,
                    start: part.start,
                    end: part.end,
                    size: size(glyph),
                    extender: part.extender,
                })
            })
            .collect::<Result<_>>()?,
    })
}

pub(super) fn write(math: &Resolved) -> Result<Vec<u8>> {
    let constants = math
        .values
        .iter()
        .fold(Obj::new().words(&math.head), |obj, value| {
            math_value(obj, *value)
        })
        .i16(math.degree_raise);
    let info = (!math.italics.is_empty()
        || !math.accents.is_empty()
        || !math.extended.is_empty()
        || !math.kerns.is_empty())
    .then(|| {
        let extended = (!math.extended.is_empty()).then(|| coverage(math.extended.iter().copied()));
        Obj::new()
            .link(values(&math.italics))
            .link(values(&math.accents))
            .link(extended)
            .link(kern_info(&math.kerns))
    });
    let count = math.vertical.len() + math.horizontal.len();
    let variants = (count > 0 || math.min_connector_overlap > 0).then(|| {
        let covered = |constructions: &BTreeMap<u16, Construction>| {
            (!constructions.is_empty()).then(|| coverage(constructions.keys().copied()))
        };
        let header = Obj::new()
            .u16(math.min_connector_overlap)
            .link(covered(&math.vertical))
            .link(covered(&math.horizontal))
            .words(&[math.vertical.len() as u16, math.horizontal.len() as u16]);
        math.vertical
            .values()
            .chain(math.horizontal.values())
            .fold(header, |obj, construction| {
                obj.link(Some(construction_table(construction)))
            })
    });
    Obj::new()
        .words(&[1, 0])
        .link(Some(constants))
        .link(info)
        .link(variants)
        .build()
        .ok_or_else(|| layout_overflow_of("MATH"))
}

/// A MathItalicsCorrectionInfo or a MathTopAccentAttachment.
fn values(values: &BTreeMap<u16, Scalar>) -> Option<Obj> {
    (!values.is_empty()).then(|| {
        values.values().fold(
            Obj::new()
                .link(Some(coverage(values.keys().copied())))
                .u16(values.len() as u16),
            |obj, value| math_value(obj, *value),
        )
    })
}

fn kern_info(kerns: &BTreeMap<u16, [Option<MathKern>; 4]>) -> Option<Obj> {
    let table = |kern: &MathKern| {
        kern.heights
            .iter()
            .chain(&kern.values)
            .fold(Obj::new().u16(kern.heights.len() as u16), |obj, value| {
                math_value(obj, *value)
            })
    };
    (!kerns.is_empty()).then(|| {
        kerns.values().flatten().fold(
            Obj::new()
                .link(Some(coverage(kerns.keys().copied())))
                .u16(kerns.len() as u16),
            |obj, kern| obj.link(kern.as_ref().map(table)),
        )
    })
}

fn construction_table(construction: &Construction) -> Obj {
    let assembly = (!construction.assembly.is_empty()).then(|| {
        let header =
            math_value(Obj::new(), Scalar::default()).u16(construction.assembly.len() as u16);
        construction.assembly.iter().fold(header, |obj, part| {
            obj.words(&[
                part.glyph,
                part.start,
                part.end,
                part.size,
                u16::from(part.extender),
            ])
        })
    });
    construction.variants.iter().fold(
        Obj::new()
            .link(assembly)
            .u16(construction.variants.len() as u16),
        |obj, (glyph, size)| obj.words(&[*glyph, *size]),
    )
}

pub(super) fn read(face: &Face<'_>) -> Result<Option<Resolved>> {
    let Some(data) = face.table_data(b"MATH") else {
        return Ok(None);
    };
    let math = sofel::math::Math::new(data).map_err(unreadable)?;
    let constants = present(math.constants())?;
    let mut read = Resolved {
        head: [
            constants.script_percent_scale_down() as u16,
            constants.script_script_percent_scale_down() as u16,
            constants.delimited_sub_formula_min_height(),
            constants.display_operator_min_height(),
        ],
        values: (0..VALUES.len())
            .map(|index| scalar(constants.value(index)))
            .collect::<Result<_>>()?,
        degree_raise: constants.radical_degree_bottom_raise_percent(),
        italics: BTreeMap::new(),
        accents: BTreeMap::new(),
        extended: BTreeSet::new(),
        kerns: BTreeMap::new(),
        min_connector_overlap: 0,
        vertical: BTreeMap::new(),
        horizontal: BTreeMap::new(),
    };
    if let Some(info) = math.glyph_info().map_err(unreadable)? {
        read.italics = read_values(info.italics_correction().map_err(unreadable)?)?;
        read.accents = read_values(info.top_accent_attachment().map_err(unreadable)?)?;
        if let Some(shapes) = info.extended_shape_coverage().map_err(unreadable)? {
            read.extended = coverage_glyphs(&shapes).into_iter().collect();
        }
        if let Some(kerns) = info.kern_info().map_err(unreadable)? {
            let glyphs = coverage_glyphs(&present(kerns.coverage())?);
            for (index, glyph) in glyphs.into_iter().enumerate() {
                let mut corners = [const { None }; 4];
                for (slot, corner) in corners.iter_mut().zip([
                    Corner::TopRight,
                    Corner::TopLeft,
                    Corner::BottomRight,
                    Corner::BottomLeft,
                ]) {
                    if let Some(kern) = kerns.kern(index, corner).map_err(unreadable)? {
                        let count = kern.height_count();
                        *slot = Some(MathKern {
                            heights: (0..count)
                                .map(|i| scalar(kern.correction_height(i)))
                                .collect::<Result<_>>()?,
                            values: (0..=count)
                                .map(|i| scalar(kern.kern_value(i)))
                                .collect::<Result<_>>()?,
                        });
                    }
                }
                read.kerns.insert(glyph, corners);
            }
        }
    }
    if let Some(variants) = math.variants().map_err(unreadable)? {
        read.min_connector_overlap = variants.min_connector_overlap();
        if let Some(glyphs) = variants.vert_coverage().map_err(unreadable)? {
            for (index, glyph) in coverage_glyphs(&glyphs).into_iter().enumerate() {
                let construction = present(variants.vert_construction(index))?;
                read.vertical
                    .insert(glyph, read_construction(&construction)?);
            }
        }
        if let Some(glyphs) = variants.horiz_coverage().map_err(unreadable)? {
            for (index, glyph) in coverage_glyphs(&glyphs).into_iter().enumerate() {
                let construction = present(variants.horiz_construction(index))?;
                read.horizontal
                    .insert(glyph, read_construction(&construction)?);
            }
        }
    }
    Ok(Some(read))
}

fn scalar(value: Option<MathValue<'_>>) -> Result<Scalar> {
    let value = value.ok_or_else(unexpected)?;
    read_scalar(value.value(), value.device().map_err(unreadable)?)
}

fn read_values(table: Option<MathValueTable<'_>>) -> Result<BTreeMap<u16, Scalar>> {
    let Some(table) = table else {
        return Ok(BTreeMap::new());
    };
    coverage_glyphs(&present(table.coverage())?)
        .into_iter()
        .enumerate()
        .map(|(index, glyph)| Ok((glyph, scalar(table.value(index))?)))
        .collect()
}

fn read_construction(table: &MathGlyphConstruction<'_>) -> Result<Construction> {
    let assembly = match table.glyph_assembly().map_err(unreadable)? {
        None => Vec::new(),
        Some(assembly) => (0..assembly.num_parts())
            .map(|index| {
                let part = assembly.part(index).ok_or_else(unexpected)?;
                Ok(Part {
                    glyph: part.glyph.0 as u16,
                    start: part.start_connector_length,
                    end: part.end_connector_length,
                    size: part.full_advance,
                    extender: part.flags & 1 != 0,
                })
            })
            .collect::<Result<_>>()?,
    };
    Ok(Construction {
        variants: (0..table.num_variants())
            .map(|index| {
                let (glyph, size) = table.variant(index).ok_or_else(unexpected)?;
                Ok((glyph.0 as u16, size))
            })
            .collect::<Result<_>>()?,
        assembly,
    })
}
