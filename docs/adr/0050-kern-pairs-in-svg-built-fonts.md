# ADR 0050: SVG から作るフォントのカーニング

Status: superseded-pending [{"part":"OS/2 の `usMaxContext`","by":["docs/adr/0051-count-lookahead-in-max-context.md"],"kind":"replace"}]

## 文脈

[ADR 0045](0045-build-fonts-from-svg.md) の `ktav font build` は、字形ごとの送り幅だけを持つフォントを作り、GPOS のカーニングを実装しないことに挙げている ([ADR 0045](0045-build-fonts-from-svg.md) の「実装しないこと」)。
送り幅だけでは、`T` と `o` のように形の噛み合う二字の間が空きすぎる。
逆に、間が詰まりすぎる組もある。

人工言語のフォントの字形は、Golem (tett23/golem) で組むプロジェクトとして、tett23/prose の `trapahi/conlang/font/` で描く。
そのプロジェクトの中のスクリプト (以下、カーニングを計算するスクリプト) が、字形の輪郭から二字の組ごとのカーニングの値を計算する。
その値をフォントに入れる口が ktav に無い。
[ADR 0045](0045-build-fonts-from-svg.md) はまだ実装していないので、この ADR は [ADR 0045](0045-build-fonts-from-svg.md) の実装の後に実装する。

この ADR は、マニフェストに二字の組ごとのカーニングの値を書き、出力のフォントの GPOS の `kern` の機能にする決まりを決める。

## 調査した事項

