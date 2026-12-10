# ADR 0045: SVG の字形からフォントを作る

Status: superseded [{"part":"入力の形","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"合字","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"GSUB の書き出し","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"書き出しと記録","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"誤り","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"実装しないこと","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"入力の形","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"出力の形","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"OS/2 の値","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"書き出しと記録","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"誤り","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"実装しないこと","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"OS/2 の値（usMaxContext の行）","by":["docs/adr/0051-count-lookahead-in-max-context.md"],"kind":"replace"}]

## 文脈

ktav は、既存のフォントを探し、手元に置き、合成フォントにまとめる。
しかし、利用者が描いた字形から新しいフォントを作る機能は無い。
利用者は、次のフォントを自分の字形から作りたい。

- 外字: 既存のフォントに無い漢字や記号。
  組版で私用領域の符号位置に割り当てて使う。
- 特殊グリフとアイコン: 記号やアイコンを並べたフォント。
- 人工言語のフォント: ASCII の文字で書いた文を、人工言語の字形で表示するフォント。
  音節を表す文字の並びを、合字で一つの字形に置き換える。

字形は SVG で描く。
SVG はベクターの絵を描く道具で広く書き出せるので、字形の原稿として扱いやすい。
この ADR は、SVG のファイルと、それらを文字に対応させる TOML のマニフェストからフォントを作る `ktav font build` を決める。
異体字は [ADR 0046](0046-add-glyph-variants.md) で、既存のフォントの字形の編集は [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) で決める。
cmap の format 14 の書き手と GSUB の書き方は、三つの ADR で共有するので、この ADR で決める。

## 調査した事項

