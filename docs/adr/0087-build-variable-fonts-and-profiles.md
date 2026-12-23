# ADR 0087: マニフェストから可変フォントと、機能を絞ったフォントを作る

Status: proposed

## 文脈

`ktav font build` は、一つのマニフェストから、一つの太さの静的なフォントを一つだけ作る。
太さや幅を変えたフォントを作るには、SVG とマニフェストをもう一組用意することになる。
要らない機能を外したフォントを作るにも、マニフェストを写して書き換えることになる。

今後 ktav に同梱する Slop フォントでは、同じ元データから、すべての機能を持つ可変フォントと、機能を絞った静的なフォントの両方を作りたい。
この ADR は、可変の軸とマスターをマニフェストに足し、そこから取り出す組み合わせを「プロファイル」として書く形を決める。

## 調査した事項

ktav はコミット [70584b8](https://github.com/tett23/ktav/tree/70584b8) を、sofel は ktav が依存するコミット [0eea5aa](https://github.com/tett23/sofel/tree/0eea5aab015ed6974aec20f01a591c868075f49c) を読んだ。

- `build` は `fvar`、`avar`、`gvar`、`HVAR`、`MVAR`、`STAT` を書かない (`src/glyphs.rs` 302-393 行目)。
- `glyf` の出力は、座標が変わらない二次曲線の輪郭を、トポロジーの確かめの前に受けいれる ([ADR 0060](0060-require-verified-topology-for-rounded-outlines.md))。
- sofel は、`fvar`、`avar`、`gvar`、`HVAR`、`MVAR`、`STAT`、`FeatureVariations` を読む (`crates/sofel-read/src/` の同じ名前のファイル)。
- `ktav font shape` と `ktav font render` は、軸の値を受けない (`ktav font shape --help` と `ktav font render --help`)。

## 実装すること

### 軸とマスター

`[[axis]]` は、可変の軸を一つ足す。
`[[master]]` は、軸の上の一点で描いた SVG の組を一つ足す。

```toml
[[axis]]
tag = "wght"
name = "Weight"
min = 100
default = 400
max = 900
map = [[100, 100], [400, 400], [900, 900]]   # 任意。avar の対応
hidden = false                                # 任意

[[master]]
name = "black"
location = { wght = 900 }                     # 書かない軸は既定の値
svg = "masters/black"
metrics = { x_height = 520, cap_height = 700 } # 任意
```

`[[glyph]]` の `svg` は、既定の値の点の SVG である。
マスターの SVG は、マスターの `svg` のディレクトリに、`[[glyph]]` の `svg` と同じ相対パスで置く。
マスターにそのファイルが無い字形は、`svg_unreadable` の誤りにする。
ただし、`sparse = true` のマスターでは、ファイルの無い字形をそのマスターで変化させない。

マスターの送り幅は、マスターの SVG の `viewBox` の幅から求める。
`advance` を持つ字形は、どのマスターでも同じ送り幅にする。

既定の点のほかのマスターの位置は、どの軸でも、既定の値か、最小か最大の値のどれかでなければならない。
途中の位置のマスターは、`invalid_manifest` の誤りにする。
`map` は、利用者が指定する値と、マスターの間を補間する値の対の列である。
二つの値はどちらも昇順で、`min`、`default`、`max` は自分自身に対応する。
この三つの対は省ける。
決まりに合わない `map` は `invalid_manifest` の誤りにする。
二つ以上の軸が既定の値から離れるマスターは、角のマスターとして受ける。
角のマスターが無ければ、角の形は、それぞれの軸の差の和になる。

`metrics` は、`x_height`、`cap_height`、`underline_position`、`underline_thickness` を受ける。
既定の点の値は、`[font]` の同じ名前のキーである。

軸を持つマニフェストの字形は単色に限る。

### 輪郭の対応

可変フォントは `outline = "glyf"` だけで作る。
`[font]` が `cff` なら、軸を残したビルドは `invalid_manifest` の誤りにする。
字形の輪郭は、マスターの間で、輪郭の数、輪郭ごとの区間の数と種類が等しくなければならない。
等しくなければ、字形とマスターの名前を示して `incompatible_masters` の誤りにする。

三次の曲線をマスターごとに二次に直すと、分割の数がマスターで変わる。
そのため、可変フォントの SVG は、直線と二次の曲線だけで描く。
三次の曲線と弧があれば、`incompatible_masters` の誤りにする。

可変フォントの輪郭は、重なりを許す。
`glyf` の字形には、今と同じく `OVERLAP_SIMPLE` を立てる。
軸の途中の値で輪郭が交わらないことは確かめられないからである。
そのため、可変フォントの字形では [ADR 0060](0060-require-verified-topology-for-rounded-outlines.md) のトポロジーの確かめをせず、座標を最近接整数に丸めるだけにする。

重なりを許す設定は、静的なフォントにも `[font]` の `overlap = true` で使える。
`overlap = true` の静的な `glyf` の字形も、トポロジーの確かめをせず、座標を最近接整数に丸めるだけにする。
`outline = "cff"` の出力は輪郭を整数に丸めないので、`overlap` で変わらない。
既定は `false` で、今と同じく確かめる。

### 書く表

| 表 | 中身 |
| --- | --- |
| `fvar` | 軸と、`[[instance]]` の名前付きの組み合わせ。固定した軸の値に合わない `[[instance]]` は書かない |
| `avar` | どれかの軸に `map` があるときだけ |
| `gvar` | 字形ごとの点の差と、四つの仮想の点の差 |
| `HVAR` | 送り幅の差 |
| `MVAR` | `metrics` に差があるときだけ。`xhgt`、`cpht`、`undo`、`unds` |
| `STAT` | 軸と `[[axis_value]]` |

`gvar` の差は、省略 (IUP) を使わず、すべての点に書く。
ただし、すべての差が 0 の組は書かない。

`[[instance]]` は `name` と `location` を、`[[axis_value]]` は `axis`、`value`、`name`、任意の `elidable`、`linked` を持つ。
どちらの名前も、`name` の表の 256 以上の番号に書く。

### 可変のカーニングと機能の切り替え

`[[kerning]]` の `value` と、[ADR 0086](0086-write-layout-and-math-tables-from-manifests.md) の `[[lookup]]` の位置の値と座標、`[gdef]` の `carets` の座標は、数の代わりに、マスターごとの値を書ける。

```toml
[[kerning]]
left = "A"
right = "V"
value = { default = -60, black = -90 }
```

書かないマスターの差は 0 にする。
差は `GDEF` の `ItemVariationStore` に書き、`GPOS` と `GDEF` から `VariationIndex` で指す。
この差があるときは、[ADR 0086](0086-write-layout-and-math-tables-from-manifests.md) の条件に当たらなくても `GDEF` を書く。

`[[substitution]]` は、軸の範囲で字形を切り替える。

```toml
[[substitution]]
conditions = { wght = [700, 900] }
tag = "rvrn"
map = { dollar = "dollar.heavy" }
```

`GSUB` の `FeatureVariations` に書く。
条件は書いた順に試し、最初に当たったものだけを使う。
`FeatureVariations` がこの形なので、`rvrn` と `rclt` をまたいで一つだけが当たる。
置き換えは、`GSUB` のすべての用字系と言語に登録する。
`tag` は `rvrn` か `rclt` で、既定は `rvrn` である。

軸を固定したプロファイルでは、固定した軸の条件を先に調べる。
当たらない条件を持つ置き換えは捨てる。
すべての条件が当たる置き換えは、条件の無い `rvrn` か `rclt` の機能として書く。
固定していない軸の条件が残る置き換えは、残った条件だけで `FeatureVariations` に書く。
この書き換えは、最初に当たったものだけを使う決まりを保つ。

### プロファイル

`[[profile]]` は、一つのマニフェストから取り出すフォントの形を一つ決める。

```toml
[[profile]]
name = "text-bold"
style = "Text Bold"
outline = "cff"
location = { wght = 700 }
features = ["kern", "liga"]
```

| キー | 省いたとき | 意味 |
| --- | --- | --- |
| `name` | 必須 | プロファイルの名前。字形の名前と同じ規則に `-` を足したもの |
| `family`、`style`、`weight`、`width` | `[font]` の値 | 書体の名前と分類。`location` が `wght` を持てば、`weight` の既定はその値 |
| `outline` | `[font]` の値 | `cff` か `glyf` |
| `location` | 無し | 軸を値に固定する。書かない軸は可変のまま残す |
| `static` | `false` | `true` なら、`location` に無い軸も既定の値に固定する |
| `features` | すべて | 残す機能のタグの列。`rvrn` と `rclt` は、書かなくても残す |
| `drop_features` | 無し | 外す機能のタグの列。`features` と同時に書けない。`rvrn` と `rclt` も外せる |
| `drop_tables` | 無し | 外す表。`GDEF`、`BASE`、`JSTF`、`MATH`、`STAT` のどれか |

`ktav font build MANIFEST --profile NAME --to DIR` で、プロファイルのフォントを作る。
`--profile` を省けば、`[font]` のとおりに、すべての機能を持つフォントを作る。

固定した軸の値では、可変フォントに書く丸めた差を OpenType の可変フォントと同じ式で足し、その和を最近接整数に丸めて書く。
`family` か `style` を書いたプロファイルは、`[font]` の `typographic_family` と `typographic_style` を使わない。

すべての軸を固定したフォントは、`fvar`、`avar`、`gvar`、`HVAR`、`MVAR`、`STAT` を持たない静的なフォントになる。
`outline = "cff"` は、すべての軸を固定するプロファイルでだけ使える。

機能を外すと、どの機能からも届かない lookup と、`cmap` と残した lookup から届かない字形も外す。
ただし、`MATH` を残すときは、`MATH` から届く字形を残す。
`JSTF` を残すときは、`JSTF` から届く lookup と、その lookup から届く字形を残す。
何も外さないプロファイルでは、どこからも届かない字形も残す。
残した機能の規則が、外した機能からしか届かない字形だけを使うときは、その規則と字形を残す。

機能が無くなった用字系は、空のまま残す。
消すと `DFLT` の機能が当たり、組んだ結果が変わるからである。

可変の値の差が残るプロファイルで `drop_tables` に `GDEF` を書くと、`invalid_manifest` の誤りにする。
残した lookup が `mark_set` を使うときに `GDEF` を外すと、書いた表の検証に通らず、`invalid_output` の誤りになる。

### 調べるコマンド

`ktav font shape` と `ktav font render` に、`--variations wght=700,wdth=75` を足す。
フォントに無い軸のタグと、数でない値は、`invalid_shape_option` の誤りにする。
軸の範囲の外の値は、範囲の端に丸める。
`font render` では、`--text`、`--glyph`、`--char` のどれとも一緒に使える。

### 誤り

次のコードを足す。

| コード | 起きるとき |
| --- | --- |
| `incompatible_masters` | マスターの間で輪郭が対応しないか、直線と二次の曲線でない区間がある |
| `unknown_profile` | `--profile` の名前がマニフェストに無い |

同じ名前のマスターかプロファイル、同じタグの軸、同じ位置のマスターは、`invalid_manifest` の誤りにする。
`features` か `drop_features` に、マニフェストに無い機能を書いたときも、同じ誤りにする。

## CLI の呼び出しとヘルプ

```console
$ ktav font build --help
Build an OpenType font from SVG glyphs and a TOML manifest

Usage: ktav font build [OPTIONS] --to <DIR> <MANIFEST>

Options:
      --to <DIR>
      --profile <NAME>  Build the profile of this name from the manifest
```

```console
$ ktav font render --file SlopSans.ttf --variations wght=700 --ppem 48 --text Hamburg --output a.png
```

```text
      --variations <LIST>      Axis values such as wght=700,wdth=75
```

## 実装しないこと

- CFF2 の可変フォント。
- `cvar`、`VVAR`、`VARC`、`avar` の版 2。
- 軸の途中に置くマスターと、軸の範囲を狭めるプロファイル。
- 可変のカラーグリフ、可変の `MATH`、可変の `BASE`。
- 重なった輪郭の合成。

## 不変条件

- `I1`: この ADR のどのキーも持たないマニフェストの出力は、この ADR の実装の前とバイト単位で等しい。
- `I2`: どのマスターの位置でも、そのマスターに SVG がある字形の点は、その SVG から作った点に等しい。`advance` を持たない字形の送り幅も、同じく等しい。
- `I3`: すべての軸を固定したプロファイルの字形の点は、同じ位置の可変フォントの点と、各座標で 0.5 以下しか違わない。
- `I4`: プロファイルが外した機能のタグは、出力の `GSUB` と `GPOS` に無い。残した機能は、すべて出力にある。
- `I5`: 残した機能で組んだ結果は、字形の名前で比べると、絞る前と等しい。
- `I6`: 出力に `sofel_validate::validate` の指摘は無い。
- `I7`: 誤りになるマニフェストでは、出力先に何も作らない。
- `I8`: 位置を固定したプロファイルで組んだ字形の列は、同じ位置の可変フォントで組んだ字形の列と、残した機能について等しい。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 新しいキーの無い今の見本 | 前と同じバイト列 | `I1` |
| 軸が一つでマスターが無い | `fvar` と `STAT` を書き、`gvar` と `HVAR` は書かない | `I2, I6` |
| 軸の最小、既定、最大の値 | 対応するマスターの点 | `I2` |
| 区間の数が違うマスター | `incompatible_masters` | `I7` |
| 途中の位置のマスター | `invalid_manifest` | `I7` |
| `features = []` で、`[[substitution]]` が無く、`JSTF` を外す | `GSUB` と `GPOS` を書かない | `I4, I5` |
| 固定した位置が `[[substitution]]` の条件の端と等しい | 置き換えを条件なしで書く | `I8` |
| 固定した位置が条件の外 | 置き換えを書かない | `I8` |
| 残した機能が、外した機能の lookup を `apply` で呼ぶ | 呼ばれる lookup を残す | `I5` |

## 受けいれ条件

- `A1`: 二つの軸と三つのマスターを持つ見本で、`ktav font render --variations` の画像が、軸の値で変わる。
- `A2`: `--profile` で作った静的なフォントに、可変の表が無い。
- `A3`: HarfBuzz の `hb-shape --variations` の送り幅が、見本の三つの位置で `ktav font shape --variations` と等しい。手で確かめ、使った版を PR に書く。

## テスト設計

`I1` は、今の見本の出力の SHA-256 を、実装の前に採って比べる。
`I2` から `I7`、`A1`、`A2` は、`src/glyphs/` と `tests/` のテストで、二つの軸を持つ小さい見本から作ったフォントを調べる。
テストの名前は `adr0087_i1_…` の形にする。
`A3` は、同じ位置で `hb-shape` と比べる。

## トレードオフ

二次の曲線だけに限ると、三次で描いた SVG を描き直すことになる。
マスターをまとめて近似すれば三次も受けられるが、分割の数をそろえる処理が要る。
必要になったら、別の ADR で足す。

`gvar` にすべての点の差を書くと、省略を使う場合より表が大きい。
書き手と確かめが単純なことを優先した。

プロファイルを別のファイルにすれば、元のマニフェストを触らずに足せる。
しかし、字形や軸の名前の誤りを読み込みのときに確かめるには、二つのファイルを必ず組で渡すことになるので、同じファイルに置く。

## 参考文献

- Microsoft, OpenType Specification 1.9.1: [可変フォントの概要](https://learn.microsoft.com/en-us/typography/opentype/spec/otvaroverview)、[fvar](https://learn.microsoft.com/en-us/typography/opentype/spec/fvar)、[gvar](https://learn.microsoft.com/en-us/typography/opentype/spec/gvar)、[HVAR](https://learn.microsoft.com/en-us/typography/opentype/spec/hvar)、[MVAR](https://learn.microsoft.com/en-us/typography/opentype/spec/mvar)、[STAT](https://learn.microsoft.com/en-us/typography/opentype/spec/stat)、[FeatureVariations](https://learn.microsoft.com/en-us/typography/opentype/spec/chapter2#featurevariations-table)
