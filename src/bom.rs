//! A bill of materials for the fonts in one output, as CycloneDX 1.6 JSON (ADR 0093).

use crate::{
    EmbeddedLicense, EmbeddingFlags, Error, FontInfo, FontSelection, FontSelectionBasis, Library,
    LicenseKind, Origin, Result,
    catalog::Catalog,
    font_data, imports, license,
    permissions::{self, PermissionUse, ProjectFont},
    sfnt, sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const NOTICE: &str = "This lists what ktav checked. It is not legal advice and does not guarantee that the use is permitted.";
const SCOPE: &str = "Fonts that Golem embedded or bundled, and fonts inside placed PDF figures. Text drawn as outlines and fonts inside SVG figures are not listed.";
const DOCUMENT_COMMENT: &str = "Read by ktav in the project. Not attached to this artifact.";
const MACOS_LICENSE: &str = "macOS Software License Agreement";

/// The fonts of one output. Golem's font plan also has `role` and `documents`,
/// which the list does not use.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BomInput {
    version: u32,
    target: String,
    generator: Tool,
    artifact: Option<Artifact>,
    fonts: Vec<BomFont>,
    figure_fonts: Vec<FigureFont>,
}

#[derive(Deserialize)]
struct Tool {
    name: String,
    version: String,
}

#[derive(Deserialize)]
struct Artifact {
    name: String,
    sha256: String,
}

#[derive(Deserialize)]
struct BomFont {
    target: String,
    #[serde(flatten)]
    font: ProjectFont,
    #[serde(rename = "use")]
    usage: PermissionUse,
    id: Option<String>,
}

#[derive(Deserialize)]
struct FigureFont {
    figure: String,
    sha256: String,
    names: Vec<String>,
}

impl BomInput {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let input: Self =
            serde_json::from_slice(bytes).map_err(|error| invalid_input(error.to_string()))?;
        input.validate()?;
        Ok(input)
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(invalid_input(format!(
                "Expected input version 1, found {}.",
                self.version
            )));
        }
        let format = target_format(&self.target)
            .ok_or_else(|| invalid_input(format!("Unknown target {:?}.", self.target)))?;
        for font in &self.fonts {
            let path = font.font.path.display();
            if font.target != self.target {
                return Err(invalid_input(format!(
                    "{path} has the target {:?}, but the output is {:?}.",
                    font.target, self.target
                )));
            }
            if font.usage.output().0 != format {
                return Err(invalid_input(format!(
                    "{path} has the use {}, which {:?} does not have.",
                    use_name(font.usage),
                    self.target
                )));
            }
        }
        let files = self
            .artifact
            .iter()
            .map(|artifact| (&artifact.name, &artifact.sha256))
            .chain(
                self.figure_fonts
                    .iter()
                    .map(|figure| (&figure.figure, &figure.sha256)),
            );
        for (path, digest) in files {
            if file_name(Path::new(path)).is_none() {
                return Err(invalid_input(format!("{path:?} has no file name.")));
            }
            permissions::validate_digest(digest)
                .map_err(|error| invalid_input(format!("{path}: {error}")))?;
        }
        Ok(())
    }
}

fn invalid_input(message: impl Into<String>) -> Error {
    Error::new("invalid_bom_input", message)
}

fn target_format(target: &str) -> Option<license::Format> {
    match target {
        "pdf" | "pdf-screen" => Some(license::Format::Pdf),
        "html" => Some(license::Format::Html),
        "epub" => Some(license::Format::Epub),
        _ => target
            .strip_prefix("pdf:")
            .filter(|name| !name.is_empty())
            .map(|_| license::Format::Pdf),
    }
}

fn use_name(usage: PermissionUse) -> &'static str {
    match usage {
        PermissionUse::PdfSubset => "pdf-subset",
        PermissionUse::PdfWhole => "pdf-whole",
        PermissionUse::HtmlBundle => "html-bundle",
        PermissionUse::EpubBundle => "epub-bundle",
    }
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

/// What ktav found out about a font.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Check {
    Checked(BTreeSet<Basis>),
    UserDeclared,
    Refused(BTreeSet<String>),
    NotExamined,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Basis {
    Catalog,
    EmbeddedLicense,
    ProjectDocument,
    MacosLicense,
}

impl Basis {
    fn name(self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::EmbeddedLicense => "embedded-license",
            Self::ProjectDocument => "project-document",
            Self::MacosLicense => "macos-license",
        }
    }
}