ktav のコードは、コミット [26fad62](https://github.com/tett23/ktav/tree/26fad6237adbc2419d8d2ba70fff875df172b00d) で読んだ。

### ktav の GPOS の書き出し

- `write_layout` ([`src/compose_layout.rs:2625`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2625)) は、GPOS も書く。
  すべての lookup を拡張の lookup にする。
  ファイルの上の lookup の型は、GPOS では拡張の 9 である ([2709 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2709)、[569 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L569))。
- 字形ごとの組の位置の調整 (PairPos の format 1) は、`OutSubtable::PairGlyphs` で書ける ([1487 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L1487)、[2416-2432 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2416-L2432))。
  最初の字形ごとに組の集合を持ち、二つの ValueFormat を部分表に一つずつ持つ。
- `PairGlyphs` の部分表は、16 ビットのオフセットに収まらないとき、最初の字形の集合を半分ずつの二つの部分表に分ける ([2541-2548 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2541-L2548))。
  分けても収まらなければ、`subtable_bytes` が誤りを返す ([2604-2614 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2604-L2614))。
  `subtable_bytes` は、`write_layout` の前に、部分表ごとに呼ばれる ([225 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L225))。
- レイアウトの表を読む `read_layout` は、モジュールの外から見えない関数である ([615 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L615))。

### ktav の `probe::shape` と sofel-shape の既定の機能

- ktav は、sofel-shape で文字列を組む `probe::shape` を持つ ([`src/probe.rs:720`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/probe.rs#L720))。
- `probe::shape` は、`units_per_em` の倍率で組む ([727 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/probe.rs#L727))。
  組んだ字形ごとの `ShapedGlyph` の `x_advance` は、sofel-shape の位置の `x_advance` である ([756 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/probe.rs#L756))。
- ktav が使う sofel v1.0.0-rc4 の sofel-shape は、横書きの既定の機能の配列 `HORIZONTAL_FEATURES` に `kern` を持つ ([`crates/sofel-shape/src/plan.rs:330`](https://github.com/tett23/sofel/blob/v1.0.0-rc4/crates/sofel-shape/src/plan.rs#L330))。
  横書きでは、この配列の機能を値 1 で足す ([369-371 行目](https://github.com/tett23/sofel/blob/v1.0.0-rc4/crates/sofel-shape/src/plan.rs#L369-L371))。

### 人工言語のフォントのカーニング

人工言語 (tett23/prose の `trapahi/conlang`) の字形を作る作業で、カーニングを計算するスクリプトが、二字の組ごとのカーニングを計算した。
その作業の報告によれば、組は 653 組で、値は -60 から 28 の整数だった (1 em は 1000)。
値の絶対値が 10 未満の組は、計算の段階で捨てている。
この数は報告から写したもので、この ADR を書くときに数え直してはいない (未確認)。

## 実装すること

### マニフェストのキー

マニフェストに `[[kerning]]` の表を足す。

```toml
[[kerning]]
left = "t"
right = "o"
value = -40
```

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `left` | 必須 | | 組の前の字形の名前 |
| `right` | 必須 | | 組の後ろの字形の名前 |
| `value` | 必須 | | `left` の送り幅に足す値。-32768 以上 32767 以下の 0 でない、TOML の整数。負なら詰め、正なら広げる |

`[[kerning]]` は、[ADR 0045](0045-build-fonts-from-svg.md) の「入力の形」のマニフェストの知っているキーに加わる。
`[[kerning]]` の知らないキーと、必須のキーが無いときは、[ADR 0045](0045-build-fonts-from-svg.md) のとおり `invalid_manifest` の誤りにする。
`value` は TOML の整数でなければならず、整数に等しい浮動小数 (`-40.0` など) も `invalid_manifest` の誤りにする。

`left` と `right` は、[ADR 0045](0045-build-fonts-from-svg.md) のマニフェストの `[[glyph]]` の `name` を指す。
合字の字形と、[ADR 0046](0046-add-glyph-variants.md) の異体字の字形も指せる。
カラーグリフの層の字形 (`<name>.layer<n>`) は、マニフェストの `[[glyph]]` の `name` ではないので指せない。
GPOS は GSUB の後に当たるので、置き換えた後の字形の組にもカーニングが当たる。
`left` と `right` は同じ字形でもよい。

次のときは誤りにする。

| 場合 | 誤りのコード |
| --- | --- |
| `[[kerning]]` に必須のキーが無い | `invalid_manifest` |
| `[[kerning]]` に知らないキーがある | `invalid_manifest` |
| `left` か `right` が `.notdef` | `invalid_manifest` |
| `value` が範囲の外か 0 か、TOML の整数でない | `invalid_manifest` |
| `left` か `right` が、マニフェストに無い字形の名前を指す | `unknown_glyph` |
| 同じ `left` と `right` の組が二つある | `duplicate_kerning` |

`left` か `right` が `.notdef` なら、マニフェストに `.notdef` の `[[glyph]]` があっても無くても、`invalid_manifest` の誤りにする。
`.notdef` は字形の無い文字を示す字形で、組を調整する意味が無いからである。

`value` が 0 の組は、何も変えないのに GPOS を大きくするので、書き間違いとして誤りにする。
大文字と小文字が同じ SVG を指す別の字形のときは、大文字の字形の組も、別の `[[kerning]]` として書く。
ktav は、字形の名前から組を補わない。

### GPOS

`[[kerning]]` が一つでもあれば、出力に GPOS を書く。
GPOS は、次の一つの lookup を持つ。

- lookup は拡張の lookup で、拡張の lookup の中の型は 2 (PairPos) である。lookup の flag は 0 である。
- 部分表は format 1 で、最初の ValueFormat は `XAdvance` (0x0004)、二つ目の ValueFormat は 0 である。
- 最初の字形の Coverage と組の集合は、`left` の字形番号の昇順に並べ、集合の中の組は `right` の字形番号の昇順に並べる。
- その lookup を `kern` の機能にし、[ADR 0045](0045-build-fonts-from-svg.md) の合字と同じく、用字系 `DFLT` と `latn` の既定の言語に登録する。

GPOS の部分表は `subtable_bytes` で書き、GPOS は [ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」と同じく `write_layout` で書く。
部分表を分けても収まらずに `subtable_bytes` が誤りを返したときと、`write_layout` が誤りを返したときは、`layout_overflow` の誤りにする。

`[[kerning]]` が無ければ、GPOS を書かない。
[ADR 0045](0045-build-fonts-from-svg.md) の「出力の形」の表に、GPOS の行を「`[[kerning]]` があるときだけ」として足す。

### OS/2 の `usMaxContext`

`[[kerning]]` が一つでもあれば、OS/2 の `usMaxContext` は、[ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」の表の `usMaxContext` の行の値と 2 の、大きい方にする。
組の調整は、二つの字形を見るからである。
`[[kerning]]` が無ければ、`usMaxContext` は [ADR 0045](0045-build-fonts-from-svg.md) の値のままである。

### 公開の前の読み直し

[ADR 0045](0045-build-fonts-from-svg.md) の「書き出しと記録」は、公開の前に出力を読み直し、マニフェストと比べる。
この読み直しで、GPOS の組の集合も、マニフェストの `[[kerning]]` と比べる。
合わなければ、公開せずに `invalid_output` の誤りにする。

### 誤りのコード

[ADR 0045](0045-build-fonts-from-svg.md) の「誤り」の表に、次の行を足す。

| コード | 起きるとき |
| --- | --- |
| `duplicate_kerning` | 同じ `left` と `right` の組が二つある |

`unknown_glyph` は、カーニングでも同じ意味で使う。
`layout_overflow` は、GSUB に加えて、GPOS が `subtable_bytes` か `write_layout` の範囲に収まらないときにも使う。
`invalid_output` は、読み直した GPOS の組の集合がマニフェストと合わないときにも使う。

### 仕様書と README

仕様書の「SVG からフォントを作る」の節に、`[[kerning]]` のキーと GPOS の作り方と `duplicate_kerning` を書き、この ADR へのリンクを付ける。
README の `ktav font build` の例に、`[[kerning]]` を一つ足す。

## 実装しないこと

- ktav の中でカーニングの値を字形の輪郭から計算すること。
  値は、カーニングを計算するスクリプトのような、字形を描く側の道具が計算する。
  ktav は与えられた値をフォントに書くだけにして、計算の方式の選択を字形を描く側に残す。
- 字形の組をクラスにまとめるカーニング (PairPos の format 2)。
  人工言語のフォントの 653 組では、format 1 で足りる。
- 縦書きのカーニング (`vkrn`) と、`kern` の表 (古い形式)。
- 前の字形の位置や後ろの字形の送り幅の調整 (`XPlacement` と二つ目の ValueFormat)。
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集のマニフェストへの `[[kerning]]`。
  既存のフォントの GPOS を書き換える決まりが要るからである。
- `DFLT` と `latn` のほかの用字系への登録。

## 前の ADR のステータス

この ADR は、[ADR 0045](0045-build-fonts-from-svg.md) の次の節を補う。

- 「入力の形」: マニフェストの知っているキーに `[[kerning]]` を加える。
- 「出力の形」: 表に GPOS の行を足す。
- 「OS/2 の値」: `[[kerning]]` があるときの `usMaxContext` を決める。
- 「書き出しと記録」: 読み直しで GPOS の組の集合も比べる。
- 「誤り」: `duplicate_kerning` の行を足し、`layout_overflow` と `invalid_output` の起きるときを広げる。
- 「実装しないこと」: GPOS のカーニングを、実装することに変える。

この ADR を採択したら、[ADR 0045](0045-build-fonts-from-svg.md) のステータスに、次の六つの変更を記録する。

```json
[{"part":"入力の形","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"出力の形","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"OS/2 の値","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"書き出しと記録","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"誤り","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"},{"part":"実装しないこと","by":["docs/adr/0050-kern-pairs-in-svg-built-fonts.md"],"kind":"supplement"}]
```

[ADR 0045](0045-build-fonts-from-svg.md) のステータスは今 `accepted-pending` なので、記録した後のステータスは `superseded-pending [...]` で、配列は上の六つである。
[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) が、この ADR より先に採択されて [ADR 0045](0045-build-fonts-from-svg.md) のステータスに変更を記録していれば、その配列の最後にこの六つを足す。

## 不変条件

- I1: `[[kerning]]` が無いマニフェストの出力は、GPOS を持たない。
- I2: `[[kerning]]` があれば、出力の GPOS は、`kern` の機能に登録された lookup を一つだけ持ち、その lookup は拡張の lookup の中の型が 2 で、その機能は `DFLT` と `latn` の既定の言語にだけ登録されている。
- I3: その lookup の部分表はどれも format 1 で、最初の ValueFormat は 0x0004、二つ目の ValueFormat は 0 である。
- I4: その lookup の組の集合は、マニフェストの `[[kerning]]` の `(left の字形番号, right の字形番号, value)` の集合と等しい。
- I5: 最初の字形の Coverage と組の集合は、`left` の字形番号の昇順で、集合の中の組は `right` の字形番号の昇順である。
- I6: `probe::shape` を `features` を指定せずに呼ぶと (sofel-shape は `kern` を既定で有効にする)、`left` の字形の後ろに `right` の字形が続くとき、`left` の字形の `ShapedGlyph` の `x_advance` (フォントの単位) は、`hmtx` の送り幅に `value` を足した値である。
  組に無い二字の前の字形の `x_advance` は、`hmtx` の送り幅である。
- I7: 誤りの表の場合と、`subtable_bytes` か `write_layout` が誤りを返す場合と、読み直した GPOS の組の集合がマニフェストと合わない場合は、その誤りのコードで終わり、出力先を作らない。
- I8: 出力のフォントは、[ADR 0045](0045-build-fonts-from-svg.md) I12 のとおり、`sofel_validate::validate` の指摘が一つも無い。
- I9: `[[kerning]]` があれば、出力の OS/2 の `usMaxContext` は、[ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」の `usMaxContext` の値と 2 の、大きい方である。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `[[kerning]]` が無い | GPOS が無い | I1 |
| `[[kerning]]` が一つで、合字も `[[alternate]]` も無い | 組が一つの GPOS で、`usMaxContext` は 2 | I2, I3, I4, I8, I9 |
| `[[kerning]]` が一つで、`components` が三つの合字がある | `usMaxContext` は 3 | I9 |
| 同じ `left` に三つの `right` (マニフェストでは字形番号の降順) | 組の集合の中は字形番号の昇順 | I4, I5 |
| `left` と `right` が同じ字形の組 (`o` と `o`) | 受ける | I4, I6 |
| `left` が合字の字形 | その合字の後ろの字形との組が当たる | I4, I6 |
| `right` が [ADR 0046](0046-add-glyph-variants.md) の異体字の字形 | 受ける | I4 |
| 部分表が分かれる多くの組 (たとえば 130 個の字形のすべての組) | 部分表が二つ以上で、どれも I3 と I5 を満たし、組の集合は I4 のとおり | I3, I4, I5, I8 |
| `value` が -32768 と 32767 | そのまま書く | I4 |
| `value` が 0 | `invalid_manifest` | I7 |
| `value` が 32768 か -32769 か 1.5 | `invalid_manifest` | I7 |
| `value = -40.0` (TOML の浮動小数は、整数に等しくても誤り) | `invalid_manifest` | I7 |
| 必須のキーが無い `[[kerning]]` | `invalid_manifest` | I7 |
| 知らないキーを持つ `[[kerning]]` | `invalid_manifest` | I7 |
| `left` が `.notdef` で、マニフェストに `.notdef` の `[[glyph]]` がある | `invalid_manifest` | I7 |
| `left` が `.notdef` で、マニフェストに `.notdef` の `[[glyph]]` が無い | `invalid_manifest` | I7 |
| `right` が無い名前 | `unknown_glyph` | I7 |
| `left` がカラーグリフの層の字形の名前 (`a.layer0`。マニフェストの `name` ではない) | `unknown_glyph` | I7 |
| 同じ `left` と `right` の組が二つ (値が同じでも違っても) | `duplicate_kerning` | I7 |
| `t o` を組む (`value = -40`) | `t` の `x_advance` が送り幅より 40 小さい | I6 |
| `o t` を組む (組に無い) | `o` の `x_advance` は送り幅のまま | I6 |
| `subtable_bytes` を、誤りを返す関数に差し替える | `layout_overflow` | I7 |
| `write_layout` を、誤りを返す関数に差し替える | `layout_overflow` | I7 |
| `write_layout` を、組の一つを落とした GPOS を返す関数に差し替える | `invalid_output` | I7 |

部分表が分かれる行の組の数は例で、何組から部分表が分かれるかは、実装のときに確かめる。

## 受けいれ条件

- A1: 不変条件 I1 から I9 のテストが通る。
- A2: 仕様書と README に、`[[kerning]]` が、この ADR へのリンクとともに書かれている。
- A3: 人工言語のフォントを、カーニングを計算するスクリプトが計算したカーニングを書いたマニフェストで作り、InDesign で、カーニングの設定を「メトリクス」にして組んだとき、組の間が詰まることを、メンテナーが確かめる。

## テスト設計

- I1 から I5: `src/compose_layout.rs` の単体テストに置き、可視性は変えない。
  そこで `read_layout` ([`src/compose_layout.rs:615`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L615)) で出力の GPOS を読み、lookup の型、機能の登録、部分表の形式と ValueFormat、組の集合と並びを確かめる。
- I6: 出力のフォントを `probe::shape` で `features` を指定せずに組み、字形ごとの `x_advance` を `hmtx` の送り幅と比べる。
- I7: 誤りのマニフェストで `ktav font build` を動かし、誤りのコードと、出力先が無いことを確かめる。
  `layout_overflow` は、[ADR 0045](0045-build-fonts-from-svg.md) と同じく、テストでだけ使う差し替えの口で確かめる。
  差し替えの口は、`subtable_bytes` と `write_layout` のそれぞれを誤りを返す関数に差し替えられるようにし、二つの経路を別々に確かめる。
  読み直しの `invalid_output` は、入力では起こせない。
  `write_layout` の差し替えの口で、組の一つを落とした GPOS を返す関数に差し替え、`invalid_output` の誤りと、出力先が無いことを確かめる。
- I8: 上のどのテストのフォントでも、`sofel_validate::validate` の指摘が一つも無いことを確かめる。
- I9: 出力の OS/2 を読み、`usMaxContext` を確かめる。
- A3: 手で確かめる。

テストの名前は、`adr0050_i<番号>_<内容>` とする。

## トレードオフ

- 利点: 字形を描く側のスクリプトが計算したカーニングを、そのままフォントに入れられる。
- 利点: GPOS の書き手は、ktav に既にある `write_layout` と `PairGlyphs` を使える。
- 欠点: 字形ごとの組なので、組が多いと GPOS が大きくなる。
  形の似た字形をクラスにまとめれば小さくできるが、この ADR ではしない。
- 欠点: 大文字と小文字が同じ形でも、組を別々に書く必要がある。
  人工言語のフォントでは、組の数が大文字の分だけ増える。

## 参考文献

- [ADR 0045](0045-build-fonts-from-svg.md)
- [ADR 0046](0046-add-glyph-variants.md)
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md)
- sofel v1.0.0-rc4 の `crates/sofel-shape/src/plan.rs`: https://github.com/tett23/sofel/blob/v1.0.0-rc4/crates/sofel-shape/src/plan.rs
- OpenType GPOS, Lookup Type 2: Pair Adjustment Positioning Subtable: https://learn.microsoft.com/en-us/typography/opentype/spec/gpos
- OpenType Layout tag registry, feature `kern`: https://learn.microsoft.com/en-us/typography/opentype/spec/features_ko
