use crate::cache::{Cache, FetchResult};
use crate::catalog::Catalog;
use crate::compose::{self, CharacterClass, PreflightReport, Recipe, Source, SourceDocument};
use crate::compose_ttf::{self, Allocation, Export};
use crate::embedded_license::EmbeddedLicense;
use crate::imports::Imports;
use crate::license::{self, Format, LicenseReport, Use};
use crate::local::LocalStore;
use crate::matching::{Match, resolve, verified_license};
use crate::{CopyResult, DocumentRole, Error, FontInfo, LicenseKind, Origin, Result, search};
use read_fonts::{FontRef, TableProvider, tables::cmap::CmapIterLimits, types::GlyphId};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// The shared management directory used by the CLI and GUI.
pub fn default_state_dir() -> Result<PathBuf> {
    dirs::data_local_dir()
        .map(|directory| directory.join("ktav"))
        .ok_or_else(|| Error::new("state_dir_unavailable", "Choose a ktav state directory"))
}

pub struct Library {
    state_dir: PathBuf,
    local: LocalStore,
    imports: Imports,
}

#[derive(Debug, Serialize)]
pub struct InstallResult {
    pub font_id: String,
    pub font: PathBuf,
    pub documents: Vec<PathBuf>,
    #[serde(flatten)]
    pub files: CopyResult,
}

/// One search row, with project selection independent of file availability.
#[derive(Clone, Debug, Serialize)]
pub struct FontSearchEntry {
    #[serde(flatten)]
    pub font: FontInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded_license: Option<EmbeddedLicense>,
    pub selection: FontSelection,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub license_texts: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "status", content = "reason")]
pub enum FontSelection {
    Enabled,
    Disabled(String),
}

/// Results from all retrieved sources. System enumeration can emit a diagnostic
/// without discarding results from the catalog or the local library.
#[derive(Clone, Debug)]
pub struct FontSearchResult {
    pub fonts: Vec<FontSearchEntry>,
    pub diagnostics: Vec<Error>,
}

impl FontSearchEntry {
    fn new(
        font: FontInfo,
        embedded_license: Option<EmbeddedLicense>,
        license_texts: Vec<String>,
    ) -> Self {
        let selection = if !font.available {
            FontSelection::Disabled("font_unavailable".into())
        } else if let Some(embedded) = &embedded_license {
            if embedded.kind.is_some() {
                FontSelection::Enabled
            } else {
                FontSelection::Disabled(format!("embedded_license_{}", embedded.status.name()))
            }
        } else if font.license_unconfirmed || font.license_kind.is_none() {
            FontSelection::Disabled("license_unconfirmed".into())
        } else {
            FontSelection::Enabled
        };
        Self {
            font,
            embedded_license,
            selection,
            license_texts,
        }
    }
}

impl Library {
    pub fn open(state_dir: &Path) -> Result<Self> {
        Ok(Self {
            state_dir: state_dir.to_path_buf(),
            local: LocalStore::open(state_dir)?,
            imports: Imports::open(state_dir)?,
        })
    }

    pub fn local(&self) -> &LocalStore {
        &self.local
    }

    pub fn imports(&self) -> &Imports {
        &self.imports
    }

    pub fn set_license(&self, id: &str, path: &Path) -> Result<FontInfo> {
        if id.starts_with("import-") {
            self.imports.set_license(id, path)
        } else {
            self.local.set_license(id, path)
        }
    }

    pub fn search(&self, query: Option<&str>, origin: Option<Origin>) -> Result<Vec<FontInfo>> {
        Ok(self
            .search_details(query, origin, false)?
            .fonts
            .into_iter()
            .map(|entry| entry.font)
            .collect())
    }

