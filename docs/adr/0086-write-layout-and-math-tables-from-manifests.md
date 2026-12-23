# ADR 0086: マニフェストからレイアウトの表と数式の表を書く

Status: accepted

## 文脈

`ktav font build` は、マニフェストの専用の表からだけ GSUB と GPOS を作る。
書ける機能は、合字の `liga`・`rlig`・`dlig`、異体字の `aalt`・`salt`・`ss01` から `ss20`・`cv01` から `cv99`、接続形の `calt`、カーニングの `kern` である ([仕様書「SVG からフォントを作る」](../specifications.md#svg-からフォントを作る))。
小型大文字、分数、数字の字形の切り替え、結合文字の位置合わせ、数式の組版に使う表は書けない。

一方、今後 ktav に同梱する Slop フォントは、OpenType の機能を広く持つ検査とベンチマークの入力として使う。
専用の表を機能ごとに足すと、機能の数だけマニフェストの形が増える。
OpenType のレイアウトは、置き換えと位置の規則を持つ lookup と、lookup をタグで束ねる feature の二層でできている。
この ADR は、その二層をマニフェストにそのまま書く形を決め、どの機能タグも同じ書き方で作れるようにする。

## 調査した事項

ktav はコミット [70584b8](https://github.com/tett23/ktav/tree/70584b8) を、sofel は ktav が依存するコミット [0eea5aa](https://github.com/tett23/sofel/tree/0eea5aab015ed6974aec20f01a591c868075f49c) を読んだ。

- 入力の `Feature` は `Rlig`、`Liga`、`Dlig` の三つだけである (`src/glyphs/manifest.rs` 97-101 行目)。
- `build` が書く GSUB と GPOS は、用字系 `DFLT` と `latn` の既定の言語にだけ機能を登録する (`src/glyphs.rs` 169 行目)。
- `build` は `GDEF`、`BASE`、`JSTF`、`MATH` を書かない (`src/glyphs.rs` 302-393 行目)。
- 合成フォントのための書き手は、GSUB の型 1、2、3、4、6、8 の内部の型を持つ (`src/compose_emoji.rs` の `Lookup`)。
- `name` は、名前 ID 0 から 6、13、14 だけを書く (`src/glyphs/tables.rs` 171-208 行目)。
- `OS/2` は、太さを 400、幅を 5 に固定し、`PANOSE`、`sxHeight`、`sCapHeight` を 0 のまま書く (`src/glyphs/tables.rs` 367-418 行目)。
- sofel の検証は、`GSUB`、`GPOS`、`GDEF`、`BASE`、`JSTF`、`MATH` を読む (`crates/sofel-read/src/validate.rs`)。

## 実装すること

### 決まりの全体

次の表をマニフェストに足す。
どれも省ける。
今までの表 (`[[ligature]]`、`[[alternate]]`、`[[kerning]]`、`[[contextual]]`) は、そのまま使える。

| 表 | 作るもの |
| --- | --- |
| `[font]` の新しいキー | `OS/2`、`post`、`head`、`hhea`、`name` の書体の情報 |
| `[groups]` | 字形の集合の名前 |
| `[[lookup]]` | GSUB と GPOS の lookup |
| `[[feature]]` | GSUB と GPOS の機能 |
| `[gdef]` | `GDEF` |
| `[[baseline]]` | `BASE` |
| `[[justification]]` | `JSTF` |
| `[math]` | `MATH` |

### 書体の情報

`[font]` に次のキーを足す。
省いたときは、今と同じ値を書く。

| キー | 既定 | 書く先 |
| --- | --- | --- |
| `style` | `"Regular"` | 名前 ID 2。名前 ID 4 は、`Regular` ならファミリー名、ほかは「ファミリー名 スタイル名」。名前 ID 6 は、`Regular` なら今と同じ値、ほかは「ファミリー名の PostScript 名-スタイル名」 |
| `typographic_family`、`typographic_style` | 無し | 名前 ID 16 と 17。片方だけなら誤り |
| `weight` | 400 | `usWeightClass`。1 から 1000 |
| `width` | 5 | `usWidthClass`。1 から 9 |
| `italic_angle` | 0 | `post` の `italicAngle` と、`hhea` のキャレットの傾き。-90 より大きく 90 より小さい数 |
| `fixed_pitch` | `false` | `post` の `isFixedPitch` |
| `panose` | 10 個の 0 | `panose`。0 から 255 の整数 10 個 |
| `x_height`、`cap_height` | 0 | `sxHeight`、`sCapHeight` |
| `underline_position`、`underline_thickness` | 今の式の値 | `post` |

`style` が `Bold`、`Italic`、`Bold Italic` のときだけ、`fsSelection` と `macStyle` の太字と斜体のビットを立てる。
`style` が `Regular` で `italic_angle` が 0 のときだけ、`fsSelection` の `REGULAR` を立てる。
ほかのスタイル名では、`REGULAR` も太字と斜体のビットも立てない。
`italic_angle` が 0 でなければ、どのスタイル名でも斜体のビットを立てる。

キャレットの傾きは、`italic_angle` が 0 なら `caretSlopeRise` を 1、`caretSlopeRun` を 0 にする。
0 でなければ、`caretSlopeRise` を `units_per_em`、`caretSlopeRun` を `round(-tan(italic_angle) × units_per_em)` にする。

名前 ID 6 のスタイル名からは空白を除く。
PostScript 名に使えない文字があるか、全体が 63 文字を超えるときは、今のファミリー名と同じくハッシュの名前にする。

### 字形の集合

`[groups]` は、集合の名前から字形の名前の列への対応である。
集合の名前は、字形の名前と同じ規則に従う。
字形の名前の列を書く所には、`"@名前"` で集合を書ける。
無い集合を指すと、`invalid_manifest` の誤りにする。
集合の中に別の集合を書けるが、循環は `invalid_manifest` の誤りにする。

```toml
[groups]
lower = ["a", "b", "c"]
letters = ["@lower", "A"]
```

### lookup

`[[lookup]]` は、`name`、`kind` と、`kind` ごとの規則を持つ。
`name` は一意で、字形の名前と同じ規則に従う。

| `kind` | 表と型 | 規則のキー |
| --- | --- | --- |
| `single` | GSUB 1 | `map = { a = "a.sc" }` |
| `multiple` | GSUB 2 | `map = { ffi = ["f", "f", "i"] }` |
| `alternate` | GSUB 3 | `map = { a = ["a.alt1", "a.alt2"] }` |
| `ligature` | GSUB 4 | `rules = [{ components = ["f", "i"], glyph = "f_i" }]` |
| `context` | GSUB 5 | `rules = [{ input = [[…]], apply = […] }]` |
| `chain` | GSUB 6 | `rules = [{ before = [[…]], input = [[…]], after = [[…]], apply = […] }]` |
| `reverse` | GSUB 8 | `rules = [{ before = [[…]], map = {…}, after = [[…]] }]` |
| `adjust` | GPOS 1 | `values = { a = { x = 0, y = 0, x_advance = 0, y_advance = 0 } }` |
| `pair` | GPOS 2 | `pairs = [{ left = […], right = […], first = {…}, second = {…} }]` |
| `cursive` | GPOS 3 | `anchors = { a = { entry = [x, y], exit = [x, y] } }` |
| `mark_to_base` | GPOS 4 | `marks` と `bases` |
| `mark_to_ligature` | GPOS 5 | `marks` と `ligatures` |
| `mark_to_mark` | GPOS 6 | `marks` と `bases` |
| `position_context` | GPOS 7 | `context` と同じ |
| `position_chain` | GPOS 8 | `chain` と同じ |

GSUB の型 7 と GPOS の型 9 は、ほかの lookup を 32 ビットのオフセットで包む形であり、書き手がすべての lookup に使う。

`before`、`input`、`after` は、位置ごとの字形の集合の列で、どれも読み順に書く。
`apply` は `{ at = 入力の位置, lookup = "lookup の名前" }` の列で、位置は 0 から数える。
`apply` が空の規則は、何も置き換えずに一致する。
`apply` が指す lookup は、同じ表 (GSUB か GPOS) のものである。
規則は書いた順に試し、最初に一致した規則だけを当てる。
`ligature` の規則も、同じ字形で始まるものどうしは書いた順に試す。
どの形の文脈も format 3 で書く。

`single` の `map` の値は、同じ数の字形を持つ二つの集合の対応でも書ける。
キーが `"@名前"` なら、値も `"@名前"` で、展開した順に対応させる。

`marks` は `{ gravecomb = { class = "top", anchor = [x, y] } }`、`bases` は `{ a = { top = [x, y] } }` の形である。
`ligatures` は、字形ごとに、部品の順の `{ top = [x, y] }` の列を持つ。

`pair` の `left` か `right` が二つ以上の字形を持つ組は format 2 (クラスの組) で、ほかの組は format 1 で書く。
format 1 の部分表を先に置くので、一字ずつの組がクラスの組より優先する。
集合が一部だけ重なるときは、クラスを細かく分けて書く。
二つのクラスの組が同じ字形の組を動かすときと、何も動かさない組は、`invalid_manifest` の誤りにする。

`ignore = ["bases", "ligatures", "marks"]`、`right_to_left = true`、`mark_class = "名前"`、`mark_set = "名前"` を、どの lookup にも書ける。
`mark_class` と `mark_set` は `[gdef]` の名前を指し、二つを同時には使えない。
無い名前を指すと、`invalid_manifest` の誤りにする。

### 機能

`[[feature]]` は、機能のタグと lookup の名前の列を結ぶ。

```toml
[[feature]]
tag = "smcp"
lookups = ["small_capitals"]
scripts = ["DFLT", "latn"]
languages = ["dflt"]
```

`scripts` の既定は `["DFLT", "latn"]`、`languages` の既定は `["dflt"]` である。
機能、用字系、言語、基準の線のタグは、1 文字から 4 文字の ASCII の印字文字で書く。
4 文字に足りないタグは、後ろを空白で埋めて書く (`TRK` は `TRK␣`)。
機能の登録の一覧に無いタグも受ける。
`dflt` は、用字系の既定の言語を表す。
`lookups` に GSUB と GPOS の lookup が混ざるときは、両方の表に同じタグの機能を書く。
既定でない言語のシステムには、その言語を挙げた機能に加えて、同じ用字系の `dflt` の機能もすべて登録する。
その言語が同じタグの機能を持つときは、その言語の機能だけを登録する。
OpenType では、既定でない言語のシステムは既定の言語の機能を受け継がないからである。
`required = true` の機能は、必須の機能 (`requiredFeatureIndex`) に登録する。
必須の機能が一つの言語に二つ以上あるときは、受け継いだものも数えて、`invalid_manifest` の誤りにする。

今までの表が作る機能は、`DFLT` と `latn` にだけ登録する。
`lookups` が空の機能は、`size` なら GPOS に、ほかは GSUB に書く。

機能のパラメータは、次のキーで書く。

| タグ | キー |
| --- | --- |
| `ss01` から `ss20` | `label` (設定の画面に出す名前) |
| `cv01` から `cv99` | `label`、`tooltip`、`sample`、`parameters` (選択肢の名前の列)、`characters` (符号位置の列) |
| `size` | `size = { design = 10, subfamily = 1, name = "Text", from = 8, to = 14 }` |

`size` の `design`、`from`、`to` の単位はポイントで、10 倍した値を書く。

lookup の順は、今までの表が作る lookup、`[[lookup]]` の順である。
今までの表と `[[feature]]` が同じタグを持つときは、一つの機能にまとめる。

### GDEF

`GDEF` は、`[[lookup]]`、`[[feature]]`、`[gdef]` のどれかがあるときに書く。
字形のクラスは次の順に決め、最初に当たったものにする。

1. `[gdef]` の `bases`、`ligatures`、`marks`、`components` に挙げた字形は、そのクラスにする。
2. `mark_to_*` の `marks` の字形は、結合文字にする。
3. `kind = "ligature"` の lookup の置き換え先の字形は、合字にする。`[[ligature]]` の置き換え先は含めない。
4. ほかの字形は、`.notdef` を除いて基底の字形にする。

`[gdef]` には、`mark_classes` (名前から字形の列)、`mark_sets` (名前から字形の列)、`carets` (合字の字形から x 座標の列)、`attach_points` (字形から点の番号の列) も書ける。
`mark_classes` と `mark_sets` に挙げても、字形のクラスは変わらない。
`carets` と `attach_points` は昇順で書く。

### BASE

`[[baseline]]` は、`axis` (`horizontal` か `vertical`)、`script`、`default` (基準の線のタグ)、`values` (タグから座標) を持つ。
任意の `min` と `max` は、行の最小と最大の座標である。

### JSTF

`[[justification]]` は、`script`、任意の `language`、`extenders` (伸ばす字形の列)、`priorities` を持つ。
`priorities` の要素は、`shrink_enable`、`shrink_disable`、`extend_enable`、`extend_disable` に lookup の名前の列を書く。
一つの用字系の `extenders` は、どの言語でも同じ列にする。
`JstfMax` は書かない。

### MATH

`[math]` は、`constants` に MATH の定数の名前と値を書く。
仕様の 56 個の定数のうち、書かないものは 0 にする。
ただし、知らない名前は `invalid_manifest` の誤りにする。

`[[math.glyph]]` は、`name` と、`italic_correction`、`accent`、`extended`、`kern`、`vertical`、`horizontal` を持つ。
`kern` は、四隅 (`top_right`、`top_left`、`bottom_right`、`bottom_left`) ごとの `{ heights = […], values = […] }` である。
`vertical` と `horizontal` は、`variants` (大きさの順の字形の列) と `assembly` (部品の列) を持つ。
部品は `{ glyph, start, end, extender }` で、長さは字形の箱から求める。
変化形の大きさも、字形の箱から求める。
`min_connector_overlap` は `[math]` に書く。
部品を組み立てた字形の斜体の補正は、0 を書く。

### 確かめと誤り

公開の前に、書いた表を sofel で読み直し、`sofel_validate::validate` の指摘が一つも無いことを確かめる。
誤りのコードは今あるものを使い、次の三つを足す。

| コード | 起きるとき |
| --- | --- |
| `unknown_lookup` | 機能、`apply`、`JSTF` の指定が無い lookup を指す |
| `duplicate_lookup` | 同じ名前の lookup が二つある |
| `duplicate_feature` | 同じ用字系と言語に、同じタグの `[[feature]]` が二つある |

`usMaxContext` は、`[[lookup]]` の規則も [ADR 0051](0051-count-lookahead-in-max-context.md) の数え方で数える。

## 実装しないこと

- 機能のタグの意味の確かめ。`smcp` に小型大文字でない字形を書いても誤りにしない。
- `JstfMax`、GDEF と GPOS の点の番号による位置合わせ、端末の解像度ごとの補正の表 (Device)。
- AAT (`morx`、`kerx` など)、Graphite、ヒントの命令、ビットマップの表。
- Adobe の feature ファイル (`.fea`) の読み込み。
- lookup の圧縮。どの部分表も共有しない。

## 不変条件

- `I1`: この ADR のどのキーも持たないマニフェストの出力は、この ADR の実装の前とバイト単位で等しい。
- `I2`: `[[lookup]]` の規則は、出力の表を読み直した規則と、字形と値が等しい。`context`、`chain`、`reverse`、`position_context`、`position_chain` では、規則の順序も等しい。
- `I3`: 用字系と言語の組ごとに登録される機能の集合は、「機能」の節の規則で求めた集合と等しい。
- `I4`: 出力に `sofel_validate::validate` の指摘は無い。
- `I5`: 誤りになるマニフェストでは、出力先に何も作らない。
- `I6`: 同じマニフェストと SVG からは、同じバイト列ができる。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 新しいキーの無い今の見本 | 前と同じバイト列 | `I1` |
| `[[lookup]]` が一つで、どの機能も指さない | lookup を書き、機能を書かない | `I2, I3` |
| `map` が空の `single` | `invalid_manifest` | `I5` |
| `apply` が入力の長さと同じ位置を指す | `invalid_manifest` | `I5` |
| 16 ビットのオフセットに収まらない数の組 | 部分表を分けて書く | `I2, I4` |
| 既定でない言語が既定の言語と同じタグを持つ | その言語の機能だけを登録する | `I3` |
| 循環する `[groups]` | `invalid_manifest` | `I5` |

## 受けいれ条件

- `A1`: `[[lookup]]` の 15 種類の `kind` のそれぞれで、`ktav font shape` の結果が、規則どおりの字形と位置になる。
- `A2`: `[gdef]`、`[[baseline]]`、`[[justification]]`、`[math]` を持つフォントを読み直した値が、マニフェストと等しい。
- `A3`: HarfBuzz の `hb-shape` の結果が、`A1` の見本で `ktav font shape` と等しい。手で確かめ、使った版を PR に書く。

## テスト設計

`I1` は、今の見本のマニフェストの出力の SHA-256 を、実装の前に採って比べる。
`I2` から `I6` と `A1`、`A2` は、`src/glyphs/` のテストで、小さい見本のマニフェストから作ったフォントを調べる。
テストの名前は `adr0086_i1_…` の形にする。
`A3` は、`hb-shape --font-file` で同じ文字列と機能を組んで比べる。

## トレードオフ

lookup と feature をそのまま書く形は、専用の表より長く、OpenType の知識が要る。
その代わり、新しい機能タグのたびに ktav を変えなくてよい。
Adobe の feature ファイルを読む形なら、今ある資産を使える。
しかし、別の言語の構文解析が要り、マニフェストと二つの場所に字形の名前が分かれるので、選ばなかった。

文脈の規則を format 3 だけで書くと、format 1 と 2 より表が大きくなる。
読む側の三つの format を一つのフォントで試すこともできない。
書き手が一つで済むことを優先した。

## 参考文献

- Microsoft, OpenType Specification 1.9.1: [GSUB](https://learn.microsoft.com/en-us/typography/opentype/spec/gsub)、[GPOS](https://learn.microsoft.com/en-us/typography/opentype/spec/gpos)、[GDEF](https://learn.microsoft.com/en-us/typography/opentype/spec/gdef)、[BASE](https://learn.microsoft.com/en-us/typography/opentype/spec/base)、[JSTF](https://learn.microsoft.com/en-us/typography/opentype/spec/jstf)、[MATH](https://learn.microsoft.com/en-us/typography/opentype/spec/math)、[OS/2](https://learn.microsoft.com/en-us/typography/opentype/spec/os2)、[登録済みの機能](https://learn.microsoft.com/en-us/typography/opentype/spec/featurelist)
