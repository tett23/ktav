use crate::cache::{Cache, FetchResult};
use crate::catalog::Catalog;
use crate::compose::{self, ComposeMode, PreflightReport, Recipe, Source, SourceDocument};
use crate::compose_ttf::{self, ComposeResult};
use crate::embedded_license::EmbeddedLicense;
use crate::glyphs::edit::{Edit, EditManifest};
use crate::imports::Imports;
use crate::license::{self, Format, LicenseReport, Use};
use crate::local::LocalStore;
use crate::matching::{Match, resolve, verified_license};
use crate::permissions::{self, Permission, PermissionUse, ProjectFont};
use crate::project_license::ProjectDocOutcome;
use crate::{
    CopyResult, DocumentRole, Error, FontInfo, FontPurpose, FontSelection, FontSelectionBasis,
    LicenseDocument, LicenseKind, Origin, Result, SearchQuery, sha256, take_search_match,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

/// The shared management directory used by the CLI and GUI.
pub fn default_state_dir() -> Result<PathBuf> {
    crate::platform::dirs::data_local_dir()
        .map(|directory| directory.join("ktav"))
        .ok_or_else(|| Error::new("state_dir_unavailable", "Choose a ktav state directory"))
}

/// The machine-local system font index used by the CLI.
pub fn default_system_font_index() -> Option<PathBuf> {
    crate::platform::dirs::cache_dir().map(|directory| directory.join("ktav/system-fonts.json"))
}

pub struct Library {
    state_dir: PathBuf,
    catalog_dir: PathBuf,
    system_font_index: Option<PathBuf>,
    refresh_system_font_index: bool,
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

impl FontSearchEntry {
    /// The row that `search --source catalog --for project` gives for an index entry,
    /// using only the fields recorded in the catalog index.
    pub fn catalog_listing(font: FontInfo) -> Self {
        let mut entry = Self::new(font, None, Vec::new());
        entry.purpose = Some(FontPurpose::Project);
        entry
    }
}

impl Library {
    pub fn open(state_dir: &Path) -> Result<Self> {
        Ok(Self {
            state_dir: state_dir.to_path_buf(),
            catalog_dir: state_dir.join("catalog"),
            system_font_index: None,
            refresh_system_font_index: false,
            local: LocalStore::open(state_dir)?,
            imports: Imports::open(state_dir)?,
        })
    }

    /// Overrides the directory holding `current.zip` and its sidecar indexes.
    pub fn with_catalog_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.catalog_dir = dir.into();
        self
    }

    /// Returns the directory holding the active catalog and its sidecar indexes.
    pub fn catalog_dir(&self) -> &Path {
        &self.catalog_dir
    }

    /// Opts into a system font index for searches and ID lookups.
    pub fn with_system_font_index(mut self, path: Option<PathBuf>) -> Self {
        self.system_font_index = path;
        self
    }

    /// Reads system files again during searches and refreshes the configured index.
    pub fn with_system_font_index_refresh(mut self, refresh: bool) -> Self {
        self.refresh_system_font_index = refresh;
        self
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

    /// Adds pasted license text to an imported font package.
    pub fn set_license_text(&self, id: &str, text: &[u8]) -> Result<FontInfo> {
        if !id.starts_with("import-") {
            return Err(Error::new(
                "stdin_requires_import",
                "License text requires an imported font",
            ));
        }
        self.imports.set_license_text(id, text)
    }

    /// Sets or clears an imported package's source URL without changing its ID.
    pub fn set_source_url(&self, id: &str, url: Option<&str>) -> Result<FontInfo> {
        if !id.starts_with("import-") {
            return Err(Error::new(
                "not_imported",
                "Source URLs require an imported font",
            ));
        }
        self.imports.set_source_url(id, url)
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
        let diagnostics = self.visit_search_for(
            query,
            origin,
            license_text,
            purpose,
            0..usize::MAX,
            |font| {
                fonts.push(font);
                Ok(())
            },
        )?;
        Ok(FontSearchResult { fonts, diagnostics })
    }

    /// Visits matching rows in the requested zero-based, end-exclusive range.
    /// Returns system enumeration diagnostics for an all-source search. A visitor
    /// error stops the search and is returned unchanged.
    pub fn visit_search_for(
        &self,
        query: Option<&str>,
        origin: Option<Origin>,
        license_text: bool,
        purpose: FontPurpose,
        mut range: Range<usize>,
        mut visit: impl FnMut(FontSearchEntry) -> Result<()>,
    ) -> Result<Vec<Error>> {
        if range.start > range.end {
            return Err(Error::new(
                "invalid_search_range",
                "The search range end must be at least its start.",
            ));
        }
        if range.is_empty() {
            return Ok(Vec::new());
        }

        let filter = SearchQuery::new(query, origin);
        let mut emit = |mut entry: FontSearchEntry| {
            entry.purpose = Some(purpose);
            visit(entry)
        };
        let mut catalog = None;
        if matches!(origin, None | Some(Origin::Catalog)) {
            let used_index = if purpose == FontPurpose::Project
                && !license_text
                && let Some(mut index) = crate::catalog::SearchIndex::open_dir(&self.catalog_dir)
            {
                let consumed = index.visit(query, range.clone(), |font| {
                    emit(FontSearchEntry::new(font, None, Vec::new()))
                })?;
                range.start = range.start.saturating_sub(consumed);
                range.end -= consumed;
                true
            } else {
                false
            };
            if !used_index {
                let current = Catalog::open_dir(&self.catalog_dir)?;
                if purpose == FontPurpose::Project && !license_text {
                    let _ = current.rebuild_search_index(&self.catalog_dir);
                }
                for font in current.fonts().iter().filter(|font| filter.matches(font)) {
                    if take_search_match(&mut range) {
                        let texts = catalog_license_texts(&current, font, license_text)?;
                        emit(search_entry(&current, font.clone(), texts, purpose))?;
                        if range.end == 0 {
                            return Ok(Vec::new());
                        }
                    }
                }
                catalog = Some(current);
            }
            if range.end == 0 {
                return Ok(Vec::new());
            }
        }
        if matches!(origin, None | Some(Origin::Local)) {
            for font in self
                .local
                .fonts()?
                .into_iter()
                .filter(|font| filter.matches(font))
            {
                if take_search_match(&mut range) {
                    let current = match &mut catalog {
                        Some(current) => current,
                        None => catalog.insert(Catalog::open_dir(&self.catalog_dir)?),
                    };
                    let font = verified_license(&font, current.fonts()).unwrap_or(font);
                    emit(search_entry(current, font, Vec::new(), purpose))?;
                    if range.end == 0 {
                        return Ok(Vec::new());
                    }
                }
            }
        }
        if matches!(origin, None | Some(Origin::Local | Origin::Import)) {
            for font in self
                .imports
                .fonts()?
                .into_iter()
                .filter(|font| filter.matches(font))
            {
                if take_search_match(&mut range) {
                    emit(import_search_entry(font, license_text, purpose))?;
                    if range.end == 0 {
                        return Ok(Vec::new());
                    }
                }
            }
        }
        if matches!(origin, None | Some(Origin::System)) {
            let paths = match crate::system::platform_paths() {
                Ok(paths) => paths,
                Err(error) if origin.is_none() => return Ok(vec![error]),
                Err(error) => return Err(error),
            };
            visit_system_search(
                paths,
                crate::system::IndexUse::from_path(
                    self.system_font_index.as_deref(),
                    self.refresh_system_font_index,
                ),
                &filter,
                license_text,
                purpose,
                range,
                emit,
            )?;
        }
        Ok(Vec::new())
    }

    /// Inspect the precise font edition and include the embedded text on system and imported fonts.
    pub fn font_details(&self, id: &str) -> Result<FontSearchEntry> {
        if id.starts_with("system-") {
            return system_font(id, true, self.system_font_index.as_deref());
        }
        let font = self.font(id)?;
        let embedded =
            (font.origin == Origin::Import).then(|| EmbeddedLicense::from_font(&font, true));
        Ok(FontSearchEntry::new(font, embedded, Vec::new()))
    }

    /// Reads the verified bytes and face of a library font for [`crate::probe`].
    /// Catalog fonts are read from the catalog archive without extracting them into the cache.
    pub fn probe_target(&self, id: &str) -> Result<crate::probe::Target> {
        self.probe_target_with_path(id).map(|(target, _)| target)
    }

    /// Also returns the local path when the verified bytes are stored in a file.
    pub fn probe_target_with_path(
        &self,
        id: &str,
    ) -> Result<(crate::probe::Target, Option<PathBuf>)> {
        let font = self.font(id)?;
        let bytes = if font.origin == Origin::Catalog {
            let catalog = Catalog::open_dir(&self.catalog_dir)?;
            edition_bytes(&catalog, &font)?
        } else {
            checked_file(&font)?
        };
        let target = crate::probe::Target {
            source: id.to_owned(),
            bytes,
            face: Some(font.face),
        };
        Ok((
            target,
            (font.origin != Origin::Catalog).then_some(font.path),
        ))
    }

    pub fn font(&self, id: &str) -> Result<FontInfo> {
        if id.starts_with("system-") {
            return Ok(system_font(id, false, self.system_font_index.as_deref())?.font);
        }
        if id.starts_with("import-") {
            return self.imports.font(id);
        }
        if id.starts_with("local-") {
            return self.local.font(id);
        }
        if !id.starts_with("catalog:") {
            if let Ok(font) = self.local.font(id) {
                return Ok(font);
            }
            if Path::new(id).is_file() {
                return Err(Error::new(
                    "file_target_requires_flag",
                    format!("\"{id}\" is a file path; pass it with --file"),
                ));
            }
        }
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
        let Some(font) = catalog.fonts().iter().find(|font| font.id == id) else {
            return self.local.copy(id, destination);
        };
        Cache::open(&self.state_dir)?.copy(&catalog, font, destination)
    }

    pub fn fetch(&self, id: &str) -> Result<FetchResult> {
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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

    /// Clears extracted bundles and indexes and returns the number of bundles removed.
    pub fn clear_cache(&self) -> Result<usize> {
        let removed = Cache::open(&self.state_dir)?.clear()?;
        crate::catalog::clear_index_cache(&self.state_dir)?;
        if let Some(path) = &self.system_font_index {
            crate::system::clear_index(path)?;
        }
        Ok(removed)
    }

    /// Checks the exact managed editions and their public documents before export.
    pub fn compose_preflight(&self, recipe: &Recipe) -> Result<PreflightReport> {
        self.compose_preflight_with_mode(recipe, ComposeMode::Materialized)
    }

    /// Checks the exact managed editions for the requested composition mode.
    pub fn compose_preflight_with_mode(
        &self,
        recipe: &Recipe,
        mode: ComposeMode,
    ) -> Result<PreflightReport> {
        self.with_composition_sources(recipe, |input| {
            let (_, sources, mut report) =
                compose::prepare_managed_with_mode(input, mode).into_parts();
            for issue in &mut report.issues {
                describe_managed_issue(issue, sources);
            }
            Ok(report)
        })
    }

    /// Composes the fixed editions in a recipe into a newly published directory.
    pub fn compose(&self, recipe: &Recipe, to: &Path) -> Result<ComposeResult> {
        self.compose_with_mode(recipe, to, ComposeMode::Materialized)
    }

    /// Composes a virtual composite configuration into a newly published directory.
    pub fn compose_virtual(&self, recipe: &Recipe, to: &Path) -> Result<ComposeResult> {
        self.compose_with_mode(recipe, to, ComposeMode::Virtual)
    }

    /// Composes the fixed editions in a recipe in either materialized or virtual mode.
    pub fn compose_with_mode(
        &self,
        recipe: &Recipe,
        to: &Path,
        mode: ComposeMode,
    ) -> Result<ComposeResult> {
        self.with_composition_sources(recipe, |input| {
            let sources = input.sources();
            let checked = compose::prepare_managed_with_mode(input, mode);
            if let Some(issue) = checked.report().issues.first() {
                let mut issue = issue.clone();
                describe_managed_issue(&mut issue, sources);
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
            let assignments = compose_ttf::allocate(recipe, sources)?;
            compose_ttf::export_managed_with_mode(checked, &assignments, to, mode)
        })
    }

    /// Checks the license of the source font of an edit and the output
    /// family before export (ADR 0047).
    pub fn edit_preflight(&self, edit: &EditManifest) -> Result<PreflightReport> {
        self.with_edit_source(&edit.source, |source| {
            crate::glyphs::edit::preflight(edit, source)
        })
    }

    /// Edits the glyphs of a managed font into a newly published directory
    /// (ADR 0047).
    pub fn edit_font(&self, edit: &EditManifest, to: &Path) -> Result<Edit> {
        self.with_edit_source(&edit.source, |source| {
            crate::glyphs::edit::edit(edit, source, to)
        })
    }

    /// Reads a font edition for the batch editing API (ADR 0055).
    pub fn inspect_font_for_batch(&self, id: &str) -> Result<crate::glyphs::batch::FontView> {
        let target = self.probe_target(id)?;
        crate::glyphs::batch::inspect(&target.bytes, target.face.unwrap_or(0))
    }

    /// Reads a font edition at `axes`; an axis that is left out has its
    /// default value (ADR 0091).
    pub fn inspect_font_for_batch_at(
        &self,
        id: &str,
        axes: &BTreeMap<String, f64>,
    ) -> Result<crate::glyphs::batch::FontView> {
        let target = self.probe_target(id)?;
        crate::glyphs::batch::inspect_at(&target.bytes, target.face.unwrap_or(0), axes)
    }

    /// Reads only `glyphs` and their components at `axes` (ADR 0091).
    pub fn inspect_glyphs_for_batch(
        &self,
        id: &str,
        glyphs: &[u16],
        axes: &BTreeMap<String, f64>,
    ) -> Result<crate::glyphs::batch::GlyphsView> {
        let target = self.probe_target(id)?;
        crate::glyphs::batch::inspect_glyphs(&target.bytes, target.face.unwrap_or(0), glyphs, axes)
    }

    /// Applies a batch to a managed font edition (ADR 0055).
    pub fn edit_font_batch(
        &self,
        id: &str,
        batch: &crate::glyphs::batch::Batch,
        to: &Path,
    ) -> Result<Edit> {
        self.with_edit_source(id, |source| crate::glyphs::batch::edit(batch, source, to))
    }

    /// The managed edition of the source of an edit. An ID that the
    /// management data does not have is `missing_font_source`, as in a
    /// composition (ADR 0047, ライセンスの確かめ).
    fn with_edit_source<T>(
        &self,
        id: &str,
        apply: impl FnOnce(&Source<'_>) -> Result<T>,
    ) -> Result<T> {
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
        let owned = self.composition_source(&catalog, id).map_err(|error| {
            if matches!(
                error.code.as_str(),
                "unknown_composition_font" | "unknown_font" | "unknown_system_font"
            ) {
                Error {
                    font_id: Some(id.to_owned()),
                    ..Error::new(
                        "missing_font_source",
                        format!("The management data has no font {id}."),
                    )
                }
            } else {
                error
            }
        })?;
        let documents: Vec<_> = owned
            .documents
            .iter()
            .map(|(path, bytes)| SourceDocument { path, bytes })
            .collect();
        apply(&Source {
            font: &owned.font,
            bytes: &owned.bytes,
            documents: &documents,
            reserved_font_names: owned.reserved_font_names.as_deref(),
        })
    }

    fn with_composition_sources<T>(
        &self,
        recipe: &Recipe,
        apply: impl FnOnce(ManagedComposition<'_>) -> Result<T>,
    ) -> Result<T> {
        recipe.validate()?;
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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
        apply(ManagedComposition {
            recipe,
            sources: &sources,
        })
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
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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
                attachments: Vec::new(),
                evidence_documents: Vec::new(),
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
            let terms = report.fonts[0].terms.as_ref();
            if terms.map(|terms| &terms.digest) == permission.reviewed_terms.as_ref() {
                permission.verify_documents(&root)?;
                license::apply_manual_permission(&mut report, permission);
            } else {
                license::reject_changed_terms(&mut report);
            }
        }
        Ok(report)
    }

    /// Rechecks the edition and restrictions before recording a portable permission.
    /// `reviewed_terms` is the digest of the terms in the report of
    /// `check_project_license`, and is required exactly when the report has terms.
    pub fn add_project_permission(
        &self,
        project: &Path,
        font: &ProjectFont,
        purpose: PermissionUse,
        basis: &str,
        documents: &[PathBuf],
        reviewed_terms: Option<&str>,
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
        let current = row.terms.as_ref().map(|terms| terms.digest.as_str());
        if current != reviewed_terms {
            return Err(Error::new(
                "terms_not_reviewed",
                match &row.terms {
                    Some(terms) => format!(
                        "Read the font's terms, then pass --reviewed-terms <DIGEST>.\n{}\n{terms}",
                        row.reason.as_deref().unwrap_or_default()
                    ),
                    None => "The documents next to this font have changed, and it no longer has terms to review. Omit --reviewed-terms.".into(),
                },
            ));
        }
        permissions::add(
            &root,
            font,
            purpose,
            basis,
            documents,
            reviewed_terms.map(str::to_owned),
        )
    }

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
                None,
                false,
                Vec::new(),
                Vec::new(),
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
        let nearby = crate::project_license::nearby_documents(root, &font);
        let managed = self.find_project_edition(expected, id)?;
        if let Some(edition) = managed {
            if edition.sha256 != expected.sha256 || edition.face != expected.face {
                return Ok(deny(font, "font_changed"));
            }
            if sets_terms(&edition) {
                let mut report = self.check_licenses_for(
                    format,
                    usage,
                    std::slice::from_ref(&edition.id),
                    permission_use == PermissionUse::PdfWhole,
                )?;
                let mut candidates = crate::project_license::candidates(root, &font);
                let outcome = crate::project_license::assess(
                    root,
                    &font,
                    &embedded,
                    edition.license_kind,
                    &mut candidates,
                );
                let row = &mut report.fonts[0];
                row.path = Some(expected.path.clone());
                row.nearby_documents = nearby;
                row.manual_confirmation_eligible = false;
                if embedding_needs_review(row, purpose)
                    && crate::purpose::technical_restriction(Some(&embedded), None, purpose)
                        .is_none()
                {
                    let same_kind = embedded.kind.is_none() || embedded.kind == row.license_kind;
                    match outcome {
                        ProjectDocOutcome::Rejected {
                            permission_allowed: false,
                            detail,
                            ..
                        } => row.reason = detail.or(row.reason.take()),
                        _ if same_kind
                            && !embedded.review_blocked
                            && embedded.status != crate::LicenseStatus::Unreadable =>
                        {
                            permit_after_review(row, &embedded, candidates);
                        }
                        _ => {}
                    }
                }
                return Ok(report);
            }
        }
        if let Some(reason) = crate::purpose::technical_restriction(Some(&embedded), None, purpose)
        {
            let mut report = deny(font, reason);
            report.fonts[0].nearby_documents = nearby;
            return Ok(report);
        }
        let mut candidates = crate::project_license::candidates(root, &font);
        let outcome = crate::project_license::assess(root, &font, &embedded, None, &mut candidates);
        let mut detail = None;
        // Whether the user may add a permission after reading terms that ktav cannot judge.
        let mut review = false;
        let mut report = match outcome {
            ProjectDocOutcome::Matched {
                kind,
                documents,
                attachments,
            } => {
                font.license_kind = Some(kind);
                font.license_unconfirmed = false;
                font.licenses = documents.clone();
                let metrics = match (embedded.os2_version, embedded.fs_type) {
                    (Some(version), crate::EmbeddingFlags::Value(flags)) => Some((version, flags)),
                    _ => None,
                };
                let selection = crate::purpose::select(&font, None, metrics, purpose);
                project_report(
                    format,
                    usage,
                    font,
                    selection,
                    Some(FontSelectionBasis::ProjectDocument),
                    false,
                    documents,
                    attachments,
                )
            }
            ProjectDocOutcome::Rejected {
                reason,
                detail: explanation,
                permission_allowed,
                evidence_documents,
            } => {
                detail = explanation;
                review = permission_allowed;
                project_report(
                    format,
                    usage,
                    font,
                    FontSelection::Disabled(reason.to_owned()),
                    None,
                    false,
                    evidence_documents,
                    Vec::new(),
                )
            }
            ProjectDocOutcome::None => {
                let selection = crate::purpose::select(&font, Some(&embedded), None, purpose);
                // A font without terms of its own needs only a basis, as in ADR 0022.
                let eligible = crate::purpose::manual_confirmation_eligible(
                    &font, &embedded, purpose, &selection,
                ) && candidates.is_empty();
                review = !eligible
                    && embedded.kind.is_none()
                    && !embedded.review_blocked
                    && embedded.status != crate::LicenseStatus::Unreadable;
                let source = embedded_source(font, bytes, &embedded);
                project_report(
                    format,
                    usage,
                    source.font,
                    selection,
                    None,
                    eligible,
                    Vec::new(),
                    source.documents,
                )
            }
        };
        let row = &mut report.fonts[0];
        row.nearby_documents = nearby;
        if detail.is_some() {
            row.reason = detail;
        }
        if review || embedding_needs_review(row, purpose) {
            permit_after_review(row, &embedded, candidates);
        }
        Ok(report)
    }

    /// The edition in ktav whose terms `check_project_license` used for the project font
    /// instead of the font's own records and the documents next to it.
    pub(crate) fn licensed_edition(
        &self,
        expected: &ProjectFont,
        id: Option<&str>,
    ) -> Result<Option<FontInfo>> {
        Ok(self.find_project_edition(expected, id)?.filter(sets_terms))
    }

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
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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
        let catalog = Catalog::open_dir(&self.catalog_dir)?;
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

fn system_font(id: &str, license_text: bool, index_path: Option<&Path>) -> Result<FontSearchEntry> {
    crate::system::font(id, license_text, index_path)?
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
        source_url: None,
        path: font.path.clone(),
        face: font.face,
        sha256: font.sha256.clone(),
        licenses: Vec::new(),
        license_kind: None,
        license_unconfirmed: true,
        available: true,
    }
}

/// Whether an edition in ktav decides the terms of its copy in a project. A reviewed
/// license or agreement can impose terms even when the copied file has no name-table
/// license record.
fn sets_terms(edition: &FontInfo) -> bool {
    edition.license_kind.is_some()
        || !edition.licenses.is_empty()
        || (edition.origin == Origin::System && crate::system::is_macos_bundled(&edition.path))
}

/// Whether the font has a license that ADR 0010 leaves to the user for PDF embedding.
fn embedding_needs_review(row: &license::FontReport, purpose: FontPurpose) -> bool {
    matches!(purpose, FontPurpose::PdfEmbed { .. })
        && row
            .license_kind
            .is_some_and(|kind| crate::terms::standard_text(kind).is_some())
        && row.selection == Some(FontSelection::Disabled("license_review_required".into()))
}

/// Lets the user add a permission for this font after reading everything ktav found.
fn permit_after_review(
    row: &mut license::FontReport,
    embedded: &EmbeddedLicense,
    candidates: Vec<crate::project_license::Candidate>,
) {
    // The font's own records may name the license when a document next to it is unknown.
    let kind = row
        .license_kind
        .or(embedded.kind)
        .filter(|kind| crate::terms::standard_text(*kind).is_some());
    if let Some(kind) = kind {
        row.references = license::references_for(kind, Use::Embedded);
        if row.license_kind.is_some() {
            row.reason = Some(license::embedding_review_reason(kind).into());
        }
    }
    let standard = kind.filter(|kind| {
        !candidates
            .iter()
            .any(|candidate| candidate.applies_text_of(*kind))
    });
    row.manual_confirmation_eligible = true;
    row.terms = Some(license::Terms::new(
        embedded,
        candidates.into_iter().map(Into::into),
        standard,
    ));
}

#[allow(clippy::too_many_arguments)]
fn project_report(
    format: Format,
    usage: Use,
    font: FontInfo,
    selection: FontSelection,
    selection_basis: Option<FontSelectionBasis>,
    eligible: bool,
    evidence_documents: Vec<LicenseDocument>,
    attachments: Vec<(PathBuf, Vec<u8>)>,
) -> LicenseReport {
    let path = font.path.clone();
    let mut report = license::check(format, usage, &[font]);
    report.fonts[0].path = Some(path);
    license::set_selections(
        &mut report,
        vec![license::OutputDecision {
            selection: Some(selection),
            selection_basis,
            attachment: None,
            attachments,
            evidence_documents,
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

fn import_search_entry(
    font: FontInfo,
    license_text: bool,
    purpose: FontPurpose,
) -> FontSearchEntry {
    let bytes = checked_file(&font);
    let license = match &bytes {
        Ok(bytes) => EmbeddedLicense::from_bytes(bytes, font.face, license_text),
        Err(_) => EmbeddedLicense::unreadable(),
    };
    let mut entry = FontSearchEntry::new(font, Some(license), Vec::new());
    entry.selection = match bytes {
        Ok(_) => {
            crate::purpose::select(&entry.font, entry.embedded_license.as_ref(), None, purpose)
        }
        Err(error) => FontSelection::Disabled(error.code),
    };
    entry
}

pub(crate) fn visit_system_search(
    paths: Vec<PathBuf>,
    index_use: crate::system::IndexUse<'_>,
    filter: &SearchQuery,
    license_text: bool,
    purpose: FontPurpose,
    range: Range<usize>,
    mut visit: impl FnMut(FontSearchEntry) -> Result<()>,
) -> Result<()> {
    crate::system::visit_fonts(
        paths,
        index_use,
        filter,
        license_text,
        range,
        |font, license| {
            visit(system_search_entry(
                font,
                license,
                purpose,
                crate::system::is_macos_bundled,
            ))
        },
    )
}

fn system_search_entry(
    font: FontInfo,
    license: EmbeddedLicense,
    purpose: FontPurpose,
    is_macos_bundled: impl FnOnce(&Path) -> bool,
) -> FontSearchEntry {
    let macos_selection =
        if font.available && purpose != FontPurpose::Compose && is_macos_bundled(&font.path) {
            crate::purpose::macos_search_selection(purpose, license.fs_type)
        } else {
            None
        };
    let mut entry = FontSearchEntry::new(font, Some(license), Vec::new());
    if let Some(selection) = macos_selection {
        entry.selection = selection;
        entry.selection_basis = Some(FontSelectionBasis::MacosSla);
    } else {
        entry.selection =
            crate::purpose::select(&entry.font, entry.embedded_license.as_ref(), None, purpose);
    }
    entry
}

#[cfg(test)]
#[test]
fn adr0066_i3_only_purposes_that_use_macos_selection_check_bundling() {
    let font = FontInfo {
        id: "system-example".into(),
        origin: Origin::System,
        family: "Example".into(),
        style: "Regular".into(),
        version: None,
        source: None,
        source_url: None,
        path: PathBuf::from("/example/Font.ttf"),
        face: 0,
        sha256: String::new(),
        licenses: Vec::new(),
        license_kind: None,
        license_unconfirmed: true,
        available: true,
    };
    let mut license = EmbeddedLicense::from_bytes(&[], 0, false);
    license.fs_type = crate::EmbeddingFlags::Value(0);
    let compose = system_search_entry(font.clone(), license.clone(), FontPurpose::Compose, |_| {
        panic!("compose does not need macOS bundling status")
    });
    assert_eq!(compose.selection_basis, None);

    let pdf = system_search_entry(
        font.clone(),
        license.clone(),
        FontPurpose::PdfEmbed { whole_font: false },
        |path| {
            assert_eq!(path, font.path);
            true
        },
    );
    assert_eq!(pdf.selection, FontSelection::Enabled);
    assert_eq!(pdf.selection_basis, Some(FontSelectionBasis::MacosSla));
    let whole_pdf = system_search_entry(
        font,
        license,
        FontPurpose::PdfEmbed { whole_font: true },
        |_| true,
    );
    assert_eq!(
        whole_pdf.selection,
        FontSelection::Disabled("macos_pdf_subset_required".into())
    );
    assert_eq!(
        whole_pdf.selection_basis,
        Some(FontSelectionBasis::MacosSla)
    );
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
    // The index ties the edition and document digests to their assets.
    // Catalog::bytes verifies each extracted member against that asset.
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

/// Validated recipe and verified edition bytes from one management operation.
pub(crate) struct ManagedComposition<'a> {
    recipe: &'a Recipe,
    sources: &'a [Source<'a>],
}

impl<'a> ManagedComposition<'a> {
    pub(crate) fn recipe(&self) -> &'a Recipe {
        self.recipe
    }

    pub(crate) fn sources(&self) -> &'a [Source<'a>] {
        self.sources
    }
}

fn describe_managed_issue(issue: &mut compose::Issue, sources: &[Source<'_>]) {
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

pub(crate) fn edition_error(font: &FontInfo, mut error: Error) -> Error {
    let edition = font.version.as_deref().unwrap_or("unknown");
    error.font_id = Some(font.id.clone());
    error.message = format!("{} (edition {edition}): {}", font.id, error.message);
    error
}

#[cfg(test)]
#[path = "library/compose_tests.rs"]
mod compose_tests;
