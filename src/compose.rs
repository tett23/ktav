//! Composite font recipes and checks for redistribution of derived fonts.

pub(crate) mod emoji_18;
mod indesign_2027;
mod indesign_2027_emoji;

use crate::{
    DocumentRole, Error, FontInfo, LicenseKind, Origin, Result, license::Reference, sha256,
};

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum CharacterClass {
    Kanji,
    Kana,
    FullwidthPunctuation,
    FullwidthSymbols,
    HalfwidthLatin,
    HalfwidthDigits,
    /// The optional emoji class of ADR 0031. InDesign has no such class.
    Emoji,
}

impl CharacterClass {
    /// Looks up characters measured in InDesign 2027 (22.0.0.104).
    pub fn from_indesign_2027(character: char) -> Option<Self> {
        indesign_2027::classify(character)
    }

    /// Looks up emoji measured in InDesign 2027 (22.0.0.104) with an emoji
    /// face assigned. These characters are absent from the six-class table.
    pub fn from_indesign_2027_emoji(character: char) -> Option<Self> {
        indesign_2027_emoji::classify(character)
    }

    /// Whether the character belongs to the emoji class of ADR 0031: it has
    /// `Emoji` or `Emoji_Component` in Unicode 18.0.0 and is absent from the
    /// six-class table.
    pub fn in_emoji_class(character: char) -> bool {
        emoji_18::in_emoji_class(character)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Adjustment {
    pub font: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characters: Option<String>,
    #[serde(default = "hundred")]
    pub size: f64,
    #[serde(default)]
    pub baseline: f64,
    #[serde(default = "hundred")]
    pub vertical_scale: f64,
    #[serde(default = "hundred")]
    pub horizontal_scale: f64,
    #[serde(default)]
    pub scale_from_center: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub axes: BTreeMap<String, f64>,
}

const fn hundred() -> f64 {
    100.0
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Recipe {
    pub family: String,
    pub kanji: Adjustment,
    pub kana: Adjustment,
    pub fullwidth_punctuation: Adjustment,
    pub fullwidth_symbols: Adjustment,
    pub halfwidth_latin: Adjustment,
    pub halfwidth_digits: Adjustment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<Adjustment>,
    #[serde(default)]
    pub special: Vec<Adjustment>,
}

impl Recipe {
    pub fn parse(input: &str) -> Result<Self> {
        let recipe: Self = toml::from_str(input)
            .map_err(|error| Error::new("invalid_recipe", error.to_string()))?;
        recipe.validate()?;
        Ok(recipe)
    }

    pub fn validate(&self) -> Result<()> {
        if self.family.trim().is_empty() || self.family.chars().any(char::is_control) {
            return Err(invalid_recipe(
                "Choose a family name without control characters.",
            ));
        }
        for (name, adjustment) in self.classes().into_iter().chain(self.emoji_class()) {
            validate_adjustment(name, adjustment, name == "kana")?;
            if adjustment.characters.is_some() {
                return Err(invalid_recipe(format!(
                    "{name} selects a class. Use a special entry to list characters."
                )));
            }
        }
        for adjustment in &self.special {
            validate_adjustment("special", adjustment, true)?;
            adjustment
                .characters
                .as_deref()
                .filter(|characters| !characters.is_empty())
                .ok_or_else(|| invalid_recipe("List characters in each special entry."))?;
        }
        Ok(())
    }

    pub fn font_ids(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        self.classes()
            .into_iter()
            .chain(self.emoji_class())
            .map(|(_, adjustment)| adjustment)
            .chain(&self.special)
            .map(|adjustment| adjustment.font.as_str())
            .filter(|font| seen.insert(*font))
            .collect()
    }

    /// Applies the last matching special entry before using the caller's class.
    pub fn for_character(&self, character: char, class: CharacterClass) -> Result<&Adjustment> {
        if let Some(selected) = self.special.iter().rev().find(|adjustment| {
            adjustment
                .characters
                .as_deref()
                .is_some_and(|text| text.contains(character))
        }) {
            return Ok(selected);
        }
        Ok(match class {
            CharacterClass::Kanji => &self.kanji,
            CharacterClass::Kana => &self.kana,
            CharacterClass::FullwidthPunctuation => &self.fullwidth_punctuation,
            CharacterClass::FullwidthSymbols => &self.fullwidth_symbols,
            CharacterClass::HalfwidthLatin => &self.halfwidth_latin,
            CharacterClass::HalfwidthDigits => &self.halfwidth_digits,
            CharacterClass::Emoji => self
                .emoji
                .as_ref()
                .ok_or_else(|| invalid_recipe("The recipe has no emoji class."))?,
        })
    }

    /// Whether only the emoji class selects the emoji face.
    pub(crate) fn emoji_face_is_dedicated(&self) -> bool {
        self.emoji.as_ref().is_some_and(|emoji| {
            self.classes()
                .into_iter()
                .map(|(_, adjustment)| adjustment)
                .chain(&self.special)
                .all(|adjustment| adjustment.font != emoji.font)
        })
    }

    fn emoji_class(&self) -> Option<(&'static str, &Adjustment)> {
        self.emoji.as_ref().map(|emoji| ("emoji", emoji))
    }

    fn classes(&self) -> [(&'static str, &Adjustment); 6] {
        [
            ("kanji", &self.kanji),
            ("kana", &self.kana),
            ("fullwidth-punctuation", &self.fullwidth_punctuation),
            ("fullwidth-symbols", &self.fullwidth_symbols),
            ("halfwidth-latin", &self.halfwidth_latin),
            ("halfwidth-digits", &self.halfwidth_digits),
        ]
    }
}

fn validate_adjustment(name: &str, adjustment: &Adjustment, center_allowed: bool) -> Result<()> {
    if adjustment.font.trim().is_empty() {
        return Err(invalid_recipe(format!("{name} needs a font ID.")));
    }
    let scales = [
        adjustment.size,
        adjustment.vertical_scale,
        adjustment.horizontal_scale,
    ];
    if scales
        .iter()
        .any(|scale| !scale.is_finite() || *scale <= 0.0)
        || !adjustment.baseline.is_finite()
    {
        return Err(invalid_recipe(format!(
            "{name} needs positive finite sizes and scales, and a finite baseline."
        )));
    }
    if adjustment.scale_from_center && (!center_allowed || adjustment.baseline != 0.0) {
        return Err(invalid_recipe(format!(
            "{name} cannot scale from the center with this class or baseline."
        )));
    }
    for (tag, &value) in &adjustment.axes {
        if tag.len() != 4 || !tag.is_ascii() || !value.is_finite() {
            return Err(invalid_recipe(format!(
                "{name} has an invalid variation axis {tag:?}."
            )));
        }
    }
    Ok(())
}

fn invalid_recipe(message: impl Into<String>) -> Error {
    Error::new("invalid_recipe", message)
}

/// The independently verified edition, font bytes, and upstream documents.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub font: &'a FontInfo,
    pub bytes: &'a [u8],
    pub documents: &'a [SourceDocument<'a>],
    /// None means the RFN declarations for an OFL edition have not been reviewed.
    pub reserved_font_names: Option<&'a [String]>,
}

#[derive(Clone, Copy)]
pub struct SourceDocument<'a> {
    pub path: &'a Path,
    pub bytes: &'a [u8],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PreflightReport {
    pub allowed: bool,
    pub output_license: Option<LicenseKind>,
    pub fonts: Vec<FontPreflight>,
    pub issues: Vec<Issue>,
    pub references: Vec<Reference>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FontPreflight {
    pub id: String,
    pub source: Option<String>,
    pub version: Option<String>,
    pub sha256: String,
    pub license_kind: Option<LicenseKind>,
    pub fs_type: Option<u16>,
    pub documents: Vec<PreflightDocument>,
    pub reserved_font_names: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PreflightDocument {
    pub path: PathBuf,
    pub sha256: String,
    pub role: DocumentRole,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Issue {
    pub font_id: Option<String>,
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositeKind {
    Materialized,
    Virtual,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComposeMode {
    #[default]
    Materialized,
    Virtual,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct VirtualLicenseSummary {
    pub source_licenses: Vec<SourceLicenseRequirement>,
    pub requires_attribution: bool,
    pub requires_notice: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SourceLicenseRequirement {
    pub font_id: String,
    pub license_kind: Option<LicenseKind>,
    pub notice_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VirtualCompositeConfig {
    pub version: u32,
    pub kind: CompositeKind,
    pub family: String,
    pub fallback: Vec<String>,
    pub sources: Vec<VirtualSourceRef>,
    pub recipe: Recipe,
    pub license_requirements: VirtualLicenseSummary,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VirtualSourceRef {
    pub id: String,
    pub sha256: String,
    pub face: u32,
    pub origin: Origin,
    pub family: String,
    pub style: String,
    pub license_kind: Option<LicenseKind>,
}

/// Checks the release conditions for the requested composition without writing files.
pub fn preflight(recipe: &Recipe, sources: &[Source<'_>]) -> Result<PreflightReport> {
    preflight_with_mode(recipe, sources, ComposeMode::Materialized)
}

/// Checks the release conditions for the requested composition mode without writing files.
pub fn preflight_with_mode(
    recipe: &Recipe,
    sources: &[Source<'_>],
    mode: ComposeMode,
) -> Result<PreflightReport> {
    recipe.validate()?;
    Ok(preflight_sources(
        recipe,
        sources,
        SourceIntegrity::Unchecked,
        mode,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceIntegrity {
    Unchecked,
    Verified,
}

/// The preflight result for precisely these inputs and this recipe.
pub(crate) struct ManagedPreflight<'a> {
    input: crate::library::ManagedComposition<'a>,
    report: PreflightReport,
}

impl<'a> ManagedPreflight<'a> {
    pub(crate) fn report(&self) -> &PreflightReport {
        &self.report
    }

    pub(crate) fn into_parts(self) -> (&'a Recipe, &'a [Source<'a>], PreflightReport) {
        (self.input.recipe(), self.input.sources(), self.report)
    }
}

pub(crate) fn prepare_managed_with_mode(
    input: crate::library::ManagedComposition<'_>,
    mode: ComposeMode,
) -> ManagedPreflight<'_> {
    let report = preflight_sources(
        input.recipe(),
        input.sources(),
        SourceIntegrity::Verified,
        mode,
    );
    ManagedPreflight { input, report }
}

fn preflight_sources(
    recipe: &Recipe,
    sources: &[Source<'_>],
    integrity: SourceIntegrity,
    mode: ComposeMode,
) -> PreflightReport {
    let mut report = PreflightReport {
        allowed: false,
        output_license: None,
        fonts: Vec::new(),
        issues: Vec::new(),
        references: Vec::new(),
    };
    let mut by_id = BTreeMap::new();
    let mut ambiguous_ids = BTreeSet::new();
    for source in sources {
        let id = source.font.id.as_str();
        if by_id.insert(id, source).is_some() {
            ambiguous_ids.insert(id);
        }
    }
    for id in recipe.font_ids() {
        if ambiguous_ids.contains(id) {
            report.issues.push(issue(
                Some(id),
                "ambiguous_font_source",
                "More than one source has this ID.",
            ));
        } else if let Some(source) = by_id.get(id) {
            report.fonts.push(inspect_source_with_integrity(
                source,
                &recipe.family,
                &mut report.issues,
                integrity,
                mode,
            ));
        } else {
            report.issues.push(issue(
                Some(id),
                "missing_font_source",
                "The recipe source is unavailable.",
            ));
        }
    }

    if mode == ComposeMode::Virtual {
        let mut seen_kinds = Vec::new();
        for kind in report.fonts.iter().filter_map(|font| font.license_kind) {
            if !seen_kinds.contains(&kind) {
                seen_kinds.push(kind);
                report.references.extend(license_references(kind));
            }
        }
        if report.issues.is_empty() {
            report.allowed = true;
        }
        return report;
    }

    let candidate = report.fonts.first().and_then(|font| font.license_kind);
    if let Some(kind) = candidate
        && crate::license::policy(kind).is_some_and(|policy| policy.allows_modification)
        && report
            .fonts
            .iter()
            .all(|font| font.license_kind == candidate)
    {
        report.references.extend(license_references(kind));
        if report.issues.is_empty() {
            report.allowed = true;
            report.output_license = candidate;
        }
    } else {
        report.issues.push(issue(
            None,
            "license_combination_unverified",
            "Only confirmed OFL 1.1 sources together, or confirmed MIT sources together, have a composition rule.",
        ));
    }
    report
}

pub(crate) fn inspect_source(
    source: &Source<'_>,
    family: &str,
    issues: &mut Vec<Issue>,
) -> FontPreflight {
    inspect_source_with_integrity(
        source,
        family,
        issues,
        SourceIntegrity::Unchecked,
        ComposeMode::Materialized,
    )
}

fn inspect_source_with_integrity(
    source: &Source<'_>,
    family: &str,
    issues: &mut Vec<Issue>,
    integrity: SourceIntegrity,
    mode: ComposeMode,
) -> FontPreflight {
    let font = source.font;
    let id = Some(font.id.as_str());
    if font.family.trim().to_lowercase() == family.trim().to_lowercase() {
        issues.push(issue(
            id,
            "family_name_conflict",
            "Choose a new family name for the composite font.",
        ));
    }
    if !font.available {
        issues.push(issue(
            id,
            "font_unavailable",
            "The selected edition is unavailable.",
        ));
    }
    let is_macos_bundled_system =
        font.origin == Origin::System && crate::system::is_macos_bundled(&font.path);
    match mode {
        ComposeMode::Materialized => {
            if font
                .source
                .as_ref()
                .is_none_or(|value| value.trim().is_empty())
                || font
                    .version
                    .as_ref()
                    .is_none_or(|value| value.trim().is_empty())
                || font.license_unconfirmed
                || !font
                    .license_kind
                    .and_then(crate::license::policy)
                    .is_some_and(|policy| policy.allows_modification)
            {
                issues.push(issue(
                    id,
                    "font_license_unverified",
                    "The source, edition, and composition license must be verified.",
                ));
            }
        }
        ComposeMode::Virtual => {
            if !is_macos_bundled_system
                && (font.license_unconfirmed
                    || font.license_kind.and_then(crate::license::policy).is_none())
            {
                issues.push(issue(
                    id,
                    "font_license_unverified",
                    "The source license must be verified for virtual composition.",
                ));
            }
        }
    }
    let fs_type = if integrity == SourceIntegrity::Unchecked && sha256(source.bytes) != font.sha256
    {
        issues.push(issue(
            id,
            "font_changed",
            "The font bytes do not match this edition.",
        ));
        None
    } else {
        inspect_fs_type(source, issues, mode)
    };

    let documents = inspect_documents(
        source,
        issues,
        integrity,
        is_macos_bundled_system && mode == ComposeMode::Virtual,
    );
    let reserved_font_names =
        if mode == ComposeMode::Materialized && font.license_kind == Some(LicenseKind::Ofl11) {
            inspect_reserved_names(source, family, issues)
        } else {
            source
                .reserved_font_names
                .map(<[String]>::to_vec)
                .unwrap_or_default()
        };
    FontPreflight {
        id: font.id.clone(),
        source: font.source.clone(),
        version: font.version.clone(),
        sha256: font.sha256.clone(),
        license_kind: font.license_kind,
        fs_type,
        documents,
        reserved_font_names,
    }
}

fn inspect_fs_type(source: &Source<'_>, issues: &mut Vec<Issue>, mode: ComposeMode) -> Option<u16> {
    let id = Some(source.font.id.as_str());
    let purpose = match mode {
        ComposeMode::Materialized => crate::FontPurpose::Compose,
        ComposeMode::Virtual => crate::FontPurpose::Project,
    };
    match crate::purpose::metrics(source.bytes, source.font.face) {
        Some((version, flags)) => {
            if let Some(reason) = crate::purpose::embedding_restriction(version, flags, purpose) {
                issues.push(issue(
                    id,
                    if reason == "embedding_unverified" {
                        reason
                    } else {
                        "embedding_restriction"
                    },
                    format!(
                        "Review how to preserve the embedding restrictions in fsType 0x{flags:04X}."
                    ),
                ));
            }
            Some(flags)
        }
        None => {
            issues.push(issue(
                id,
                "embedding_unverified",
                "Could not verify OpenType fsType.",
            ));
            None
        }
    }
}

fn inspect_documents(
    source: &Source<'_>,
    issues: &mut Vec<Issue>,
    integrity: SourceIntegrity,
    skip_missing_license_text: bool,
) -> Vec<PreflightDocument> {
    let id = Some(source.font.id.as_str());
    let requires_license_text = !skip_missing_license_text
        && source
            .font
            .license_kind
            .and_then(crate::license::policy)
            .is_none_or(|policy| policy.requires_license_text);
    if requires_license_text
        && !source
            .font
            .licenses
            .iter()
            .any(|document| document.role == DocumentRole::License)
    {
        issues.push(issue(
            id,
            "license_document_missing",
            "The edition has no verified license text.",
        ));
    }
    let mut checked = Vec::new();
    for document in source
        .font
        .licenses
        .iter()
        .filter(|document| document.role != DocumentRole::Private)
    {
        let Some(input) = source
            .documents
            .iter()
            .find(|input| input.path == document.path)
        else {
            issues.push(issue(
                id,
                "license_document_missing",
                format!("Missing {}.", document.path.display()),
            ));
            continue;
        };
        if input.bytes.is_empty()
            || (integrity == SourceIntegrity::Unchecked && sha256(input.bytes) != document.sha256)
        {
            issues.push(issue(
                id,
                "license_document_changed",
                format!("Bytes do not match {}.", document.path.display()),
            ));
            continue;
        }
        checked.push(PreflightDocument {
            path: document.path.clone(),
            sha256: document.sha256.clone(),
            role: document.role,
        });
    }
    checked
}

fn inspect_reserved_names(
    source: &Source<'_>,
    family: &str,
    issues: &mut Vec<Issue>,
) -> Vec<String> {
    let id = Some(source.font.id.as_str());
    let Some(names) = source.reserved_font_names else {
        issues.push(issue(
            id,
            "rfn_unverified",
            "Review the Reserved Font Name declarations for this edition.",
        ));
        return Vec::new();
    };
    let family: BTreeSet<_> = words(family).collect();
    for name in names {
        let mut reserved = words(name).peekable();
        if reserved.peek().is_none() {
            issues.push(issue(
                id,
                "rfn_unverified",
                "A recorded Reserved Font Name is empty.",
            ));
        } else if reserved.any(|word| family.contains(&word)) {
            issues.push(issue(
                id,
                "reserved_font_name",
                format!("The family name uses Reserved Font Name {name:?}."),
            ));
        }
    }
    names.to_vec()
}

fn words(name: &str) -> impl Iterator<Item = String> {
    name.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

pub(crate) fn license_references(kind: LicenseKind) -> Vec<Reference> {
    match kind {
        LicenseKind::Ofl11 => vec![
            Reference {
                rule: "OFL 1.1 Conditions 2, 3, and 5",
                url: "https://openfontlicense.org/open-font-license-official-text/",
            },
            Reference {
                rule: "OFL FAQ 3.2 and 5.1–5.8",
                url: "https://openfontlicense.org/ofl-faq/",
            },
        ],
        _ => crate::license::references_for(kind, crate::license::Use::Bundled),
    }
}

pub(crate) fn issue(id: Option<&str>, code: &'static str, message: impl Into<String>) -> Issue {
    Issue {
        font_id: id.map(str::to_owned),
        code,
        message: message.into(),
    }
}
