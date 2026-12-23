# Slop fonts

Slop is a set of six plain typefaces that you can use for anything.
An AI drew the glyphs, and ktav builds the fonts from the SVG files and the `font.toml` in each directory.

| Directory | Family | What it is |
| --- | --- | --- |
| `sans` | Slop Sans | A plain sans serif with a width axis |
| `serif` | Slop Serif | A plain serif |
| `mono` | Slop Mono | A general monospaced face |
| `code` | Slop Code | A monospaced face for source code, with a dotted zero and operator ligatures |
| `ud` | Slop UD | A sans serif that gives similar characters different shapes, in one weight |
| `math` | Slop Math | Slop Serif with a `MATH` table and stretching brackets |

All families except Slop UD have a weight axis from 300 to 700.
The fonts cover printable ASCII and a few characters that the OpenType features need.

## Use a font

Each `build` directory holds two fonts.
`variable.ttf` has every feature. It is a variable font, except in `ud`, where it has one weight.
`text.otf` is a small static font with only the features that body text needs.

## Build another variant

A profile in `font.toml` picks the axes, features, and tables of a font.
This command builds the static bold font:

```bash
ktav font build fonts/slop/sans/font.toml --profile bold --to slop-sans-bold
```

Add a `[[profile]]` to make your own variant.
To rename a family, change `family` at the top of `font.toml` and build again.

After you change a glyph or a manifest, run `bin/build-slop-fonts` to rebuild the fonts in the `build` directories.

## Limits

- Nobody has tested the legibility of Slop UD with readers. Its shapes are meant to be easy to tell apart, but that is a design intent and not a result.
- Slop Math has no radical, sum, or integral signs.
- The fonts have no hinting instructions.
- Other fonts named "Slop Sans" exist. Installing two fonts with the same family name can make an application pick the wrong one.

## License

The files in this directory are dedicated to the public domain under [CC0 1.0](LICENSE).
The rest of the ktav repository keeps its own license.

No existing font outlines were used as input.
Widely used fonts were only measured, for sizes such as stem width and x-height.
