//! Kern pairs whose values vary in a variable font (ADR 0087).

use super::{KERN_FORMAT, KernPairs, unsupported};
use crate::Result;
use std::collections::BTreeMap;

/// The outer and inner delta-set index of each pair that varies.
pub(crate) type KernVariations = BTreeMap<(u16, u16), (u16, u16)>;

/// The ValueFormat of an XAdvance with a VariationIndex table.
pub(super) const VARIED_FORMAT: u16 = KERN_FORMAT | 0x0040;

/// The PairPos format 1 subtables of kern pairs, some of which vary. The
/// left glyphs are halved until each subtable fits its 16-bit offsets.
pub(crate) fn varied_kern_subtables(
    pairs: &KernPairs,
    variations: &KernVariations,
) -> Result<Vec<(u16, Vec<u8>)>> {
    let sets = pairs
        .iter()
        .map(|(left, rights)| Ok((*left, pair_set(*left, rights, variations)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut parts = Vec::new();
    write_halves(&sets, &mut parts)?;
    Ok(parts)
}

fn too_large() -> crate::Error {
    unsupported("A GPOS subtable of the output exceeds its 16-bit offset limits.")
}

fn words(values: impl IntoIterator<Item = u16>) -> Vec<u8> {
    values.into_iter().flat_map(u16::to_be_bytes).collect()
}

fn write_halves(sets: &[(u16, Vec<u8>)], parts: &mut Vec<(u16, Vec<u8>)>) -> Result<()> {
    if let Some(bytes) = subtable(sets) {
        parts.push((2, bytes));
        return Ok(());
    }
    if sets.len() < 2 {
        return Err(too_large());
    }
    let (first, second) = sets.split_at(sets.len() / 2);
    write_halves(first, parts)?;
    write_halves(second, parts)
}

fn subtable(sets: &[(u16, Vec<u8>)]) -> Option<Vec<u8>> {
    let count = u16::try_from(sets.len()).ok()?;
    let coverage = 10 + 2 * sets.len();
    let mut at = coverage + 4 + 2 * sets.len();
    let mut out = words([1, u16::try_from(coverage).ok()?, VARIED_FORMAT, 0, count]);
    for (_, set) in sets {
        out.extend(u16::try_from(at).ok()?.to_be_bytes());
        at += set.len();
    }
    out.extend(words([1, count]));
    out.extend(words(sets.iter().map(|(left, _)| *left)));
    out.extend(sets.iter().flat_map(|(_, set)| set));
    Some(out)
}

/// A PairSet and the VariationIndex tables that its records share.
fn pair_set(
    left: u16,
    rights: &BTreeMap<u16, i16>,
    variations: &KernVariations,
) -> Result<Vec<u8>> {
    let index_at = 2 + 6 * rights.len();
    let mut out = words([u16::try_from(rights.len()).map_err(|_| too_large())?]);
    let mut indices: Vec<(u16, u16)> = Vec::new();
    let mut known = BTreeMap::new();
    for (right, value) in rights {
        let offset = match variations.get(&(left, *right)) {
            None => 0,
            Some(index) => {
                let position = *known.entry(*index).or_insert_with(|| {
                    indices.push(*index);
                    indices.len() - 1
                });
                u16::try_from(index_at + 6 * position).map_err(|_| too_large())?
            }
        };
        out.extend(words([*right, *value as u16, offset]));
    }
    out.extend(words(
        indices
            .into_iter()
            .flat_map(|(outer, inner)| [outer, inner, 0x8000]),
    ));
    Ok(out)
}
