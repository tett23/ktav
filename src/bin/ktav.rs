use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};
use ktav_fonts::bom;
use ktav_fonts::catalog;
use ktav_fonts::compose::{ComposeMode, CompositeKind, Recipe};
use ktav_fonts::glyphs::batch::parse_glyphs;
use ktav_fonts::permissions::{self, Permission, PermissionUse, ProjectFont};
use ktav_fonts::{
    CopyResult, EmbeddedText, Error, FontInfo, FontPurpose, FontSearchEntry, FontSelection,
    FontSelectionBasis, Library, LicenseKind, LicenseSource, Origin, Result, check_source_url,
    default_state_dir,
    license::{Format, LicenseReport, Use},
    local::Registration,
    probe::{
        self, CompositeInspection, Inspection, RenderRequest, ShapeRequest, Shaping, Subject,
        Target, Validation,
    },
};
use serde::Serialize;
use std::{
    borrow::Cow,
    fmt::Write as _,
    io::{self, Read as _, Write as _},
    num::NonZeroU16,
    ops::Range,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "ktav",
    bin_name = "ktav",
    version,
    about = "Find and manage project fonts",
    disable_help_subcommand = true,
    after_help = "AI Help:\n  ktav help [<SUBCOMMAND>...] --ai    Output structured JSON help for AI agents"
)]
struct Cli {
    /// Use this directory for the state, cache, and local font index.
    #[arg(long, global = true, value_name = "DIR")]
    state_dir: Option<PathBuf>,
    /// Use this directory for the active catalog and its indexes.
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        value_parser = clap::builder::OsStringValueParser::new(),
    )]
    catalog_dir: Option<std::ffi::OsString>,
    /// Write operation results or errors as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Search catalog, registered, imported and system fonts.
    Search {
        /// Search terms. Omit to list all fonts from the selected sources.
        query: Option<String>,
        #[arg(long, value_enum)]
        source: Option<Source>,
        /// Read system fonts again and refresh the local index
        #[arg(long)]
        refresh_system_index: bool,
        /// Include the available license body in each result.
        #[arg(long)]
        license_text: bool,
        #[arg(long = "for", value_enum, default_value_t = Purpose::Project)]
        purpose: Purpose,
        /// Embed the whole font in PDF instead of a subset.
        #[arg(long)]
        whole_font: bool,
        /// Select zero-based results from START up to, but excluding, END.
        #[arg(long, value_name = "START..END", value_parser = parse_search_range)]
        range: Option<Range<usize>>,
        /// Write one JSON object per matching font.
        #[arg(long)]
        jsonl: bool,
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
        /// Keep a license with the import. Use - once to read UTF-8 text from stdin.
        #[arg(long, value_name = "FILE")]
        license: Vec<PathBuf>,
        /// Record where the font was obtained.
        #[arg(long, value_name = "URL")]
        source_url: Option<String>,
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
    #[command(subcommand)]
    Catalog(CatalogCommand),
    /// Report font license requirements for a deliverable.
    #[command(subcommand)]
    License(LicenseCommand),
    /// Generate a composite font and its required license documents
    Compose {
        #[arg(value_name = "RECIPE")]
        recipe: PathBuf,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
        /// Emit virtual composite configuration without generating a physical font file
        #[arg(long = "virtual")]
        virtual_mode: bool,
    },
    /// Inspect, validate, shape, or render a font file.
    #[command(subcommand)]
    Font(FontCommand),
    /// Show human-readable or AI-structured help for ktav commands
    Help(help_cmd::HelpArgs),
}

#[derive(Subcommand)]
enum FontCommand {
    /// Build an OpenType font from SVG glyphs and a TOML manifest.
    Build {
        #[arg(value_name = "MANIFEST")]
        manifest: PathBuf,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
        /// Build the profile of this name from the manifest.
        #[arg(long, value_name = "NAME")]
        profile: Option<String>,
    },
    /// Edit the glyphs of a managed font with SVG glyphs and a TOML manifest.
    Edit {
        #[arg(value_name = "MANIFEST")]
        manifest: PathBuf,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    /// Read and edit managed font editions using a versioned change list.
    #[command(subcommand)]
    Batch(FontBatchCommand),
    /// Show the metadata of each face.
    Inspect {
        #[command(flatten)]
        target: FaceTarget,
    },
    /// Validate a font file and report findings; exit with 3 when there are errors.
    Validate {
        #[command(flatten)]
        target: FileTarget,
    },
    /// Shape text and show glyph IDs and positions in font units.
    Shape {
        #[command(flatten)]
        target: FaceTarget,
        #[arg(long, value_name = "TEXT")]
        text: String,
        #[command(flatten)]
        options: ShapeOptions,
        /// Axis values such as wght=700,wdth=75.
        #[arg(long, value_name = "LIST")]
        variations: Option<String>,
    },
    /// Render a glyph or a line of text to a PNG file.
    Render {
        #[command(flatten)]
        target: FaceTarget,
        /// Pixels per em.
        #[arg(long, value_name = "P", value_parser = clap::value_parser!(u16).range(1..))]
        ppem: u16,
        /// Choose the rendering backend
        #[arg(long, value_enum, value_name = "BACKEND", default_value = "sofel")]
        backend: RenderBackend,
        #[arg(
            long,
            value_name = "TEXT",
            required_unless_present_any = ["glyph", "character"],
            conflicts_with_all = ["glyph", "character"]
        )]
        text: Option<String>,
        #[arg(
            long,
            value_name = "GID",
            conflicts_with_all = ["character", "features", "direction", "script", "language"]
        )]
        glyph: Option<u32>,
        #[arg(
            long = "char",
            id = "character",
            value_name = "U+XXXX",
            value_parser = parse_code_point,
            conflicts_with_all = ["features", "direction", "script", "language"]
        )]
        character: Option<char>,
        #[command(flatten)]
        options: ShapeOptions,
        /// Axis values such as wght=700,wdth=75.
        #[arg(long, value_name = "LIST")]
        variations: Option<String>,
        /// Draw color glyphs and bitmap strikes.
        #[arg(long)]
        color: bool,
        /// The font palette for --color.
        #[arg(long, value_name = "N", requires = "color")]
        palette: Option<u16>,
        #[arg(long, value_name = "FILE")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum FontBatchCommand {
    /// Read glyphs and positioning data from a managed font edition.
    Inspect {
        #[arg(value_name = "FONT_ID")]
        font: String,
        /// Axis values such as wght=700,wdth=75.
        #[arg(long, value_name = "LIST")]
        variations: Option<String>,
        /// Read only these glyph IDs and their components, such as 34,3977.
        #[arg(long, value_name = "LIST")]
        glyphs: Option<String>,
    },
    /// Apply a versioned batch to a managed font edition.
    Apply {
        #[arg(value_name = "FONT_ID")]
        font: String,
        #[arg(value_name = "EDITS_JSON")]
        edits: PathBuf,
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum RenderBackend {
    Sofel,
    CoreText,
}

/// A font ID or a font file, with an optional face of the file.
#[derive(Args)]
struct FaceTarget {
    #[arg(value_name = "FONT_ID", required_unless_present = "file")]
    font: Option<String>,
    #[arg(long, value_name = "PATH", conflicts_with = "font")]
    file: Option<PathBuf>,
    #[arg(long, value_name = "N", requires = "file", conflicts_with = "font")]
    face: Option<u32>,
}

/// A font ID or a whole font file.
#[derive(Args)]
struct FileTarget {
    #[arg(value_name = "FONT_ID", required_unless_present = "file")]
    font: Option<String>,
    #[arg(long, value_name = "PATH", conflicts_with = "font")]
    file: Option<PathBuf>,
}

#[derive(Args)]
struct ShapeOptions {
    /// Features such as kern,-liga, separated by commas or spaces.
    #[arg(
        long,
        value_name = "LIST",
        requires = "text",
        allow_hyphen_values = true
    )]
    features: Option<String>,
    /// ltr, rtl, ttb or btt.
    #[arg(long, value_name = "DIRECTION", requires = "text")]
    direction: Option<String>,
    /// A four-letter ISO 15924 script.
    #[arg(long, value_name = "TAG", requires = "text")]
    script: Option<String>,
    #[arg(long, value_name = "BCP47", requires = "text")]
    language: Option<String>,
}

