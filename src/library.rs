use crate::cache::{Cache, FetchResult};
use crate::catalog::Catalog;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use crate::compose::CharacterClass;
use crate::compose::{self, PreflightReport, Recipe, Source, SourceDocument};
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use crate::compose_ttf::{self, Allocation, Export};
use crate::embedded_license::EmbeddedLicense;
use crate::imports::Imports;
use crate::license::{self, Format, LicenseReport, Use};
use crate::local::LocalStore;
use crate::matching::{Match, resolve, verified_license};
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use crate::permissions::{self, Permission, PermissionUse, ProjectFont};
use crate::{
    CopyResult, DocumentRole, Error, FontInfo, FontPurpose, FontSelection, FontSelectionBasis,
    LicenseDocument, LicenseKind, Origin, Result, search, sha256,
};
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use read_fonts::{FontRef, TableProvider, tables::cmap::CmapIterLimits, types::GlyphId};
use serde::Serialize;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use std::collections::BTreeSet;
use std::{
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

/// One font row, with selection independent of file availability.
#[derive(Clone, Debug, Serialize)]
pub struct FontSearchEntry {
    #[serde(flatten)]
    pub font: FontInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded_license: Option<EmbeddedLicense>,
    pub selection: FontSelection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<FontPurpose>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_basis: Option<FontSelectionBasis>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub license_texts: Vec<String>,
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
        mut font: FontInfo,
        embedded_license: Option<EmbeddedLicense>,
        license_texts: Vec<String>,
    ) -> Self {
        if let Some(embedded) = &embedded_license {
            font.license_kind = embedded.kind;
            font.license_unconfirmed = embedded.kind.is_none();
        }
        let selection =
            crate::purpose::select(&font, embedded_license.as_ref(), None, FontPurpose::Project);
        Self {
            font,
            embedded_license,
            selection,
            purpose: None,
            selection_basis: None,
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
        self.search_details_for(query, origin, license_text, FontPurpose::Project)
    }

    /// Reports the selection for the caller's use of each matching edition.
    pub fn search_details_for(
        &self,
        query: Option<&str>,
        origin: Option<Origin>,
        license_text: bool,
        purpose: FontPurpose,
    ) -> Result<FontSearchResult> {
        let mut fonts = Vec::new();
        if matches!(origin, None | Some(Origin::Catalog)) {
            let catalog = Catalog::open(&self.state_dir)?;
            for font in search(catalog.fonts(), query, origin) {
                let license_texts = catalog_license_texts(&catalog, font, license_text)?;
                fonts.push(search_entry(&catalog, font.clone(), license_texts, purpose));
            }
        }
        if matches!(origin, None | Some(Origin::Local)) {
            let local = self.local.fonts()?;
            let catalog = Catalog::open(&self.state_dir)?;
            fonts.extend(search(&local, query, origin).into_iter().map(|font| {
                let reviewed = verified_license(font, catalog.fonts());
                search_entry(
                    &catalog,
                    reviewed.unwrap_or_else(|| font.clone()),
                    Vec::new(),
                    purpose,
                )
            }));
        }
        if matches!(origin, None | Some(Origin::Local | Origin::Import)) {
            let imports = self.imports.fonts()?;
            fonts.extend(
                search(&imports, query, origin)
                    .into_iter()
                    .cloned()
                    .map(|font| {
                        let bytes = checked_file(&font);
                        let license = match &bytes {
                            Ok(bytes) => {
                                EmbeddedLicense::from_bytes(bytes, font.face, license_text)
                            }
                            Err(_) => EmbeddedLicense::unreadable(),
                        };
                        let mut entry = FontSearchEntry::new(font, Some(license), Vec::new());
                        entry.selection = match bytes {
                            Ok(_) => crate::purpose::select(
                                &entry.font,
                                entry.embedded_license.as_ref(),
                                None,
                                purpose,
                            ),
                            Err(error) => FontSelection::Disabled(error.code),
                        };
                        entry
                    }),
            );
        }
        let mut diagnostics = Vec::new();
        if matches!(origin, None | Some(Origin::System)) {
            match crate::system::fonts(query, license_text) {
                Ok(system_fonts) => {
                    fonts.extend(system_fonts.into_iter().map(|(font, license)| {
                        let macos_selection =
                            if font.available && crate::system::is_macos_bundled(&font.path) {
                                crate::purpose::macos_search_selection(purpose, license.fs_type)
                            } else {
                                None
                            };
                        let mut entry = FontSearchEntry::new(font, Some(license), Vec::new());
                        if let Some(selection) = macos_selection {
                            entry.selection = selection;
                            entry.selection_basis = Some(FontSelectionBasis::MacosSla);
                        } else {
                            entry.selection = crate::purpose::select(
                                &entry.font,
                                entry.embedded_license.as_ref(),
                                None,
                                purpose,
                            );
                        }
                        entry
                    }))
                }
                Err(error) if origin.is_none() => diagnostics.push(error),
                Err(error) => return Err(error),
            }
        }
        for font in &mut fonts {
            font.purpose = Some(purpose);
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

    /// Reads the verified bytes and face of a library font for [`crate::probe`].
    /// Catalog fonts are read from the catalog archive without extracting them into the cache.
    pub fn probe_target(&self, id: &str) -> Result<crate::probe::Target> {
        let font = self.font(id)?;
        let catalog = Catalog::open(&self.state_dir)?;
        Ok(crate::probe::Target {
            source: id.to_owned(),
            bytes: edition_bytes(&catalog, &font)?,
            face: Some(font.face),
        })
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
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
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

    fn composition_source(&self, catalog: &Catalog, id: &str) -> Result<PreparedFont> {
        if id.starts_with("import-") || id.starts_with("system-") {
            let font = self
                .font(id)
                .map_err(|error| output_lookup_error(id, error))?;
            let bytes = checked_file(&font)?;
            let embedded = EmbeddedLicense::from_bytes(&bytes, font.face, true);
            let mut source = embedded_source(font, bytes, &embedded);
            if source
                .font
                .licenses
                .iter()
                .any(|doc| doc.role == DocumentRole::Private)
            {
                source.font.license_unconfirmed = true;
            }
            return Ok(source);
        }
        let font = catalog
            .fonts()
            .iter()
            .find(|font| font.id == id)
            .ok_or_else(|| Error {
                font_id: Some(id.to_owned()),
                ..Error::new(
                    "unknown_composition_font",
                    format!("No catalog, imported or system edition is available for {id}."),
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
        self.check_licenses_for(format, usage, ids, false)
    }

    /// Checks permission and obligations for publication using verified font evidence.
    pub fn check_licenses_for(
        &self,
        format: Format,
        usage: Use,
        ids: &[String],
        whole_pdf_font: bool,
    ) -> Result<LicenseReport> {
        if whole_pdf_font && (format, usage) != (Format::Pdf, Use::Embedded) {
            return Err(Error::new(
                "invalid_font_use",
                "Whole-font mode requires PDF embedding.",
            ));
        }
        let purpose = match (format, usage) {
            (Format::Pdf, Use::Embedded) => Some(FontPurpose::PdfEmbed {
                whole_font: whole_pdf_font,
            }),
            (Format::Html, Use::Bundled) => Some(FontPurpose::HtmlBundle),
            (Format::Epub, Use::Bundled) => Some(FontPurpose::EpubBundle),
            _ => None,
        };
        let catalog = Catalog::open(&self.state_dir)?;
        let mut fonts = Vec::with_capacity(ids.len());
        let mut decisions = Vec::with_capacity(ids.len());
        for id in ids {
            let mut font = self.font(id)?;
            let mut contents = None;
            let mut selection_basis = None;
            let mut manual_confirmation_eligible = false;
            let selection = purpose.map(|purpose| {
                if font.origin == Origin::Local
                    && let Some(reviewed) = verified_license(&font, catalog.fonts())
                {
                    font = reviewed;
                }
                let bytes = match edition_bytes(&catalog, &font) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        if error.code != "font_changed" {
                            font.available = false;
                        }
                        return FontSelection::Disabled(error.code);
                    }
                };
                let embedded = matches!(font.origin, Origin::System | Origin::Import)
                    .then(|| EmbeddedLicense::from_bytes(&bytes, font.face, true));
                let (eligibility, basis) =
                    reviewed_output_selection(&catalog, &font, embedded.as_ref(), &bytes, purpose);
                selection_basis = basis;
                let inspected_local = (embedded.is_none() && font.origin == Origin::Local)
                    .then(|| EmbeddedLicense::from_bytes(&bytes, font.face, true));
                if let Some(evidence) = embedded.as_ref().or(inspected_local.as_ref()) {
                    manual_confirmation_eligible = crate::purpose::manual_confirmation_eligible(
                        &font,
                        evidence,
                        purpose,
                        &eligibility,
                    );
                }
                if basis.is_none()
                    && let Some(embedded) = embedded
                {
                    let source = embedded_source(font.clone(), bytes, &embedded);
                    font = source.font;
                    contents = source.documents.into_iter().next();
                }
                eligibility
            });
            decisions.push(license::OutputDecision {
                selection,
                selection_basis,
                attachment: contents,
                manual_confirmation_eligible,
            });
            fonts.push(font);
        }
        let mut report = license::check(format, usage, &fonts);
        license::set_selections(&mut report, decisions);
        Ok(report)
    }

    /// Reports the output conditions of the exact font file in a Golem workspace.
    /// A project permission can be used without the font being installed in ktav.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    pub fn check_project_license(
        &self,
        project: &Path,
        font: &ProjectFont,
        purpose: PermissionUse,
        id: Option<&str>,
    ) -> Result<LicenseReport> {
        let root = permissions::project_root(project)?;
        let permissions = permissions::font_permissions(&root)?;
        let mut report = self.check_project_edition(&root, font, purpose, id, &permissions)?;
        if report.fonts[0].manual_confirmation_eligible
            && let Some(permission) = permissions
                .iter()
                .find(|record| record.font == *font && record.purpose == purpose)
        {
            permission.verify_documents(&root)?;
            license::apply_manual_permission(&mut report, permission);
        }
        Ok(report)
    }

    /// Rechecks the edition and restrictions before recording a portable permission.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    pub fn add_project_permission(
        &self,
        project: &Path,
        font: &ProjectFont,
        purpose: PermissionUse,
        basis: &str,
        documents: &[PathBuf],
    ) -> Result<Permission> {
        let root = permissions::project_root(project)?;
        let report = self.check_project_edition(&root, font, purpose, None, &[])?;
        let row = &report.fonts[0];
        if !row.manual_confirmation_eligible {
            let (code, message) = match &row.selection {
                Some(FontSelection::Disabled(reason)) => (
                    reason.as_str(),
                    "This font cannot use an individual permission.",
                ),
                _ => (
                    "manual_permission_unnecessary",
                    "The font is already enabled for this use.",
                ),
            };
            return Err(Error::new(code, message));
        }
        permissions::add(&root, font, purpose, basis, documents)
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    fn check_project_edition(
        &self,
        root: &Path,
        expected: &ProjectFont,
        permission_use: PermissionUse,
        id: Option<&str>,
        permissions: &[Permission],
    ) -> Result<LicenseReport> {
        expected.validate()?;
        let (format, usage) = permission_use.output();
        let purpose = permission_use.into();
        let mut font = project_font(expected, id);
        let deny = |font, reason: &str| {
            project_report(
                format,
                usage,
                font,
                FontSelection::Disabled(reason.to_owned()),
                false,
                None,
            )
        };
        let bytes = match permissions::project_bytes(root, &expected.path) {
            Ok(bytes) => bytes,
            Err(error) if error.code == "not_found" => {
                font.available = false;
                return Ok(deny(font, "font_unavailable"));
            }
            Err(error) => return Err(error),
        };
        if sha256(&bytes) != expected.sha256
            || permissions.iter().any(|record| {
                record.font.path == expected.path && record.font.sha256 != expected.sha256
            })
        {
            return Ok(deny(font, "font_changed"));
        }
        let metadata = crate::read_faces(&bytes)
            .ok()
            .and_then(|faces| faces.into_iter().find(|face| face.face == expected.face));
        let Some(metadata) = metadata else {
            return Ok(deny(font, "invalid_font"));
        };
        font.family = metadata.family;
        font.style = metadata.style;
        font.version = metadata.version;

        let embedded = EmbeddedLicense::from_bytes(&bytes, expected.face, true);
        let managed = self.find_project_edition(expected, id)?;
        if let Some(edition) = managed {
            if edition.sha256 != expected.sha256 || edition.face != expected.face {
                return Ok(deny(font, "font_changed"));
            }
            // A reviewed license or agreement can impose terms even when the
            // copied file has no name-table license record.
            if edition.license_kind.is_some()
                || !edition.licenses.is_empty()
                || (edition.origin == Origin::System
                    && crate::system::is_macos_bundled(&edition.path))
            {
                let mut report = self.check_licenses_for(
                    format,
                    usage,
                    std::slice::from_ref(&edition.id),
                    permission_use == PermissionUse::PdfWhole,
                )?;
                let row = &mut report.fonts[0];
                row.path = Some(expected.path.clone());
                row.manual_confirmation_eligible = false;
                return Ok(report);
            }
        }
        if let Some(reason) = crate::purpose::technical_restriction(Some(&embedded), None, purpose)
        {
            return Ok(deny(font, reason));
        }
        let selection = crate::purpose::select(&font, Some(&embedded), None, purpose);
        let eligible =
            crate::purpose::manual_confirmation_eligible(&font, &embedded, purpose, &selection);
        let source = embedded_source(font, bytes, &embedded);
        Ok(project_report(
            format,
            usage,
            source.font,
            selection,
            eligible,
            source.documents.into_iter().next(),
        ))
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    fn find_project_edition(
        &self,
        expected: &ProjectFont,
        id: Option<&str>,
    ) -> Result<Option<FontInfo>> {
        if let Some(id) = id {
            match self.font(id) {
                Ok(font)
                    if font.sha256 != expected.sha256
                        || font.face != expected.face
                        || font.license_kind.is_some()
                        || !font.licenses.is_empty()
                        || font.origin == Origin::System =>
                {
                    return Ok(Some(font));
                }
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "unknown_font" | "unknown_system_font" | "font_unavailable"
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        let catalog = Catalog::open(&self.state_dir)?;
        let mut candidates = catalog
            .fonts()
            .iter()
            .filter(|font| font.sha256 == expected.sha256 && font.face == expected.face);
        let first = candidates.next();
        if candidates.any(|font| Some(font) != first) {
            return Err(Error::new(
                "ambiguous_font",
                "The project font matches multiple catalog entries. Select an exact edition.",
            ));
        }
        Ok(first.cloned())
    }

    /// Reloads an edition selected for output and returns the bytes that passed
    /// the identity and permission checks. Pass the SHA-256 and face returned
    /// by search, and keep these bytes through export instead of reopening a path.
    pub fn prepare_output_font(
        &self,
        id: &str,
        expected_sha256: &str,
        expected_face: u32,
        purpose: FontPurpose,
    ) -> Result<PreparedFont> {
        let catalog = Catalog::open(&self.state_dir)?;
        let font = self
            .font(id)
            .map_err(|error| output_lookup_error(id, error))?;
        if font.face != expected_face || font.sha256 != expected_sha256 {
            return Err(changed(&font));
        }
        let bytes = edition_bytes(&catalog, &font)?;
        let embedded = matches!(font.origin, Origin::System | Origin::Import)
            .then(|| EmbeddedLicense::from_bytes(&bytes, font.face, true));
        let font = if font.origin == Origin::Local {
            verified_license(&font, catalog.fonts()).unwrap_or(font)
        } else {
            font
        };
        let (selection, selection_basis) =
            reviewed_output_selection(&catalog, &font, embedded.as_ref(), &bytes, purpose);
        if let FontSelection::Disabled(reason) = selection {
            return Err(edition_error(
                &font,
                Error::new(reason, "The selected font is not enabled for this use."),
            ));
        }
        if selection_basis == Some(FontSelectionBasis::MacosSla) {
            return Ok(PreparedFont {
                font,
                bytes,
                documents: Vec::new(),
                reserved_font_names: None,
                selection_basis,
            });
        }
        if let Some(embedded) = embedded {
            Ok(embedded_source(font, bytes, &embedded))
        } else {
            let documents = font
                .licenses
                .iter()
                .filter(|doc| doc.role != DocumentRole::Private)
                .map(|doc| {
                    verified_document(&catalog, &font, doc).map(|bytes| (doc.path.clone(), bytes))
                })
                .collect::<Result<Vec<_>>>()?;
            let reserved_font_names = verified_reserved_names(&font);
            Ok(PreparedFont {
                font,
                bytes,
                documents,
                reserved_font_names,
                selection_basis: None,
            })
        }
    }
}

fn system_font(id: &str, license_text: bool) -> Result<FontSearchEntry> {
    crate::system::font(id, license_text)?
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

/// The exact edition and owned bytes to hand to an output writer.
/// For a font collection, write only the face identified by `font().face`.
/// The original bytes may contain other faces and must not be embedded whole.
#[derive(Debug)]
pub struct PreparedFont {
    font: FontInfo,
    bytes: Vec<u8>,
    documents: Vec<(PathBuf, Vec<u8>)>,
    reserved_font_names: Option<Vec<String>>,
    selection_basis: Option<FontSelectionBasis>,
}

impl PreparedFont {
    pub fn font(&self) -> &FontInfo {
        &self.font
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The permission basis, when a specific basis was used for this output purpose.
    pub fn selection_basis(&self) -> Option<FontSelectionBasis> {
        self.selection_basis
    }

    pub fn documents(&self) -> impl Iterator<Item = SourceDocument<'_>> {
        self.documents
            .iter()
            .map(|(path, bytes)| SourceDocument { path, bytes })
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn project_font(font: &ProjectFont, id: Option<&str>) -> FontInfo {
    FontInfo {
        id: id
            .map(str::to_owned)
            .unwrap_or_else(|| format!("project:{}:{}", font.sha256, font.face)),
        origin: Origin::Local,
        family: font.path.display().to_string(),
        style: String::new(),
        version: None,
        source: None,
        path: font.path.clone(),
        face: font.face,
        sha256: font.sha256.clone(),
        licenses: Vec::new(),
        license_kind: None,
        license_unconfirmed: true,
        available: true,
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn project_report(
    format: Format,
    usage: Use,
    font: FontInfo,
    selection: FontSelection,
    eligible: bool,
    attachment: Option<(PathBuf, Vec<u8>)>,
) -> LicenseReport {
    let path = font.path.clone();
    let mut report = license::check(format, usage, &[font]);
    report.fonts[0].path = Some(path);
    license::set_selections(
        &mut report,
        vec![license::OutputDecision {
            selection: Some(selection),
            selection_basis: None,
            attachment,
            manual_confirmation_eligible: eligible,
        }],
    );
    report
}

fn search_entry(
    catalog: &Catalog,
    font: FontInfo,
    license_texts: Vec<String>,
    purpose: FontPurpose,
) -> FontSearchEntry {
    let mut entry = FontSearchEntry::new(font, None, license_texts);
    if !purpose.is_local_use() {
        entry.selection = match edition_bytes(catalog, &entry.font) {
            Ok(bytes) => reviewed_selection(
                catalog,
                &entry.font,
                entry.embedded_license.as_ref(),
                &bytes,
                purpose,
            ),
            Err(error) => FontSelection::Disabled(error.code),
        };
    }
    entry
}

fn reviewed_output_selection(
    catalog: &Catalog,
    font: &FontInfo,
    embedded: Option<&EmbeddedLicense>,
    bytes: &[u8],
    purpose: FontPurpose,
) -> (FontSelection, Option<FontSelectionBasis>) {
    if matches!(purpose, FontPurpose::PdfEmbed { .. })
        && font.origin == Origin::System
        && let Some(embedded) = embedded
        && crate::system::is_macos_bundled(&font.path)
        && let Some(selection) = crate::purpose::macos_search_selection(purpose, embedded.fs_type)
    {
        return (selection, Some(FontSelectionBasis::MacosSla));
    }
    (
        reviewed_selection(catalog, font, embedded, bytes, purpose),
        None,
    )
}

fn reviewed_selection(
    catalog: &Catalog,
    font: &FontInfo,
    embedded: Option<&EmbeddedLicense>,
    bytes: &[u8],
    purpose: FontPurpose,
) -> FontSelection {
    let selection = crate::purpose::select(
        font,
        embedded,
        crate::purpose::metrics(bytes, font.face),
        purpose,
    );
    if selection != FontSelection::Enabled || embedded.is_some() || purpose == FontPurpose::Project
    {
        return selection;
    }
    if crate::purpose::is_bundle(purpose)
        && sofel_font::inspect::FontInspection::new(bytes).is_ok_and(|file| file.face_count() > 1)
    {
        return FontSelection::Disabled("collection_bundling_unverified".into());
    }
    if purpose == FontPurpose::Compose
        && font.license_kind == Some(LicenseKind::Ofl11)
        && verified_reserved_names(font).is_none()
    {
        return FontSelection::Disabled("reserved_font_names_unverified".into());
    }
    if !font
        .licenses
        .iter()
        .any(|doc| doc.role == DocumentRole::License)
    {
        return FontSelection::Disabled("license_document_missing".into());
    }
    if let Some(error) = font
        .licenses
        .iter()
        .filter(|doc| doc.role != DocumentRole::Private)
        .find_map(|doc| verified_document(catalog, font, doc).err())
    {
        return FontSelection::Disabled(error.code);
    }
    selection
}

fn output_lookup_error(id: &str, mut error: Error) -> Error {
    if error.code == "unknown_system_font" {
        error = Error::new(
            "font_changed",
            "The selected system font edition is no longer available.",
        );
    }
    error.font_id = Some(id.to_owned());
    error
}

fn changed(font: &FontInfo) -> Error {
    edition_error(
        font,
        Error::new(
            "font_changed",
            "The font bytes do not match the selected edition.",
        ),
    )
}

fn checked_file(font: &FontInfo) -> Result<Vec<u8>> {
    if !font.available {
        return Err(edition_error(
            font,
            Error::new("font_unavailable", "The selected edition is unavailable."),
        ));
    }
    let bytes = fs::read(&font.path).map_err(|error| edition_error(font, error.into()))?;
    if sha256(&bytes) != font.sha256 {
        return Err(changed(font));
    }
    Ok(bytes)
}

fn edition_bytes(catalog: &Catalog, font: &FontInfo) -> Result<Vec<u8>> {
    if font.origin != Origin::Catalog {
        return checked_file(font);
    }
    let bytes = catalog
        .bytes(&font.path)
        .map_err(|error| edition_error(font, error))?;
    if sha256(&bytes) != font.sha256 {
        return Err(changed(font));
    }
    Ok(bytes)
}

fn verified_document(
    catalog: &Catalog,
    font: &FontInfo,
    document: &LicenseDocument,
) -> Result<Vec<u8>> {
    let bytes = if font.origin == Origin::Catalog {
        catalog.bytes(&document.path)
    } else {
        fs::read(&document.path).map_err(Error::from)
    }
    .map_err(|error| edition_error(font, error))?;
    if sha256(&bytes) != document.sha256 {
        return Err(edition_error(
            font,
            Error::new(
                "license_document_changed",
                "A license document has changed.",
            ),
        ));
    }
    Ok(bytes)
}

fn embedded_source(mut font: FontInfo, bytes: Vec<u8>, embedded: &EmbeddedLicense) -> PreparedFont {
    font.license_kind = embedded.kind;
    font.license_unconfirmed = embedded.kind.is_none();
    font.licenses
        .retain(|document| document.role == DocumentRole::Private);
    let mut documents = Vec::new();
    if let Some(notice) = embedded.notice() {
        let bytes = notice.into_bytes();
        let digest = sha256(&bytes);
        let path = PathBuf::from(format!("OFL-{digest}.txt"));
        font.licenses.push(LicenseDocument {
            path: path.clone(),
            sha256: digest,
            role: DocumentRole::License,
        });
        documents.push((path, bytes));
    }
    let reserved_font_names = embedded.reserved_names_known.then(Vec::new);
    PreparedFont {
        font,
        bytes,
        documents,
        reserved_font_names,
        selection_basis: None,
    }
}

fn catalog_source(catalog: &Catalog, font: &FontInfo) -> Result<PreparedFont> {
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
    Ok(PreparedFont {
        font,
        bytes,
        documents,
        reserved_font_names,
        selection_basis: None,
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
                    "The imported font does not have verified embedded terms for composition."
                        .to_owned();
            }
        }
    }
    Ok(report)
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

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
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