ktav のコードは、コミット [0bb9684](https://github.com/tett23/ktav/tree/0bb968492db5d19130f06debc5c4c7433a6145e9) で読んだ。
sofel のコードは、ktav が依存するタグ `v1.0.0-rc4` (コミット fd98015e8fb2399c91abb00666a9c2ee04f02b70) で読んだ。

### ktav の合成フォントの書き出し

- CFF の字形は、`src/compose_cff.rs` の `Segment` (`Move`、`Line`、`Cubic`、20-24 行目) の列から、非公開の `cff_glyph` (476 行目) が 16.16 の固定小数点の charstring に書く。
  三次の曲線は三次のまま書く。
  隣り合う点の座標の差は、16.16 の `i32` の引き算で求め、あふれると `CFF coordinate delta exceeds Type 2 range.` の誤りになる (485-487 行目)。
- `cff_glyph` の外接の箱は、三次の曲線の極値を含めて求め (`include_cubic`、532-558 行目)、最小を切り下げ、最大を切り上げる (564 行目)。
  `i16` に収まらなければ誤りになる (565-571 行目)。
- CFF の表は、`cff_table(postscript_name, units_per_em, font_bbox, glyphs, advances)` (`src/compose_cff.rs` 579 行目) が CID-keyed の CFF として書く。
  charstring の送り幅は `i16` に直し、収まらなければ `CFF advance exceeds Type 2 range.` の誤りになる (669-670 行目)。
- TrueType の字形は、`encode_outline` (`src/compose_ttf.rs` 1665 行目) が二次の点の列から書く。
  三次の点を持つ字形は、`This glyph has cubic TrueType points.` の誤りで拒む (1587-1588 行目)。
  ktav にも sofel にも、三次の曲線を二次に直す処理で、TrueType の点の列を返すものは無い。
  sofel-gpu に HarfBuzz の cu2qu の移植があるが (`crates/sofel-gpu/src/cubic.rs` 1 行目)、その出力は GPU のテクセルである (`crates/sofel-gpu/src/lib.rs` 90 行目)。
- `cmap` (`src/compose_ttf.rs` 2107 行目) は、format 12 と format 14 を書き、format 4 を書かない。
  format 14 は異体字セレクタ U+FE0F の記録だけを書く (2135 行目の注釈、2183 行目)。
  format 14 の記録の型 `VariationRecord` は、文字と、既定でない記録の字形番号の組である (219 行目)。
- `name` (2203 行目) は、名前 ID 1 から 6 を書く。
- `build_font` (1870 行目) は、hhea、OS/2、post を、主の構成フォントの表を写して数値を差し替えて作る (hhea は 1930 行目、post は 1965 行目、OS/2 は 2073-2080 行目)。
  そのため、構成フォントの無いフォントには、そのまま使えない。
- `build_font` は、`head` の `flags` を 1、作成と更新の日時を定数 `2_084_000_000`、`lowestRecPPEM` を 8、`fontDirectionHint` を 2 にし、CFF のフォントの `indexToLocFormat` を 0 にする (1916-1928 行目)。
- `vertical_tables` (2027 行目) は vhea と vmtx を書く。
  vhea の版は 1.1 で (2043 行目)、元に vhea が無ければ `vertTypoAscender` と `vertTypoDescender` を `unitsPerEm` の半分と、その符号を変えた値にする (2050-2052 行目)。
  `caretSlopeRun` は 1 である (2068 行目)。
- `sfnt` (2239 行目) は表を sfnt のファイルにまとめる。
- `publish` (2309 行目) は、一時ディレクトリに出力を作り、`renameat` の `NOREPLACE` で公開する。
  出力先がすでにあれば `destination_exists` の誤りを返す (2366-2376 行目)。
- `validate_output` (1114 行目) は、出力を読み直して確かめる。
- カラーグリフの `COLR` と `CPAL` は、`src/compose_color.rs` が構成フォントから運ぶ ([ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md))。
- CLI の `ktav font` には、`inspect`、`validate`、`shape`、`render` がある (`src/bin/ktav.rs` 122-141 行目)。
- 合成フォントの format 14 を確かめるテストには、`tests/compose_emoji.rs` がある。

### ktav のレイアウトの表の読み書き

- 合成フォントの GSUB は、`src/compose_layout/gsub.rs` の `synthesize` (92 行目) が組み立て、`write_layout` で書く (592 行目)。
- `write_layout` (`src/compose_layout.rs` 2625 行目) は、すべての lookup を拡張の lookup にし、サブテーブルの中のオフセットを 16 ビットに、lookup の一覧からのオフセットを 32 ビットにする (2689-2690 行目の注釈)。
  それでも 16 ビットのオフセットや大きさに収まらなければ、誤りを返す (2627-2633 行目、2678-2687 行目、2726 行目)。
- `write_layout` は、機能の記録を、タグと lookup の組ごとに一つ、タグの順に書く (2634-2644 行目)。
- `read_layout` (`src/compose_layout.rs` 615 行目) は、フェイスの GSUB か GPOS を読む。
  版 1.0 と 1.1 だけを読み、`FeatureVariations` を持つ表は誤りにする (620-630 行目)。
  無い lookup や機能を指す表も誤りにする (654-687 行目)。
- `read_layout` が読む GSUB の lookup の型は 1 から 6 と 8 で、拡張の lookup (型 7) は中の型で読む (567-580 行目、736-750 行目)。
  サブテーブルの形式は、型 1 の形式 1 と 2、型 2 と 3 と 4 の形式 1、型 5 と 6 の形式 1 から 3、型 8 の形式 1 だけを読み、ほかは誤りにする (1149-1191 行目、1220-1223 行目)。

### sofel-svg

- sofel-svg は、OpenType の `SVG ` 表の文書を読む crate である (`Cargo.toml` の説明 `Read OpenType SVG documents`)。
- `parse_glyph(data, glyph, upem, foreground)` (`crates/sofel-svg/src/tree.rs` 20 行目) と `parse_shapes(data, glyph)` (`crates/sofel-svg/src/lib.rs` 273 行目) は、`id="glyph<番号>"` の要素を探す。
  その要素が無い文書は、空の結果になる (`tree.rs` 373-375 行目)。
  そのため、一般の SVG のファイルは、今の公開の関数では読めない。
- 図形の要素は `rect`、`circle`、`path` だけを読み、ほかの要素は `None` になる (`lib.rs` 277-293 行目)。
  `rect` は `x`、`y`、`width`、`height` だけを読む。
- `Path` の区間の型 `Segment` (`crates/sofel-svg/src/path.rs` 10 行目) と、`Path` の区間の欄 `segments` (21 行目) は非公開である。
  外から区間を得る `Shape::draw` は、座標を 26.6 の画素に丸めてペンに送る (`lib.rs` 338 行目)。
- 座標は `f32` で持つ。
  `Path` の点の型は `(f32, f32)` で (`path.rs` 7 行目)、変換を適用する `map` も `f32` で計算する (`lib.rs` 296 行目)。
- `Path::parse` は、`path` の `d` の弧 (`A` と `a`) を読む (`path.rs` 191 行目、205 行目)。
  弧は、`push_arc` (93 行目) が 90 度以下の区間ごとに一つの三次の曲線に直す (90-91 行目の注釈)。
- `fill-rule` と `stroke` を読む箇所は、`rg -n 'fill-rule|stroke' crates/sofel-svg/src` で見つからなかった。
- ktav の `Cargo.toml` は、sofel-svg に依存していない (`rg -n '^sofel' Cargo.toml` の結果は 12-20 行目の 9 個で、sofel-svg は無い)。

### sofel の検証

- `COLR` の `PaintColrLayers` の `numLayers` は `u8` である (`crates/sofel-read/src/colr.rs` 615-618 行目)。
- `hmtx` の検証は、`numberOfHMetrics` が 0 で字形が一つ以上あれば `ZeroLongMetrics` を出す (`crates/sofel-read/src/hmtx.rs` 109-112 行目)。
- `hhea` と `vhea` の検証は、`majorVersion` が 1 でなければ `UnknownVersion` を出す (`crates/sofel-read/src/hhea.rs` 39-43 行目、`crates/sofel-read/src/vhea.rs` 24-29 行目)。
- `head` の検証は、`magicNumber`、`unitsPerEm` が 16 から 16384 の内か、`indexToLocFormat` が 0 か 1 かを見る (`crates/sofel-read/src/head.rs` 147-167 行目)。
- `post` の検証は、知らない版、短い表、版 2.5 を指摘する (`crates/sofel-read/src/post.rs` 478-515 行目)。
- `OS/2` の検証は、次の四つを指摘する (`crates/sofel-read/src/os2.rs` 241-292 行目、種類は `crates/sofel-read/src/diag.rs` 271-287 行目)。
  - 版の長さより長い表 (257-265 行目)。
    版 2 から 4 の長さは 96 バイトである (29 行目、37 行目)。
  - `usWeightClass` が 1 から 1000 の外にある (266-273 行目)。
  - `fsSelection` が `REGULAR` と、`ITALIC` か `BOLD` を同時に持つ (274-282 行目)。
  - `usFirstCharIndex` が `usLastCharIndex` より大きい (283-291 行目)。
- 合成フォントの `name` は、名前の記録をプラットフォーム 3、エンコーディング 1、言語 0x409 だけで書く (`src/compose_ttf.rs` 2221-2228 行目)。
  ファミリー名が 255 個の UTF-16 の符号単位を超えれば誤りにする (2204-2208 行目)。

### 確かめていないこと

- `cff_table` の出力が `sofel_validate::validate` の指摘を出さないか (未確認)。
  不変条件 I12 は、これが成り立つことに依る。
  指摘が出れば、実装の中で `cff_table` を直す。

## 実装すること

### 入力の形

`ktav font build MANIFEST --to DIR` は、TOML のマニフェスト `MANIFEST` を読み、フォントを `DIR` に書く。
Rust のライブラリでは、`glyphs::Manifest::from_path` で読み、`glyphs::build(&manifest, &dir)` で書く。
`build` は `Library` を使わない。
ktav の管理データにあるフォントを読まないからである。

マニフェストの例は次のとおりである。

```toml
[font]
family = "Kotoba"
version = "1.000"
units_per_em = 1000
ascender = 880
descender = -120
copyright = "Copyright 2026 Example"
license = "This Font Software is licensed under the SIL Open Font License, Version 1.1."
license_url = "https://openfontlicense.org"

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
```

`[font]` のキーは次のとおりである。

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `family` | 必須 | | ファミリー名。1 以上 255 以下の UTF-16 の符号単位 (合成フォントと同じ)。名前 ID 1 と 4 に書く |
| `version` | 必須 | | 版。正規表現 `^[0-9]{1,5}\.[0-9]{1,5}$` に合い、整数の部分は 32767 以下である。名前 ID 5 には `Version ` に続けて書いたとおりの文字列を書く。`head` の `fontRevision` には、値を最も近い 1/65536 の倍数に丸めた 16.16 の固定小数点で書く |
| `units_per_em` | 任意 | `1000` | 16 から 16384 までの整数 |
| `ascender` | 任意 | `units_per_em` の 0.88 倍を整数に丸めた値 | 1 以上 32767 以下の整数 |
| `descender` | 任意 | `ascender - units_per_em` | -32768 以上 0 以下の整数。`ascender - descender` は `units_per_em` と等しくなくてよい。既定の値が正になるときは `invalid_manifest` の誤りにする |
| `copyright` | 任意 | 無し | 1 以上 8191 以下の UTF-16 の符号単位。名前 ID 0 に書く |
| `license` | 任意 | 無し | 1 以上 8191 以下の UTF-16 の符号単位。名前 ID 13 に書く |
| `license_url` | 任意 | 無し | 1 以上 8191 以下の UTF-16 の符号単位。名前 ID 14 に書く。`http://` か `https://` で始まる |

名前の表の文字列は、合成フォントと同じく、プラットフォーム 3、エンコーディング 1、言語 0x409 の記録だけに書く。

`[[glyph]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `name` | 必須 | | 字形の名前。後の「字形の名前」の規則に従う。マニフェストの中で一意 |
| `svg` | 必須 | | SVG のファイルのパス。相対パスはマニフェストのディレクトリから解く |
| `codepoint` | 任意 | 無し | `U+` に続く 4 から 6 桁の 16 進数。サロゲートの範囲と U+10FFFF を超える値は誤り。マニフェストの中で一意 |
| `advance` | 任意 | 後の「座標の換算」の値 | 送り幅。0 以上 32767 以下の整数 |
| `monochrome` | 任意 | `false` | `true` なら、色を持つ SVG も単色の輪郭として書く |

`advance` の上限が 32767 なのは、CFF の charstring の送り幅が `i16` だからである。
`advance` を省いた字形の送り幅も、同じ範囲に収まらなければ `coordinate_out_of_range` の誤りにする。

`codepoint` を持たない字形は、cmap に載らず、合字と異体字からだけ使える。
人工言語の音節の字形は、この形で書く。

`[[ligature]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `components` | 必須 | | 置き換える前の字形の名前の列。2 個以上 |
| `glyph` | 必須 | | 置き換えた後の字形の名前 |
| `feature` | 任意 | `liga` | `liga`、`rlig`、`dlig` のどれか |

マニフェストの知らないキーは、`invalid_manifest` の誤りにする。
書き間違えたキーが黙って無視されるのを防ぐためである。

### 字形の名前

字形の名前は、ASCII の英字、数字、`.`、`_` だけから成り、1 から 63 文字である。
名前は、数字と `.` で始まらない。
ただし、`.notdef` は使える。
`-` は使えない。
規則に合わない名前は、`invalid_manifest` の誤りにする。

カラーグリフの層の字形の名前 `<name>.layer<n>` も、63 文字に収まらなければならない。
収まらなければ、`invalid_manifest` の誤りにする。
たとえば、`.layer9` は 7 文字、`.layer10` は 8 文字なので、層が 10 個までなら 56 文字の名前が、11 個なら 55 文字の名前が収まる。

### 字形の並び

出力の字形番号 0 は `.notdef` である。
マニフェストに `.notdef` の字形があれば、それを字形番号 0 にする。
`.notdef` の字形が `codepoint` を持てば、`invalid_manifest` の誤りにする。
`.notdef` のほかの字形は、マニフェストの順に字形番号 1 から並べる。
カラーグリフの層の字形は、それらの後に並べる。
層の字形は、元の字形のマニフェストの順に並べ、同じ元の字形の層は層の番号の順に並べる。
層の字形の送り幅は、元の字形の送り幅と同じである。
層の字形も、ほかの字形と同じく `hmtx`、`vmtx`、`hhea`、`vhea`、`head` の値に数える。

マニフェストに `.notdef` が無ければ、次の式で枠の形の `.notdef` を作る。
丸めは、0.5 を 0 から遠い方へ丸める。

- 送り幅は `round(units_per_em / 2)` である。
- 枠の太さ `t` は `max(1, round(units_per_em / 20))` である。
- 外側の輪郭は、`(t, descender)` から `(送り幅 - t, ascender)` までの長方形である。
- 内側の輪郭は、外側の長方形を四辺とも `t` だけ内に寄せた長方形で、外側と逆向きに描く。
- 外側の長方形の幅か高さが `2t` 以下なら、内側の輪郭を作らない。

### SVG の読み方

SVG のファイルは、後の三つの表の範囲で読む。
受ける表と読まない表のどちらにも無い要素と属性は、誤りにする。
誤りの文言には、ファイルのパスと、要素の名前か属性の名前を示す。
黙って落とすと、描いた字形と違うフォントができるからである。

受ける要素は次のとおりである。
どの要素にも、後の「受ける共通の属性」を書ける。
ただし、ルートの `svg` には `transform` を書けない。

| 要素 | 受ける属性 | 扱い |
| --- | --- | --- |
| ルートの `svg` | `viewBox` (必須) | `viewBox` の幅と高さは正である |
| `g` | | 子を描く |
| `defs` | | 子は、参照されたときだけ描く |
| `use` | `href`、`xlink:href`、`x`、`y` | `href` か `xlink:href` で同じ文書の要素を指し、`x` と `y` だけ動かして描く |
| `path` | `d` | |
| `rect` | `x`、`y`、`width`、`height`、`rx`、`ry` | |
| `circle` | `cx`、`cy`、`r` | |
| `ellipse` | `cx`、`cy`、`rx`、`ry` | |
| `polygon` | `points` | |
| `polyline` | `points` | 閉じた図形として塗る |
| `linearGradient` | `x1`、`y1`、`x2`、`y2`、`gradientUnits`、`gradientTransform`、`spreadMethod` | 後の「色の勾配」のとおりに読む |
| `radialGradient` | `cx`、`cy`、`r`、`fx`、`fy`、`gradientUnits`、`gradientTransform`、`spreadMethod` | 後の「色の勾配」のとおりに読む |
| `stop` | `offset`、`stop-color`、`stop-opacity` | 後の「色の勾配」のとおりに読む |

`xlink:href` は `use` でだけ受ける。
色の勾配の `href` と `xlink:href` (ほかの勾配の属性と `stop` を受け継ぐ指定) は、`svg_unsupported` の誤りにする。

受ける共通の属性は次のとおりである。
`style` の属性の宣言も、同じ名前の属性として読む。
属性は SVG 1.1 の継承の規則で子に伝える。

| 属性 | 受ける値 |
| --- | --- |
| `transform` | SVG 1.1 の変換の列 |
| `fill` | 後の「`fill` の値」の値 |
| `fill-opacity` | 0 以上 1 以下の数 |
| `fill-rule` | `nonzero` だけ |
| `stroke` | `none` だけ。線は、描く道具で輪郭に直してから渡す |
| `opacity` | `1` だけ |
| `display` | `inline` と `none`。`none` の要素は、中身を含めて読まない |
| `style` | この表の属性と、`stop` の `stop-color` と `stop-opacity` の宣言 |

読まない要素と属性は次のとおりである。
これらは、誤りにせず、字形にも影響させない。

| 要素か属性 | 範囲 |
| --- | --- |
| `id` | どの要素でも。`use` と `url(#id)` の参照の先としてだけ使う |
| `class`、`version`、`xml:space` | どの要素でも |
| `xmlns` と `xmlns:` で始まる属性 | どの要素でも |
| `data-` で始まる属性 | どの要素でも |
| `x`、`y`、`width`、`height`、`preserveAspectRatio` | ルートの `svg` だけ。座標の換算は `viewBox` だけを使い、`preserveAspectRatio` を見ない |
| `stroke-` で始まる属性 | `stroke` が `none` か、書かれていないとき |
| 名前空間が SVG でも XLink でもない要素と属性 | Inkscape や Sodipodi などの要素と属性。要素は中身を含めて読まない |
| `title`、`desc`、`metadata` | 中身を含めて読まない |

ほかの要素と属性は、`svg_unsupported` の誤りにする。
`use` のほかの要素の `xlink:href` と、`use` の `xlink:` で始まるほかの属性も誤りである。
`style` の要素、入れ子の `svg`、`a` も誤りである。
`text`、`image`、`clipPath`、`mask`、`pattern`、`filter`、`line`、`symbol`、`switch`、`foreignObject` も、表に無いので誤りである。
表にある属性でも、受ける値の外の値は誤りにする。

### `fill` の値

`fill` は、次の値を受ける。
`fill` を書かない図形は、SVG 1.1 の初期値の黒で塗る。

- `none`: その図形を落とす。
  カラーグリフの層も作らない。
- `#rgb` と `#rrggbb`。
- `rgb()` の整数か百分率の形。
- SVG 1.1 の色の名前。
- `currentColor`。
- `url(#id)`: 同じ文書の `linearGradient` か `radialGradient` を指す。

`stop-color` は、`none` と `url(#id)` を除いた同じ値を受ける。
`fill-opacity` と `stop-opacity` は、0 以上 1 以下の数を受ける。

### 落とす図形と図形の無い SVG

次の図形は落とし、輪郭にも層にも加えない。

- `fill="none"` の図形。
- 退化した図形。
  入力の形で決め、次のものをいう。
  - `width` か `height` が 0 の `rect`。
  - `r` が 0 の `circle`。
  - `rx` か `ry` が 0 の `ellipse`。
  - すべての区間の点が一本の直線の上にある `path`、`polygon`、`polyline`。
- 後の「色の勾配」で、`stop` を持たない勾配で塗る図形。

退化した図形のほかで、すべての輪郭の符号つき面積の和が 0 の図形は、`svg_unsupported` の誤りにする。
前の「単色の輪郭のまとめ方」で、向きを決められないからである。

描く図形が一つも無い SVG を受ける。
図形の要素が無いときと、すべての図形を落としたときがこれに当たる。
その字形の輪郭は空で、左のサイドベアリングは 0、上のサイドベアリングは 0 である。
空白の文字の字形を、この形で作る。

### sofel-svg に足す関数

SVG は sofel-svg で読む。
今の sofel-svg は、一般の SVG のファイルを読めず、`ellipse`、`polygon`、`polyline` と `rect` の `rx`、`ry` も読まない。
また、座標を `f32` で持つ。
そのため、この ADR の実装の前に、次の公開の関数を sofel-svg に足す。
その関数は sofel の ADR で決め、ktav はその関数を含む sofel のタグに上げてから実装する。

- `glyph<番号>` の要素を求めずに、ルートの `svg` から文書を読む。
- 図形ごとに、変換を適用した後の区間 (直線、二次、三次の曲線) を、文書の座標の `f64` で返す。
  丸めない。
- 図形ごとに、塗り (単色、`currentColor`、線形の勾配、円形の勾配) と `fill-opacity` を返す。
- 範囲の外の要素や属性の値を、その名前とともに誤りとして返す。

### 座標の換算

SVG の `viewBox` の `(minX, minY, width, height)` を、次の式でフォントの単位に換算する。
`s = (ascender - descender) / height` とする。
SVG の点 `(x, y)` は、フォントの点 `((x - minX) × s, descender + (minY + height - y) × s)` になる。
つまり、`viewBox` の下端が `descender` に、上端が `ascender` に、左端が送り幅の始まりに合う。
`advance` を省いた字形の送り幅は、`width × s` を整数に丸めた値である。
丸めは、0.5 を 0 から遠い方へ丸める。

換算した点は、丸めずに CFF の 16.16 の固定小数点で書く。
二次の曲線は、同じ曲線の三次の曲線に直す (ktav の `two_thirds` と同じ式)。
次のどちらかに当たれば、`coordinate_out_of_range` の誤りにする。

- 換算した点の座標が、-32768 以上 32767 以下に収まらない。
- 字形の中で隣り合う二つの点の座標の差 `d` が、`-32768 ≤ d < 32768` に収まらない。
  字形の最初の点では、原点との差を見る。
  charstring は点を前の点との差で書き、その差を 16.16 の `i32` で表すからである。

### 外接の箱とサイドベアリング

字形の外接の箱は、合成フォントの `cff_glyph` と同じく、三次の曲線の極値を含めて求め、最小を切り下げ、最大を切り上げた整数にする。
サイドベアリングと、`hhea` と `vhea` の最小と最大の値は、この丸めた箱から求める。
`head` の外接の箱は、輪郭を持つ字形の丸めた箱を合わせたものである。
これらの値のどれかが `int16` に収まらなければ、`coordinate_out_of_range` の誤りにする。
たとえば、右のサイドベアリング `advance - xMax` は、`advance` が 32767 で `xMax` が -2 なら 32769 になり、収まらない。

### 単色の輪郭のまとめ方

単色の字形と、カラーグリフの元の字形には、すべての図形の輪郭を一つにまとめた輪郭を書く。
CFF の輪郭は nonzero の規則で塗るので、向きの逆な図形をそのまま重ねると、重なった所が抜ける。
そのため、まとめる前に、図形ごとに、その図形のすべての輪郭の符号つき面積の和を求める。
和が負の図形は、その図形のすべての輪郭の向きを逆にする。
こうして、どの図形も正の巻き数で塗られるので、まとめた輪郭は図形の和集合を覆う。

### 出力の形

出力は、CFF の輪郭を持つ OpenType のフォント `font.otf` である。
SVG の曲線は三次なので、CFF なら近似せずに書ける。
TrueType の輪郭で書くには三次の曲線を二次で近似する処理が要り、それは ktav にも sofel にも無いからである。

フォントは、次の表を持つ。

| 表 | 中身 |
| --- | --- |
| `head` | `unitsPerEm`、`fontRevision`、前の「外接の箱とサイドベアリング」の箱。ほかの値は合成フォントと同じで、`flags` は 1、`lowestRecPPEM` は 8、`fontDirectionHint` は 2、`indexToLocFormat` は 0、作成と更新の日時は定数 `2_084_000_000` である |
| `hhea` | 後の「hhea の値」の表のとおり |
| `maxp` | 版 0.5 と字形の数 |
| `OS/2` | 後の「OS/2 の値」の表のとおり |
| `name` | 名前 ID 0 (あれば)、1、2 (`Regular`)、3 (`<version>;<PostScript 名>`)、4、5、6、13 (あれば)、14 (あれば) |
| `post` | 後の「post の値」の表のとおり |
| `cmap` | 後の「cmap」のとおり |
| `hmtx` | 字形ごとの送り幅と左のサイドベアリング |
| `vhea` | 後の「vhea の値」の表のとおり |
| `vmtx` | 縦の送りは `ascender - descender`。上のサイドベアリングは `ascender` から丸めた箱の上端を引いた値 |
| `VORG` | 既定の縦の原点は `ascender` |
| `CFF ` | CID-keyed の CFF |
| `GSUB` | `[[ligature]]` か `[[alternate]]` ([ADR 0046](0046-add-glyph-variants.md)) があるときだけ |
| `COLR` と `CPAL` | カラーグリフがあるときだけ。`COLR` を書くときは、必ず `CPAL` も書く |

輪郭を持たない字形の左と上のサイドベアリングは 0 で、`hhea` と `vhea` の最小と最大の値には加えない。
輪郭を持つ字形が無ければ、それらの最小と最大の値は 0 にし、`head` の外接の箱と CFF の `FontBBox` も四つとも 0 にする。

PostScript 名は、合成フォントと同じ `postscript_name` の規則でファミリー名から作る。

### hhea の値

| 欄 | 値 |
| --- | --- |
| `majorVersion` と `minorVersion` | 1 と 0 |
| `ascender` | `ascender` |
| `descender` | `descender` |
| `lineGap` | 0 |
| `advanceWidthMax` | 送り幅の最大 |
| `minLeftSideBearing` | 輪郭を持つ字形の左のサイドベアリングの最小 |
| `minRightSideBearing` | 輪郭を持つ字形の `advance - xMax` の最小 |
| `xMaxExtent` | 輪郭を持つ字形の `xMax` の最大 |
| `caretSlopeRise` と `caretSlopeRun` | 1 と 0 |
| `caretOffset` | 0 |
| 予約の四つの欄 | 0 |
| `metricDataFormat` | 0 |
| `numberOfHMetrics` | 字形の数 |

`numberOfHMetrics` は、`.notdef` が必ずあるので 1 以上である。
そのため、sofel の `ZeroLongMetrics` の指摘は起きない。

### vhea の値

| 欄 | 値 |
| --- | --- |
| 版 | 1.1 (`0x00011000`) |
| `vertTypoAscender` | `units_per_em` を 2 で割って切り捨てた値 (合成フォントと同じ) |
| `vertTypoDescender` | `vertTypoAscender` の符号を変えた値 |
| `vertTypoLineGap` | 0 |
| `advanceHeightMax` | `ascender - descender` |
| `minTopSideBearing` | 輪郭を持つ字形の上のサイドベアリングの最小 |
| `minBottomSideBearing` | 輪郭を持つ字形の `(ascender - descender) - (ascender - yMin)` の最小 |
| `yMaxExtent` | 輪郭を持つ字形の `ascender - yMin` の最大 |
| `caretSlopeRise` と `caretSlopeRun` | 0 と 1 |
| `caretOffset` | 0 |
| 予約の四つの欄 | 0 |
| `metricDataFormat` | 0 |
| `numOfLongVerMetrics` | 字形の数 |

### post の値

| 欄 | 値 |
| --- | --- |
| 版 | 3.0 (`0x00030000`) |
| `italicAngle` | 0 |
| `underlinePosition` | `-round(units_per_em × 0.075)` |
| `underlineThickness` | `round(units_per_em × 0.05)` |
| `isFixedPitch` | 0 |
| `minMemType42`、`maxMemType42`、`minMemType1`、`maxMemType1` | 0 |

### OS/2 の値

`OS/2` は版 4 で、長さは 96 バイトである。
各欄の値は次のとおりである。
倍率を掛ける値は、送り幅と同じく、0.5 を 0 から遠い方へ丸める。

| 欄 | 値 | sofel の検証 |
| --- | --- | --- |
| `version` | 4 | 長さが 96 バイトなので、長さの指摘は起きない |
| `xAvgCharWidth` | 送り幅が 0 でない字形の送り幅の平均を丸めた値。そのような字形が無ければ 0 | 見ない |
| `usWeightClass` | 400 | 1 から 1000 の内なので、指摘は起きない |
| `usWidthClass` | 5 | 見ない |
| `fsType` | 0 | 見ない |
| `ySubscriptXSize` と `ySuperscriptXSize` | `units_per_em` の 0.65 倍 | 見ない |
| `ySubscriptYSize` と `ySuperscriptYSize` | `units_per_em` の 0.6 倍 | 見ない |
| `ySubscriptXOffset` と `ySuperscriptXOffset` | 0 | 見ない |
| `ySubscriptYOffset` | `units_per_em` の 0.075 倍 | 見ない |
| `ySuperscriptYOffset` | `units_per_em` の 0.35 倍 | 見ない |
| `yStrikeoutSize` | `units_per_em` の 0.05 倍 | 見ない |
| `yStrikeoutPosition` | `units_per_em` の 0.22 倍 | 見ない |
| `sFamilyClass` | 0 | 見ない |
| `panose` | 10 バイトとも 0 | 見ない |
| `ulUnicodeRange1` から `ulUnicodeRange4` | cmap の符号位置が属する範囲のビット | 見ない |
| `achVendID` | 四つの空白 | 見ない |
| `fsSelection` | `USE_TYPO_METRICS` と `REGULAR` (0x00C0) | `ITALIC` も `BOLD` も持たないので、指摘は起きない |
| `usFirstCharIndex` | cmap の最小の符号位置。U+FFFF を超えれば 0xFFFF。cmap が空なら 0xFFFF | 次の欄と合わせて、`usLastCharIndex` 以下なので指摘は起きない |
| `usLastCharIndex` | cmap の最大の符号位置。U+FFFF を超えれば 0xFFFF。cmap が空なら 0xFFFF | 前の欄を見よ |
| `sTypoAscender` | `ascender` | 見ない |
| `sTypoDescender` | `descender` | 見ない |
| `sTypoLineGap` | 0 | 見ない |
| `usWinAscent` | `ascender` | 見ない |
| `usWinDescent` | `-descender` | 見ない |
| `ulCodePageRange1` と `ulCodePageRange2` | 0 | 見ない |
| `sxHeight` と `sCapHeight` | 0 | 見ない |
| `usDefaultChar` | 0 | 見ない |
| `usBreakChar` | 0x0020 | 見ない |
| `usMaxContext` | 合字の `components` の最大の長さ。合字が無く `[[alternate]]` があれば 1。GSUB が無ければ 0 | 見ない |

### cmap

cmap は、次の三つの部分表を持つ。

- プラットフォーム 3、エンコーディング 1 の format 4: 基本多言語面 (U+0000 から U+FFFF) の対応。
- プラットフォーム 3、エンコーディング 10 の format 12: すべての対応。
- プラットフォーム 0、エンコーディング 5 の format 14: 異体字シーケンスがあるときだけ ([ADR 0046](0046-add-glyph-variants.md))。

format 4 は、符号位置の連続する並びごとに、字形番号との差が一定なら `idDelta` の区間に、そうでなければ `glyphIdArray` の区間に書く。
format 4 の長さは 65535 バイトまでなので、収まらなければ、基本多言語面の符号位置を小さい順に、収まる限り載せる。
載らない文字も、format 12 には載る。

format 14 は、この ADR で足す一般の書き手で書く。
その書き手は、どの異体字セレクタの記録も、既定の対応 (Default UVS) と既定でない対応 (Non-Default UVS) の両方も書く。
合成フォントの `cmap` も、U+FE0F だけを書く今の書き手をやめ、この書き手を使う。
合成フォントの cmap は format 4 を足さず、今の format 12 と format 14 のままにする。

### 合字

`[[ligature]]` は、GSUB の合字の置換 (lookup type 4) にする。
`feature` ごとに一つの lookup を作り、その機能を、用字系 `DFLT` と `latn` の既定の言語に登録する。
lookup は、`rlig`、`liga`、`dlig` の順に並べる。
一つの lookup の中では、先頭の字形が同じ合字を、`components` の長い順に並べる。
長さが同じものは、マニフェストの順に並べる。
OpenType の合字の置換は、並びの最初に一致したものを使うので、`k a` より `k y a` を先に試すためである。

`components` が同じ合字が二つあれば、`feature` が同じでも違っても、`duplicate_ligature` の誤りにする。
`feature` が違うと、どちらが効くかが組版の側で有効にした機能で変わり、マニフェストからは分からないからである。
`components` と `glyph` は、マニフェストの字形の名前を指す。
無い名前を指せば、`unknown_glyph` の誤りにする。

### GSUB の書き出し

GSUB は、合成フォントと同じ `write_layout` (`src/compose_layout.rs` 2625 行目) で書く。
`write_layout` は、すべての lookup を拡張の lookup にして、16 ビットのオフセットのあふれを避ける。
それでも収まらず `write_layout` が誤りを返せば、`layout_overflow` の誤りにする。
[ADR 0046](0046-add-glyph-variants.md) と [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の GSUB も、この書き出しと誤りに従う。

### カラーグリフ

図形の実効の不透明度は、`fill-opacity` に、一つの色に縮めた勾配 (後の「色の勾配」の `stop` が 1 個の場合など) ではその `stop-opacity` を掛けた値である。
一つの SVG の塗りが、すべて同じ単色か、すべて `currentColor` で、実効の不透明度がすべて 1 なら、その字形は単色である。
単色の字形は、前の「単色の輪郭のまとめ方」で一つの輪郭にまとめ、色を持たない。
文字の色は、組版の側で決めるからである。

それ以外の字形は、`monochrome = true` でなければ、カラーグリフにする。
一つの単色でも、実効の不透明度が 1 より小さい図形を持つ字形は、カラーグリフである。
カラーグリフは、`COLR` の版 1 で書く。

- 元の字形には、前の「単色の輪郭のまとめ方」でまとめた輪郭を書く。
  カラーグリフを描けない環境で使う。
- 図形ごとに、層の字形を一つ作る。
  層の字形は cmap に載せない。
  名前は `<元の字形の名前>.layer<番号>` で、番号は 0 から文書の順に付ける。
  この名前がマニフェストの字形の名前と重なれば、`duplicate_glyph_name` の誤りにする。
- 元の字形の `BaseGlyphPaint` は `PaintColrLayers` で、層は文書の順に、下から上に重ねる。
- `PaintColrLayers` の `numLayers` は `u8` なので、一つの字形の層は 255 個までである。
  図形が 255 個を超えるカラーグリフは、`too_many_layers` の誤りにする。
- 層ごとに、`PaintGlyph` で層の字形を指し、その塗りを次のとおりにする。
  - 単色は `PaintSolid` にする。
    色は `CPAL` のパレット 0 に入れ、`fill-opacity` は `PaintSolid` の `alpha` にする。
  - `currentColor` は、パレットの番号 `0xFFFF` の `PaintSolid` にする。
  - 線形の勾配は `PaintLinearGradient`、円形の勾配は `PaintRadialGradient` にする。
    `spreadMethod` の `pad`、`reflect`、`repeat` は、同じ名前の `extend` にする。

### 色の勾配

勾配の座標は、次のとおりに書く。

- 勾配の座標からフォントの単位への写像 `M` は、`gradientUnits` (`objectBoundingBox` なら図形の外接の箱への写像)、`gradientTransform`、図形の `transform`、座標の換算を合わせたものである。
- 線形の勾配の `p0` と `p1` は、`(x1, y1)` と `(x2, y2)` を `M` で写した点である。
  `p2` は、勾配の座標で `(x1, y1)` から、`(x2, y2) - (x1, y1)` に直交する向きに、同じ長さだけ動かした点を `M` で写した点である。
  そのため、線形の勾配は `PaintTransform` を使わない。
- 円形の勾配の円 0 は、中心 `(fx, fy)` と半径 0 で、円 1 は、中心 `(cx, cy)` と半径 `r` である。
- `M` の線形の部分が相似 (縦と横で等しい拡大と、回転か鏡映) なら、円形の勾配の中心を `M` で写し、半径に `M` の倍率を掛けて書く。
- `M` の線形の部分が相似でないか、`objectBoundingBox` の箱が正方形でなければ、円形の勾配を `PaintTransform` で包む。
  このとき、`M` の線形の部分の行列式の絶対値の平方根を `k` とし、円は勾配の座標を `k` 倍して書く。
  `PaintTransform` には、`M` の線形の部分を `k` で割った行列と、`M` の平行移動を書く。
- `COLR` の勾配の点は `int16`、円形の勾配の半径は `uint16` なので、送り幅と同じく、0.5 を 0 から遠い方へ丸める。
  点が -32768 以上 32767 以下に、半径が 0 以上 65535 以下に収まらなければ、`coordinate_out_of_range` の誤りにする。
- `PaintTransform` の値は 16.16 の固定小数点で書く。
  収まらなければ、`coordinate_out_of_range` の誤りにする。

勾配の個々の場合は、次のとおりに扱う。

| 場合 | 扱い |
| --- | --- |
| `M` の線形の部分が特異 (行列式が 0)。`objectBoundingBox` の箱の幅か高さが 0 の場合を含む | `svg_unsupported` |
| 属性を省く | SVG 1.1 の既定の値を使う。線形は `x1` 0%、`y1` 0%、`x2` 100%、`y2` 0%。円形は `cx`、`cy`、`r` が 50% で、`fx` と `fy` は `cx` と `cy` |
| 百分率の値 | SVG 1.1 の規則で受ける |
| `stop` が 0 個 | その勾配で塗る図形を落とす (`fill="none"` と同じ) |
| `stop` が 1 個 | その `stop` の色と不透明度の単色で塗る |
| 線形の勾配で `(x1, y1)` と `(x2, y2)` が同じ点か、円形の勾配で `r` が 0 | SVG 1.1 のとおり、最後の `stop` の色と不透明度の単色で塗る |
| `offset` | SVG 1.1 のとおり、0 から 1 の範囲に収め、前の `stop` の `offset` より小さければ、前の `offset` と同じにする |
| 焦点 `(fx, fy)` が円 1 の外にある | SVG 1.1 のとおり、中心から焦点への線分と円 1 の交点に焦点を動かす |
| `fr` | SVG 1.1 に無いので `svg_unsupported` |
| `href` か `xlink:href` | `svg_unsupported` |

色は、次のとおりに `CPAL` に書く。

- 単色の `fill` と勾配の `stop-color` を、同じパレット 0 に入れる。
- `stop-opacity` は、その色の `CPAL` の `alpha` にする。
  `fill` の単色の `alpha` は 255 である。
- 勾配を塗る図形の `fill-opacity` は、各 `ColorStop` の `alpha` にする。
- `stop-color` の `currentColor` は、パレットの番号 `0xFFFF` の `ColorStop` にし、その `alpha` は `fill-opacity × stop-opacity` にする。
- 同じ色 (赤、緑、青、`alpha` が同じもの) は、一つにまとめる。
- `COLR` を書くときは、必ず `CPAL` を書く。
  OpenType の `COLR` の仕様は、`CPAL` の無い `COLR` を使わないと定めているからである。
- フォントのどのカラーグリフも、パレットの色を使わず `currentColor` だけを使うなら、`CPAL` は、不透明な黒 (赤 0、緑 0、青 0、`alpha` 255) の一色だけのパレットを一つ持つ。

### 書き出しと記録

出力先 `DIR` には、`font.otf` と `build.json` を置く。
`build.json` は、マニフェストの中身と、各 SVG のファイルの SHA-256 と、`font.otf` の SHA-256 を持つ。
書き出しは合成フォントの `publish` と同じく、一時ディレクトリに作ってから `NOREPLACE` で公開する。
出力先がすでにあれば、`destination_exists` の誤りを返す。

公開の前に、合成フォントの `validate_output` と同じく、出力を sofel で読み直して確かめる。
読み直した cmap、送り幅、字形の数、GSUB の合字がマニフェストと合わなければ、公開せずに誤りにする。

さらに、公開の前に、`font.otf` を `sofel_validate::validate` で検証する。
これは `ktav font validate` と同じ検証である ([ADR 0033](0033-inspect-validate-shape-and-render-font-files.md))。
指摘が一つでもあれば、重大度が `error` でも `warning` でも、公開せずに `invalid_output` の誤りにする。
誤りの文言には、指摘ごとのテーブル、種類、文を含める。
出力のすべての表は ktav が書くので、`warning` の指摘も ktav の書き方の誤りだからである。

ktav は、生成したフォントのライセンスを確かめない。
字形を描いたのは利用者で、ktav はその権利を知らないからである。
`license` と `license_url` は、利用者が書いたとおりに名前の表に書く。
生成したフォントを合成フォントの構成フォントに使うには、ほかのフォントと同じく `ktav import` で取り込み、ライセンスの文書を添える。

### 誤り

誤りのコードは次のとおりである。
どの誤りも、出力先に何も書かない。

| コード | 起きるとき |
| --- | --- |
| `invalid_manifest` | TOML として読めない。知らないキーがある。キーの値が表の範囲の外にある。必須のキーが無い。字形の名前か層の字形の名前が規則に合わない。`.notdef` が `codepoint` を持つ |
| `duplicate_glyph_name` | 字形の名前が重なる。層の字形の名前が重なる場合を含む |
| `duplicate_codepoint` | 二つの字形が同じ符号位置を持つ |
| `unknown_glyph` | 合字が、無い字形の名前を指す |
| `duplicate_ligature` | `components` が同じ合字が二つある |
| `svg_unreadable` | SVG のファイルを読めない。XML として読めない。`viewBox` が無いか、幅か高さが正でない |
| `svg_unsupported` | 範囲の外の要素や属性の値がある。勾配の写像が特異である。退化した図形のほかで、符号つき面積の和が 0 の図形がある。誤りの文言に、ファイルのパスと名前を含める |
| `coordinate_out_of_range` | 換算した点、隣り合う点の差、送り幅、外接の箱から求めた値、勾配の点と半径、`PaintTransform` の値が範囲に収まらない |
| `too_many_glyphs` | 層の字形を含めた字形の数が 65535 を超える |
| `too_many_layers` | 一つのカラーグリフの層が 255 個を超える |
| `layout_overflow` | GSUB が `write_layout` のオフセットと大きさの範囲に収まらない |
| `invalid_output` | 読み直した出力がマニフェストと合わない。`sofel_validate::validate` が指摘を一つでも返す |
| `destination_exists` | 出力先がすでにある |

`invalid_output` は、ktav の書き方の誤りでだけ起き、入力では起こせない。
`layout_overflow` は、65535 個までの字形の合字では起こしにくく、テストの入力が大きくなりすぎる。
そのため、この二つのテストは、確かめの関数と `write_layout` を、テストでだけ使う差し替えの口で、誤りを返す関数に差し替えて行う。

### 仕様書と README

仕様書に「SVG からフォントを作る」の節を足し、マニフェストのキー、SVG の範囲、座標の換算、出力の表、誤りのコードを書く。
README に、`ktav font build` の使い方を短く書く。

## 実装しないこと

- TrueType の輪郭での出力。
  三次の曲線を二次で近似する処理が要るからである。
- `fill-rule="evenodd"`、線、切り抜き、マスク、文字、画像、フィルターの変換。
  輪郭の論理演算や線の輪郭化が要るからである。
  描く道具で輪郭に直してから渡す。
- 勾配の受け継ぎ (`href`) と、SVG 2 の属性 (`fr` など)。
- 合字のほかの GSUB の置換 (文脈つきの置換など) と、GPOS のカーニング。
- `DFLT` と `latn` のほかの用字系への登録。
- 合成フォントの cmap への format 4 の追加。
- ヒンティング。
- 可変フォント。
- 太さや斜体の違うフェイスを一度に作ること。
  一つのマニフェストは一つのフェイスを作る。
- 生成したフォントのライセンスの確かめと、`ktav` の管理データへの自動の取り込み。
- WASI と、macOS と Linux のほかの OS での書き出し。
  合成フォントと同じく、`renameat` の `NOREPLACE` を使うからである。

## 不変条件

- I1: マニフェストの `codepoint` を持つ字形ごとに、出力の cmap の format 12 は、その符号位置をその字形の字形番号に対応させてほかの符号位置を持たず、format 4 の対応はすべて format 12 の対応と同じである。
- I2: 出力の字形番号 0 は `.notdef` で、マニフェストの `.notdef` でない字形は、マニフェストの順に字形番号 1 から並ぶ。
- I3: 単色の字形の輪郭の区間の制御点は、輪郭の向きを除いて、sofel-svg の返す区間の制御点 (二次の曲線は三次に直した後の点) を座標の換算の式で写した点と、1/65536 の差の内で一致する。
- I4: `advance` を持つ字形の送り幅は `advance` に等しく、持たない字形の送り幅は `viewBox` の幅に `s` を掛けて丸めた値に等しい。
- I5: 同じマニフェストと同じ SVG のファイルからは、同じバイト列の `font.otf` ができる。
- I6: 合字ごとに、出力の GSUB でその合字の `feature` だけを有効にして `components` の字形の並びに適用すると、`glyph` の字形になる。
- I7: 先頭が同じで、一方の `components` が他方の `components` の先頭の部分である二つの合字では、長い方が先に試される。
- I8: 塗りがすべて同じ単色か、すべて `currentColor` で、実効の不透明度がすべて 1 の字形と、`monochrome = true` の字形は、`COLR` に載らない。
- I9: カラーグリフの層は、文書の順に下から上に重なり、層の数は、落とさない図形の数に等しい。
- I10: 誤りのとき、出力先には何も作られない。
- I11: 範囲の外の要素や属性の値を持つ SVG は、`svg_unsupported` の誤りになり、黙って落とされない。
- I12: 公開した `font.otf` を `sofel_validate::validate` で検証すると、指摘は一つも無い。
- I13: どの図形も、図形の中の巻き数がすべて 0 以上か、すべて 0 以下であるとき、単色にまとめた輪郭を塗った範囲は、各図形を塗った範囲の和集合に等しい。
- I14: 合成フォントの cmap の書き手を一般の format 14 の書き手に替えても、合成フォントの出力のバイト列は変わらない。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `[[glyph]]` が一つも無い | `.notdef` だけのフォントができる | I2, I12 |
| マニフェストの `.notdef` も、ほかの字形もすべて輪郭が空 | `head` の外接の箱と CFF の `FontBBox` は四つとも 0 | I12 |
| `family` が 255 個の UTF-16 の符号単位 | 受ける | I12 |
| `family` が空か、256 個の UTF-16 の符号単位 | `invalid_manifest` | I10 |
| `copyright` が 8191 個の UTF-16 の符号単位 | 受ける | I12 |
| `copyright` が空か、8192 個の UTF-16 の符号単位 | `invalid_manifest` | I10 |
| 基本多言語面の 8200 個の符号位置を一つおきに持つ字形 | format 4 は小さい方から収まる分だけを、format 12 はすべてを持つ | I1, I12 |
| 二つのカラーグリフ `b` と `a` (マニフェストの順) | 層の字形は `b.layer0`、`b.layer1`、`a.layer0` の順で、送り幅は元の字形と同じ | I2, I9 |
| `units_per_em` が 1000 で、`.notdef` が無い | `.notdef` の送り幅は 500、外側は (50, -120) から (450, 880)、内側は (100, -70) から (400, 830) | I2, I12 |
| `units_per_em` が 16 で、`.notdef` が無い | `t` は 1、外側は (1, -2) から (7, 14)、内側は (2, -1) から (6, 13) | I2, I12 |
| `units_per_em` が 1000、`ascender` が 60、`descender` が 0 で、`.notdef` が無い | 外側の高さ 60 が `2t` の 100 以下なので、内側の輪郭は無い | I2, I12 |
| 字形が一つで、`codepoint` を持つ | cmap は一つの対応を持つ | I1, I2 |
| `codepoint` を持たない字形だけ | cmap は空で、`usFirstCharIndex` と `usLastCharIndex` は 0xFFFF | I1, I12 |
| `codepoint` が U+FFFF と U+10000 の字形 | U+FFFF は format 4 と 12 に、U+10000 は format 12 だけに載る | I1, I12 |
| マニフェストの 3 番目に `.notdef` がある | `.notdef` が字形番号 0 で、ほかの字形は 1 から並ぶ | I2 |
| `.notdef` が `codepoint` を持つ | `invalid_manifest` | I10 |
| `codepoint` が U+10FFFF | 受ける | I1 |
| `codepoint` が U+110000 か U+D800 | `invalid_manifest` | I10 |
| `codepoint` が `U+041` (3 桁) | `invalid_manifest` | I10 |
| `codepoint` が `U+0000041` (7 桁) | `invalid_manifest` | I10 |
| 二つの字形が同じ `codepoint` | `duplicate_codepoint` | I10 |
| `units_per_em` が 16 | 受ける | I12 |
| `units_per_em` が 16384 | 受ける | I12 |
| `units_per_em` が 15 か 16385 | `invalid_manifest` | I10 |
| `version` が `32767.0` | 受ける | I12 |
| `version` が `32768.0` か `1.000000` | `invalid_manifest` | I10 |
| `ascender` が 2000 で、`units_per_em` が 1000 で、`descender` が無い | 既定の `descender` が正なので `invalid_manifest` | I10 |
| 63 文字の字形の名前 | 受ける | I2 |
| 64 文字の字形の名前 | `invalid_manifest` | I10 |
| 数字で始まる字形の名前 | `invalid_manifest` | I10 |
| `-` を含む字形の名前 | `invalid_manifest` | I10 |
| 二つの字形が同じ名前 | `duplicate_glyph_name` | I10 |
| 56 文字の名前で、層が 10 個のカラーグリフ | 層の名前は最長 63 文字で、受ける | I9, I12 |
| 57 文字の名前のカラーグリフ | 層の名前 `<name>.layer0` が 64 文字なので `invalid_manifest` | I10 |
| 55 文字の名前で、層が 11 個のカラーグリフ | 層の名前 `<name>.layer10` は 63 文字で、受ける | I9, I12 |
| 56 文字の名前で、層が 11 個のカラーグリフ | 層の名前 `<name>.layer10` が 64 文字なので `invalid_manifest` | I10 |
| `advance` を省き、`viewBox` の幅が高さの半分 | 送り幅は `(ascender - descender)` の半分を丸めた値 | I4 |
| `advance` が 32767 | 受ける | I4, I12 |
| `advance` が 32768 | `invalid_manifest` | I10 |
| 換算した点の座標が -32768 と 32767 (別の字形) | 受ける | I3 |
| 換算した点の座標が 32768 | `coordinate_out_of_range` | I10 |
| 一つの字形で、隣り合う二つの点の x が 0 と 32767 (差が 32767) | 受ける | I3, I12 |
| 一つの字形で、隣り合う二つの点の x が -1 と 32767 (差が 32768) | `coordinate_out_of_range` | I10 |
| 外接の箱の `xMin` が 0.2 で `xMax` が 9.8 | 丸めた箱は 0 から 10 で、左のサイドベアリングは 0 | I4, I12 |
| `advance` が 32767 で、`xMax` が 0 | 右のサイドベアリングは 32767 で、受ける | I12 |
| `advance` が 32767 で、`xMax` が -2 | 右のサイドベアリングが 32769 なので `coordinate_out_of_range` | I10 |
| 同じ入力から二度作る | 二つの `font.otf` のバイト列が同じ | I5 |
| `viewBox` の幅が 0 | `svg_unreadable` | I10 |
| XML として読めない SVG | `svg_unreadable` | I10 |
| `fill-rule="evenodd"` の図形 | `svg_unsupported` | I10, I11 |
| `stroke="none"` で `stroke-width` を持つ図形 | 受ける | I3 |
| `stroke="#000"` の図形 | `svg_unsupported` | I11 |
| `style` の要素 | `svg_unsupported` | I11 |
| 入れ子の `svg` | `svg_unsupported` | I11 |
| `inkscape:label` の属性と `sodipodi:namedview` の要素 | 受ける | I3 |
| `path` の `xlink:title` | `svg_unsupported` | I11 |
| ルートの `width`、`height`、`preserveAspectRatio` | 受け、座標の換算は `viewBox` だけで決まる | I3 |
| `display="none"` の図形 | その図形を読まない | I3, I9 |
| `fill-opacity="1.5"` | `svg_unsupported` | I11 |
| 図形の要素が無い SVG | 空の輪郭で、左と上のサイドベアリングは 0 | I12 |
| すべての図形が `fill="none"` | 空の輪郭で、層も無い | I8, I12 |
| `width="0"` の `rect` と、色の違う図形が一つ | `rect` を落とし、単色の字形になる | I8, I9 |
| `rx="0"` の `ellipse` と、一直線に並ぶ点の `polygon` | どちらも落とす | I9 |
| 同じ正方形を逆向きに二度回る一つの `path` (符号つき面積の和が 0) | `svg_unsupported` | I11 |
| 逆向きの二つの図形が重なる単色の字形 | 重なった所も塗られる | I3, I13 |
| 合字の `components` が一つ | `invalid_manifest` | I10 |
| 合字が無い字形の名前を指す | `unknown_glyph` | I10 |
| 同じ `feature` で `components` が同じ二つの合字 | `duplicate_ligature` | I10 |
| `liga` と `dlig` で `components` が同じ二つの合字 | `duplicate_ligature` | I10 |
| `k y a` と `k y` の合字 | `k y a` が先に試される | I6, I7 |
| `liga` の合字と `dlig` の合字 | `liga` だけを有効にすると `dlig` の合字は働かない | I6 |
| 合字も `[[alternate]]` も無い | 出力に GSUB が無い | I12 |
| 二つの色の図形と `monochrome = true` | 単色の字形になる | I8 |
| 一つの単色で、`fill-opacity` が 0.5 の図形 | 層が一つのカラーグリフになる | I8, I9, I12 |
| 二つの色の図形 | 層が二つのカラーグリフになる | I9, I12 |
| `currentColor` だけのカラーグリフだけのフォント | `CPAL` は不透明な黒の一色のパレットを一つ持つ | I12 |
| `currentColor` の `stop` で、`stop-opacity` が 0.5、`fill-opacity` が 0.5 | `ColorStop` の `alpha` は 0.25 | I9, I12 |
| 縦と横の倍率が違う `gradientTransform` の円形の勾配 | `PaintTransform` で包む | I9, I12 |
| `gradientTransform="scale(0)"` | `svg_unsupported` | I11 |
| `xlink:href` で別の勾配を受け継ぐ勾配 | `svg_unsupported` | I11 |
| `fr` を持つ円形の勾配 | `svg_unsupported` | I11 |
| `stop` が 0 個の勾配で塗る図形 | その図形を落とす | I9 |
| `stop` が 1 個で `stop-opacity` が 1 の勾配だけで塗る字形 | その色の単色の字形になり、`COLR` に載らない | I8 |
| `stop` が 1 個で `stop-opacity` が 0.5 の勾配で塗る字形 | 実効の不透明度が 0.5 なので、`COLR` に載るカラーグリフになる | I8, I9, I12 |
| `offset` が 0.5、0.2 の順の `stop` | 二つ目の `offset` は 0.5 になる | I9, I12 |
| 焦点が円の外にある円形の勾配 | 焦点を円の上に動かす | I9, I12 |
| 255 個の図形のカラーグリフ | 受ける | I9, I12 |
| 256 個の図形のカラーグリフ | `too_many_layers` | I10 |
| 層を含めて字形の数が 65535 | 受ける | I2 |
| 層を含めて字形の数が 65536 | `too_many_glyphs` | I10 |
| `write_layout` を、誤りを返す関数に差し替える | `layout_overflow` | I10 |
| 確かめの関数を、指摘を返す関数に差し替える | `invalid_output` | I10 |
| 出力先がすでにある | `destination_exists` | I10 |
| 既存の合成フォントのテストの入力 | 書き手を替える前と同じバイト列 | I14 |

## 受けいれ条件

- A1: 不変条件 I1 から I14 のテストが通る。
- A2: 三つの字形 (`k`、`a`、音節の `ka`) と合字 `k a → ka` のマニフェストから作ったフォントで、`ktav font shape` に `ka` を渡すと、`ka` の字形が一つ返る。
- A3: A2 のフォントと A4 のフォントを `ktav font validate` で確かめると、`error` の指摘も `warning` の指摘も無い。
- A4: 二色の SVG から作ったカラーグリフを `ktav font render` で描くと、二つの色が SVG と同じ順に重なる。
  手で確かめる。

## テスト設計

テストは、テスト用の小さな SVG とマニフェストを `tests/fixtures/svg-fonts/` に置いて使う。

- I1, I2: 字形の数と符号位置の組を変えたマニフェストで作り、出力の cmap の format 4 と 12 と、字形の順を sofel で読んで比べる。
- I3: 直線、二次、三次の曲線、弧、`transform` の入れ子、`use` を含む SVG から作る。
  sofel-svg の返す区間の制御点を、二次の曲線は三次に直してから式で写し、sofel-outline で読んだ CFF の区間の制御点と比べる。
  逆向きにした輪郭は、向きを戻して比べる。
- I4: `advance` の有無で、`hmtx` の送り幅を比べる。
- I5: 同じ入力から二度作り、`font.otf` のバイト列を比べる。
- I6, I7: `ktav font shape` と同じ処理で、一つの機能だけを有効にして合字を適用し、結果の字形を比べる。
  `k y a`、`k y`、`k` の三つの長さを並べる。
- I8, I9: 単色、`currentColor`、二色、勾配、`fill-opacity` が 1 より小さい単色、退化した図形、`monochrome = true` の SVG から作り、`COLR` の有無と層の数と順を読む。
- I10: 誤りの表のコードごとに入力を作り、誤りのコードと、出力先が無いことを確かめる。
  `invalid_output` と `layout_overflow` は、この入力のテストから除く。
- I10 (`invalid_output` と `layout_overflow`): テストでだけ使う差し替えの口で、確かめの関数と `write_layout` を誤りを返す関数に差し替え、誤りのコードと、出力先が無いことを確かめる。
- I11: 範囲の外の要素と属性の値 (`text`、`clipPath`、`style` の要素、入れ子の `svg`、`a`、`fill-rule="evenodd"`、`stroke`、`opacity="0.5"`、勾配の `href`、`fr`) ごとに、`svg_unsupported` と、文言のパスと名前を確かめる。
- I12: I1 から I11 と I13 のテストで作ったすべてのフォント (誤りにならないもの) を `sofel_validate::validate` で検証し、指摘が無いことを確かめる。
  テストの関数を一つの補助にまとめ、作るたびに呼ぶ。
- I13: 向きの逆な図形の重なり、向きの同じ図形の重なり、穴を持つ図形を含む SVG から作る。
  まとめた輪郭と、各図形の輪郭を、1 em を 256 画素とする同じ大きさで、画素の中心を標本にした二値の塗りで描く。
  まとめた輪郭の塗りが、各図形の塗りの和集合と画素ごとに等しいことを確かめる。
- I14: 書き手を替える前に、既存の合成フォントのテスト (`tests/compose_emoji.rs` など) が作る出力の SHA-256 を記録する。
  替えた後の出力の SHA-256 と比べる。
- A2, A3: CLI のテストで `ktav font build`、`ktav font shape`、`ktav font validate` を続けて動かす。
- A4: 手で描き、出力の画像を目で確かめる。

テストの名前は `adr0045_i1_…` の形にする。

## トレードオフ

- 出力を CFF に限ると、TrueType の輪郭を求める環境では使えない。
  しかし、近似の誤差と、その許容の値を決める必要が無くなる。
- `evenodd` と線を拒むと、利用者は描く道具で輪郭に直す手間を負う。
  しかし、輪郭の論理演算を ktav に持たずに済み、描いた字形と出力の違いが生まれない。
- 図形ごとに輪郭の向きをそろえる方法では、自分と交わる図形で、図形の中の領域の巻き数の符号が混ざるものを直せない。
  そのような図形を単色にまとめると、ほかの図形と重なった所が抜けることがある。
  符号つき面積の和が 0 になる図形は向きを決められないので、退化した図形のほかは誤りにする。
  利用者は、そのような図形を描く道具で直してから渡す。
- カラーグリフの元の字形は、すべての図形の輪郭をまとめたものなので、白で塗った図形のような、下の図形を隠す図形は、カラーグリフを描けない環境では見えない。
- SVG の読み取りを sofel-svg に足すと、この ADR の実装は sofel の変更とその版を待つ。
  しかし、`SVG ` 表の読み取りと同じ解析器を使えるので、変換と色の勾配の解き方が二つに分かれない。
- 合字の用字系を `DFLT` と `latn` に限ると、ほかの用字系の文字の合字は、組版の側の用字系の判定によっては働かない。
  人工言語を ASCII で書く用途では足りる。
- 範囲の外の要素と属性を誤りにすると、描く道具が書き出す SVG を、利用者が手で直す手間が増えることがある。
  勾配の受け継ぎを拒むので、Inkscape のように勾配を受け継ぎで書き出す道具では、受け継ぎを解いてから渡す。
  しかし、描いた字形と違うフォントが黙ってできることを防げる。

## 参考文献

- OpenType 1.9.1, `CFF ` table: https://learn.microsoft.com/en-us/typography/opentype/spec/cff
- OpenType 1.9.1, `cmap` table: https://learn.microsoft.com/en-us/typography/opentype/spec/cmap
- OpenType 1.9.1, `COLR` table: https://learn.microsoft.com/en-us/typography/opentype/spec/colr
- OpenType 1.9.1, `CPAL` table: https://learn.microsoft.com/en-us/typography/opentype/spec/cpal
- OpenType 1.9.1, GSUB lookup type 4 (ligature substitution): https://learn.microsoft.com/en-us/typography/opentype/spec/gsub
- OpenType 1.9.1, `hhea`, `vhea`, `post` tables: https://learn.microsoft.com/en-us/typography/opentype/spec/hhea
- OpenType 1.9.1, `OS/2` table: https://learn.microsoft.com/en-us/typography/opentype/spec/os2
- Scalable Vector Graphics (SVG) 1.1 (Second Edition): https://www.w3.org/TR/SVG11/
- Scalable Vector Graphics (SVG) 1.1 (Second Edition), 13.2 Gradients: https://www.w3.org/TR/SVG11/pservers.html
- [ADR 0011](0011-compose-font-files.md)
- [ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md)
