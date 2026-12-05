# ktav

ktav aims to make it easy to discover open-source fonts, add them to projects, and keep their license notices with them.

The project will provide a command-line tool and a Rust library.
The library will handle font catalog queries and font acquisition so the CLI and [Aleph](https://github.com/tett23/aleph) can share the same behavior.
Aleph will provide the graphical interface for browsing the catalog and adding fonts to a project.

The project is in the design phase.

## Contributing

Install [adr-guard](https://github.com/tett23/adr-guard) and enable the repository's Git hooks after cloning.

```sh
git config core.hooksPath .githooks
```

## License

ktav is licensed under the [MIT License](LICENSE).
Fonts in the catalog retain their own licenses.
