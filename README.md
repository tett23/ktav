# ktav

ktav helps you find open-source fonts, keep local fonts with their license documents, and add fonts to projects.
It provides a command-line tool and a Rust library for font workflows in [Aleph](https://github.com/tett23/aleph).

## Get started

Install the CLI from a checkout of this repository.

```sh
cargo install --path . --locked
ktav catalog update 1
ktav search "Source Serif"
```

Use a font ID from the search results to inspect the exact edition and copy the font with its license documents.

```sh
ktav show "$font_id"
ktav copy "$font_id" --to ./fonts
ktav license check --format epub --font-use bundled "$font_id"
```

Use `ktav import FONT_FILE` to keep a local copy of a font outside the catalog.
Add `--license FILE` for a private agreement and `--notice FILE` for a document to accompany distribution.
Use `ktav local register PATH` to index a font file or directory in place.

Run `ktav help` for the command list and `ktav help local register` for a command's arguments.
Use `--json` for scripts and `--state-dir DIR` to choose a library directory.

## Compose fonts

On macOS and Linux, `ktav compose recipe.toml --to ./composite` combines static TrueType and CFF fonts from verified editions and saves the required license documents alongside the result.
To try it with catalog version 1, run `ktav search --source catalog Andika` and use the returned ID for all six classes in `recipe.toml`. Choose a new `family` name such as `Example Composite` and start with the default adjustments. Use `[[special]]` entries to override individual characters. See the [recipe format and example](docs/adr/0011-compose-font-files.md#合成設定).

The command creates a new directory containing `font.ttf` or `font.otf`, `composition.json`, and `notices/`.
It reports the affected source or character if a license, character assignment, or layout feature cannot be preserved.
Rust clients can call `Library::compose_preflight` for the license report and `Library::compose` for the same export as the CLI.

## Contributing

Run `cargo test --workspace --locked --all-targets` to check the code.
Install [adr-guard](https://github.com/tett23/adr-guard) and enable the repository's Git hooks after cloning.

```sh
git config core.hooksPath .githooks
```

See the [specification](docs/specifications.md) for behavior and the [CI budget](docs/budgets.md) for the time limit.

## License

ktav is licensed under the [MIT License](LICENSE).
Fonts in the catalog retain their own licenses.
