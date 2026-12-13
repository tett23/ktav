# SVG からフォントを作る

SVG の字形を TOML のマニフェストに並べると、`ktav font build` が macOS と Linux で OpenType フォントを作ります。
この手引きのマニフェストと SVG は、リポジトリの [MIT ライセンス](../LICENSE) で再配布できます。
コマンドはリポジトリのルートから実行します。

## CFF と合字の最小例

[Kotoba のマニフェストと SVG](../tests/fixtures/svg-fonts/kotoba/) は、`k`、`a`、合字 `ka` を宣言します。
`k` と `a` はそれぞれ送りが 600、`ka` は送りが 1000 です。
各 SVG の `viewBox` の幅から送りが決まります。

```sh
ktav font build tests/fixtures/svg-fonts/kotoba/font.toml --to kotoba
ktav font shape --file kotoba/font.otf --text ka --features liga
```

`liga` が有効なら、`ka` は字形 ID 3 と送り 1000 になります。
`--features=-liga` で組むと、字形 ID は 1、2、送りは 600、600 です。
たとえばマニフェストで `glyph = "ka"` を `glyph = "missing"` に変えると、`unknown_glyph` が出ます。
ビルドの出力先には、まだ存在しないディレクトリを指定します。

## TrueType の筆記体の例

[筆記体のマニフェストと SVG](../tests/fixtures/svg-fonts/cursive/) は、合字 `ab` と、`c` の接続形 `c.med` を定義します。
この例には、ktav [ADR 0054](adr/0054-cursive-svg-fonts.md) の実装を含む開発版が必要です。
`outline = "glyf"` で単色の TrueType 輪郭を出力します。
`[[contextual]]` は、たとえば前が `ab`、入力が `c`、後が `d` のとき、中央の `c` を `c.med` に置き換えます。

```sh
ktav font build tests/fixtures/svg-fonts/cursive/font.toml --to cursive
ktav font shape --file cursive/font.ttf --text abcd --features liga,calt
```

| 有効な機能 | 字形 ID | 送り |
| --- | --- | --- |
| `liga,calt` | 5、6、4 | 680、520、450 |
| `liga,-calt` | 5、3、4 | 680、500、450 |
| `-liga,calt` | 1、2、6、4 | 300、400、520、450 |
| `-liga,-calt` | 1、2、3、4 | 300、400、500、450 |

`outline = "cff"` に変えると、同じ字形 ID と送りを持つ `font.otf` を作ります。
`before = []` と `after = []` の両方を指定した規則は、`invalid_manifest` になります。

## 私用領域に字形を割り当てる例

[私用領域のマニフェストと SVG](../tests/fixtures/svg-fonts/private-use/) は、人工文字の字形を U+E000 に対応させます。
U+E000 は Unicode の私用領域にあるので、このフォントと同じ割り当てを使う文書で文字を入力します。

```sh
ktav font build tests/fixtures/svg-fonts/private-use/font.toml --to private-use
ktav font shape --file private-use/font.otf --text "$(printf '\\356\\200\\200')"
```

出力は字形 ID 1 と送り 600 です。
別の字形にも `codepoint = "U+E000"` を設定すると、`duplicate_codepoint` が出ます。