impl Check {
    fn name(&self) -> &'static str {
        match self {
            Self::Checked(_) => "checked",
            Self::UserDeclared => "user-declared",
            Self::Refused(_) => "refused",
            Self::NotExamined => "not-examined",
        }
    }

    /// The bases, and the reasons of a refusal.
    fn details(&self) -> (Vec<&str>, Vec<&str>) {
        match self {
            Self::Checked(bases) => (bases.iter().map(|basis| basis.name()).collect(), vec![]),
            Self::UserDeclared => (vec!["user-permission"], vec![]),
            Self::Refused(reasons) => (vec![], reasons.iter().map(String::as_str).collect()),
            Self::NotExamined => (vec![], vec![]),
        }
    }

    fn strength(&self) -> u8 {
        match self {
            Self::Refused(_) => 0,
            Self::UserDeclared => 1,
            Self::Checked(_) => 2,
            Self::NotExamined => 3,
        }
    }
}

/// The result for one copy of a font, or for several copies together.
struct Finding {
    check: Check,
    licenses: BTreeSet<LicenseName>,
    rules: BTreeSet<&'static str>,
    /// File names and digests of the project documents that ktav read.
    documents: BTreeSet<(String, String)>,
    /// Publishers and source URLs of the matching catalog editions.
    publishers: BTreeSet<(String, Option<String>)>,
}

impl Finding {
    fn new(check: Check) -> Self {
        Self {
            check,
            licenses: BTreeSet::new(),
            rules: BTreeSet::new(),
            documents: BTreeSet::new(),
            publishers: BTreeSet::new(),
        }
    }

    /// Keeps the weaker result, or everything from two equal results.
    fn weakest(mut self, mut other: Self) -> Self {
        match self.check.strength().cmp(&other.check.strength()) {
            Ordering::Less => self,
            Ordering::Greater => other,
            Ordering::Equal => {
                match (&mut self.check, &mut other.check) {
                    (Check::Checked(all), Check::Checked(more)) => all.append(more),
                    (Check::Refused(all), Check::Refused(more)) => all.append(more),
                    _ => {}
                }
                self.licenses.append(&mut other.licenses);
                self.rules.append(&mut other.rules);
                self.documents.append(&mut other.documents);
                self.publishers.append(&mut other.publishers);
                self
            }
        }
    }

    fn supplier(&self) -> Option<Supplier> {
        let names: BTreeSet<_> = self.publishers.iter().map(|(name, _)| name).collect();
        let without_url = self.publishers.iter().any(|(_, url)| url.is_none());
        match names.into_iter().collect::<Vec<_>>().as_slice() {
            [name] if without_url => Some(Supplier {
                name: (*name).clone(),
            }),
            _ => None,
        }
    }

    fn external_references(&self) -> Vec<ExternalReference> {
        let urls: BTreeSet<_> = self
            .publishers
            .iter()
            .filter_map(|(_, url)| url.as_ref())
            .collect();
        urls.into_iter()
            .map(|url| ExternalReference {
                kind: "distribution",
                url: url.clone(),
                comment: None,
                hashes: Vec::new(),
            })
            .chain(
                self.documents
                    .iter()
                    .map(|(name, digest)| ExternalReference {
                        kind: "license",
                        url: percent_encode(name, ""),
                        comment: Some(DOCUMENT_COMMENT),
                        hashes: hashes(digest),
                    }),
            )
            .collect()
    }
}

/// What the file says about one of its faces. The catalog has no effect on it.
struct FaceRecord {
    name: String,
    version: Option<String>,
    media_type: &'static str,
    copyright: Option<String>,
    postscript_name: Option<String>,
    fs_type: Option<u16>,
}

impl FaceRecord {
    /// `None` when the file is not the one in the input, or `license check` cannot read it.
    fn read(root: &Path, font: &ProjectFont) -> Option<Self> {
        let bytes = permissions::project_bytes(root, &font.path)
            .ok()
            .filter(|bytes| sha256(bytes) == font.sha256)?;
        let face = crate::read_faces(&bytes)
            .ok()?
            .into_iter()
            .find(|face| face.face == font.face)?;
        let names = font_data::Face::from_index(&bytes, font.face)
            .ok()?
            .name()
            .ok()?;
        let fs_type = match EmbeddedLicense::from_bytes(&bytes, font.face, false).fs_type {
            EmbeddingFlags::Value(flags) => Some(flags),
            EmbeddingFlags::Missing | EmbeddingFlags::Unreadable => None,
        };
        Some(Self {
            name: format!("{} {}", face.family, face.style),
            version: face.version,
            media_type: match bytes.get(..4) {
                Some(b"OTTO") => "font/otf",
                Some(b"ttcf") => "font/collection",
                _ => "font/ttf",
            },
            copyright: sfnt::name(&names, sfnt::COPYRIGHT_NOTICE),
            postscript_name: sfnt::name(&names, sfnt::POSTSCRIPT_NAME),
            fs_type,
        })
    }
}