    /// Search every requested font source and report unavailable system enumeration.
    pub fn search_details(
        &self,
        query: Option<&str>,
        origin: Option<Origin>,
        license_text: bool,
    ) -> Result<FontSearchResult> {
        let mut fonts = Vec::new();
        if matches!(origin, None | Some(Origin::Catalog)) {
            let catalog = Catalog::open(&self.state_dir)?;
            for font in search(catalog.fonts(), query, origin) {
                let license_texts = catalog_license_texts(&catalog, font, license_text)?;
                fonts.push(FontSearchEntry::new(font.clone(), None, license_texts));
            }
        }
        if matches!(origin, None | Some(Origin::Local)) {
            let local = self.local.fonts()?;
            fonts.extend(
                search(&local, query, origin)
                    .into_iter()
                    .cloned()
                    .map(|font| FontSearchEntry::new(font, None, Vec::new())),
            );
        }
        if matches!(origin, None | Some(Origin::Local | Origin::Import)) {
            let imports = self.imports.fonts()?;
            fonts.extend(
                search(&imports, query, origin)
                    .into_iter()
                    .cloned()
                    .map(|font| {
                        let license = EmbeddedLicense::from_font(&font, license_text);
                        FontSearchEntry::new(font, Some(license), Vec::new())
                    }),
            );
        }
        let mut diagnostics = Vec::new();
        if matches!(origin, None | Some(Origin::System)) {
            match crate::system::fonts(query, license_text) {
                Ok(system_fonts) => {
                    fonts.extend(system_fonts.into_iter().map(|(font, license)| {
                        FontSearchEntry::new(font, Some(license), Vec::new())
                    }))
                }
                Err(error) if origin.is_none() => diagnostics.push(error),
                Err(error) => return Err(error),
            }
        }
        Ok(FontSearchResult { fonts, diagnostics })
    }

    /// Inspect the precise font edition and include the embedded text on system and imported fonts.
    pub fn font_details(&self, id: &str) -> Result<FontSearchEntry> {
        if id.starts_with("system-") {
            return system_font(id, true);
        }
        let font = self.font(id)?;
        let embedded =
            (font.origin == Origin::Import).then(|| EmbeddedLicense::from_font(&font, true));
        Ok(FontSearchEntry::new(font, embedded, Vec::new()))
    }

    pub fn font(&self, id: &str) -> Result<FontInfo> {
        if id.starts_with("system-") {
            return Ok(system_font(id, false)?.font);
        }
        if id.starts_with("import-") {
            return self.imports.font(id);
        }
        if id.starts_with("local-") {
            return self.local.font(id);
        }
        let catalog = Catalog::open(&self.state_dir)?;
        if let Some(font) = catalog.fonts().iter().find(|font| font.id == id) {
            return Ok(font.clone());
        }
        self.local.font(id)
    }

    pub fn copy(&self, id: &str, destination: &Path) -> Result<CopyResult> {
        if id.starts_with("import-") {
            return self.imports.copy(id, destination, false);
        }
        if id.starts_with("local-") {
            return self.local.copy(id, destination);
        }
        let catalog = Catalog::open(&self.state_dir)?;
        let Some(font) = catalog.fonts().iter().find(|font| font.id == id) else {
            return self.local.copy(id, destination);
        };
        Cache::open(&self.state_dir)?.copy(&catalog, font, destination)
    }

    pub fn fetch(&self, id: &str) -> Result<FetchResult> {
        let catalog = Catalog::open(&self.state_dir)?;
        let font = catalog
            .fonts()
            .iter()
            .find(|font| font.id == id)
            .ok_or_else(|| {
                Error::new(
                    "unknown_catalog_font",
                    format!("Unknown catalog font: {id}"),
                )
            })?;
        Cache::open(&self.state_dir)?.fetch(&catalog, font)
    }

    pub fn clear_cache(&self) -> Result<usize> {
        Cache::open(&self.state_dir)?.clear()
    }

    /// Checks the exact managed editions and their public documents before export.
    pub fn compose_preflight(&self, recipe: &Recipe) -> Result<PreflightReport> {
        self.with_composition_sources(recipe, |sources| managed_preflight(recipe, sources))
    }

    /// Composes the fixed editions in a recipe into a newly published directory.
    pub fn compose(&self, recipe: &Recipe, to: &Path) -> Result<Export> {
        self.with_composition_sources(recipe, |sources| {
            let report = managed_preflight(recipe, sources)?;
            if let Some(issue) = report.issues.first() {
                let error = Error::new(issue.code, &issue.message);
                return Err(
                    if let Some(source) = issue
                        .font_id
                        .as_deref()
                        .and_then(|id| sources.iter().find(|source| source.font.id == id))
                    {
                        edition_error(source.font, error)
                    } else {
                        error
                    },
                );
            }
            let assignments = character_assignments(recipe, sources)?;
            compose_ttf::export(recipe, sources, &assignments, to)
        })
    }

