# ADR 0091: font batch inspect で基準の値と可変軸の輪郭を返す

Status: accepted-pending

## 文脈

Aleph の字形の画面は、`ktav font batch inspect` の JSON から字形を描く（[tett23/aleph ADR 0269](https://github.com/tett23/aleph/blob/42478ee3a75bea702bb1c84b1f47d365b284aa42/docs/adr/0269-apply-font-editor-batches-through-ktav.md)）。
この画面に x ハイト、キャップハイト、仮想ボディ、平均字面などの基準を描くには、フォントがどの値を持ち、どの値を持たないかを知る必要がある。
しかし、今の JSON は基準の値を返さない。

可変フォントについても、今の JSON は既定の軸の値の輪郭だけを返す。
利用者が選んだ太さの輪郭を描くには、軸の値を受ける口が要る。
画面のつまみに合わせて輪郭を描き直すには、一つの字形だけを短い時間で読む口も要る。

## 調査した事項

ktav はコミット [48c7518](https://github.com/tett23/ktav/tree/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2) を、sofel は ktav が依存するコミット [0eea5aa](https://github.com/tett23/sofel/tree/0eea5aab015ed6974aec20f01a591c868075f49c) を読んだ。

- `FontView` は `units_per_em`、`glyphs`、`axes`、`pairs` などを持ち、OS/2、hhea、vhea、BASE の値を持たない。`GlyphView` は `vmtx` の送りと上側サイドベアリングを持ち、VORG の値を持たない（[batch_view.rs](https://github.com/tett23/ktav/blob/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2/src/glyphs/edit/batch_view.rs)）。
- `font batch inspect` の引数はフォント ID だけである。`Variations::parse` は `wght=700,wdth=75` の形を読む（[probe.rs](https://github.com/tett23/ktav/blob/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2/src/probe.rs)）。
- `var_instance::instantiate` は `glyf` の可変フォントを、軸の値での静的なフォントにする。このとき MVAR を外し、OS/2 の値を既定のまま写す。CFF2 は `unsupported_source` で拒む（[var_instance.rs](https://github.com/tett23/ktav/blob/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2/src/var_instance.rs)）。
- sofel の `Instance::metrics_variation` は、軸の値での MVAR の差分を返す。`Instance::baseline` は、軸の値での BASE の値を返す（[var.rs](https://github.com/tett23/sofel/blob/0eea5aab015ed6974aec20f01a591c868075f49c/crates/sofel-font/src/var.rs)）。
- sofel の `Cff::subfont_with_blend` は、軸の値に応じた重みを受ける（[cff.rs](https://github.com/tett23/sofel/blob/0eea5aab015ed6974aec20f01a591c868075f49c/crates/sofel-font/src/cff.rs)）。ktav の `cff_path` は、既定の軸の値の重みだけを使う。
- OpenType の仕様は、x か H の字形が無いとき `sxHeight` か `sCapHeight` を 0 にすると定める。macOS の New York は、x の輪郭の上端が 938 であるのに `sxHeight` が 0 で、MVAR には `xhgt` を持つ。

### 読み取りにかかる時間

ktav 1.0.0-rc9 で、全部の字形を返す今の `font batch inspect` と、一つの字形を軸の値で描く `font render` の時間を計った。
CPU の空きがほとんど無い状態で計ったので、値は目安である。
`font render` は PNG を作る時間を含み、JSON を書く時間を含まない。

| フォント | `font batch inspect`（3 回） | JSON の大きさ | `font render` で「国」（10 回の中央値と最大） |
| --- | --- | --- | --- |
| Source Han Sans JP VF（CFF2） | 11.0 から 11.6 秒 | 55 MB | 0.03 秒、0.06 秒 |
| Source Han Sans JP VF（TrueType） | 1.7 から 2.3 秒 | 70 MB | 0.03 秒、0.13 秒 |

全部の字形を読む呼び出しは、つまみの動きに合わせて繰り返せない。
一つの字形だけなら、軸の値を渡しても 0.1 秒前後で読める見込みがある。

## 実装すること

### 基準の値

`FontView` に `metrics` を足す。
`metrics` はフォントの表にある値だけを持ち、推定した値を持たない。

- `x_height` と `cap_height` は OS/2 の値である。OS/2 が無い、版が 2 より前である、保存された値が 0 である、のどれかなら `null` とする。保存された値が 0 なら、MVAR に差分があっても `null` とする。
- `typo` と `win` は OS/2 の値、`vhea` は vhea の値である。表が無ければ `null` とする。
- `hhea` は hhea の値である。hhea が無いフォントは、今と同じく診断を返す。
- `baselines` は BASE の値を、軸の向き、スクリプト、タグの組ごとに、BASE の表の順（横、縦の順で、その中はスクリプト、タグの順）に並べる。BASE が無ければ空とする。
- `cjk` は、OS/2 の `ulCodePageRange1` のビット 17 から 21（日本語、簡体字、ハングル、繁体字、Johab）のどれかが立つときに真とする判定の結果である。OS/2 が無いときと、この欄を持たない版 0 では偽とする。

`GlyphView` に `vertical_origin` を足す。
値は VORG が定める縦組みの原点の y 座標で、VORG が無ければ `null` とする。

### 軸の値

`font batch inspect` に `--variations LIST` を足す。
書式は `font render` などの同じ名前のオプションと同じである。
渡した軸の値で、輪郭、送り、サイドベアリング、`metrics` を返す。
`FontView` の `axis_values` に、すべての軸の値を入れる。渡さなかった軸には既定値を入れ、静的なフォントでは空とする。

書式の誤りは、`font render` と同じく `invalid_shape_option` の診断で拒む。
軸の範囲を外れた値、フォントに無い軸、二度書いた軸は、`invalid_axes` の診断で拒む。
`font render` は範囲を外れた値を軸の端に寄せるが、ここでは渡した値と `axis_values` が食い違わないように拒む。
すべての軸が既定値になるときは、`--variations` を渡さないときと同じ経路で読む。
`instantiate` は複合字形のフラグを書き直すので、既定値で通すと JSON が変わるからである。

`glyf` の輪郭、送り、サイドベアリングは、`instantiate` と同じ計算で求める。
CFF2 の輪郭には軸の値の重みを使い、送りには HVAR と VVAR の差分を足す。
CFF2 のサイドベアリングには、HVAR の `LsbMap` と VVAR の `TsbMap` があればその差分を足す。
Source Han Sans JP VF と Source Serif 4 Variable のように、どちらも無いフォントがある。このとき保存された値のままでは軸の値での輪郭と合わない。Source Han Sans JP VF の「国」では、`wght` が 900 のときの輪郭の左端が 71 であるのに、保存された値は 95 である。
そのため、`LsbMap` が無ければ、輪郭の左端が既定の軸の値から動いた量を左サイドベアリングに足す。`TsbMap` が無ければ、縦組みの原点が動いた量を上側サイドベアリングに足し、輪郭の上端が動いた量を引く。
輪郭の端は、制御点の端ではなく、曲線そのものの端とする。VORG が無いフォントでは、縦組みの原点は動かないものとする。
差分はどれも丸めずに足し、最後に一度だけ整数に丸める。
輪郭の無い字形では、保存された値のままとする。
`vertical_origin` には VVAR の差分を足す。
OS/2 と vhea の値には MVAR の差分を足し、整数に丸める。
hhea の値は、MVAR に対応するタグが無いので既定のままとする。
BASE の値には sofel の `Instance::baseline` を使う。

`sha256`、`face`、`names`、`characters`、`axes`、`pairs` は原本のままとする。

### 一部の字形だけの読み取り

`font batch inspect` に `--glyphs LIST` を足す。
`LIST` は、グリフ ID をコンマで区切った列である。
`--variations` と組み合わせても、単独でも使える。

返す JSON は `GlyphsView` とし、`names`、`characters`、`pairs` などの全体の情報を持たない。
空の列にすると、フォントに無い場合と見分けられないからである。
`glyphs` には、指定した字形と、それらが部品として直接または間接に使う字形を、グリフ ID の順に一度ずつ入れる。
複合字形の輪郭を、この応答だけで描けるようにするためである。

壊れた部品の参照は、全部の字形を読むときに合わせて扱う。
既定の軸の値では、存在しない部品の ID を飛ばし、循環する部品は一度だけたどって、診断を返さない。
既定以外の軸の値では、存在しない部品と、循環を含む 32 段を超える連鎖を、`instantiate` と同じ診断で拒む。

指定した字形と部品のほかは、輪郭を読まず、軸の値での計算もしない。
空の列、数でない値、フォントに無いグリフ ID は、`invalid_glyphs` の診断で拒む。

## 実装しないこと

- 仮想ボディと平均字面の矩形の計算。JSON を読む側が、元の値と出どころを示せるようにするためである。
- 軸の値に応じたカーニングの値。
- `font batch apply` の変更。CFF2 のフォントの編集は、今と同じく拒む。軸の値は版 2 の変更列の `axes` で既に渡せる。

## 型とデータ構造

```rust
pub struct FontView {
    // 既存のフィールドに足す
    pub axis_values: BTreeMap<String, f64>,
    pub metrics: MetricsView,
}

pub struct MetricsView {
    pub x_height: Option<i32>,
    pub cap_height: Option<i32>,
    pub typo: Option<(i32, i32, i32)>,  // ascender, descender, line gap
    pub win: Option<(i32, i32)>,        // ascent, descent
    pub hhea: (i32, i32, i32),
    pub vhea: Option<(i32, i32, i32)>,
    pub baselines: Vec<BaselineView>,
    pub cjk: bool,
}

pub struct BaselineView {
    pub axis: BaselineAxis,  // "horizontal" | "vertical"
    pub script: String,
    pub tag: String,
    pub value: i32,
}

// --glyphs を渡したときの JSON
pub struct GlyphsView {
    pub sha256: String,
    pub face: u32,
    pub units_per_em: u16,
    pub axis_values: BTreeMap<String, f64>,
    pub metrics: MetricsView,
    pub glyphs: Vec<GlyphView>,
}

pub struct GlyphView {
    // 既存のフィールドに足す
    pub vertical_origin: Option<i32>,
}

impl Library {
    // 既存の inspect_font_for_batch(id) は、引数も戻り値も変えない
    pub fn inspect_font_for_batch_at(&self, id: &str, axes: &BTreeMap<String, f64>) -> Result<FontView>;
    // axes が空なら、すべての軸を既定値とする
    pub fn inspect_glyphs_for_batch(&self, id: &str, glyphs: &[u16], axes: &BTreeMap<String, f64>) -> Result<GlyphsView>;
}
```

## CLI の呼び出しとヘルプ

```sh
ktav font batch inspect FONT_ID --json
ktav font batch inspect FONT_ID --variations wght=700 --json
ktav font batch inspect FONT_ID --glyphs 34,3977 --variations wght=700 --json
```

```text
Read glyphs and positioning data from a managed font edition

Usage: ktav font batch inspect [OPTIONS] <FONT_ID>

Options:
      --variations <LIST>  Axis values such as wght=700,wdth=75
      --glyphs <LIST>      Read only these glyph IDs and their components, such as 34,3977
```

## 不変条件

- I1: `metrics` の `null` でない数値は、既定の軸の値では、フォントの表に保存された値と等しい。
- I2: フォントに無い数値は `null` か空の列になる。
- I3: `--variations` を渡さない JSON から `axis_values`、`metrics`、`vertical_origin` を除くと、この変更の前の JSON と等しい。
- I4: `--variations` に全部の軸の既定値を渡した JSON は、渡さない JSON と等しい。
- I5: `glyf` の可変フォントで、`--variations` を渡した輪郭、送り、左と上側のサイドベアリングは、同じ軸の値で `instantiate` したフォントのものと等しい。
- I6: 受けられない軸の値と、軸の値で計算できない字形では診断を返し、JSON を返さない。
- I7: CFF2 の可変フォントの輪郭のある字形で、`LsbMap` が無いとき、左サイドベアリングから輪郭の左端を引いた値は、既定の軸の値でのものと 1 以内で等しい。`TsbMap` が無いとき、上側サイドベアリングと輪郭の上端の和から縦組みの原点を引いた値も、既定の軸の値でのものと 1 以内で等しい。VORG が無ければ、原点を 0 として比べる。
- I8: `--glyphs` を渡した JSON の `glyphs`、`metrics`、`axis_values` は、同じ軸の値で `--glyphs` を渡さない JSON のものと、同じグリフ ID どうしで等しい。
- I9: `--glyphs` を渡した JSON の `glyphs` は、指定した字形と、その部品をたどって届く字形だけを、一度ずつ含む。
- I10: 受けられないグリフ ID の列では診断を返し、JSON を返さない。
- I11: CFF2 の可変フォントのサイドベアリングは、対応表があれば、保存された値に表の差分を足して丸めた値と等しい。輪郭も対応表も無い字形では、保存された値と等しい。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| OS/2 の無いフォント | `x_height`、`cap_height`、`typo`、`win` が `null` | I2 |
| OS/2 の版 1 | `x_height` と `cap_height` が `null` | I2 |
| `sxHeight` が 0 で MVAR に `xhgt` がある | `x_height` が `null` | I2 |
| OS/2 の版 0 | `x_height` と `cap_height` が `null`、`cjk` が偽 | I2 |
| BASE の無いフォント | `baselines` が空 | I2 |
| 静的なフォント | `axis_values` が空、ほかは変更の前と同じ | I3 |
| 全部の軸の既定値（命令つきの複合字形を含む） | 渡さないときと同じ | I4 |
| 軸の最小値と最大値 | `instantiate` の結果と同じ | I5 |
| `LsbMap` と `TsbMap` の無い CFF2 で、輪郭の端が動く軸の値 | サイドベアリングが輪郭の端に合わせて動く | I7 |
| VORG も `TsbMap` も無い CFF2 で、輪郭の上端が動く軸の値 | 上側サイドベアリングが上端の動いた量だけ減る | I7 |
| `LsbMap` だけがある CFF2 | 左は差分を足した値、上側は輪郭の端に合わせた値 | I7, I11 |
| 輪郭の無い字形で、`LsbMap` も `TsbMap` も無い CFF2 | 保存された値のまま | I11 |
| 既定の軸の値で、存在しない部品か循環のある字形を `--glyphs` に渡す | 届いた字形を一度ずつ返す | I9 |
| 既定以外の軸の値で、同じ字形を渡す | `instantiate` と同じ診断 | I6 |
| `wght` や `wght=abc` のような書式の誤り | `invalid_shape_option` | I6 |
| 静的なフォントに軸の値、無い軸のタグ、範囲を外れた値、二度書いた軸 | `invalid_axes` | I6 |
| `--glyphs` に単純な字形を一つ | その字形だけ | I8, I9 |
| `--glyphs` に、複合字形を部品に持つ複合字形 | 二段の部品まで入る | I8, I9 |
| `--glyphs` に、同じ部品を使う二つの複合字形と、同じ ID の繰り返し | どの字形も一度だけ | I9 |
| `--glyphs` と軸の最大値（`glyf` と CFF2） | 全部の字形を読んだときと同じ値 | I8 |
| `--glyphs` に空の列、数でない値、字形の数と等しい ID | `invalid_glyphs` | I10 |

## 受けいれ条件

- A1: Hiragino Mincho ProN W3 で、`x_height` が 538、`cap_height` が 743、`hani` の `icfb`、`icft`、`ideo` が -76、836、-120 になる。
- A2: CFF2 の可変フォントで、軸の最大値の輪郭、送り、縦組みの原点が、sofel が同じ軸の値で返すものと一致する。
- A3: Source Han Sans JP VF の CFF2 と TrueType で、`--glyphs 3977 --variations wght=900` の呼び出しが、10 回の中央値で 0.06 秒以内に終わる。

## テスト設計

`adr0091_i1_` から `adr0091_i11_` は、テストの中で組み立てた小さいフォントで、上の表の入力を一つずつ確かめる。
A2 も、テストの中で組み立てた CFF2 の可変フォントで自動で確かめる。
A1 はシステムフォントを使うため、macOS で `ktav font batch inspect` を動かして手で確かめる。
A3 は、リリースビルドを使い、CPU の空きがあるときに手で計る。

## トレードオフ

値を推定せずに返すので、読む側は値が無い場合を扱うことになる。
代わりに、フォントが持つ値と推定した値を取り違えない。

`--glyphs` を渡さずに軸の値を渡すと、全部の字形を計算するので、渡さない呼び出しより遅くなる。
差の大きさは未計測である。

`--glyphs` の有無で JSON の形が変わるので、読む側は二つの形を扱う。
代わりに、読まなかった情報を、フォントに無い情報と取り違えない。

## 参考文献

- [OS/2 — OS/2 and Windows Metrics Table](https://learn.microsoft.com/en-us/typography/opentype/spec/os2)
- [Baseline tags](https://learn.microsoft.com/en-us/typography/opentype/spec/baselinetags)
- [MVAR — Metrics Variations Table](https://learn.microsoft.com/en-us/typography/opentype/spec/mvar)
- [VORG — Vertical Origin Table](https://learn.microsoft.com/en-us/typography/opentype/spec/vorg)
