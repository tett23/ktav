use clap::{CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};
#[cfg(not(target_os = "wasi"))]
use ktav_fonts::catalog;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use ktav_fonts::compose::Recipe;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
use ktav_fonts::permissions::{self, Permission, PermissionUse, ProjectFont};
use ktav_fonts::{
    CopyResult, EmbeddedText, Error, FontInfo, FontPurpose, FontSearchEntry, FontSelection,
    FontSelectionBasis, Library, LicenseKind, Origin, Result, default_state_dir,
    license::{Format, LicenseReport, Use},
    local::Registration,
};
use serde::Serialize;
use std::{
    fmt::Write as _,
    io::{self, Write as _},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser)]
#[command(name = "ktav", version, about = "Find and manage project fonts")]
struct Cli {
    /// Use this directory for the catalog and font index.
    #[arg(long, global = true, value_name = "DIR")]
    state_dir: Option<PathBuf>,
    /// Write operation results or errors as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Search catalog, registered, imported and system fonts.
    Search {
        query: Option<String>,
        #[arg(long, value_enum)]
        source: Option<Source>,
        /// Include the available license body in each result.
        #[arg(long)]
        license_text: bool,
        #[arg(long = "for", value_enum, default_value_t = Purpose::Project)]
        purpose: Purpose,
        /// Embed the whole font in PDF instead of a subset.
        #[arg(long)]
        whole_font: bool,
    },
    /// Show details and license documents for a font.
    Show {
        #[arg(value_name = "FONT_ID")]
        font: String,
    },
    /// Copy a font and its license documents into a project or shared library.
    Copy {
        #[arg(value_name = "FONT_ID")]
        font: String,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
        /// Copy only the font from an import for local project use.
        #[arg(long)]
        local_use: bool,
    },
    /// Store a local font and its documents in the private ktav library.
    Import {
        #[arg(value_name = "FONT_FILE")]
        font: PathBuf,
        /// Keep a license or private agreement with the import.
        #[arg(long, value_name = "FILE")]
        license: Vec<PathBuf>,
        /// Mark a document to include when the font is copied for distribution.
        #[arg(long, value_name = "FILE")]
        notice: Vec<PathBuf>,
    },
    /// Extract a verified catalog font and its documents into the cache.
    Fetch {
        #[arg(value_name = "FONT_ID")]
        font: String,
    },
    /// Manage files extracted from the catalog.
    #[command(subcommand)]
    Cache(CacheCommand),
    /// Manage fonts at their existing local paths.
    #[command(subcommand)]
    Local(LocalCommand),
    /// Build and select font catalog snapshots.
    #[cfg(not(target_os = "wasi"))]
    #[command(subcommand)]
    Catalog(CatalogCommand),
    /// Report font license requirements for a deliverable.
    #[command(subcommand)]
    License(LicenseCommand),
    /// Generate a composite font and its required license documents.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    Compose {
        #[arg(value_name = "RECIPE")]
        recipe: PathBuf,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Source {
    Catalog,
    Local,
    Import,
    System,
}

impl From<Source> for Origin {
    fn from(source: Source) -> Self {
        match source {
            Source::Catalog => Self::Catalog,
            Source::Local => Self::Local,
            Source::Import => Self::Import,
            Source::System => Self::System,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Purpose {
    Project,
    Print,
    PdfEmbed,
    HtmlBundle,
    EpubBundle,
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    Compose,
}

impl Purpose {
    fn for_selection(self, whole_font: bool) -> Result<FontPurpose> {
        if whole_font && !matches!(self, Self::PdfEmbed) {
            return Err(Error::new(
                "invalid_font_use",
                "--whole-font requires --for pdf-embed.",
            ));
        }
        Ok(match self {
            Self::Project => FontPurpose::Project,
            Self::Print => FontPurpose::Print,
            Self::PdfEmbed => FontPurpose::PdfEmbed { whole_font },
            Self::HtmlBundle => FontPurpose::HtmlBundle,
            Self::EpubBundle => FontPurpose::EpubBundle,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            Self::Compose => FontPurpose::Compose,
        })
    }
}

#[derive(Subcommand)]
enum LocalCommand {
    /// Register and scan a font file or directory.
    Register { path: PathBuf },
    /// List paths registered with ktav.
    List,
    /// Refresh one registration or all registrations.
    Rescan {
        #[arg(value_name = "REGISTRATION_ID")]
        id: Option<String>,
    },
    /// Remove a registration from the index.
    Unregister {
        #[arg(value_name = "REGISTRATION_ID")]
        id: String,
    },
    /// Associate a license document with a local font file.
    SetLicense {
        #[arg(value_name = "FONT_ID")]
        font: String,
        path: PathBuf,
    },
}

#[cfg(not(target_os = "wasi"))]
#[derive(Subcommand)]
enum CatalogCommand {
    /// Build a snapshot and checksum from a pinned TOML definition.
    Build {
        #[arg(value_name = "DEFINITION")]
        definition: PathBuf,
        #[arg(long, value_name = "FILE")]
        to: PathBuf,
    },
    /// Select a published snapshot from the ktav repository.
    Update {
        #[arg(value_name = "CATALOG_VERSION")]
        version: String,
    },
}

#[derive(Subcommand)]
enum CacheCommand {
    /// Clear extracted files while preserving the active catalog and imported fonts.
    Clear,
}

#[derive(Subcommand)]
enum LicenseCommand {
    /// Report required documents and review items.
    Check {
        #[arg(long, value_enum)]
        format: OutputFormat,
        #[arg(long, value_enum)]
        font_use: FontUse,
        /// Embed the whole font in PDF instead of a subset.
        #[arg(long)]
        whole_font: bool,
        #[arg(value_name = "FONT_ID")]
        fonts: Vec<String>,
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        #[arg(long, requires_all = ["font_path", "face", "sha256"])]
        project: Option<PathBuf>,
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        #[arg(long, requires = "project")]
        font_path: Option<PathBuf>,
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        #[arg(long, requires = "project")]
        face: Option<u32>,
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        #[arg(long, requires = "project")]
        sha256: Option<String>,
    },
    /// Add, list, or revoke a permission in a Golem workspace.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[command(subcommand)]
    Permission(PermissionCommand),
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[derive(Subcommand)]
enum PermissionCommand {
    /// Save an individually confirmed permission for a single edition and use.
    Add {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        font_path: PathBuf,
        #[arg(long)]
        face: u32,
        #[arg(long)]
        sha256: String,
        #[arg(long, value_enum)]
        purpose: OutputPurpose,
        #[arg(long)]
        basis: String,
        #[arg(long = "document")]
        documents: Vec<PathBuf>,
    },
    /// Show the permissions recorded in this workspace.
    List {
        #[arg(long)]
        project: PathBuf,
    },
    /// Remove an existing permission by its ID.
    Revoke {
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        id: String,
    },
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[derive(Clone, Copy, ValueEnum)]
enum OutputPurpose {
    PdfSubset,
    PdfWhole,
    HtmlBundle,
    EpubBundle,
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
impl From<OutputPurpose> for PermissionUse {
    fn from(purpose: OutputPurpose) -> Self {
        match purpose {
            OutputPurpose::PdfSubset => Self::PdfSubset,
            OutputPurpose::PdfWhole => Self::PdfWhole,
            OutputPurpose::HtmlBundle => Self::HtmlBundle,
            OutputPurpose::EpubBundle => Self::EpubBundle,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Pdf,
    Html,
    Epub,
}

impl From<OutputFormat> for Format {
    fn from(format: OutputFormat) -> Self {
        match format {
            OutputFormat::Pdf => Self::Pdf,
            OutputFormat::Html => Self::Html,
            OutputFormat::Epub => Self::Epub,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum FontUse {
    Embedded,
    Bundled,
    Generic,
}

impl From<FontUse> for Use {
    fn from(font_use: FontUse) -> Self {
        match font_use {
            FontUse::Embedded => Self::Embedded,
            FontUse::Bundled => Self::Bundled,
            FontUse::Generic => Self::Generic,
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::License(LicenseCommand::Check {
        font_use,
        fonts,
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        project,
        ..
    }) = &cli.command
        && !matches!(font_use, FontUse::Generic)
        && fonts.is_empty()
    {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        let needs_font = project.is_none();
        #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
        let needs_font = true;
        if needs_font {
            Cli::command()
                .error(
                    ErrorKind::MissingRequiredArgument,
                    "Specify a FONT_ID for embedded or bundled fonts.",
                )
                .exit();
        }
    }
    let json = cli.json;
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if json {
                let error = serde_json::to_string(&error)
                    .expect("an error containing strings can be serialized");
                eprintln!("{error}");
            } else {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: Cli) -> Result<()> {
    let state_dir = match cli.state_dir {
        Some(directory) => directory,
        None => default_state_dir()?,
    };
    let library = Library::open(&state_dir)?;
    let json = cli.json;

    match cli.command {
        Command::Search {
            query,
            source,
            license_text,
            purpose,
            whole_font,
        } => {
            let result = library.search_details_for(
                query.as_deref(),
                source.map(Origin::from),
                license_text,
                purpose.for_selection(whole_font)?,
            )?;
            for warning in result.diagnostics {
                if json {
                    writeln!(io::stderr().lock(), "{}", serde_json::to_string(&warning)?)?;
                } else {
                    writeln!(io::stderr().lock(), "Warning: {}", warning.message)?;
                }
            }
            emit(json, &result.fonts, |fonts| display_search(fonts))
        }
        Command::Show { font } => emit(json, &library.font_details(&font)?, display_font_details),
        Command::Copy {
            font,
            to,
            local_use,
        } => emit(json, &library.copy_to(&font, &to, local_use)?, |install| {
            display_copy(&install.files)
        }),
        Command::Import {
            font,
            license,
            notice,
        } => {
            let fonts = library.imports().import(&font, &license, &notice)?;
            emit(json, &fonts, |fonts| display_fonts(fonts))
        }
        Command::Fetch { font } => emit(json, &library.fetch(&font)?, |result| {
            if result.reused {
                format!("Reused {}", result.id)
            } else {
                format!("Cached {}", result.id)
            }
        }),
        Command::Cache(CacheCommand::Clear) => emit(json, &library.clear_cache()?, |count| {
            format!("Removed {count} cached bundles.")
        }),
        Command::Local(command) => execute_local(&library, command, json),
        #[cfg(not(target_os = "wasi"))]
        Command::Catalog(CatalogCommand::Build { definition, to }) => {
            emit(json, &catalog::build_from(&definition, &to)?, |snapshot| {
                format!(
                    "Catalog {}: {} ({})",
                    snapshot.version,
                    snapshot.path.display(),
                    snapshot.sha256
                )
            })
        }
        #[cfg(not(target_os = "wasi"))]
        Command::Catalog(CatalogCommand::Update { version }) => {
            emit(json, &catalog::update(&state_dir, &version)?, |version| {
                format!("Catalog {version} selected.")
            })
        }
        Command::License(LicenseCommand::Check {
            format,
            font_use,
            whole_font,
            fonts,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            project,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            font_path,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            face,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            sha256,
        }) => {
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            if let Some(project) = project {
                if fonts.len() > 1 {
                    return Err(Error::new(
                        "invalid_font_use",
                        "Choose at most one FONT_ID in project mode.",
                    ));
                }
                let expected = ProjectFont {
                    path: font_path.expect("clap requires --font-path"),
                    face: face.expect("clap requires --face"),
                    sha256: sha256.expect("clap requires --sha256"),
                };
                let purpose =
                    PermissionUse::from_output(format.into(), font_use.into(), whole_font)?;
                let report = library.check_project_license(
                    &project,
                    &expected,
                    purpose,
                    fonts.first().map(String::as_str),
                )?;
                return emit(json, &report, display_license_report);
            }
            let report =
                library.check_licenses_for(format.into(), font_use.into(), &fonts, whole_font)?;
            emit(json, &report, display_license_report)
        }
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        Command::License(LicenseCommand::Permission(command)) => {
            execute_permission(&library, command, json)
        }
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        Command::Compose { recipe, to } => {
            let settings =
                Recipe::parse(&std::fs::read_to_string(&recipe)?).map_err(|mut error| {
                    error.path = Some(recipe);
                    error
                })?;
            emit(json, &library.compose(&settings, &to)?, |export| {
                format!("Generated {}", export.font.display())
            })
        }
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn execute_permission(library: &Library, command: PermissionCommand, json: bool) -> Result<()> {
    match command {
        PermissionCommand::Add {
            project,
            font_path,
            face,
            sha256,
            purpose,
            basis,
            documents,
        } => {
            let font = ProjectFont {
                path: font_path,
                face,
                sha256,
            };
            emit(
                json,
                &library.add_project_permission(
                    &project,
                    &font,
                    purpose.into(),
                    &basis,
                    &documents,
                )?,
                display_permission,
            )
        }
        PermissionCommand::List { project } => emit(json, &permissions::list(&project)?, |rows| {
            if rows.is_empty() {
                return "No project font permissions.".to_owned();
            }
            rows.iter()
                .map(display_permission)
                .collect::<Vec<_>>()
                .join("\n")
        }),
        PermissionCommand::Revoke { project, id } => {
            emit(json, &permissions::revoke(&project, &id)?, |record| {
                format!("Removed {}", display_permission(record))
            })
        }
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn display_permission(record: &Permission) -> String {
    format!(
        "{}  {} face {} ({:?})  {}",
        record.id,
        record.font.path.display(),
        record.font.face,
        record.purpose,
        record.basis
    )
}

fn execute_local(library: &Library, command: LocalCommand, json: bool) -> Result<()> {
    let local = library.local();
    match command {
        LocalCommand::Register { path } => {
            emit(json, &local.register(&path)?, display_registration)
        }
        LocalCommand::List => emit(json, &local.registrations()?, |paths| {
            display_registrations(paths)
        }),
        LocalCommand::Rescan { id } => emit(json, &local.rescan(id.as_deref())?, |paths| {
            display_registrations(paths)
        }),
        LocalCommand::Unregister { id } => emit(json, &local.unregister(&id)?, |path| {
            format!("Removed {}", display_registration(path))
        }),
        LocalCommand::SetLicense { font, path } => {
            emit(json, &library.set_license(&font, &path)?, display_font)
        }
    }
}

fn emit<T: Serialize>(
    json: bool,
    value: &T,
    human_output: impl FnOnce(&T) -> String,
) -> Result<()> {
    let output = if json {
        serde_json::to_string(value)
            .map_err(|error| Error::new("output_error", error.to_string()))?
    } else {
        human_output(value)
    };
    writeln!(io::stdout().lock(), "{output}")?;
    Ok(())
}

fn display_fonts(fonts: &[FontInfo]) -> String {
    if fonts.is_empty() {
        return "No matching fonts.".into();
    }
    fonts
        .iter()
        .map(|font| {
            format!(
                "{}\t{}\t{}\t{}",
                font.id,
                font.family,
                font.style,
                origin_name(font.origin)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_search(entries: &[FontSearchEntry]) -> String {
    if entries.is_empty() {
        return "No matching fonts.".into();
    }
    entries
        .iter()
        .map(|entry| {
            let mut text = format!(
                "{}\t{}\t{}\t{}\t{}",
                entry.font.id,
                entry.font.family,
                entry.font.style,
                origin_name(entry.font.origin),
                selection_label(&entry.selection)
            );
            if let Some(purpose) = entry.purpose {
                let _ = write!(text, "\t{}", purpose.name());
            }
            if entry.selection_basis == Some(FontSelectionBasis::MacosSla) {
                let _ = write!(text, "\tmacos_sla");
            }
            append_license_details(&mut text, entry);
            text
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_font_details(entry: &FontSearchEntry) -> String {
    let mut text = display_font(&entry.font);
    let _ = write!(text, "\nSelection: {}", selection_label(&entry.selection));
    append_license_details(&mut text, entry);
    text
}

fn selection_label(selection: &FontSelection) -> String {
    match selection {
        FontSelection::Enabled => "enabled".into(),
        FontSelection::Disabled(reason) => format!("disabled ({reason})"),
    }
}

fn append_license_details(text: &mut String, entry: &FontSearchEntry) {
    if let Some(embedded) = &entry.embedded_license {
        let _ = write!(text, "\nEmbedded license: {}", embedded.status.name());
        if let Some(kind) = embedded.kind {
            let _ = write!(text, " ({})", license_kind_label(kind));
        }
        for (label, records) in [
            ("License URL", &embedded.url),
            ("Copyright", &embedded.copyright),
            ("License text", &embedded.description),
        ] {
            for record in records {
                if let EmbeddedText::Decoded(value) = &record.text {
                    let _ = write!(text, "\n{label}: {value}");
                }
            }
        }
    } else if let Some(kind) = entry.font.license_kind {
        let _ = write!(text, "\nLicense: {}", license_kind_label(kind));
    }
    for license in &entry.license_texts {
        let _ = write!(text, "\nLicense text: {license}");
    }
}

fn license_kind_label(kind: LicenseKind) -> &'static str {
    match kind {
        LicenseKind::Ofl11 => "SIL Open Font License 1.1",
        LicenseKind::Mit => "MIT",
        LicenseKind::Apache20 => "Apache 2.0",
        LicenseKind::Ipa10 => "IPA Font License 1.0",
        LicenseKind::Other => "other",
    }
}

fn display_font(font: &FontInfo) -> String {
    let origin = origin_name(font.origin);
    let mut lines = vec![
        format!("{} {}", font.family, font.style),
        format!("ID: {}", font.id),
        format!("Origin: {origin}"),
    ];
    if let Some(source) = &font.source {
        lines.push(format!("Source: {source}"));
    }
    if let Some(version) = &font.version {
        lines.push(format!("Version: {version}"));
    }
    if font.origin != Origin::Catalog {
        lines.push(format!("Path: {}", font.path.display()));
        let availability = if font.available {
            "available"
        } else {
            "unavailable"
        };
        lines.push(format!("Status: {availability}"));
    }
    let license = match (font.license_unconfirmed, font.license_kind) {
        (true, _) | (false, None) => "unconfirmed",
        (false, Some(kind)) => license_kind_label(kind),
    };
    lines.push(format!("License: {license}"));
    lines.extend(
        font.licenses
            .iter()
            .map(|license| format!("License document: {}", license.path.display())),
    );
    lines.join("\n")
}

fn origin_name(origin: Origin) -> &'static str {
    match origin {
        Origin::Catalog => "catalog",
        Origin::Local => "local",
        Origin::Import => "import",
        Origin::System => "system",
    }
}

fn display_copy(copy: &CopyResult) -> String {
    let mut output = String::new();
    for (verb, paths) in [("Saved", &copy.saved), ("Reused", &copy.reused)] {
        for path in paths {
            let _ = writeln!(output, "{verb}: {}", path.display());
        }
    }
    output.trim_end_matches('\n').to_owned()
}

fn display_registration(path: &Registration) -> String {
    format!("{}\t{}", path.id, path.path.display())
}

fn display_registrations(paths: &[Registration]) -> String {
    if paths.is_empty() {
        return "No registered paths.".into();
    }
    paths
        .iter()
        .map(display_registration)
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_license_report(report: &LicenseReport) -> String {
    let mut lines = vec![format!(
        "{:?} / {:?}: {:?}",
        report.format, report.usage, report.status
    )];
    for font in &report.fonts {
        lines.push(format!("{}: {:?} ({})", font.family, font.status, font.id));
        if let Some(reason) = &font.reason {
            lines.push(format!("  {reason}"));
        }
        if let Some(selection) = &font.selection {
            lines.push(format!("  Selection: {}", selection_label(selection)));
        }
        if font.selection_basis == Some(FontSelectionBasis::MacosSla) {
            lines.push("  Selection basis: macos_sla".into());
        }
        if let Some(id) = &font.manual_permission_id {
            lines.push(format!("  Project permission: {id}"));
        }
        for reference in &font.references {
            lines.push(format!("  {} — {}", reference.rule, reference.url));
        }
    }
    for document in &report.documents {
        let label = if document.required {
            "Attach"
        } else {
            "Preserve if supplied"
        };
        lines.push(format!(
            "{label}: {} ({})",
            document.path.display(),
            document.sha256
        ));
    }
    lines.join("\n")
}
