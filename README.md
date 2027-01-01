# ktav

ktav helps you find open-source fonts, keep local fonts with their license documents, and add fonts to projects.
It provides a command-line tool and a Rust library for font workflows in [Aleph](https://github.com/tett23/aleph).

## Get started

Download the archive for your platform and its `.sha256` file from [GitHub Releases](https://github.com/tett23/ktav/releases).
In the download directory, run `shasum -a 256 -c ARCHIVE.tar.gz.sha256` and `tar -xzf ARCHIVE.tar.gz`, replacing `ARCHIVE` with the downloaded filename stem.
On Linux and macOS, move `ktav` to a directory on your `PATH` and run `ktav --help`. For WASI, follow the [Wasmtime instructions](#wasi) below.

To build from source instead, run `cargo install --path . --locked` from a checkout of this repository.

Load the catalog and search for a font.

```sh
ktav catalog update 1
ktav search "Source Serif"
```

Use `ktav catalog update 2` for the full catalog. ktav verifies each downloaded part and the complete snapshot before selecting it.

To see what a catalog version contains before selecting it, run `ktav catalog list 2`.
It downloads only the published index of that version, keeps a verified copy, and prints the same rows as `ktav search --source catalog`; add `--no-cache` to download the index again without keeping it.
If a version has no published index, ktav prints the download size and downloads the whole catalog to read its index.
For a catalog ZIP you built or downloaded yourself, pass the file and its SHA-256: `ktav catalog list 2 --from catalog-2.zip --sha256 DIGEST` lists it without a network connection, and `ktav catalog update 2 --from catalog-2.zip --sha256 DIGEST` selects it.

To build your own catalog from the [SIL font collection](https://github.com/silnrsi/fonts), run `ktav catalog sync --publisher sil --revision COMMIT --version sil-1 --to sil-1.zip` with a complete commit ID.
ktav downloads each OFL distribution the list names, keeps the fonts together with the distribution's `OFL.txt`, records skipped entries and their reasons in the ZIP's `upstream.json`, and prints the ZIP's SHA-256.
Pass that SHA-256 to `ktav catalog update sil-1 --from sil-1.zip --sha256 DIGEST` to select the catalog.
Run `ktav catalog sync --all --version all-1 --to all-1.zip` to read the complete current lists of every supported publisher: SIL, Adobe Fonts and The League of Moveable Type on GitHub, Font Library, Google Fonts, the `fonts` section of Debian stable, and Fontsource.
ktav includes a font only when every license document that applies to it is the full text of the SIL Open Font License 1.1, MIT, Apache 2.0, IPA, the Ubuntu Font Licence or the GPL 2.0 or 3.0, all of the same kind and with a copyright notice, skips the whole distribution otherwise, and retries transient network failures up to three times.
Set `GITHUB_TOKEN` to raise GitHub's API rate limit.
`--all` also reads three distributions pinned in ktav by URL and SHA-256 (Adobe's Source Serif 4.005R, The League of Moveable Type's League Spartan 2.220 and Font Library's Bagnard), and fails without writing the ZIP if one of them cannot be downloaded or no longer has the pinned SHA-256.
The output is large, and ktav writes each distribution to a temporary file next to the output ZIP while it verifies it.
In a run on 2026-12-10, the output ZIP was 31.3 GB (29.2 GiB), and the output directory, including the temporary files, peaked at 31.3 GB, so leave at least 35 GB free on that disk.
That run took about 5 hours 22 minutes and used up to 3.8 GB of memory.
To rebuild the same catalog later, pass a previous output as `--inventory all-1.zip`: ktav downloads the files of every included entry recorded in its `upstream.json` again and fails if any of them changed; skipped entries stay skipped without a download.
Select the `--all` output the same way with the SHA-256 that `catalog sync` prints.

Without `--source`, `ktav search` includes catalog, registered, imported, and system fonts. Use `--source system` to list fonts from Core Text on macOS or Fontconfig on Linux, and `--source import` to list only imports. `--source local` includes both registered fonts and imports.

The CLI keeps a system font index at `~/Library/Caches/ktav/system-fonts.json` on macOS.
On Linux it uses `$XDG_CACHE_HOME/ktav/system-fonts.json` if `XDG_CACHE_HOME` is absolute, or `~/.cache/ktav/system-fonts.json` otherwise.
The index stays on this machine even when multiple installations share a state directory. Use `ktav cache clear` to remove it.

Search reuses system font entries when the file metadata matches, so a change that leaves the metadata unchanged can keep a stale result.
Use `ktav search --refresh-system-index` to read the current system font files and refresh the local index after a successful search.

Search leaves the system font index file in place when its entries are unchanged. [System font index updates](docs/adr/0066-reduce-redundant-system-index-work.md)

Search results report whether each font is available and whether ktav can verify permission for the selected use.
Use `ktav search --for pdf-embed` to check a PDF candidate, or choose `project`, `print`, `html-bundle`, `epub-bundle`, or `compose`.
Add `--whole-font` for a PDF export that embeds the entire font.
For HTML and EPUB, ktav checks bundling for single-face font files.
System and imported fonts report the license evidence from the exact font face.
Use `--license-text` to include the available text or `ktav show FONT_ID` to inspect one edition.

`ktav search --range 0..50` returns the first 50 matches.
Add `--jsonl` to read one result at a time.
On macOS and Linux, run `ktav catalog index` to build a search index for the active catalog.

On a Mac, `ktav search --source system --for print Helvetica` checks whether a font can be displayed or printed on that Mac.
For fonts bundled with macOS, search allows local display and printing and checks the font’s embedding flags for print PDF subsets.
When the search relies on the macOS agreement, it marks HTML and EPUB font bundling and whole-font PDF embedding as unavailable.
For a print PDF, run `ktav license check --format pdf --font-use embedded FONT_ID` to check subset embedding and see the agreement used for the decision.
Rust clients can use `Library::prepare_output_font` to obtain the checked font bytes and face for a permitted PDF subset.

Use a font ID from the search results to inspect the exact edition and copy the font with its license documents.

```sh
ktav show "$font_id"
ktav copy "$font_id" --to ./fonts
ktav license check --format epub --font-use bundled "$font_id"
```

Use `ktav import FONT_FILE` to keep a local copy of a font outside the catalog.
Add `--license FILE` for a private agreement and `--notice FILE` for a document to accompany distribution.
Use `--license -` to read a non-empty UTF-8 license from standard input and `--source-url URL` to record where you obtained the font.
For an existing import, use `ktav local set-license FONT_ID -` to add license text, `ktav local set-source-url FONT_ID URL` to set the URL, and `ktav local unset-source-url FONT_ID` to clear it.
The URL appears in `ktav show` and in the `source_url` field of JSON search and show results.
Changing the URL keeps the font ID.
Adding a license document changes the ID when it changes the set of documents.
[ADR 0042](docs/adr/0042-record-import-source-urls-and-pasted-license-texts.md)

Use `ktav local register PATH` to index a font file or directory in place.

Run `ktav` with no arguments or `ktav help` for the command list, `ktav help local register` for a command's arguments, and `ktav help [<SUBCOMMAND>...] --ai` for machine-readable JSON help. [ADR 0083](docs/adr/0083-cli-help-human-and-ai-json.md)
Use `--json` for scripts, `--state-dir DIR` to choose a state directory, and `--catalog-dir DIR` to choose the directory that holds the active catalog and its indexes.
Without `--state-dir`, the state directory is `ktav` under `$HOME/Library/Application Support` on macOS, and under `$XDG_DATA_HOME` (when it is an absolute path) or `$HOME/.local/share` on Linux. When `HOME` is unset or empty, pass `--state-dir`.
Without `--catalog-dir`, the catalog directory defaults to `<state-dir>/catalog`.
When you pass `--catalog-dir DIR`, ktav reads and writes `current.zip`, `search-index.v2`, and `verified-index.v2` directly inside `DIR` without appending `/catalog`, while keeping `local/` and `cache/` under `--state-dir`.
`--catalog-dir` rejects empty strings and existing non-directories with `invalid_catalog`.
There is no `KTAV_CATALOG_DIR` environment variable.
ktav exits with code 0 on success, 1 when an operation fails, 2 for invalid arguments, and 3 when `ktav font validate` finds an error in a font.

### WASI

The `wasm32-wasip1` archive contains `ktav.wasm`, a WASI Preview 1 module for Wasmtime.
Download a catalog ZIP and its SHA-256 file from [GitHub Releases](https://github.com/tett23/ktav/releases). Verify the ZIP with `shasum -a 256 -c`, then place it at `state/catalog/current.zip` and run the CLI from the directory containing `state` and `ktav.wasm`.

```sh
wasmtime run --dir . ktav.wasm --state-dir state search --source catalog
```

Wasmtime's `--dir .` grants the CLI access to the current directory. The CLI uses `--state-dir state` to locate the catalog within it, or you can pass `--catalog-dir DIR` to point directly at a directory containing `current.zip`.
Use a native build to download catalogs, find system fonts, compose fonts, or check and manage individual workspace permissions.

## Record a project font permission

If you verified permission to include a font that ktav cannot verify by itself, you can record that permission for one face and use. The example below assumes a project with `manifest.toml` and `fonts/Example.ttf`. Use your own documented basis for the permission.

```sh
font_digest=$(shasum -a 256 fonts/Example.ttf | cut -d ' ' -f 1)
ktav license permission add --project . --font-path fonts/Example.ttf --face 0 \
  --sha256 "$font_digest" --purpose pdf-subset --basis "Permission confirmed by the font author"
ktav license check --json --format pdf --font-use embedded --project . \
  --font-path fonts/Example.ttf --face 0 --sha256 "$font_digest"
git add .ktav/font-permissions.json
```

Commit the permission file so that another checkout can use it with the same font and any required documents. The other checkout can start with an empty ktav library. You can choose `pdf-subset`, `pdf-whole`, `html-bundle`, or `epub-bundle` and supply required accompanying files with `--document PROJECT_RELATIVE_PATH`. Use `ktav license permission list --project .` to find a permission ID and `ktav license permission revoke --project . --id PERMISSION_ID` to remove it.

When ktav finds license terms that it cannot judge, `license check` lists them with a digest. Read them, then pass the digest with `--reviewed-terms`. The permission stops working when the license documents next to the font change. See the [specification](docs/specifications.md#規約を読んだうえでの個別許可) for the fonts this covers.

A permission applies only to the selected bytes, face, and use. ktav still checks embedding flags and required documents. When project-mode JSON reports `manual_permission_id`, the caller can recheck that same permission before publishing.

In project mode, ktav also verifies standard OFL 1.1 short embedded notices (when paired with a known OFL 1.1 URL and non-empty copyright notice) and matching license documents in the same directory as the font file. A document named only `LICENSE`, `OFL`, or `COPYING` applies when the font itself identifies its license, or when the font has no license information and every font in the folder belongs to one family. Otherwise, name the document after the font, such as `LICENSE-Example.txt`. When a project license document establishes the license terms, JSON reports `selection_basis: "project_document"` with `evidence_documents` (relative path and SHA-256), and `html` / `epub` bundle checks attach that real file in `documents` with `required: true` and its UTF-8 `text`. Symlinks, parent directories, subdirectories, files larger than 1 MiB, non-UTF-8 files, and conflicting notices are rejected.

## List the fonts in an output

`ktav license bom` writes a CycloneDX 1.6 JSON list of the fonts in one output. It reads the fonts from standard input, in the form that the [specification](docs/specifications.md#出力のフォントの一覧) describes.

```sh
ktav license bom --project . --require-approved < input.json > fonts.cdx.json
```

For each font, `ktav:check` tells whether ktav read the license (`checked`), you recorded a permission (`user-declared`), ktav did not approve the use (`refused`), or ktav did not see the font file (`not-examined`, for fonts inside placed PDF figures). With `--require-approved`, the command fails and writes nothing if any font is refused. The list leaves out the details of your permissions and the folders on your machine, so you can pass it on with the output. It is not legal advice.

## Compose fonts

On macOS and Linux, `ktav compose recipe.toml --to ./composite` combines static TrueType and CFF fonts from verified editions and saves the required license documents alongside the result.
To try it with catalog version 1, run `ktav search --source catalog Andika` and use the returned ID for all six classes in `recipe.toml`. Choose a new `family` name such as `Example Composite` and start with the default adjustments. Use `[[special]]` entries to override individual characters. See the [recipe format and example](docs/adr/0011-compose-font-files.md#合成設定).
Add `emoji = { font = "..." }` to choose a font for emoji. The result keeps that font's emoji sequences, such as flags, keycaps, and ZWJ sequences. See the [emoji class](docs/adr/0031-add-emoji-class-to-composite-recipes.md).
One font of a recipe may be a color font with COLR, CBDT, sbix, or SVG glyphs, such as Noto Color Emoji. The result carries its color tables; whether an application shows the glyphs in color depends on its support for that format. Bitmap glyphs of CBDT and sbix fonts take only the default size, scales, and baseline. See [color glyphs](docs/adr/0032-carry-color-glyphs-in-composite-fonts.md).
The result also carries the kerning, mark positioning, and proportional advances (`GPOS`) of each font, and the baselines (`BASE`) of the kanji font. Positions are adjusted only between characters of the same font and adjustment, so there is no kerning between Latin and Japanese text. See [BASE and GPOS](docs/adr/0034-carry-base-and-gpos-in-composite-fonts.md).
It also carries every glyph substitution feature (`GSUB`) of each font other than the emoji font, such as old forms (`jp78`), halfwidth forms (`hwid`), vertical kana (`vkna`), and ligatures, with the glyphs those features reach. Apart from the emoji sequences above, substitutions apply only between characters of the same font and adjustment, so there is no ligature between characters of different fonts. See [GSUB features](docs/adr/0035-carry-gsub-features-in-composite-fonts.md).

The command creates a new directory containing `font.ttf` or `font.otf`, `composition.json`, and `notices/`.
Add `--virtual` (`ktav compose recipe.toml --to ./virtual-composite --virtual`) to emit a virtual composite configuration (`virtual-composite.toml`, `composition.json`, and `notices/`) without generating a physical font file. Virtual mode allows non-modifiable (`ND`), macOS-bundled, and mixed-license sources while still verifying that each source is available and licensed for use. See [virtual composite fonts](docs/adr/0080-virtual-composite-fonts.md).
It reports the affected source or character if a license, character assignment, or layout feature cannot be preserved.
Rust clients can call `Library::compose_preflight` / `Library::compose_preflight_with_mode` for the license report and `Library::compose`, `Library::compose_with_mode`, or `Library::compose_virtual` for export.

Managed composition reuses the verified source bytes through export. Each new composition opens and verifies its inputs. [Composition verification](docs/adr/0065-reuse-verified-composition-inputs.md)

The composer accepts fonts with a valid FontForge `FFTM` timestamp table.
It drops the table from the composite font and records the digest of the original source in `composition.json`.
The source still needs verified composition rights. See [FontForge timestamps](docs/adr/0058-accept-fontforge-timestamps-in-composition.md).

## Build fonts from SVG

Follow the [SVG font building guide](docs/svg-font-build.md) for examples of ligatures, cursive forms and private-use characters.

On macOS and Linux, `ktav font build font.toml --to ./kotoba` builds a CFF OpenType font from glyphs drawn as SVG files, such as gaiji, icons, or the script of a constructed language.
The TOML manifest names the family and version in `[font]`, maps each SVG file to a glyph name and an optional codepoint in `[[glyph]]`, and replaces sequences of glyphs with one glyph in `[[ligature]]`.
A ligature with `boundary = "word"` applies only to a whole word: the glyph before it and the glyph after it must each be a word separator (the space by default; set `word_separators` in `[font]`), a variant of one, or the end of the text, so that a glyph for a short word such as `an` does not appear inside `plan` or `answer`.
It can also give characters variant glyphs: `[[variation_sequence]]` selects a glyph by a variation selector after the character, as in Ideographic Variation Sequences, and `[[alternate]]` switches a glyph with an OpenType feature (`salt`, `ss01` to `ss20`, or `cv01` to `cv99`), which also lists it under `aalt`.
`[[kerning]]` tightens or loosens the space between two glyphs: `value` is added to the advance of `left` when `right` follows it, in font units, and becomes a pair of the `kern` feature in `GPOS`.
Kerning is not inferred from glyph names, so write the pairs of uppercase glyphs separately even when they share an SVG with lowercase ones.

```toml
[font]
family = "Kotoba"
version = "1.000"

[[glyph]]
name = "k"
svg = "glyphs/k.svg"
codepoint = "U+006B"

[[glyph]]
name = "a"
svg = "glyphs/a.svg"
codepoint = "U+0061"

[[glyph]]
name = "ka"
svg = "glyphs/ka.svg"

[[ligature]]
components = ["k", "a"]
glyph = "ka"

[[kerning]]
left = "k"
right = "a"
value = -40

[[glyph]]
name = "n"
svg = "glyphs/n.svg"
codepoint = "U+006E"

[[glyph]]
name = "word_an"
svg = "glyphs/word-an.svg"

[[ligature]]
components = ["a", "n"]
glyph = "word_an"
boundary = "word"

[[glyph]]
name = "a.round"
svg = "glyphs/a-round.svg"

[[variation_sequence]]
base = "U+0061"
selector = "U+FE00"
glyph = "a.round"
```

The `viewBox` of each SVG spans the font's descender to ascender, so draw glyphs on the same canvas height.
Convert strokes, clipping, and even-odd fills to plain filled outlines in your drawing tool first; ktav stops with the file and element name when an SVG uses something it cannot convert exactly.
An SVG with more than one color, or with translucent fills, becomes a color glyph (`COLR` and `CPAL`); add `monochrome = true` to a glyph to keep only its outline.
Set `outline = "glyf"` in `[font]` to build a monochrome TrueType font.
ktav writes TrueType outlines after it verifies that rounding preserved the contour arrangement.
If ktav can establish a change, it reports `outline_topology_changed`. If it cannot verify the arrangement, it reports `outline_topology_unverified`. [ADR 0060](docs/adr/0060-require-verified-topology-for-rounded-outlines.md)

A `[[contextual]]` rule replaces a glyph when the glyphs before and after it match, using the OpenType `calt` feature in either outline format.
The command validates the font and creates a new directory containing `font.otf` or `font.ttf` and `build.json`, which records the manifest and the SHA-256 of every input and the output font. [ADR 0054](docs/adr/0054-cursive-svg-fonts.md)
ktav does not check the license of the glyphs you drew; to use the font in a composite font, `ktav import` it with its license.
Rust clients can call `glyphs::Manifest::from_path` and `glyphs::build`. See the [manifest and SVG rules](docs/adr/0045-build-fonts-from-svg.md) the [glyph variants](docs/adr/0046-add-glyph-variants.md), the [word-boundary ligatures](docs/adr/0049-apply-ligatures-only-at-word-boundaries.md), and the [kerning](docs/adr/0050-kern-pairs-in-svg-built-fonts.md).

## Edit glyphs of a font

On macOS and Linux, `ktav font edit edit.toml --to ./gaiji` makes a new font from a managed OFL 1.1 or MIT font with some glyphs edited, so that gaiji match the body text font.
The manifest names the source font by the font ID that `ktav search` shows in `[source]`, and the new family in `[font]`.
`[[replace]]` replaces the outline of a glyph with an SVG, `[[glyph]]` adds a glyph, `[[metrics]]` changes an advance or a left side bearing, and `[[unmap]]` removes a character from the cmap; `[[variation_sequence]]` and `[[alternate]]` add glyph variants as in `ktav font build`.
A glyph is referred to as `U+8FBB` (the glyph of that character in the source), `gid:42` (a source glyph id), or the `name` of a `[[glyph]]`.

```toml
[source]
font = "catalog:<hexadecimal SHA-256>"

[font]
family = "Kotoba Mincho Gaiji"

[[replace]]
target = "U+8FBB"
svg = "glyphs/tsuji.svg"

[[glyph]]
name = "gaiji_001"
svg = "glyphs/gaiji_001.svg"
codepoint = "U+E000"
```

The `viewBox` of each SVG spans the source's typographic descender to ascender, which is the em box of a Japanese font.
The glyph ids of the source stay as they are, and `glyf` glyphs that the edit does not touch are copied byte for byte; a CFF font is written again without hints.
ktav checks the license as it does for a composite font, refuses a family that uses a Reserved Font Name, and validates the font before it writes anything.
The command creates a new directory containing `font.ttf` or `font.otf`, `edit.json` with the manifest and the SHA-256 of every input and of the font, and `notices/` with the source's license.
Rust clients can call `glyphs::edit::EditManifest::from_path` and `Library::edit_font`. See the [edit rules](docs/adr/0047-edit-glyphs-of-existing-fonts.md).

Editing clients can call `Library::inspect_font_for_batch` to read the original glyphs, metrics, and kerning. Pass a version-one `glyphs::batch::Batch` to `Library::edit_font_batch` to apply an ordered edit list to that exact font and face. ktav validates the full list and writes the result and provenance together. [ADR 0055](docs/adr/0055-batch-font-edits.md)
New TrueType outlines go through the same contour verification as SVG builds. [ADR 0060](docs/adr/0060-require-verified-topology-for-rounded-outlines.md)

On macOS and Linux, editing clients can use the same operations from the command line.
With `--json`, `inspect` returns a managed font's glyphs, positioning data, and the metrics that its tables hold, such as the x-height and the baselines.
`apply` reads a version-one edit list and returns the paths to the published font and its edit record in the `font` and `record` JSON fields.
[ADR 0061](docs/adr/0061-expose-font-batches-to-cli-clients.md)

```sh
ktav font batch inspect "$font_id" --json
ktav font batch inspect "$font_id" --glyphs 34,3977 --variations wght=700 --json
ktav font batch apply "$font_id" edits.json --to ./edited --json
```

`--variations` reads a variable font at the given axis values, and `--glyphs` reads only the given glyph IDs and the glyphs that they use as components.
The two options can be combined, for example to redraw one glyph while a weight slider moves.
Rust clients can call `Library::inspect_font_for_batch_at` and `Library::inspect_glyphs_for_batch`. [ADR 0091](docs/adr/0091-report-metrics-and-axis-values-in-batch-inspect.md)

## Inspect font files

Use `ktav font inspect`, `validate`, `shape`, or `render` to examine a single font file, or pass a composite output directory, `composition.json`, or `virtual-composite.toml` to `ktav font inspect --file` to distinguish `materialized` and `virtual` composite outputs.
Pass a font ID from the library, or a file with `--file PATH` and optionally `--face N` for one face of a collection.

```sh
ktav font inspect "$font_id"
ktav font validate --file ./composite/font.ttf
ktav --json font shape "$font_id" --text "Hello" --features kern,-liga
ktav font render "$font_id" --ppem 64 --text "Hello" --output hello.png
ktav font render --file Emoji.ttf --ppem 64 --char U+1F600 --color --output smile.png
```

`inspect` lists names, metrics, the character count, outline and color tables, variation axes, the table directory, and the scripts and features of `GSUB` and `GPOS`.
On macOS and Linux, the emoji summary counts mapped characters, outlines, and color glyphs.
It also reports whether the face passes the per-face checks for composition.
WASI reports `emoji: none` in text and `"emoji": null` in JSON.
See [emoji coverage](docs/adr/0043-report-emoji-coverage-in-font-inspect.md).

`validate` accepts WOFF, WOFF2, and other wrapped formats. It prints every finding and exits with code 3 when any finding is an error.
`shape` reports glyph IDs, clusters, advances, offsets, and pen positions in font units. It rejects an unknown direction, script, or language instead of guessing. Separate features with commas or spaces; a feature that cannot be read stops the command.
`render` uses `--backend sofel` by default. It writes a grayscale PNG with black ink, or an RGBA PNG with color glyphs and bitmap strikes when you add `--color`. Choose a font palette with `--palette N`.

On macOS, `inspect` reports `emoji.local_preview_backend: "core-text"` for face 0 of the system copy of Apple Color Emoji. It reports `null` for other faces when the emoji summary is present. Use the system font ID or file path with `--backend core-text` to render a color PNG from text. A run that needs a fallback font causes the preview to fail. The composition check is reported separately in `emoji.composable.accepted`. See [Apple Color Emoji previews](docs/adr/0057-preview-apple-color-emoji-on-macos.md).

```sh
ktav font render --file '/System/Library/Fonts/Apple Color Emoji.ttc' --face 0 \
  --backend core-text --ppem 64 --text '👩🏽‍💻' --output emoji.png
```

The four commands also work in the WASI build with the default backend.
Rust clients can call the same operations in `ktav_fonts::probe`.

## Contributing

Run `cargo build --workspace --locked --all-targets` to build the CLI and library, and `cargo test --workspace --locked --all-targets` to run the tests.
Run `cargo +stable clippy --workspace --locked --all-targets -- -D warnings` before opening a pull request; CI fails on any clippy warning.
GitHub Actions runs `adr` for every pull request. Changes limited to documentation need only that job. Changes to Rust code, CI configuration, and test inputs such as `LICENSE` also run `rust`, which links with `mold` and caches builds with `sccache` ([Release CI split and speedup ADR](docs/adr/0069-split-release-ci-and-speed-up-builds.md)).

The regular Rust tests pass the seeds from `fuzz/seeds/` and any fixtures in `fuzz/regressions/` through the local parsers.
To run a parser with libFuzzer, install the pinned nightly Rust and cargo-fuzz, then pass a target name and a duration in seconds.

```sh
nightly=$(cat fuzz/nightly.txt)
rustup toolchain install "$nightly" --profile minimal
cargo +"$nightly" install cargo-fuzz --version 0.13.2 --locked
sh fuzz/run.sh roundtrip 60
```

The target names match the files in `fuzz/fuzz_targets/`.

Install [adr-guard v0.14.0](https://github.com/tett23/adr-guard/releases/tag/v0.14.0) and enable the repository's Git hooks after cloning.

```sh
git config core.hooksPath .githooks
```

See the [specification](docs/specifications.md) for behavior and the [CI budget](docs/budgets.md) for the time limit. Budget overruns on `main` and on release tags that pass the version check are tracked in GitHub Issues.

On AArch64 and x86-64, ktav uses CPU SHA instructions when available. The digest is the same on the portable path. [SHA-256 implementation](docs/adr/0064-accelerate-sha256-on-native-cpus.md)

### Profile CPU usage on macOS

Build an optimized ktav binary with Rust debug information using `cargo build --locked --profile profiling --bin ktav`.
The [profiling procedure](docs/specifications.md#開発時のプロファイリング) shows how to record CPU samples with Xcode Instruments and keep the measurement data separate from your ktav library.

## Releases

The Release workflow packages `ktav` for Linux x86-64, Linux AArch64, and macOS Apple silicon. It also packages `ktav.wasm` for WASI Preview 1.
The native release job builds only the `ktav` binary (`--bin ktav`) and runs smoke checks (`--version` and `--help`) before packaging; full unit and integration tests run in regular CI. Linux targets link with `mold`, and the workflow uses `restore-keys` and `sccache`. [Release CI split and speedup ADR](docs/adr/0069-split-release-ci-and-speed-up-builds.md)
After the version change reaches `main`, run the Release workflow manually before tagging to warm the Rust build cache and check the packages. Download the archives and SHA-256 files from Actions.

For a release, set the version in `Cargo.toml` and update `Cargo.lock`, then push an annotated tag for that commit on `main`, such as `v0.1.0`.
Write the English release notes in the tag annotation.
A tag such as `v0.1.0-rc` publishes a prerelease when it matches the Cargo version and all build, test, checksum, and budget checks pass.
The Release workflow has a 480-second budget for the sum of measured job times.
[CLI release workflow ADR](docs/adr/0012-build-and-publish-cli-releases.md), [Release CI timing and cache ADR](docs/adr/0029-limit-release-ci-and-cache-rust-builds.md), [Release CI budget ADR](docs/adr/0056-raise-the-release-ci-budget.md)

After a tag push, the Release workflow opens or comments on a GitHub issue with the `ci-failure` label when a job fails, a target misses the Rust build cache, or the GitHub Release is not published. The scheduled fuzzing workflow does the same for each fuzz target that fails. Close these issues by hand after fixing the cause. [CI failure issue ADR](docs/adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)

## License

ktav is licensed under the [MIT License](LICENSE).
Fonts in the catalog retain their own licenses.