/// Writes the list for the output that `input` describes, as JSON.
///
/// With `require_approved`, a font that is not approved for its use is an error.
pub fn write(
    library: &Library,
    project: &Path,
    input: &[u8],
    require_approved: bool,
) -> Result<String> {
    let input = BomInput::parse(input)?;
    let root = permissions::project_root(project)?;
    let catalog = Catalog::open_dir(library.catalog_dir())?;

    // The roles of a font do not matter, so the same file is checked once.
    let fonts: BTreeMap<_, _> = input
        .fonts
        .iter()
        .map(|entry| {
            let ProjectFont { path, face, sha256 } = &entry.font;
            ((sha256, *face, entry.usage, path, &entry.id), entry)
        })
        .collect();
    let checked = fonts
        .into_values()
        .map(|entry| Ok((entry, examine(library, &catalog, &root, entry)?)))
        .collect::<Result<Vec<_>>>()?;
    if require_approved {
        require_approval(&checked)?;
    }

    let mut editions = BTreeMap::<_, Vec<_>>::new();
    for (entry, finding) in checked {
        editions
            .entry((&entry.font.sha256, entry.font.face, entry.usage))
            .or_default()
            .push((&entry.font, finding));
    }
    let components = editions
        .into_iter()
        .map(|((_, _, usage), copies)| font_component(&root, usage, copies))
        .chain(figure_components(&input.figure_fonts).map(Ok))
        .map(|component| component.map(|component| (component.bom_ref.clone(), component)))
        .collect::<Result<BTreeMap<_, _>>>()?;

    let document = Document {
        bom_format: "CycloneDX",
        spec_version: "1.6",
        version: 1,
        metadata: metadata(&input, catalog.version()),
        components: components.into_values().collect(),
    };
    Ok(serde_json::to_string_pretty(&document)?)
}

/// Asks the same question as `license check --project`.
fn examine(library: &Library, catalog: &Catalog, root: &Path, entry: &BomFont) -> Result<Finding> {
    let id = entry.id.as_deref();
    let report = library.check_project_license(root, &entry.font, entry.usage, id)?;
    let row = &report.fonts[0];
    match &row.selection {
        Some(FontSelection::Enabled) => {}
        Some(FontSelection::Disabled(reason)) => {
            return Ok(Finding::new(Check::Refused([reason.clone()].into())));
        }
        None => {
            return Err(Error::new(
                "invalid_font_use",
                "ktav has no decision for this use.",
            ));
        }
    }
    let licenses = row.license_kind.and_then(spdx_id).map(LicenseName::Id);
    let (basis, edition) = match row.selection_basis {
        Some(FontSelectionBasis::ManualPermission) => {
            return Ok(Finding {
                licenses: licenses.into_iter().collect(),
                ..Finding::new(Check::UserDeclared)
            });
        }
        Some(FontSelectionBasis::MacosSla) => (Basis::MacosLicense, None),
        Some(FontSelectionBasis::ProjectDocument) => (Basis::ProjectDocument, None),
        None => match library.licensed_edition(&entry.font, id)? {
            Some(edition) if matches!(edition.origin, Origin::Catalog | Origin::Local) => {
                (Basis::Catalog, Some(edition))
            }
            _ => (Basis::EmbeddedLicense, None),
        },
    };
    Ok(Finding {
        check: Check::Checked([basis].into()),
        licenses: match basis {
            Basis::MacosLicense => [LicenseName::Name(MACOS_LICENSE)].into(),
            _ => licenses.into_iter().collect(),
        },
        rules: row
            .references
            .iter()
            .map(|reference| reference.url)
            .collect(),
        documents: row
            .evidence_documents
            .iter()
            .filter(|_| basis == Basis::ProjectDocument)
            .filter_map(|document| Some((file_name(&document.path)?, document.sha256.clone())))
            .collect(),
        publishers: edition.map_or_else(BTreeSet::new, |edition| publishers(catalog, &edition)),
    })
}

/// The publishers of a catalog edition, or of the editions that a registered font matched.
fn publishers(catalog: &Catalog, edition: &FontInfo) -> BTreeSet<(String, Option<String>)> {
    catalog
        .fonts()
        .iter()
        .filter(|font| match edition.origin {
            Origin::Catalog => font.id == edition.id,
            _ => font.sha256 == edition.sha256 && font.face == edition.face,
        })
        .filter_map(|font| {
            let url = font
                .source_url
                .as_deref()
                .filter(|url| imports::check_source_url(url).is_ok() && has_valid_escapes(url))
                .map(|url| percent_encode(url, ":/?#@!$&'()*+,;=%"));
            Some((font.source.clone()?, url))
        })
        .collect()
}

