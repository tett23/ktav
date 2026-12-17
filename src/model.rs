use serde::{Deserialize, Serialize};
use std::fmt;
use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Error {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_id: Option<String>,
}

impl Error {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            path: None,
            font_id: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        let code = match error.kind() {
            io::ErrorKind::NotFound => "not_found",
            io::ErrorKind::PermissionDenied => "permission_denied",
            _ => "io_error",
        };
        Self::new(code, error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new("invalid_json", error.to_string())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Catalog,
    Local,
    Import,
    System,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentRole {
    License,
    Notice,
    Private,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LicenseKind {
    #[serde(rename = "OFL-1.1", alias = "OFL-1.1-RFN", alias = "OFL-1.1-no-RFN")]
    Ofl11,
    #[serde(rename = "MIT")]
    Mit,
    #[serde(rename = "Apache-2.0")]
    Apache20,
    #[serde(rename = "IPA", alias = "IPA-1.0")]
    Ipa10,
    #[serde(rename = "CC-BY-4.0")]
    CcBy40,
    #[serde(rename = "CC-BY-ND-4.0")]
    CcByNd40,
    #[serde(rename = "CC0-1.0")]
    Cc010,
    #[serde(rename = "BSD-2-Clause")]
    Bsd2Clause,
    #[serde(rename = "BSD-3-Clause")]
    Bsd3Clause,
    #[serde(rename = "MPL-2.0")]
    Mpl20,
    #[serde(rename = "UFL-1.0")]
    Ufl10,
    #[serde(rename = "Other")]
    Other,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LicenseDocument {
    pub path: PathBuf,
    pub sha256: String,
    pub role: DocumentRole,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FontInfo {
    pub id: String,
    pub origin: Origin,
    pub family: String,
    pub style: String,
    pub version: Option<String>,
    pub source: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    pub path: PathBuf,
    pub face: u32,
    pub sha256: String,
    pub licenses: Vec<LicenseDocument>,
    pub license_kind: Option<LicenseKind>,
    pub license_unconfirmed: bool,
    pub available: bool,
}
