use crate::cache::{Cache, FetchResult};
use crate::catalog::Catalog;
use crate::imports::Imports;
use crate::license::{self, Format, LicenseReport, Use};
use crate::local::LocalStore;
use crate::matching::{Match, resolve, verified_license};
use crate::{CopyResult, Error, FontInfo, Origin, Result, search};
use serde::Serialize;
use std::path::{Path, PathBuf};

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
        let mut fonts = Vec::new();
        if matches!(origin, None | Some(Origin::Catalog)) {
            fonts.extend_from_slice(Catalog::open(&self.state_dir)?.fonts());
        }
        if origin != Some(Origin::Catalog) {
            fonts.extend(self.local.fonts()?);
            fonts.extend(self.imports.fonts()?);
        }
        Ok(search(&fonts, query, origin).into_iter().cloned().collect())
    }

    pub fn font(&self, id: &str) -> Result<FontInfo> {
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