impl ShapeOptions {
    fn request(self, text: String) -> ShapeRequest {
        ShapeRequest {
            text,
            features: self.features,
            direction: self.direction,
            script: self.script,
            language: self.language,
        }
    }
}

fn axis_values(list: Option<String>) -> ktav_fonts::Result<probe::Variations> {
    probe::Variations::parse(&list.unwrap_or_default())
}

fn parse_code_point(value: &str) -> std::result::Result<char, String> {
    value
        .strip_prefix("U+")
        .filter(|digits| (1..=6).contains(&digits.len()))
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .and_then(char::from_u32)
        .ok_or_else(|| "expected U+ and 1 to 6 hexadecimal digits of a Unicode scalar value".into())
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
        /// License document. For imports, use - to read UTF-8 text from stdin.
        #[arg(value_name = "FILE")]
        path: PathBuf,
    },
    /// Set the source URL of an imported font.
    SetSourceUrl {
        #[arg(value_name = "FONT_ID")]
        font: String,
        url: String,
    },
    /// Clear the source URL of an imported font.
    UnsetSourceUrl {
        #[arg(value_name = "FONT_ID")]
        font: String,
    },
}

#[derive(Subcommand)]
enum CatalogCommand {
    /// Build the search index for the currently selected local catalog.
    Index,
    /// Build a snapshot and checksum from a pinned TOML definition.
    Build {
        #[arg(value_name = "DEFINITION")]
        definition: PathBuf,
        #[arg(long, value_name = "FILE")]
        to: PathBuf,
    },
    /// List the fonts of a published or local snapshot without selecting it.
    List {
        #[arg(value_name = "CATALOG_VERSION")]
        version: String,
        /// Fetch the published index even when a verified copy is cached, and do not cache it.
        #[arg(long, conflicts_with = "from")]
        no_cache: bool,
        #[command(flatten)]
        local: LocalSnapshot,
        /// Write one JSON object per font.
        #[arg(long)]
        jsonl: bool,
    },
    /// Build a local snapshot from upstream font lists and print its SHA-256.
    #[cfg(not(target_os = "wasi"))]
    Sync {
        /// Read every registered publisher at the head of its list, and the distributions
        /// pinned in ktav by URL and SHA-256.
        #[arg(long, conflicts_with_all = ["publisher", "revision"], required_unless_present = "publisher")]
        all: bool,
        /// Read this publisher's list.
        #[arg(long, value_enum, requires = "revision")]
        publisher: Option<SyncPublisher>,
        /// The complete Git commit ID of the publisher's list.
        #[arg(long, value_name = "COMMIT", requires = "publisher")]
        revision: Option<String>,
        /// With --all, read no list: fetch again the entries recorded in the upstream.json
        /// of FILE, a catalog ZIP made by an earlier sync.
        #[arg(
            long,
            value_name = "FILE",
            requires = "all",
            conflicts_with_all = ["publisher", "revision"]
        )]
        inventory: Option<PathBuf>,
        /// The catalog version recorded in the snapshot.
        #[arg(long = "version", value_name = "CATALOG_VERSION")]
        catalog_version: String,
        #[arg(long, value_name = "FILE")]
        to: PathBuf,
    },
    /// Select a published snapshot from the ktav repository, or a local snapshot.
    Update {
        #[arg(value_name = "CATALOG_VERSION")]
        version: String,
        #[command(flatten)]
        local: LocalSnapshot,
    },
}

/// A publisher that `catalog sync` reads.
#[cfg(not(target_os = "wasi"))]
#[derive(Clone, Copy, ValueEnum)]
enum SyncPublisher {
    /// The SIL font collection (silnrsi/fonts).
    Sil,
}

/// A local catalog ZIP and the SHA-256 it must have.
#[derive(Args)]
struct LocalSnapshot {
    /// Read this catalog ZIP instead of the published one.
    #[arg(long, value_name = "FILE", requires = "sha256")]
    from: Option<PathBuf>,
    /// The SHA-256 of the --from file.
    #[arg(long, value_name = "DIGEST", requires = "from")]
    sha256: Option<String>,
}

#[derive(Subcommand)]
enum CacheCommand {
    /// Clear extracted files while preserving the active catalog and imported fonts.
    Clear,
}

/// Describes the input below the summary, in the short and the long help alike.
const BOM_HELP: &str = "\
{about}

Reads the output's fonts as JSON from standard input and writes CycloneDX 1.6 JSON to standard output.

{usage-heading} {usage}

{all-args}";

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
        /// Folder of the Golem workspace, the one that contains manifest.toml.
        #[arg(long, requires_all = ["font_path", "face", "sha256"])]
        project: Option<PathBuf>,
        #[arg(long, requires = "project")]
        font_path: Option<PathBuf>,
        #[arg(long, requires = "project")]
        face: Option<u32>,
        #[arg(long, requires = "project")]
        sha256: Option<String>,
    },
    /// Write a bill of materials for the fonts in one output
    #[command(help_template = BOM_HELP)]
    Bom {
        /// Folder of the Golem workspace, the one that contains manifest.toml
        #[arg(long)]
        project: PathBuf,
        /// Write nothing and fail if any font is not approved for its use
        #[arg(long, display_order = 0)]
        require_approved: bool,
    },
    /// Add, list, or revoke a permission in a Golem workspace.
    #[command(subcommand)]
    Permission(PermissionCommand),
}