/// Whether each `%` starts an escape and at most one `#` starts a fragment.
fn has_valid_escapes(url: &str) -> bool {
    let is_escape = |rest: &str| {
        let digits = rest.as_bytes().get(..2);
        digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    };
    url.split('%').skip(1).all(is_escape) && url.matches('#').count() <= 1
}

fn require_approval(checked: &[(&BomFont, Finding)]) -> Result<()> {
    let refused: Vec<_> = checked
        .iter()
        .filter(|(_, finding)| matches!(finding.check, Check::Refused(_)))
        .map(|(entry, finding)| {
            let (_, reasons) = finding.check.details();
            format!("{} ({})", entry.font.path.display(), reasons.join(", "))
        })
        .collect();
    if refused.is_empty() {
        return Ok(());
    }
    Err(Error::new(
        "font_not_approved",
        format!(
            "These fonts are not approved for their use: {}. Run ktav license check --project for each font.",
            refused.join(", ")
        ),
    ))
}

/// The SPDX identifier of a license that ktav can tell.
fn spdx_id(kind: LicenseKind) -> Option<&'static str> {
    match kind {
        LicenseKind::Ufl10 => Some("Ubuntu-font-1.0"),
        _ => license::policy(kind).map(|policy| policy.id),
    }
}

/// Percent-encodes every byte except ASCII letters, digits, `-._~` and `keep`.
fn percent_encode(text: &str, keep: &str) -> String {
    text.bytes()
        .map(|byte| {
            let character = char::from(byte);
            if byte.is_ascii_alphanumeric()
                || "-._~".contains(character)
                || keep.contains(character)
            {
                character.to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn font_component(
    root: &Path,
    usage: PermissionUse,
    copies: Vec<(&ProjectFont, Finding)>,
) -> Result<Component> {
    let (font, _) = copies[0];
    let files: BTreeSet<_> = copies
        .iter()
        .filter_map(|(font, _)| file_name(&font.path))
        .collect();
    let record = copies
        .iter()
        .find_map(|(font, _)| FaceRecord::read(root, font));
    let finding = copies
        .into_iter()
        .map(|(_, finding)| finding)
        .reduce(Finding::weakest)
        .expect("an edition has a copy");
    let checked = matches!(finding.check, Check::Checked(_));
    if record.is_none() && !matches!(finding.check, Check::Refused(_)) {
        return Err(Error {
            path: Some(font.path.clone()),
            ..Error::new(
                "font_changed",
                "The font changed while ktav was reading it.",
            )
        });
    }

    let (bases, reasons) = finding.check.details();
    let record = record.as_ref();
    let face = font.face.to_string();
    let fs_type = record
        .and_then(|record| record.fs_type)
        .map(|flags| flags.to_string());
    let postscript_name = record.and_then(|record| record.postscript_name.as_deref());
    let properties = properties([
        ("ktav:check", vec![finding.check.name()]),
        ("ktav:basis", bases),
        ("ktav:reason", reasons),
        ("ktav:use", vec![use_name(usage)]),
        ("ktav:file", files.iter().map(String::as_str).collect()),
        ("ktav:face", vec![&face]),
        (
            "ktav:postscript-name",
            postscript_name.into_iter().collect(),
        ),
        ("ktav:fs-type", fs_type.as_deref().into_iter().collect()),
        ("ktav:rule", finding.rules.iter().copied().collect()),
    ]);
    Ok(Component {
        supplier: finding.supplier(),
        version: record.and_then(|record| record.version.clone()),
        media_type: record.map(|record| record.media_type),
        hashes: hashes(&font.sha256),
        licenses: finding
            .licenses
            .iter()
            .map(|name| LicenseChoice {
                license: License {
                    name: *name,
                    acknowledgement: "declared",
                },
            })
            .collect(),
        copyright: record
            .filter(|_| checked)
            .and_then(|record| record.copyright.clone()),
        external_references: finding.external_references(),
        properties,
        ..Component::file(
            format!("font:{}:{face}:{}", font.sha256, use_name(usage)),
            record
                .map(|record| record.name.clone())
                .or_else(|| files.first().cloned())
                .unwrap_or_default(),
        )
    })
}

/// One component for each figure and font name. Copies of a figure share them.
fn figure_components(figures: &[FigureFont]) -> impl Iterator<Item = Component> {
    let mut fonts = BTreeMap::<_, BTreeSet<String>>::new();
    for figure in figures {
        for name in &figure.names {
            fonts
                .entry((&figure.sha256, name))
                .or_default()
                .extend(file_name(Path::new(&figure.figure)));
        }
    }
    fonts.into_iter().map(|((digest, name), files)| Component {
        properties: properties([
            ("ktav:check", vec![Check::NotExamined.name()]),
            ("ktav:figure", files.iter().map(String::as_str).collect()),
            ("ktav:figure-sha256", vec![digest]),
        ]),
        ..Component::file(format!("figure-font:{digest}:{name}"), name.clone())
    })
}

fn metadata(input: &BomInput, catalog_version: Option<&str>) -> Metadata {
    let tool = |name: &str, version: &str| ToolComponent {
        kind: "application",
        name: name.to_owned(),
        version: version.to_owned(),
    };
    Metadata {
        tools: Tools {
            components: vec![
                tool(&input.generator.name, &input.generator.version),
                tool("ktav", env!("CARGO_PKG_VERSION")),
            ],
        },
        component: input.artifact.as_ref().map(|artifact| Component {
            media_type: match target_format(&input.target) {
                Some(license::Format::Pdf) => Some("application/pdf"),
                Some(license::Format::Epub) => Some("application/epub+zip"),
                _ => None,
            },
            hashes: hashes(&artifact.sha256),
            ..Component::file(
                "artifact".into(),
                file_name(Path::new(&artifact.name)).unwrap_or_default(),
            )
        }),
        properties: properties([
            ("ktav:target", vec![input.target.as_str()]),
            (
                "ktav:catalog-version",
                catalog_version.into_iter().collect(),
            ),
            ("ktav:notice", vec![NOTICE]),
            ("ktav:scope", vec![SCOPE]),
        ]),
    }
}

/// Lists each name with its values in order.
fn properties<const N: usize>(values: [(&'static str, Vec<&str>); N]) -> Vec<Property> {
    values
        .into_iter()
        .flat_map(|(name, mut values)| {
            values.sort_unstable();
            values.into_iter().map(move |value| Property {
                name,
                value: value.to_owned(),
            })
        })
        .collect()
}

fn hashes(digest: &str) -> Vec<Hash> {
    vec![Hash {
        alg: "SHA-256",
        content: digest.to_owned(),
    }]
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    bom_format: &'static str,
    spec_version: &'static str,
    version: u32,
    metadata: Metadata,
    components: Vec<Component>,
}

#[derive(Serialize)]
struct Metadata {
    tools: Tools,
    #[serde(skip_serializing_if = "Option::is_none")]
    component: Option<Component>,
    properties: Vec<Property>,
}

#[derive(Serialize)]
struct Tools {
    components: Vec<ToolComponent>,
}

#[derive(Serialize)]
struct ToolComponent {
    #[serde(rename = "type")]
    kind: &'static str,
    name: String,
    version: String,
}

#[derive(Serialize)]
struct Component {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "bom-ref")]
    bom_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    supplier: Option<Supplier>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(rename = "mime-type", skip_serializing_if = "Option::is_none")]
    media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hashes: Vec<Hash>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    licenses: Vec<LicenseChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    copyright: Option<String>,
    #[serde(rename = "externalReferences", skip_serializing_if = "Vec::is_empty")]
    external_references: Vec<ExternalReference>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    properties: Vec<Property>,
}

impl Component {
    fn file(bom_ref: String, name: String) -> Self {
        Self {
            kind: "file",
            bom_ref,
            supplier: None,
            name,
            version: None,
            media_type: None,
            hashes: Vec::new(),
            licenses: Vec::new(),
            copyright: None,
            external_references: Vec::new(),
            properties: Vec::new(),
        }
    }
}

#[derive(Serialize)]
struct Supplier {
    name: String,
}

#[derive(Serialize)]
struct Hash {
    alg: &'static str,
    content: String,
}

#[derive(Serialize)]
struct LicenseChoice {
    license: License,
}

#[derive(Serialize)]
struct License {
    #[serde(flatten)]
    name: LicenseName,
    acknowledgement: &'static str,
}

/// An SPDX identifier, or the name of a license that has none.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
enum LicenseName {
    Id(&'static str),
    Name(&'static str),
}

#[derive(Serialize)]
struct ExternalReference {
    #[serde(rename = "type")]
    kind: &'static str,
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hashes: Vec<Hash>,
}

#[derive(Serialize)]
struct Property {
    name: &'static str,
    value: String,
}