    fn with_composition_sources<T>(
        &self,
        recipe: &Recipe,
        apply: impl FnOnce(&[Source<'_>]) -> Result<T>,
    ) -> Result<T> {
        recipe.validate()?;
        let catalog = Catalog::open(&self.state_dir)?;
        let owned = recipe
            .font_ids()
            .into_iter()
            .map(|id| self.composition_source(&catalog, id))
            .collect::<Result<Vec<_>>>()?;
        let documents: Vec<Vec<_>> = owned
            .iter()
            .map(|source| {
                source
                    .documents
                    .iter()
                    .map(|(path, bytes)| SourceDocument { path, bytes })
                    .collect()
            })
            .collect();
        let sources: Vec<_> = owned
            .iter()
            .zip(&documents)
            .map(|(source, documents)| Source {
                font: &source.font,
                bytes: &source.bytes,
                documents,
                reserved_font_names: source.reserved_font_names.as_deref(),
            })
            .collect();
        apply(&sources)
    }

    fn composition_source(&self, catalog: &Catalog, id: &str) -> Result<ManagedSource> {
        if id.starts_with("import-") {
            let imported = self.imports.font(id).map_err(|mut error| {
                error.font_id = Some(id.to_owned());
                error
            })?;
            let bytes =
                fs::read(&imported.path).map_err(|error| edition_error(&imported, error.into()))?;
            // A private agreement can qualify the public terms and is never sent to the exporter.
            if imported
                .licenses
                .iter()
                .all(|doc| doc.role != DocumentRole::Private)
                && let Some(reviewed) = reviewed_import_edition(catalog, &imported)?
            {
                let mut source = catalog_source(catalog, reviewed)?;
                source.font.id = imported.id;
                source.font.origin = Origin::Import;
                source.bytes = bytes;
                return Ok(source);
            }
            return Ok(ManagedSource {
                font: imported,
                bytes,
                documents: Vec::new(),
                reserved_font_names: None,
            });
        }
        let font = catalog
            .fonts()
            .iter()
            .find(|font| font.id == id)
            .ok_or_else(|| Error {
                font_id: Some(id.to_owned()),
                ..Error::new(
                    "unknown_composition_font",
                    format!("No catalog or imported edition is available for {id}."),
                )
            })?;
        catalog_source(catalog, font)
    }

    pub fn copy_to(&self, id: &str, to: &Path, local_use: bool) -> Result<InstallResult> {
        let font = self.font(id)?;
        let files = if local_use {
            self.imports.copy(id, to, true)
        } else {
            self.copy(id, to)
        }
        .map_err(|mut error| {
            error.font_id = Some(id.to_owned());
            error
        })?;
        let mut copied = files.saved.iter().chain(&files.reused);
        let font_file = copied
            .clone()
            .find(|path| path.file_name() == font.path.file_name())
            .cloned()
            .ok_or_else(|| Error::new("font_output_missing", format!("No font output for {id}")))?;
        let documents = copied
            .by_ref()
            .filter(|path| **path != font_file)
            .cloned()
            .collect();
        Ok(InstallResult {
            font_id: font.id,
            font: font_file,
            documents,
            files,
        })
    }

    pub fn resolve(&self, font: &Path, face: Option<u32>, documents: &[PathBuf]) -> Result<Match> {
        let catalog = Catalog::open(&self.state_dir)?;
        let mut candidates = catalog.fonts().to_vec();
        candidates.extend(self.imports.fonts()?);
        resolve(font, face, documents, &candidates)
    }

    pub fn check_licenses(
        &self,
        format: Format,
        usage: Use,
        ids: &[String],
    ) -> Result<LicenseReport> {
        let catalog = Catalog::open(&self.state_dir)?;
        let mut fonts = Vec::with_capacity(ids.len());
        for id in ids {
            let mut font = if id.starts_with("import-") {
                self.imports.font(id)?
            } else if id.starts_with("local-") {
                self.local.font(id)?
            } else {
                catalog
                    .fonts()
                    .iter()
                    .find(|font| font.id == *id)
                    .cloned()
                    .ok_or_else(|| Error::new("unknown_font", format!("Unknown font: {id}")))?
            };
            if usage != Use::Generic {
                if font.origin == Origin::Catalog {
                    font.available = catalog.bytes(&font.path).is_ok();
                    font.license_unconfirmed = font
                        .licenses
                        .iter()
                        .any(|document| catalog.bytes(&document.path).is_err());
                } else if let Some(verified) = verified_license(&font, catalog.fonts()) {
                    font = verified;
                }
            }
            fonts.push(font);
        }
        Ok(license::check(format, usage, &fonts))
    }
}

fn system_font(id: &str, license_text: bool) -> Result<FontSearchEntry> {
    crate::system::fonts(None, license_text)?
        .into_iter()
        .find(|(font, _)| font.id == id)
        .map(|(font, license)| FontSearchEntry::new(font, Some(license), Vec::new()))
        .ok_or_else(|| Error::new("unknown_system_font", format!("Unknown system font: {id}")))
}

fn catalog_license_texts(catalog: &Catalog, font: &FontInfo, include: bool) -> Result<Vec<String>> {
    if !include {
        return Ok(Vec::new());
    }
    font.licenses
        .iter()
        .filter(|document| document.role == DocumentRole::License)
        .map(|document| {
            let bytes = catalog.bytes(&document.path)?;
            String::from_utf8(bytes)
                .map_err(|error| Error::new("license_text_unreadable", error.to_string()))
        })
        .collect()
}

struct ManagedSource {
    font: FontInfo,
    bytes: Vec<u8>,
    documents: Vec<(PathBuf, Vec<u8>)>,
    reserved_font_names: Option<Vec<String>>,
}

fn catalog_source(catalog: &Catalog, font: &FontInfo) -> Result<ManagedSource> {
    let bytes = catalog
        .bytes(&font.path)
        .map_err(|error| edition_error(font, error))?;
    let documents = font
        .licenses
        .iter()
        .filter(|document| document.role != DocumentRole::Private)
        .map(|document| {
            catalog
                .bytes(&document.path)
                .map(|bytes| (document.path.clone(), bytes))
                .map_err(|error| edition_error(font, error))
        })
        .collect::<Result<Vec<_>>>()?;
    let reserved_font_names = verified_reserved_names(font);
    let mut font = font.clone();
    if font
        .licenses
        .iter()
        .any(|doc| doc.role == DocumentRole::Private)
    {
        font.license_unconfirmed = true;
    }
    Ok(ManagedSource {
        font,
        bytes,
        documents,
        reserved_font_names,
    })
}

fn managed_preflight(recipe: &Recipe, sources: &[Source<'_>]) -> Result<PreflightReport> {
    let mut report = compose::preflight(recipe, sources)?;
    for issue in &mut report.issues {
        if issue.code == "font_license_unverified"
            && let Some(source) = sources
                .iter()
                .find(|source| issue.font_id.as_deref() == Some(&source.font.id))
        {
            if source
                .font
                .licenses
                .iter()
                .any(|doc| doc.role == DocumentRole::Private)
            {
                issue.message =
                    "The edition has private license terms that require review before export."
                        .to_owned();
            } else if source.font.origin == Origin::Import {
                issue.message =
                    "The import and its public documents have no unique reviewed catalog edition."
                        .to_owned();
            }
        }
    }
    Ok(report)
}

fn reviewed_import_edition<'a>(
    catalog: &'a Catalog,
    imported: &FontInfo,
) -> Result<Option<&'a FontInfo>> {
    let public_hashes = imported
        .licenses
        .iter()
        .map(|document| {
            let bytes =
                fs::read(&document.path).map_err(|error| edition_error(imported, error.into()))?;
            if crate::sha256(&bytes) != document.sha256 {
                return Err(edition_error(
                    imported,
                    Error::new(
                        "license_document_changed",
                        "An imported public document has changed.",
                    ),
                ));
            }
            Ok(document.sha256.as_str())
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let mut matches = catalog.fonts().iter().filter(|font| {
        font.sha256 == imported.sha256
            && font.face == imported.face
            && font.available
            && !font.license_unconfirmed
            && font
                .licenses
                .iter()
                .any(|document| document.role == DocumentRole::License)
            && font
                .licenses
                .iter()
                .all(|document| document.role != DocumentRole::Private)
            && font
                .licenses
                .iter()
                .map(|document| document.sha256.as_str())
                .collect::<BTreeSet<_>>()
                == public_hashes
    });
    Ok(matches.next().filter(|_| matches.next().is_none()))
}

fn verified_reserved_names(font: &FontInfo) -> Option<Vec<String>> {
    if font.license_kind != Some(LicenseKind::Ofl11) {
        return None;
    }
    let mut licenses = font
        .licenses
        .iter()
        .filter(|doc| doc.role == DocumentRole::License);
    let document = licenses.next()?;
    if licenses.next().is_some() {
        return None;
    }
    // Reviewed against the original license headers in catalog snapshot 1.
    let names: &[&str] = match (font.id.as_str(), document.sha256.as_str()) {
        (
            "catalog:35f95437bfb4135d87040d4967e2894392c7766b281db6f0e18a5474ee006a71",
            "fd0f044f061aa463fa1675a71fa0c229a067e2062c321c89e5f20965883f23b2",
        ) => &["Andika", "SIL"],
        (
            "catalog:8f03de3a0756be113564fbd3833ff4685e5b2ed2c4b2f79cc9dc006bbbd88720",
            "c7e64cc54584efb02eec2d6c47146baf677db2b082ff2e3434e398adb61e3d66",
        ) => &["League Spartan"],
        (
            "catalog:efea5be818d6b8350cba03f6a81af4cc4c36478543ae0918dd2af4d25b413980",
            "75784a295293a8992f5a8d99210566e0064a012e6dab6731305e3787f15896c7",
        ) => &["Source"],
        _ => return None,
    };
    Some(names.iter().map(|&name| name.to_owned()).collect())
}

fn edition_error(font: &FontInfo, mut error: Error) -> Error {
    let edition = font.version.as_deref().unwrap_or("unknown");
    error.font_id = Some(font.id.clone());
    error.message = format!("{} (edition {edition}): {}", font.id, error.message);
    error
}

fn character_assignments(recipe: &Recipe, sources: &[Source<'_>]) -> Result<Vec<Allocation>> {
    let mut characters = BTreeSet::new();
    for source in sources {
        let read_error = |error: read_fonts::ReadError| {
            edition_error(
                source.font,
                Error::new("invalid_composition_font", error.to_string()),
            )
        };
        let font = FontRef::from_index(source.bytes, source.font.face).map_err(read_error)?;
        let cmap = font.cmap().map_err(read_error)?;
        let (_, _, table) = cmap
            .best_subtable()
            .filter(|(_, record, _)| !record.is_symbol() && !record.is_mac_roman())
            .ok_or_else(|| {
                edition_error(
                    source.font,
                    Error::new(
                        "unsupported_composition_cmap",
                        "The selected face has no supported Unicode cmap.",
                    ),
                )
            })?;
        characters.extend(
            table
                .iter_with_limits(CmapIterLimits::default_for_font(&font))
                .filter(|&(_, id)| id != GlyphId::NOTDEF)
                .filter_map(|(point, _)| char::from_u32(point)),
        );
    }
    let uniform = [
        &recipe.kana,
        &recipe.fullwidth_punctuation,
        &recipe.fullwidth_symbols,
        &recipe.halfwidth_latin,
        &recipe.halfwidth_digits,
    ]
    .into_iter()
    .all(|adjustment| *adjustment == recipe.kanji);
    let special: BTreeSet<_> = recipe
        .special
        .iter()
        .filter_map(|adjustment| adjustment.characters.as_deref())
        .flat_map(str::chars)
        .collect();
    characters.extend(special.iter().copied());
    characters
        .into_iter()
        .map(|character| {
            CharacterClass::from_indesign_2027(character)
                .or_else(|| {
                    (uniform || special.contains(&character)).then_some(CharacterClass::Kanji)
                })
                .map(|class| Allocation { character, class })
                .ok_or_else(|| {
                    Error::new(
                        "composition_class_unverified",
                        format!(
                            "The InDesign character class for U+{:04X} has not been verified.",
                            character as u32
                        ),
                    )
                })
        })
        .collect()
}