#[derive(Subcommand)]
enum PermissionCommand {
    /// Save an individually confirmed permission for a single edition and use.
    Add {
        /// Folder of the Golem workspace, the one that contains manifest.toml.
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
        /// Digest of the terms you have read, as shown by license check
        #[arg(long, value_name = "SHA256")]
        reviewed_terms: Option<String>,
    },
    /// Show the permissions recorded in this workspace.
    List {
        /// Folder of the Golem workspace, the one that contains manifest.toml.
        #[arg(long)]
        project: PathBuf,
    },
    /// Remove an existing permission by its ID.
    Revoke {
        /// Folder of the Golem workspace, the one that contains manifest.toml.
        #[arg(long)]
        project: PathBuf,
        #[arg(long)]
        id: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputPurpose {
    PdfSubset,
    PdfWhole,
    HtmlBundle,
    EpubBundle,
}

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

fn validate_cli_catalog_dir(dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() {
        return Err(Error::new(
            "invalid_catalog",
            "Catalog directory must not be empty",
        ));
    }
    match std::fs::metadata(dir) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(Error::new(
            "invalid_catalog",
            format!("Catalog path is not a directory: {}", dir.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if std::fs::symlink_metadata(dir).is_ok() {
                return Err(Error::new(
                    "invalid_catalog",
                    format!("Catalog path is not a directory: {}", dir.display()),
                ));
            }
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn open_cli_library(state_dir: &Path, catalog_dir: Option<&Path>) -> Result<Library> {
    let mut library =
        Library::open(state_dir)?.with_system_font_index(ktav_fonts::default_system_font_index());
    if let Some(dir) = catalog_dir {
        validate_cli_catalog_dir(dir)?;
        library = library.with_catalog_dir(dir);
    }
    Ok(library)
}

fn parse_search_range(value: &str) -> std::result::Result<Range<usize>, &'static str> {
    let invalid = "expected START..END with non-negative integer indexes";
    let (start, end) = value.split_once("..").ok_or(invalid)?;
    let parse_index = |index: &str| {
        if !index.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid);
        }
        index.parse::<usize>().map_err(|_| invalid)
    };
    let (start, end) = (parse_index(start)?, parse_index(end)?);
    if start > end {
        return Err("expected START..END with START less than or equal to END");
    }
    Ok(start..end)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let command = match cli.command {
        None => return help_cmd::run_root_human_help(&mut Cli::command()),
        Some(Command::Help(args)) => return help_cmd::run_help(&mut Cli::command(), args),
        Some(command) => command,
    };
    let jsonl = matches!(
        command,
        Command::Search { jsonl: true, .. }
            | Command::Catalog(CatalogCommand::List { jsonl: true, .. })
    );
    // Validate after clap propagates the global flag to the subcommand.
    if cli.json && jsonl {
        Cli::command()
            .error(
                ErrorKind::ArgumentConflict,
                "The arguments '--json' and '--jsonl' cannot be used together.",
            )
            .exit();
    }
    if let Command::License(LicenseCommand::Check {
        font_use,
        fonts,
        project,
        ..
    }) = &command
        && !matches!(font_use, FontUse::Generic)
        && fonts.is_empty()
        && project.is_none()
    {
        Cli::command()
            .error(
                ErrorKind::MissingRequiredArgument,
                "Specify a FONT_ID for embedded or bundled fonts.",
            )
            .exit();
    }
    let json = cli.json;
    let catalog_dir = cli.catalog_dir.map(PathBuf::from);
    let result = match command {
        Command::Font(command) => execute_font(cli.state_dir, catalog_dir, command, json),
        command => execute(cli.state_dir, catalog_dir, json, command).map(|()| ExitCode::SUCCESS),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            if json || jsonl {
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

fn execute(
    state_dir: Option<PathBuf>,
    catalog_dir: Option<PathBuf>,
    json: bool,
    command: Command,
) -> Result<()> {
    let mut license_text = preflight_import_input(&command)?;
    if let Some(dir) = catalog_dir.as_deref() {
        validate_cli_catalog_dir(dir)?;
    }
    let state_dir = match state_dir {
        Some(directory) => directory,
        None => default_state_dir()?,
    };
    let library = open_cli_library(&state_dir, catalog_dir.as_deref())?;

    match command {
        Command::Help(_) => unreachable!("help is handled before execute"),
        Command::Search {
            query,
            source,
            refresh_system_index,
            license_text,
            purpose,
            whole_font,
            range,
            jsonl,
        } => {
            let unrestricted = range.is_none();
            let mut rows = Vec::new();
            let mut wrote_row = false;
            let mut stdout = io::stdout().lock();
            let library = library.with_system_font_index_refresh(refresh_system_index);
            let diagnostics = library.visit_search_for(
                query.as_deref(),
                source.map(Origin::from),
                license_text,
                purpose.for_selection(whole_font)?,
                range.unwrap_or(0..usize::MAX),
                |entry| {
                    if json {
                        rows.push(entry);
                        return Ok(());
                    }
                    if jsonl {
                        writeln!(stdout, "{}", output_json(&entry)?)?;
                    } else {
                        writeln!(stdout, "{}", display_search_row(&entry))?;
                    }
                    stdout.flush()?;
                    wrote_row = true;
                    Ok(())
                },
            )?;
            for warning in diagnostics {
                if json || jsonl {
                    writeln!(io::stderr().lock(), "{}", serde_json::to_string(&warning)?)?;
                } else {
                    writeln!(io::stderr().lock(), "Warning: {}", warning.message)?;
                }
            }
            if json {
                writeln!(stdout, "{}", output_json(&rows)?)?;
            } else if !jsonl && unrestricted && !wrote_row {
                writeln!(stdout, "No matching fonts.")?;
            }
            Ok(())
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
            source_url,
        } => {
            let licenses: Vec<_> = license
                .into_iter()
                .map(
                    |path| match license_text.take_if(|_| path.as_os_str() == "-") {
                        Some(text) => LicenseSource::Text(text),
                        None => LicenseSource::Path(path),
                    },
                )
                .collect();
            let fonts = library.imports().import_with_source(
                &font,
                &licenses,
                &notice,
                source_url.as_deref(),
            )?;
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
        Command::Local(command) => execute_local(&library, command, json, license_text),
        Command::Catalog(CatalogCommand::Index) => emit(
            json,
            &catalog::Catalog::build_search_index_in(library.catalog_dir())?,
            |count| format!("Indexed {count} catalog faces."),
        ),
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
        Command::Catalog(CatalogCommand::List {
            version,
            no_cache,
            local,
            jsonl,
        }) => {
            let fonts = match (local.from, local.sha256) {
                (Some(path), Some(digest)) => catalog::list_from(&version, &path, &digest)?,
                _ => catalog::list(&state_dir, &version, !no_cache, |size| {
                    eprintln!("{}", download_notice(&version, size));
                })?,
            };
            let rows: Vec<_> = fonts
                .into_iter()
                .map(FontSearchEntry::catalog_listing)
                .collect();
            let mut stdout = io::stdout().lock();
            if json {
                writeln!(stdout, "{}", output_json(&rows)?)?;
            } else if jsonl {
                for row in &rows {
                    writeln!(stdout, "{}", output_json(row)?)?;
                }
            } else if rows.is_empty() {
                writeln!(stdout, "No matching fonts.")?;
            } else {
                for row in &rows {
                    writeln!(stdout, "{}", display_search_row(row))?;
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "wasi"))]
        Command::Catalog(CatalogCommand::Sync {
            publisher,
            revision,
            inventory,
            catalog_version,
            to,
            ..
        }) => {
            let snapshot = match (publisher, revision, inventory) {
                (Some(SyncPublisher::Sil), Some(revision), _) => {
                    catalog::sync(catalog::Publisher::Sil, &revision, &catalog_version, &to)?
                }
                (_, _, Some(inventory)) => {
                    catalog::sync_inventory(&inventory, &catalog_version, &to)?
                }
                _ => catalog::sync_all(&catalog_version, &to)?,
            };
            emit(json, &snapshot, |snapshot| snapshot.sha256.clone())
        }
        Command::Catalog(CatalogCommand::Update { version, local }) => {
            let selected = match (local.from, local.sha256) {
                (Some(path), Some(digest)) => {
                    catalog::install_dir(library.catalog_dir(), &version, &path, &digest)?
                }
                _ => catalog::update_dir(library.catalog_dir(), &version)?,
            };
            emit(json, &selected, |version| {
                format!("Catalog {version} selected.")
            })
        }
        Command::License(LicenseCommand::Check {
            format,
            font_use,
            whole_font,
            fonts,
            project,
            font_path,
            face,
            sha256,
        }) => {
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
        Command::License(LicenseCommand::Bom {
            project,
            require_approved,
        }) => {
            let mut input = Vec::new();
            io::stdin().lock().read_to_end(&mut input)?;
            let list = bom::write(&library, &project, &input, require_approved)?;
            writeln!(io::stdout().lock(), "{list}")?;
            Ok(())
        }
        Command::License(LicenseCommand::Permission(command)) => {
            execute_permission(&library, command, json)
        }
        Command::Compose {
            recipe,
            to,
            virtual_mode,
        } => {
            let settings =
                Recipe::parse(&std::fs::read_to_string(&recipe)?).map_err(|mut error| {
                    error.path = Some(recipe);
                    error
                })?;
            let mode = if virtual_mode {
                ComposeMode::Virtual
            } else {
                ComposeMode::Materialized
            };
            let result = library.compose_with_mode(&settings, &to, mode)?;
            emit(json, &result, |result| match result.kind {
                CompositeKind::Materialized => {
                    let path = result.font.as_deref().unwrap_or(&result.composition);
                    format!("Generated {}", path.display())
                }
                CompositeKind::Virtual => {
                    let path = result
                        .virtual_config
                        .as_deref()
                        .unwrap_or(&result.composition);
                    format!("Generated virtual composite {}", path.display())
                }
            })
        }
        Command::Font(_) => unreachable!("font commands do not open the library first"),
    }
}

fn download_notice(version: &str, size: Option<u64>) -> String {
    match size {
        Some(bytes) => format!("Downloading the catalog {version} ZIP: {bytes} bytes."),
        None => format!("Downloading the catalog {version} ZIP: size unknown."),
    }
}

/// Exit code of `ktav font validate` when the file has an error finding (ADR 0033).
const INVALID_FONT_EXIT: u8 = 3;

fn execute_font(
    state_dir: Option<PathBuf>,
    catalog_dir: Option<PathBuf>,
    command: FontCommand,
    json: bool,
) -> Result<ExitCode> {
    if let Some(dir) = catalog_dir.as_deref()
        && dir.as_os_str().is_empty()
    {
        return Err(Error::new(
            "invalid_catalog",
            "Catalog directory must not be empty",
        ));
    }
    let open_library = || match &state_dir {
        Some(directory) => open_cli_library(directory, catalog_dir.as_deref()),
        None => open_cli_library(&default_state_dir()?, catalog_dir.as_deref()),
    };
    let load = |target: FaceTarget| match (target.font, target.file) {
        (_, Some(path)) => Target::from_file(&path, target.face).map(|font| (font, Some(path))),
        (Some(id), None) => open_library()?.probe_target_with_path(&id),
        (None, None) => unreachable!("clap requires FONT_ID or --file"),
    };
    match command {
        FontCommand::Build {
            manifest: path,
            to,
            profile,
        } => {
            let mut manifest = ktav_fonts::glyphs::Manifest::from_path(&path)?;
            if let Some(name) = profile {
                manifest = manifest.profile(&name).map_err(|mut error| {
                    error.path = Some(path);
                    error
                })?;
            }
            emit(json, &ktav_fonts::glyphs::build(&manifest, &to)?, |build| {
                format!("Built {}", build.font.display())
            })?;
        }
        FontCommand::Edit { manifest, to } => {
            let manifest = ktav_fonts::glyphs::edit::EditManifest::from_path(&manifest)?;
            emit(json, &open_library()?.edit_font(&manifest, &to)?, |edit| {
                format!("Edited {}", edit.font.display())
            })?;
        }
        FontCommand::Batch(FontBatchCommand::Inspect {
            font,
            variations,
            glyphs,
        }) => {
            let axes = probe::Variations::axis_values(&variations.unwrap_or_default())?;
            let glyphs = glyphs.as_deref().map(parse_glyphs).transpose()?;
            let library = open_library()?;
            let display =
                |count: usize, face: u32| format!("Read {count} glyphs from face {face}.");
            match glyphs {
                Some(glyphs) => emit(
                    json,
                    &library.inspect_glyphs_for_batch(&font, &glyphs, &axes)?,
                    |view| display(view.glyphs.len(), view.face),
                )?,
                None => emit(
                    json,
                    &library.inspect_font_for_batch_at(&font, &axes)?,
                    |view| display(view.glyphs.len(), view.face),
                )?,
            }
        }
        FontCommand::Batch(FontBatchCommand::Apply { font, edits, to }) => {
            let with_path = |mut error: Error| {
                error.path = Some(edits.clone());
                error
            };
            let bytes = std::fs::read(&edits).map_err(|error| with_path(error.into()))?;
            let batch = serde_json::from_slice(&bytes).map_err(|error| with_path(error.into()))?;
            let result = open_library()?.edit_font_batch(&font, &batch, &to)?;
            emit(json, &result, |edit| {
                format!("Edited {}", edit.font.display())
            })?;
        }
        FontCommand::Inspect { target } => {
            if target.font.is_none()
                && target.face.is_none()
                && let Some(path) = target.file.as_deref()
                && is_composite_inspect_path(path)
            {
                emit(
                    json,
                    &probe::inspect_composite(path)?,
                    display_composite_inspection,
                )?;
            } else {
                let (target, path) = load(target)?;
                emit(
                    json,
                    &probe::inspect_at(&target, path.as_deref())?,
                    display_inspection,
                )?;
            }
        }
        FontCommand::Validate { target } => {
            let (target, _) = load(FaceTarget {
                font: target.font,
                file: target.file,
                face: None,
            })?;
            let validation = probe::validate(&target);
            emit(json, &validation, display_validation)?;
            if !validation.valid {
                return Ok(ExitCode::from(INVALID_FONT_EXIT));
            }
        }
        FontCommand::Shape {
            target,
            text,
            options,
            variations,
        } => {
            let request = options.request(text);
            request.check()?;
            let variations = axis_values(variations)?;
            emit(
                json,
                &probe::shape_at(&load(target)?.0, &request, &variations)?,
                display_shaping,
            )?;
        }
        FontCommand::Render {
            target,
            ppem,
            backend,
            text,
            glyph,
            character,
            options,
            variations,
            color,
            palette,
            output,
        } => {
            let subject = match (text, glyph, character) {
                (Some(text), _, _) => Subject::Text(options.request(text)),
                (None, Some(glyph), _) => Subject::Glyph(glyph),
                (None, None, Some(character)) => Subject::Char(character),
                (None, None, None) => unreachable!("clap requires --text, --glyph or --char"),
            };
            let request = RenderRequest {
                ppem: NonZeroU16::new(ppem).expect("clap rejects --ppem 0"),
                subject,
                color: color.then(|| palette.unwrap_or(0)),
            };
            request.check()?;
            let variations = axis_values(variations)?;
            let (target, path) = load(target)?;
            let image = match backend {
                RenderBackend::Sofel => probe::render_at(&target, &request, &variations)?,
                RenderBackend::CoreText if !variations.is_empty() => {
                    return Err(Error::new(
                        "render_failed",
                        "Could not render: Core Text does not support --variations",
                    ));
                }
                RenderBackend::CoreText => {
                    probe::render_core_text(&target, path.as_deref(), &request)?
                }
            };
            write_output(&output, &image.png())?;
            let result = RenderResult {
                source: target.source,
                output,
                width: image.width(),
                height: image.height(),
                left: image.left(),
                top: image.top(),
                color: image.is_color(),
            };
            emit(json, &result, |result| {
                format!(
                    "Wrote {} ({}x{})",
                    result.output.display(),
                    result.width,
                    result.height
                )
            })?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[derive(Serialize)]
struct RenderResult {
    source: String,
    output: PathBuf,
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    color: bool,
}

/// Writes a temporary file next to `path`, then renames it over `path`.
fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    let failed = |error: io::Error| {
        let mut error = Error::new(
            "output_error",
            format!("Could not write {}: {error}", path.display()),
        );
        error.path = Some(path.to_path_buf());
        error
    };
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = ktav_fonts::tempfile::NamedTempFile::new_in(directory).map_err(failed)?;
    file.write_all(bytes).map_err(failed)?;
    file.persist(path).map_err(|error| failed(error.error))?;
    Ok(())
}

fn or_none<T: ToString>(value: &Option<T>) -> String {
    value
        .as_ref()
        .map_or_else(|| "none".to_owned(), ToString::to_string)
}

/// A tag for the human-readable output, without trailing spaces (ADR 0037).
fn tag(value: &str) -> &str {
    value.trim_end_matches(' ')
}

fn is_composite_inspect_path(path: &Path) -> bool {
    (path.is_dir()
        && (path.join("composition.json").is_file()
            || path.join("virtual-composite.toml").is_file()))
        || matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("composition.json" | "virtual-composite.toml")
        )
}

fn display_composite_inspection(inspection: &CompositeInspection) -> String {
    let kind = match inspection.kind {
        CompositeKind::Materialized => "materialized",
        CompositeKind::Virtual => "virtual",
    };
    let mut lines = vec![format!("composite_kind: {kind}")];
    if let Some(font) = &inspection.font {
        lines.push(format!("font: {}", font.display()));
    }
    if let Some(virtual_config) = &inspection.virtual_config {
        lines.push(format!("virtual_config: {}", virtual_config.display()));
    }
    if let Some(composition) = &inspection.composition {
        lines.push(format!("composition: {}", composition.display()));
    }
    lines.join("\n")
}

fn display_inspection(inspection: &Inspection) -> String {
    inspection
        .faces
        .iter()
        .flat_map(|face| {
            let list = |values: &[String]| {
                if values.is_empty() {
                    "none".to_owned()
                } else {
                    values.join(", ")
                }
            };
            let tags = |values: &[String]| {
                values
                    .iter()
                    .map(|value| tag(value).to_owned())
                    .collect::<Vec<_>>()
            };
            let mut lines = vec![
                format!("Face {}", face.face),
                format!("  family: {}", or_none(&face.family)),
                format!("  style: {}", or_none(&face.style)),
                format!("  version: {}", or_none(&face.version)),
                format!("  postscript_name: {}", or_none(&face.postscript_name)),
                format!("  units_per_em: {}", or_none(&face.units_per_em)),
                format!("  glyph_count: {}", or_none(&face.glyph_count)),
                format!("  ascender: {}", or_none(&face.ascender)),
                format!("  descender: {}", or_none(&face.descender)),
                format!("  line_gap: {}", or_none(&face.line_gap)),
                format!("  fs_type: {}", or_none(&face.fs_type)),
                format!("  character_count: {}", or_none(&face.character_count)),
                format!("  outlines: {}", list(&tags(&face.outlines))),
                format!("  color: {}", list(&tags(&face.color))),
                format!(
                    "  emoji: {}",
                    face.emoji.as_ref().map_or_else(
                        || "none".to_owned(),
                        |emoji| {
                            let composable = emoji.composable.reason.map_or_else(
                                || "composable".to_owned(),
                                |reason| format!("not composable ({reason})"),
                            );
                            format!(
                                "{} of {} (Unicode {}), outline {}, color {}, {composable}{}",
                                emoji.mapped,
                                emoji.class_size,
                                emoji.unicode_version,
                                or_none(&emoji.outline),
                                or_none(&emoji.color),
                                match emoji.local_preview_backend {
                                    Some(probe::LocalPreviewBackend::CoreText) =>
                                        ", preview core-text",
                                    None => "",
                                },
                            )
                        },
                    )
                ),
                format!(
                    "  axes: {}",
                    list(
                        &face
                            .axes
                            .iter()
                            .map(|axis| format!(
                                "{} {}/{}/{}",
                                tag(&axis.tag),
                                axis.min,
                                axis.default,
                                axis.max
                            ))
                            .collect::<Vec<_>>()
                    )
                ),
                format!(
                    "  tables: {}",
                    list(
                        &face
                            .tables
                            .iter()
                            .map(|table| format!("{} ({})", tag(&table.tag), table.length))
                            .collect::<Vec<_>>()
                    )
                ),
            ];
            for (name, layout) in [("gsub", &face.gsub), ("gpos", &face.gpos)] {
                let Some(layout) = layout else {
                    lines.push(format!("  {name}: none"));
                    continue;
                };
                let status = match layout.status {
                    probe::TableStatus::Missing => "missing",
                    probe::TableStatus::Unreadable => "unreadable",
                    probe::TableStatus::Present => "present",
                };
                let incomplete = if layout.complete { "" } else { " (incomplete)" };
                lines.push(format!("  {name}: {status}{incomplete}"));
                for script in &layout.scripts {
                    for language in &script.languages {
                        let feature_tag = |feature: &probe::FeatureRef| {
                            feature.tag.as_deref().map_or_else(
                                || format!("#{}", feature.index),
                                |value| tag(value).to_owned(),
                            )
                        };
                        let required = language
                            .required
                            .as_ref()
                            .map(|feature| format!("required {}", feature_tag(feature)));
                        let features = Some(
                            language
                                .features
                                .iter()
                                .map(feature_tag)
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                        .filter(|features| !features.is_empty());
                        let described = [required, features]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>();
                        lines.push(format!(
                            "  {name} {}/{}: {}",
                            tag(&script.script),
                            tag(language.language.as_deref().unwrap_or("dflt")),
                            if described.is_empty() {
                                "none".to_owned()
                            } else {
                                described.join("; ")
                            }
                        ));
                    }
                }
            }
            lines
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_validation(validation: &Validation) -> String {
    let at = |font: Option<u32>| match font {
        Some(font) => format!("{}#{font}", validation.source),
        None => validation.source.clone(),
    };
    validation
        .findings
        .iter()
        .map(|finding| {
            let severity = match finding.severity {
                probe::Severity::Error => "error",
                probe::Severity::Warning => "warning",
            };
            format!(
                "{}: {}+0x{:x}: {severity}: {}",
                at(finding.font),
                finding.table,
                finding.offset,
                finding.message
            )
        })
        .chain(
            validation
                .layout
                .iter()
                .filter(|damage| damage.damage_count > 0 || !damage.complete)
                .map(|damage| {
                    let incomplete = if damage.complete { "" } else { " (incomplete)" };
                    format!(
                        "{}: layout damage: {}{incomplete}",
                        at(damage.font),
                        damage.damage_count
                    )
                }),
        )
        .chain([format!(
            "{} errors, {} warnings",
            validation.errors, validation.warnings
        )])
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_shaping(shaping: &Shaping) -> String {
    ["glyph_id\tcluster\tx\ty\tx_advance\ty_advance\tx_offset\ty_offset".to_owned()]
        .into_iter()
        .chain(shaping.glyphs.iter().map(|glyph| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                glyph.glyph_id,
                glyph.cluster,
                glyph.x,
                glyph.y,
                glyph.x_advance,
                glyph.y_advance,
                glyph.x_offset,
                glyph.y_offset
            )
        }))
        .collect::<Vec<_>>()
        .join("\n")
}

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
            reviewed_terms,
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
                    reviewed_terms.as_deref(),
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

fn preflight_import_input(command: &Command) -> Result<Option<Vec<u8>>> {
    let use_stdin = match command {
        Command::Import {
            license,
            notice,
            source_url,
            ..
        } => {
            if let Some(url) = source_url {
                check_source_url(url)?;
            }
            if notice.iter().any(|path| path.as_os_str() == "-") {
                return Err(Error::new("stdin_not_allowed", "--notice requires a file"));
            }
            let stdin_count = license
                .iter()
                .filter(|path| path.as_os_str() == "-")
                .count();
            if stdin_count > 1 {
                return Err(Error::new(
                    "stdin_used_twice",
                    "Pass --license - at most once",
                ));
            }
            stdin_count == 1
        }
        Command::Local(
            LocalCommand::SetSourceUrl { font, .. } | LocalCommand::UnsetSourceUrl { font },
        ) if !font.starts_with("import-") => {
            return Err(Error::new(
                "not_imported",
                "Source URLs require an imported font",
            ));
        }
        Command::Local(LocalCommand::SetSourceUrl { url, .. }) => {
            check_source_url(url)?;
            false
        }
        Command::Local(LocalCommand::SetLicense { font, path }) if path.as_os_str() == "-" => {
            if !font.starts_with("import-") {
                return Err(Error::new(
                    "stdin_requires_import",
                    "License text requires an imported font",
                ));
            }
            true
        }
        _ => false,
    };
    if !use_stdin {
        return Ok(None);
    }
    let mut text = Vec::new();
    io::stdin().lock().read_to_end(&mut text)?;
    if text.is_empty() || std::str::from_utf8(&text).is_err() {
        return Err(Error::new(
            "invalid_license_text",
            "Expected non-empty UTF-8 license text",
        ));
    }
    Ok(Some(text))
}

fn execute_local(
    library: &Library,
    command: LocalCommand,
    json: bool,
    license_text: Option<Vec<u8>>,
) -> Result<()> {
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
            let entry = match license_text {
                Some(text) => library.set_license_text(&font, &text)?,
                None => library.set_license(&font, &path)?,
            };
            emit(json, &entry, display_font)
        }
        LocalCommand::SetSourceUrl { font, url } => emit(
            json,
            &library.set_source_url(&font, Some(&url))?,
            display_font,
        ),
        LocalCommand::UnsetSourceUrl { font } => {
            emit(json, &library.set_source_url(&font, None)?, display_font)
        }
    }
}

fn emit<T: Serialize>(
    json: bool,
    value: &T,
    human_output: impl FnOnce(&T) -> String,
) -> Result<()> {
    let output = if json {
        output_json(value)?
    } else {
        human_output(value)
    };
    writeln!(io::stdout().lock(), "{output}")?;
    Ok(())
}

fn output_json(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|error| Error::new("output_error", error.to_string()))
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

fn display_search_row(entry: &FontSearchEntry) -> String {
    let selection = selection_label(&entry.selection);
    let mut text = [
        entry.font.id.as_str(),
        entry.font.family.as_str(),
        entry.font.style.as_str(),
        origin_name(entry.font.origin),
        selection.as_str(),
    ]
    .map(escape_search_column)
    .join("\t");
    if let Some(purpose) = entry.purpose {
        let _ = write!(text, "\t{}", purpose.name());
    }
    if entry.selection_basis == Some(FontSelectionBasis::MacosSla) {
        text.push_str("\tmacos_sla");
    }
    append_license_details(&mut text, entry, '\t');
    text
}

fn escape_search_column(column: &str) -> Cow<'_, str> {
    if !column.contains(['\\', '\t', '\r', '\n']) {
        return Cow::Borrowed(column);
    }
    column
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
        .into()
}

fn display_font_details(entry: &FontSearchEntry) -> String {
    let mut text = display_font(&entry.font);
    let _ = write!(text, "\nSelection: {}", selection_label(&entry.selection));
    append_license_details(&mut text, entry, '\n');
    text
}

fn selection_label(selection: &FontSelection) -> String {
    match selection {
        FontSelection::Enabled => "enabled".into(),
        FontSelection::Disabled(reason) => format!("disabled ({reason})"),
    }
}

fn append_license_details(text: &mut String, entry: &FontSearchEntry, separator: char) {
    let mut append = |label: &str, value: &str| {
        text.push(separator);
        text.push_str(label);
        text.push_str(": ");
        if separator == '\t' {
            text.push_str(&escape_search_column(value));
        } else {
            text.push_str(value);
        }
    };
    if let Some(embedded) = &entry.embedded_license {
        let mut status = embedded.status.name().to_owned();
        if let Some(kind) = embedded.kind {
            let _ = write!(status, " ({})", license_kind_label(kind));
        }
        append("Embedded license", &status);
        for (label, records) in [
            ("License URL", &embedded.url),
            ("Copyright", &embedded.copyright),
            ("License text", &embedded.description),
        ] {
            for record in records {
                if let EmbeddedText::Decoded(value) = &record.text {
                    append(label, value);
                }
            }
        }
    } else if let Some(kind) = entry.font.license_kind {
        append("License", license_kind_label(kind));
    }
    for license in &entry.license_texts {
        append("License text", license);
    }
}

fn license_kind_label(kind: LicenseKind) -> &'static str {
    match kind {
        LicenseKind::Ofl11 => "SIL Open Font License 1.1",
        LicenseKind::Mit => "MIT",
        LicenseKind::Apache20 => "Apache 2.0",
        LicenseKind::Ipa10 => "IPA Font License 1.0",
        LicenseKind::CcBy40 => "CC BY 4.0",
        LicenseKind::CcByNd40 => "CC BY-ND 4.0",
        LicenseKind::Cc010 => "CC0 1.0",
        LicenseKind::Bsd2Clause => "BSD 2-Clause",
        LicenseKind::Bsd3Clause => "BSD 3-Clause",
        LicenseKind::Mpl20 => "MPL 2.0",
        LicenseKind::Ufl10 => "Ubuntu Font Licence 1.0",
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
    if let Some(url) = &font.source_url {
        lines.push(format!("Source URL: {url}"));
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
        if let Some(terms) = &font.terms {
            lines.push(terms.to_string());
        }
        if !font.nearby_documents.is_empty() {
            lines.push("  Other documents in the font's folder, not used for this result:".into());
            lines.extend(
                font.nearby_documents
                    .iter()
                    .map(|path| format!("    {}", path.display())),
            );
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

mod help_cmd {
    use std::process::ExitCode;

    use clap::{Arg, ArgAction, Args, Command};
    use serde::Serialize;

    /// Arguments for `ktav help [<SUBCOMMAND>...] [--human | --ai]`.
    #[derive(Debug, Args)]
    pub struct HelpArgs {
        /// Target subcommand path (e.g. `local register` or `font batch inspect`)
        #[arg(value_name = "SUBCOMMAND")]
        pub subcommands: Vec<String>,

        /// Output human-readable help text (default)
        #[arg(long, conflicts_with = "ai")]
        pub human: bool,

        /// Output machine-readable JSON for AI agents
        #[arg(long, conflicts_with = "human")]
        pub ai: bool,
    }

    #[derive(Debug, Serialize, PartialEq, Eq)]
    struct HelpAiDocument {
        schema_version: &'static str,
        command: String,
        path: Vec<String>,
        about: Option<String>,
        usage: String,
        args: Vec<HelpAiArg>,
        options: Vec<HelpAiOption>,
        subcommands: Vec<HelpAiSubcommand>,
        examples: Vec<String>,
    }

    #[derive(Debug, Serialize, PartialEq, Eq)]
    struct HelpAiArg {
        name: String,
        value_name: Option<String>,
        required: bool,
        multiple: bool,
        help: Option<String>,
        possible_values: Vec<String>,
    }

    #[derive(Debug, Serialize, PartialEq, Eq)]
    struct HelpAiOption {
        long: Option<String>,
        short: Option<String>,
        value_name: Option<String>,
        required: bool,
        takes_value: bool,
        help: Option<String>,
        possible_values: Vec<String>,
        env: Option<String>,
    }

    #[derive(Debug, Serialize, PartialEq, Eq)]
    struct HelpAiSubcommand {
        name: String,
        about: Option<String>,
    }

    /// Prints root human-readable help when `ktav` is invoked with no subcommand.
    pub fn run_root_human_help(root: &mut Command) -> ExitCode {
        run_help(
            root,
            HelpArgs {
                subcommands: Vec::new(),
                human: true,
                ai: false,
            },
        )
    }

    /// Executes `ktav help [<SUBCOMMAND>...] [--human | --ai]`.
    pub fn run_help(root: &mut Command, args: HelpArgs) -> ExitCode {
        root.build();

        let mut path = vec![root.get_name().to_string()];
        let mut current = root;

        for segment in &args.subcommands {
            if let Some(next) = current.find_subcommand_mut(segment) {
                path.push(next.get_name().to_string());
                current = next;
            } else {
                let attempted = path
                    .iter()
                    .chain(std::iter::once(segment))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ");
                eprintln!("ktav: error: unknown subcommand '{segment}' in `{attempted}`");
                return ExitCode::from(2);
            }
        }

        if args.ai {
            let doc = build_ai_document(current, path);
            match serde_json::to_string_pretty(&doc) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ktav: error: failed to serialize help JSON: {error}");
                    ExitCode::FAILURE
                }
            }
        } else {
            let mut out = current.render_help().to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            print!("{out}");
            ExitCode::SUCCESS
        }
    }

    fn build_ai_document(cmd: &mut Command, path: Vec<String>) -> HelpAiDocument {
        let raw_usage = cmd.render_usage().to_string();
        let usage = raw_usage
            .strip_prefix("Usage:")
            .unwrap_or(&raw_usage)
            .trim()
            .to_string();

        let args = cmd.get_positionals().map(build_ai_arg).collect();
        let options = cmd
            .get_arguments()
            .filter(|arg| !arg.is_positional() && !arg.is_hide_set())
            .map(build_ai_option)
            .collect();
        let subcommands = cmd
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set())
            .map(|sub| HelpAiSubcommand {
                name: sub.get_name().to_string(),
                about: sub.get_about().map(ToString::to_string),
            })
            .collect();
        let examples = examples_for_path(&path)
            .into_iter()
            .map(str::to_string)
            .collect();

        HelpAiDocument {
            schema_version: "1",
            command: cmd.get_name().to_string(),
            path,
            about: cmd.get_about().map(ToString::to_string),
            usage,
            args,
            options,
            subcommands,
            examples,
        }
    }

    fn build_ai_arg(arg: &Arg) -> HelpAiArg {
        let multiple = arg.get_num_args().is_some_and(|r| r.max_values() > 1)
            || matches!(arg.get_action(), ArgAction::Append);
        HelpAiArg {
            name: arg.get_id().as_str().to_string(),
            value_name: first_value_name(arg),
            required: arg.is_required_set(),
            multiple,
            help: arg.get_help().map(ToString::to_string),
            possible_values: possible_values(arg),
        }
    }

    fn build_ai_option(arg: &Arg) -> HelpAiOption {
        HelpAiOption {
            long: arg.get_long().map(str::to_string),
            short: arg.get_short().map(|c| c.to_string()),
            value_name: first_value_name(arg),
            required: arg.is_required_set(),
            takes_value: arg.get_action().takes_values(),
            help: arg.get_help().map(ToString::to_string),
            possible_values: possible_values(arg),
            env: None,
        }
    }

    fn first_value_name(arg: &Arg) -> Option<String> {
        arg.get_value_names()
            .and_then(|names| names.first().map(|s| s.as_str().to_string()))
    }

    fn possible_values(arg: &Arg) -> Vec<String> {
        arg.get_possible_values()
            .into_iter()
            .filter(|pv| !pv.is_hide_set())
            .map(|pv| pv.get_name().to_string())
            .collect()
    }

    fn examples_for_path(path: &[String]) -> Vec<&'static str> {
        let key = path.join(" ");
        match key.as_str() {
            "ktav" => vec![
                "ktav search",
                "ktav local register path/to/font.ttf",
                "ktav help local register --ai",
            ],
            "ktav help" => vec![
                "ktav help",
                "ktav help --ai",
                "ktav help local register --ai",
            ],
            "ktav search" => vec![
                "ktav search \"serif\"",
                "ktav search --source catalog --json",
            ],
            "ktav show" => vec!["ktav show <FONT_ID>"],
            "ktav copy" => vec!["ktav copy <FONT_ID> --to fonts/"],
            "ktav import" => vec!["ktav import path/to/font.ttf --license path/to/LICENSE.txt"],
            "ktav fetch" => vec!["ktav fetch <FONT_ID>"],
            "ktav cache" => vec!["ktav cache clear"],
            "ktav cache clear" => vec!["ktav cache clear"],
            "ktav local" => vec!["ktav local register path/to/font.ttf", "ktav local list"],
            "ktav local register" => vec!["ktav local register path/to/font.ttf"],
            "ktav local list" => vec!["ktav local list"],
            "ktav local rescan" => vec!["ktav local rescan"],
            "ktav local unregister" => vec!["ktav local unregister <REGISTRATION_ID>"],
            "ktav local set-license" => {
                vec!["ktav local set-license <FONT_ID> path/to/LICENSE.txt"]
            }
            "ktav local set-source-url" => {
                vec!["ktav local set-source-url <FONT_ID> https://example.com/font"]
            }
            "ktav local unset-source-url" => vec!["ktav local unset-source-url <FONT_ID>"],
            "ktav catalog" => vec!["ktav catalog update 1", "ktav catalog list 1"],
            "ktav catalog index" => vec!["ktav catalog index"],
            "ktav catalog build" => vec!["ktav catalog build catalog.toml --to catalog.zip"],
            "ktav catalog list" => vec!["ktav catalog list 1"],
            "ktav catalog sync" => vec!["ktav catalog sync --all --version 1 --to catalog.zip"],
            "ktav catalog update" => vec!["ktav catalog update 1"],
            "ktav license" => vec!["ktav license check --format pdf --font-use embedded <FONT_ID>"],
            "ktav license check" => {
                vec!["ktav license check --format pdf --font-use embedded <FONT_ID>"]
            }
            "ktav license bom" => vec![
                "ktav license bom --project . --require-approved < input.json > fonts.cdx.json",
            ],
            "ktav license permission" => vec!["ktav license permission list --project ."],
            "ktav license permission add" => vec![
                "ktav license permission add --project . --font-path fonts/font.ttf --face 0 --sha256 <SHA256> --purpose pdf-subset --basis \"confirmed\"",
            ],
            "ktav license permission list" => vec!["ktav license permission list --project ."],
            "ktav license permission revoke" => {
                vec!["ktav license permission revoke --project . --id <PERMISSION_ID>"]
            }
            "ktav compose" => vec!["ktav compose recipe.toml --to out/"],
            "ktav font" => vec![
                "ktav font inspect path/to/font.ttf",
                "ktav font validate path/to/font.ttf",
            ],
            "ktav font build" => vec!["ktav font build manifest.toml --to out/"],
            "ktav font edit" => vec!["ktav font edit manifest.toml --to out/"],
            "ktav font batch" => vec!["ktav font batch inspect <FONT_ID>"],
            "ktav font batch inspect" => vec!["ktav font batch inspect <FONT_ID>"],
            "ktav font batch apply" => vec!["ktav font batch apply <FONT_ID> edits.json --to out/"],
            "ktav font inspect" => vec!["ktav font inspect --file path/to/font.ttf"],
            "ktav font validate" => vec!["ktav font validate --file path/to/font.ttf"],
            "ktav font shape" => vec!["ktav font shape --file path/to/font.ttf --text \"Hello\""],
            "ktav font render" => vec![
                "ktav font render --file path/to/font.ttf --ppem 64 --text \"Hello\" --output out.png",
            ],
            _ => Vec::new(),
        }
    }
}
