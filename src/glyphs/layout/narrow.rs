//! Lookups with fewer glyphs, for the profiles of ADR 0087.

use super::{ApplyLookup, ChainRule, LigatureRule, LookupRules, Names, PairRule, ReverseRule};
use super::{Ignore, LookupEntry, SequenceRule};
use crate::Result;
use crate::compose_layout::Table;
use std::collections::{BTreeMap, BTreeSet};

/// Whether a glyph stays.
pub(in crate::glyphs) type Has<'a> = &'a dyn Fn(&str) -> bool;

fn kept(glyphs: &[String], has: Has<'_>) -> Vec<String> {
    glyphs.iter().filter(|name| has(name)).cloned().collect()
}

/// The positions of a context with the glyphs that stay, or nothing when a
/// position has none.
fn positions(positions: &[Vec<String>], has: Has<'_>) -> Option<Vec<Vec<String>>> {
    let positions = positions.iter().map(|glyphs| kept(glyphs, has));
    positions
        .map(|glyphs| (!glyphs.is_empty()).then_some(glyphs))
        .collect()
}

fn keyed<T: Clone>(map: &BTreeMap<String, T>, has: Has<'_>) -> BTreeMap<String, T> {
    map.iter()
        .filter(|(name, _)| has(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// The glyphs of a pair whose sides have one glyph each.
fn single_pair(rule: &PairRule) -> Option<(&String, &String)> {
    let one = |glyphs: &'_ [String]| glyphs.iter().collect::<BTreeSet<_>>().len() == 1;
    (one(&rule.left) && one(&rule.right)).then(|| (&rule.left[0], &rule.right[0]))
}

impl LookupEntry {
    pub(in crate::glyphs) fn table(&self) -> Table {
        self.rules.table()
    }

    /// The lookup with the glyphs of its groups in their place. `order` has
    /// the glyph names by id.
    pub(in crate::glyphs) fn expanded(
        &self,
        names: &Names<'_>,
        order: &[&str],
    ) -> Result<LookupEntry> {
        let list = |items: &Vec<String>| -> Result<Vec<String>> {
            let glyphs = names.list(items)?;
            Ok(glyphs
                .into_iter()
                .map(|glyph| order[usize::from(glyph)].to_owned())
                .collect())
        };
        let lists = |items: &mut Vec<Vec<String>>| -> Result<()> {
            items
                .iter_mut()
                .try_for_each(|items| list(items).map(|expanded| *items = expanded))
        };
        let singles = |map: &mut BTreeMap<String, String>| -> Result<()> {
            let name = |glyph: u16| order[usize::from(glyph)].to_owned();
            let pairs = names.singles(map)?;
            *map = pairs.into_iter().map(|(a, b)| (name(a), name(b))).collect();
            Ok(())
        };
        let mut entry = self.clone();
        match &mut entry.rules {
            LookupRules::Single { map } => singles(map)?,
            LookupRules::Multiple { map } | LookupRules::Alternate { map } => {
                for glyphs in map.values_mut() {
                    *glyphs = list(glyphs)?;
                }
            }
            LookupRules::Ligature { rules } => {
                for rule in rules {
                    rule.components = list(&rule.components)?;
                }
            }
            LookupRules::Context { rules } | LookupRules::PositionContext { rules } => {
                for rule in rules {
                    lists(&mut rule.input)?;
                }
            }
            LookupRules::Chain { rules } | LookupRules::PositionChain { rules } => {
                for rule in rules {
                    lists(&mut rule.before)?;
                    lists(&mut rule.input)?;
                    lists(&mut rule.after)?;
                }
            }
            LookupRules::Reverse { rules } => {
                for rule in rules {
                    lists(&mut rule.before)?;
                    singles(&mut rule.map)?;
                    lists(&mut rule.after)?;
                }
            }
            LookupRules::Pair { pairs } => {
                for rule in pairs {
                    rule.left = list(&rule.left)?;
                    rule.right = list(&rule.right)?;
                }
            }
            LookupRules::Adjust { .. }
            | LookupRules::Cursive { .. }
            | LookupRules::MarkToBase { .. }
            | LookupRules::MarkToLigature { .. }
            | LookupRules::MarkToMark { .. } => {}
        }
        Ok(entry)
    }

    /// The rules of an expanded lookup that can apply to the glyphs that
    /// stay, or `None` when there is none. `has` is asked about the glyphs
    /// that a rule needs, and not about those that it makes.
    pub(in crate::glyphs) fn narrowed(&self, has: Has<'_>) -> Option<LookupEntry> {
        let some = |any: bool, rules: LookupRules| any.then_some(rules);
        let rules = match &self.rules {
            LookupRules::Single { map } => {
                let map = keyed(map, has);
                some(!map.is_empty(), LookupRules::Single { map })
            }
            LookupRules::Multiple { map } => {
                let map = keyed(map, has);
                some(!map.is_empty(), LookupRules::Multiple { map })
            }
            LookupRules::Alternate { map } => {
                let map = keyed(map, has);
                some(!map.is_empty(), LookupRules::Alternate { map })
            }
            LookupRules::Ligature { rules } => {
                let rules: Vec<LigatureRule> = rules
                    .iter()
                    .filter(|rule| rule.components.iter().all(|name| has(name)))
                    .cloned()
                    .collect();
                some(!rules.is_empty(), LookupRules::Ligature { rules })
            }
            LookupRules::Context { rules } => {
                let rules = sequences(rules, has);
                some(!rules.is_empty(), LookupRules::Context { rules })
            }
            LookupRules::PositionContext { rules } => {
                let rules = sequences(rules, has);
                some(!rules.is_empty(), LookupRules::PositionContext { rules })
            }
            LookupRules::Chain { rules } => {
                let rules = chains(rules, has);
                some(!rules.is_empty(), LookupRules::Chain { rules })
            }
            LookupRules::PositionChain { rules } => {
                let rules = chains(rules, has);
                some(!rules.is_empty(), LookupRules::PositionChain { rules })
            }
            LookupRules::Reverse { rules } => {
                let rules: Vec<ReverseRule> = rules
                    .iter()
                    .filter_map(|rule| {
                        let map = keyed(&rule.map, has);
                        (!map.is_empty()).then_some(ReverseRule {
                            before: positions(&rule.before, has)?,
                            map,
                            after: positions(&rule.after, has)?,
                        })
                    })
                    .collect();
                some(!rules.is_empty(), LookupRules::Reverse { rules })
            }
            LookupRules::Adjust { values } => {
                let values = keyed(values, has);
                some(!values.is_empty(), LookupRules::Adjust { values })
            }
            LookupRules::Pair { pairs } => {
                let pairs = self::pairs(pairs, has);
                some(!pairs.is_empty(), LookupRules::Pair { pairs })
            }
            LookupRules::Cursive { anchors } => {
                let anchors = keyed(anchors, has);
                some(!anchors.is_empty(), LookupRules::Cursive { anchors })
            }
            LookupRules::MarkToBase { marks, bases } => {
                let (marks, bases) = attached(marks, bases, has);
                let any = !marks.is_empty() && !bases.is_empty();
                some(any, LookupRules::MarkToBase { marks, bases })
            }
            LookupRules::MarkToMark { marks, bases } => {
                let (marks, bases) = attached(marks, bases, has);
                let any = !marks.is_empty() && !bases.is_empty();
                some(any, LookupRules::MarkToMark { marks, bases })
            }
            LookupRules::MarkToLigature { marks, ligatures } => {
                let marks = keyed(marks, has);
                let mut ligatures = keyed(ligatures, has);
                ligatures.retain(|_, components| {
                    for anchors in &mut *components {
                        anchors.retain(|class, _| marks.values().any(|mark| mark.class == *class));
                    }
                    components.iter().any(|anchors| !anchors.is_empty())
                });
                let any = !marks.is_empty() && !ligatures.is_empty();
                some(any, LookupRules::MarkToLigature { marks, ligatures })
            }
        };
        Some(LookupEntry {
            rules: rules?,
            ..self.clone()
        })
    }

    /// The glyphs that an expanded lookup puts in place of others.
    pub(in crate::glyphs) fn outputs(&self) -> Vec<&String> {
        match &self.rules {
            LookupRules::Single { map } => map.values().collect(),
            LookupRules::Multiple { map } | LookupRules::Alternate { map } => {
                map.values().flatten().collect()
            }
            LookupRules::Ligature { rules } => rules.iter().map(|rule| &rule.glyph).collect(),
            LookupRules::Reverse { rules } => {
                rules.iter().flat_map(|rule| rule.map.values()).collect()
            }
            _ => Vec::new(),
        }
    }

    fn applied(&mut self) -> Vec<&mut Vec<ApplyLookup>> {
        match &mut self.rules {
            LookupRules::Context { rules } | LookupRules::PositionContext { rules } => {
                rules.iter_mut().map(|rule| &mut rule.apply).collect()
            }
            LookupRules::Chain { rules } | LookupRules::PositionChain { rules } => {
                rules.iter_mut().map(|rule| &mut rule.apply).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Leaves only the calls of lookups that `keep` accepts.
    pub(in crate::glyphs) fn retain_calls(&mut self, mut keep: impl FnMut(&str) -> bool) {
        for apply in self.applied() {
            apply.retain(|record| keep(&record.lookup));
        }
    }

    /// Skips every mark in place of those outside a class or a set that has
    /// no glyph left.
    pub(in crate::glyphs) fn skip_marks_of(
        &mut self,
        empty_classes: &BTreeSet<String>,
        empty_sets: &BTreeSet<String>,
    ) {
        let class = self
            .mark_class
            .take_if(|name| empty_classes.contains(name))
            .is_some();
        let set = self
            .mark_set
            .take_if(|name| empty_sets.contains(name))
            .is_some();
        if (class || set) && !self.ignore.contains(&Ignore::Marks) {
            self.ignore.push(Ignore::Marks);
        }
    }

    /// The glyphs of a mark lookup that it attaches.
    pub(in crate::glyphs) fn marks(&self) -> Vec<&String> {
        match &self.rules {
            LookupRules::MarkToBase { marks, .. }
            | LookupRules::MarkToMark { marks, .. }
            | LookupRules::MarkToLigature { marks, .. } => marks.keys().collect(),
            _ => Vec::new(),
        }
    }

    /// The ligatures of a ligature lookup.
    pub(in crate::glyphs) fn ligatures(&self) -> Vec<&String> {
        match &self.rules {
            LookupRules::Ligature { .. } => self.outputs(),
            _ => Vec::new(),
        }
    }
}

fn sequences(rules: &[SequenceRule], has: Has<'_>) -> Vec<SequenceRule> {
    let narrowed = |rule: &SequenceRule| {
        Some(SequenceRule {
            input: positions(&rule.input, has)?,
            apply: rule.apply.clone(),
        })
    };
    rules.iter().filter_map(narrowed).collect()
}

fn chains(rules: &[ChainRule], has: Has<'_>) -> Vec<ChainRule> {
    let narrowed = |rule: &ChainRule| {
        Some(ChainRule {
            before: positions(&rule.before, has)?,
            input: positions(&rule.input, has)?,
            after: positions(&rule.after, has)?,
            apply: rule.apply.clone(),
        })
    };
    rules.iter().filter_map(narrowed).collect()
}

/// A pair of single glyphs wins over the pairs of classes. A pair of classes
/// that has become the same single pair would never apply, and two rules for
/// one pair are an error.
fn pairs(rules: &[PairRule], has: Has<'_>) -> Vec<PairRule> {
    let singles: BTreeSet<_> = rules.iter().filter_map(single_pair).collect();
    rules
        .iter()
        .filter_map(|rule| {
            let narrowed = PairRule {
                left: kept(&rule.left, has),
                right: kept(&rule.right, has),
                ..rule.clone()
            };
            let applies = !narrowed.left.is_empty() && !narrowed.right.is_empty();
            let hidden = single_pair(rule).is_none()
                && single_pair(&narrowed).is_some_and(|pair| singles.contains(&pair));
            (applies && !hidden).then_some(narrowed)
        })
        .collect()
}

type Attached<T> = (BTreeMap<String, super::Mark>, BTreeMap<String, T>);

fn attached<P: Clone>(
    marks: &BTreeMap<String, super::Mark>,
    bases: &BTreeMap<String, BTreeMap<String, P>>,
    has: Has<'_>,
) -> Attached<BTreeMap<String, P>> {
    let marks = keyed(marks, has);
    let mut bases = keyed(bases, has);
    bases.retain(|_, anchors| {
        anchors.retain(|class, _| marks.values().any(|mark| mark.class == *class));
        !anchors.is_empty()
    });
    (marks, bases)
}
