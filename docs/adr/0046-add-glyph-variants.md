# ADR 0046: 異体字を足す

Status: accepted-pending

## 文脈

外字や人名の漢字では、同じ文字の別の字形 (異体字) を選んで組みたいことがある。
人工言語やアイコンのフォントでも、一つの文字に複数の字形を持たせたいことがある。
OpenType には、異体字を選ぶ仕組みが二つある。

- 異体字シーケンス: 基底の文字の後に異体字セレクタ (VS) を置き、cmap の format 14 で字形を選ぶ。
  文字の並びに字形の選択が残るので、テキストを写しても異体字が保たれる。
  漢字では Adobe-Japan1 などの IVS が使われている。
- GSUB の字形の切り替え: 組版の側で機能 (`salt`、`ss01` など) を有効にして字形を選ぶ。
  文字の並びは変わらない。
  OpenType の機能の登録簿は、`aalt` を、利用者に字形の候補を示すための機能と定めている。

この ADR は、[ADR 0045](0045-build-fonts-from-svg.md) のマニフェストと、[ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集のマニフェストに、この二つの異体字を書く決まりを決める。

## 調査した事項

ktav のコードは、コミット [0bb9684](https://github.com/tett23/ktav/tree/0bb968492db5d19130f06debc5c4c7433a6145e9) で読んだ。

- 合成フォントの `cmap` (`src/compose_ttf.rs` 2107 行目) は、`VariationRecord` の列を受け、format 14 を書く。
  ただし、その format 14 は異体字セレクタ U+FE0F の記録だけを書く (2135 行目の注釈、2183 行目)。
  `VariationRecord` は、文字と、既定でない記録の字形番号の組で、異体字セレクタを持たない (219 行目)。
- InDesign 2027 の字形パネルの「選択された文字の異体字」は、`aalt` の候補を示す。
  2026-12-09 に、League Spartan Bold 2.220 から GSUB、GPOS、GDEF を除き、次の二つのフォントを fontTools で作って確かめた。
  - `aalt` だけを持ち、`a` の候補を `g` とするフォントでは、`a` を選ぶと、パネルに `a` と `g` が出た。
  - `ss01` だけを持ち、`a` を `g` に置き換えるフォントでも、パネルに `a` と `g` が出た。
  - 比べるために選んだ Arial Black では、パネルに `a` だけが出た。
  そのため、InDesign の字形パネルは、`aalt` のほかに `ss01` の単一の置換も候補として示す。
- 合成フォントの GSUB は、`src/compose_layout/gsub.rs` の `synthesize` (92 行目) が組み立て ([ADR 0036](0036-unify-composite-gsub-construction.md))、`src/compose_layout.rs` の `write_layout` (2625 行目) で書く (`gsub.rs` 592 行目)。

## 実装すること

### 異体字シーケンス

マニフェストの `[[variation_sequence]]` は、cmap の format 14 の一つの対応を足す。
format 14 は、[ADR 0045](0045-build-fonts-from-svg.md) の「cmap」の節が決める一般の書き手で書く。

```toml
[[variation_sequence]]
base = "U+845B"
selector = "U+E0100"
glyph = "kuzu.var1"
```

| キー | 必須 | 意味 |
| --- | --- | --- |
| `base` | 必須 | 基底の文字の符号位置。`U+` に続く 4 から 6 桁の 16 進数 |
| `selector` | 必須 | 異体字セレクタ。U+FE00 から U+FE0F か、U+E0100 から U+E01EF |
| `glyph` | 必須 | 選ぶ字形の名前 |

`base` は、出力の cmap の format 12 に載る文字でなければならない。
載らない文字の異体字シーケンスは、組版の側で基底の文字を描けないからである。
`glyph` が、出力の cmap で `base` に対応する字形と同じなら、format 14 の既定の対応 (Default UVS) に書く。
違えば、既定でない対応 (Non-Default UVS) に書く。

同じ `base` と `selector` の組が、マニフェストに二つあれば誤りにする。

### GSUB の字形の切り替え

マニフェストの `[[alternate]]` は、GSUB の一つの切り替えを足す。

```toml
[[alternate]]
glyph = "a"
alternate = "a.round"
feature = "ss01"
```

| キー | 必須 | 意味 |
| --- | --- | --- |
| `glyph` | 必須 | 切り替える前の字形の名前 |
| `alternate` | 必須 | 切り替えた後の字形の名前 |
| `feature` | 必須 | `salt`、`ss01` から `ss20`、`cv01` から `cv99` のどれか |

`feature` ごとに、単一の置換 (lookup type 1) の lookup を一つ作る。
同じ `feature` に同じ `glyph` の切り替えが二つあれば、誤りにする。
`glyph` と `alternate` が同じ字形を指せば、`invalid_manifest` の誤りにする。

さらに、`[[alternate]]` が一つでもあれば、`aalt` の機能に、代替の置換 (lookup type 3) の lookup を一つ作る。
その lookup は、`glyph` ごとに、その字形の `alternate` をマニフェストの順に、重なりを除いて並べる。
機能の登録簿は、候補の一覧に `aalt` を使うと定めている。
InDesign の字形パネルは `aalt` の候補を示す (「調査した事項」)。
InDesign は `ss01` の置換も候補として示すが、`aalt` も持たせるのは、機能の登録簿が候補の一覧に `aalt` を使うと定めているからである。
ほかの組版の道具が字形の候補にどの機能を使うかは、確かめていない (未確認)。
ktav が作ったフォントで InDesign に候補が出ることは、受けいれ条件 A3 で確かめる。

### 字形の名前

`glyph` と `alternate` が指す名前は、[ADR 0045](0045-build-fonts-from-svg.md) のマニフェストでは `[[glyph]]` の `name` である。
[ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集のマニフェストでの名前の解き方は、その ADR で決める。
無い名前を指せば、`unknown_glyph` の誤りにする。

### 用字系と機能の登録

[ADR 0045](0045-build-fonts-from-svg.md) の作るフォントでは、この ADR の機能を、合字と同じく用字系 `DFLT` と `latn` の既定の言語に登録する。
組版の側は、フォントに無い用字系の文字に `DFLT` を使うので、漢字の異体字の切り替えも働く。
既存のフォントへの登録は、[ADR 0047](0047-edit-glyphs-of-existing-fonts.md) で決める。

lookup の並びは、合字の lookup の後に、`aalt`、`salt`、`ss01` から `ss20`、`cv01` から `cv99` の順に置く。

### GSUB の書き出し

この ADR の lookup を含む GSUB は、[ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」のとおりに書く。
収まらなければ、同じ節の `layout_overflow` の誤りにする。

### 出力の検証

異体字を持つ出力も、[ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の決まりで `sofel_validate::validate` の検証を通す。

### 誤り

| コード | 起きるとき |
| --- | --- |
| `invalid_manifest` | `selector` が異体字セレクタの範囲の外にある。`feature` が表に無い。`glyph` と `alternate` が同じ字形を指す |
| `unknown_glyph` | `glyph` か `alternate` が、無い字形の名前を指す |
| `base_not_mapped` | `base` が出力の cmap に載らない |
| `duplicate_variation_sequence` | 同じ `base` と `selector` の組が二つある |
| `duplicate_alternate` | 同じ `feature` に同じ `glyph` の切り替えが二つある |
| `layout_overflow` | [ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」のとおり、GSUB が収まらない |

### 仕様書と README

仕様書の「SVG からフォントを作る」の節に、異体字のキーと誤りを書く。
README の `ktav font build` の例に、異体字シーケンスを一つ加える。

## 実装しないこと

- 異体字の集まりを Adobe-Japan1 などの登録済みの IVD のコレクションと照らすこと。
  ktav は IVD に登録しない私用の異体字も受ける。
- 一つの字形に複数の候補を持つ `salt` (代替の置換)。
  `salt` も単一の置換にする。
- 文脈つきの切り替え (`calt` など)。
- `cvXX` の機能の名前 (`featureParams` の UI 名)。

## 不変条件

- I1: `[[variation_sequence]]` ごとに、出力の cmap で `base` と `selector` の組から選ばれる字形は `glyph` である。
- I2: `glyph` が `base` の既定の字形と同じ組は Default UVS に、違う組は Non-Default UVS に書かれる。
- I3: `[[alternate]]` ごとに、出力の GSUB で `glyph` に `feature` を適用すると `alternate` になる。
- I4: `[[alternate]]` が一つでもあれば、出力の `aalt` の代替の置換は、`glyph` ごとに、その字形の `alternate` をマニフェストの順に重なりなく持つ。
- I5: [ADR 0045](0045-build-fonts-from-svg.md) の作るフォントでは、`[[variation_sequence]]` が無ければ、出力の cmap に format 14 は無く、`[[alternate]]` が無ければ、出力に `aalt` の機能は無い。
- I6: 誤りのとき、出力先には何も作られない。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `selector` が U+FE00 | 受ける | I1 |
| `selector` が U+E01EF | 受ける | I1 |
| `selector` が U+FE10 か U+E01F0 | `invalid_manifest` | I6 |
| `glyph` が `base` の既定の字形 | Default UVS に書く | I2 |
| `base` が cmap に無い | `base_not_mapped` | I6 |
| 異体字の指定が一つも無い | 出力に format 14 も `aalt` も無い | I5 |
| 同じ `glyph` の `ss01` と `ss02` | 二つの lookup と、二つの候補を持つ `aalt` | I3, I4 |
| 同じ `glyph` と同じ `alternate` の `ss01` と `salt` | `aalt` の候補は一つ | I4 |
| 同じ `feature` と同じ `glyph` の二つの指定 | `duplicate_alternate` | I6 |
| 同じ `base` と `selector` の組が二つ | `duplicate_variation_sequence` | I6 |
| `glyph` か `alternate` が無い字形の名前 | `unknown_glyph` | I6 |
| `glyph` と `alternate` が同じ字形 | `invalid_manifest` | I6 |
| `feature` が `ss20` か `cv99` | 受ける | I3 |
| `feature` が `ss21`、`ss00`、`cv00`、`cv100` のどれか | `invalid_manifest` | I6 |
| `[[variation_sequence]]` だけがあり、`[[alternate]]` が無い | format 14 はあり、`aalt` は無い | I1, I5 |
| `[[alternate]]` だけがあり、`[[variation_sequence]]` が無い | `aalt` はあり、format 14 は無い | I4, I5 |

## 受けいれ条件

- A1: 不変条件 I1 から I6 のテストが通る。
- A2: 異体字シーケンスを一つ持つフォントを `ktav font shape` に `葛` と U+E0100 の並びで渡すと、`glyph` の字形が一つ返る。
- A3: `[[alternate]]` を持つフォントを InDesign で開き、字形パネルで `glyph` を選ぶと、`alternate` が候補に出る。
  手で確かめる。

## テスト設計

- I1, I2: 既定と既定でない組を混ぜたマニフェストで作り、sofel で format 14 を読んで比べる。
- I3: `ktav font shape` と同じ処理で、`--features` に機能を渡して結果の字形を比べる。
- I4, I5: GSUB の `aalt` の lookup を読み、候補の並びを比べる。
  I5 は [ADR 0045](0045-build-fonts-from-svg.md) の作るフォントで確かめる。
  [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集したフォントでの同じ性質は、その ADR の不変条件で確かめる。
- I6: 誤りの表のコードごとに入力を作り、誤りのコードと、出力先が無いことを確かめる。
  `layout_overflow` は、[ADR 0045](0045-build-fonts-from-svg.md) と同じく、テストでだけ使う差し替えの口で `write_layout` を誤りを返す関数に差し替えて確かめる。
- A2: CLI のテストで `ktav font build` と `ktav font shape` を続けて動かす。
- A3: InDesign で手で確かめる。

テストの名前は `adr0046_i1_…` の形にする。

## トレードオフ

- 異体字シーケンスと GSUB の切り替えの両方を持たせると、マニフェストの書き方が二つになる。
  しかし、テキストに選択を残したい外字と、組版の機能で選びたいアイコンや人工言語の字形では、要る仕組みが違う。
- `salt` を単一の置換に限ると、`salt` で複数の候補から選ぶ使い方はできない。
  候補を並べて選ぶのは `aalt` が受け持つ。

## 参考文献

- OpenType 1.9.1, `cmap` format 14 (Unicode Variation Sequences): https://learn.microsoft.com/en-us/typography/opentype/spec/cmap
- OpenType 1.9.1, GSUB lookup types 1 and 3: https://learn.microsoft.com/en-us/typography/opentype/spec/gsub
- OpenType Layout tag registry, features `aalt`, `salt`, `ss01`-`ss20`, `cv01`-`cv99`: https://learn.microsoft.com/en-us/typography/opentype/spec/featurelist
- Unicode Ideographic Variation Database: https://unicode.org/ivd/
- [ADR 0045](0045-build-fonts-from-svg.md)
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md)
