# ADR 0036: 合成フォントの GSUB を一つの作り方にまとめる

Status: accepted-pending

## 文脈

[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) は、字形を再構成する合成で、出力の `GSUB` に二つの作り方を残した。
一つは、構成フォントの `GSUB` の機能を区画ごとに写す [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則である。
もう一つは、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) より前の規則 (以下「前の規則」) で、スクリプト `DFLT` の既定の言語システムだけに、縦書きの単一置換を `vert` と `vrt2` で持たせる。
[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「使う場面」の節は、絵文字の書体のほかの構成フォントの `GSUB` が、単一置換でフラグが 0 の `vert` と `vrt2` のほかの機能を持たないとき (`GSUB` を持たないときを含む) に、前の規則を使うと決めている。
この ADR では、前の規則を使う合成設定を「前の規則の合成設定」と呼ぶ。

二つの作り方を残した理由は、今ある合成設定の出力のバイト列を変えないためだけである ([ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「トレードオフ」)。
この決まりは、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) I6 と A3 になっている。
しかし、二つの作り方は、次の食い違いを生んだ。

- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「GDEF」の節は、構成フォントのどれかが `GDEF` を持ち、出力が `GSUB` か `GPOS` を持つときに `GDEF` を作ると決めた。前の規則の合成設定でもこの条件に当たるが、`GDEF` を作ると I6 が破れる。そのため、実装と仕様書は、この条件を [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則を使う合成設定だけに当てている。
- 前の規則の合成設定の出力は、構成フォントのスクリプトと言語システムを持たない。同じ書体に `vert` のほかの機能が一つ加わるだけで、出力のスクリプトの一覧が変わる。

ktav の合成フォントには、まだ使用者がいない。
そのため、出力のバイト列をこの ADR の前と同じに保つ必要は無い。
この ADR は、前の規則をやめて、字形を再構成する合成の `GSUB` を [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則だけで作る。

この ADR の「区画」「写し」「写しの並び」は、[ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) の「区画」の節と、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「不変条件」の節の定義のとおりである。
「この ADR の前」は、コミット b3dcf91 の実装を指す。

## 調査した事項

この節は、コミット b3dcf91 のソースとテストを読んで確かめた。
実装を変えてテストを動かすことはしていない。

### 二つの作り方の分かれ目

- `src/compose_ttf.rs:249` は、絵文字の書体のほかの書体のどれかが `uses_gsub_features` (`src/compose_ttf.rs:1009`) を満たすときだけ、書体ごとの `FaceGsub` を読んで `carried_faces` を作る。`src/compose_ttf.rs:262` は、その有無を `carried` に入れる。
- `uses_gsub_features` は、`GSUB` を読めないときに偽を返し、前の規則に読めないことを報告させる (`src/compose_ttf.rs:1005`〜`1008` の文書)。
- `carried` が偽のとき、出力の `GSUB` は次のどちらかになる (`src/compose_ttf.rs:642`〜`654`)。絵文字の書体が無ければ、縦書きの置換を `vertical_gsub` (`src/compose_ttf.rs:1976`) で `DFLT` だけの表にする。絵文字の書体があれば、`compose_emoji::write_gsub` (`src/compose_emoji.rs:685`) で `DFLT` だけの表にする。どちらも、置換が無ければ `GSUB` を出さない (`src/compose_ttf.rs:644`〜`647`)。
- `carried` が偽の枝は、ほかに `src/compose_ttf.rs:407`〜`416`、`459`〜`505`、`536`〜`541` にある。
- `read_vertical_substitutions` (`src/compose_ttf.rs:1904`) は、`carried` のときも絵文字の書体の `vert` と `vrt2` を読むのに使う (`src/compose_ttf.rs:263`〜`267`、`1173`〜`1176`)。
- `GSUB` の計画 (`GsubPlan`) は、`carried` のときだけ作られる (`src/compose_ttf.rs:831`)。`src/compose_layout.rs:126`〜`128` は、構成フォントが `GPOS` を持たず計画も無いときに、`GDEF` を読まずに返る。計画があれば、`GSUB` を必ず書く (`src/compose_layout.rs:237`〜`246`)。規則の無いルックアップは、空のサブテーブルを一つ持つ (`docs/specifications.md:375`)。

### 二つの作り方の違い

前の規則は、`vert` と `vrt2` の機能が指すルックアップだけを読む (`src/compose_ttf.rs:1916`〜`1965`)。
[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則は、`GSUB` の版、すべてのルックアップの型と形式、機能が指すルックアップの有無を読み、スクリプトと言語システムを読む (`src/compose_layout.rs:607`〜`657`、`156`、`1999`)。
また、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則は `GDEF` を読み、GlyphClassDef を持たない書体のクラスを合成する。

前の規則は、縦書きの置換の先か、ベースラインか中央を基準に伸縮する調整値を持つ文字ごとに、縦向きのグリフを一つ作る (`src/compose_ttf.rs:474`〜`503`)。
[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則は、縦向きの写しを作る区画では、区画のグリフの集合のすべてのグリフに二つの写しを作る (`src/compose_ttf.rs:1194`〜`1196`)。
同じ区画で同じ元のグリフを引く二つの文字は、一つの写しを共有する (`src/compose_ttf.rs:333`〜`341`)。

### バイト列の決まりとテスト

- 出力のバイト列をこの ADR の前の版と同じに保つ決まりは、次の不変条件と受けいれ条件にある。
  - [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) I1 と A3 (絵文字の文字種を使わない合成設定)
  - [ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md) I1 と A3 (カラーグリフのテーブルを持たない合成設定)
  - [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) A3 (`BASE`、`GDEF`、`GPOS` を持たない入力)
  - [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) I6 と A3 (前の規則の合成設定)
- 出力のバイト列の SHA-256 を記録して比べるテストは、次の四つである (`rg -n '"[0-9a-f]{64}"' tests/`)。
  - `tests/compose_ttf.rs:803` の `adr0031_i1_a3_outputs_without_emoji_keep_their_bytes`
  - `tests/compose_cff.rs:274` の `adr0031_i1_a3_cff_outputs_without_emoji_keep_their_bytes`
  - `tests/compose_color.rs:488` の `adr0032_i1_a3_outputs_without_color_tables_keep_their_bytes`
  - `tests/compose_gsub.rs:1458` の `adr0035_i6_a3_vertical_only_sources_keep_their_bytes`
- 前の規則の `GDEF` の条件を確かめるテストは、`tests/compose_layout.rs:632` の `adr0034_i1_faces_without_gpos_make_no_gpos_or_gdef` である。`GDEF` を持ち `GPOS` を持たない書体の合成で、出力に `GDEF` が無いことを確かめる。
- `tests/compose_ttf.rs` と `tests/compose_cff.rs` の二つのテストは、定数の割り当てを `export` に直接渡す (`tests/compose_ttf.rs:818`、`tests/compose_cff.rs:280`)。`compose_ttf::allocate` を通すテストは、`tests/compose_color.rs:117` と `tests/compose_gsub.rs:531` などである。
- `tests/compose_color.rs:510` は、カラーグリフのテーブルを持たない合成で、`composition.json` に `color` が無いことも確かめる。
- `composition.json` は、合成設定、文字の割り当て (`allocations`)、出力のフォントの SHA-256 (`font_sha256`) などを持つ (`src/compose_ttf.rs:2453`〜`2465` の `Composition`)。そのため、出力のフォントのバイト列が変わると、`composition.json` のバイト列も変わる。
- [ADR 0011](0011-compose-font-files.md) I5 は、設定、元ファイルのバイト列、生成ツールの版が同じなら、出力のパスとバイト列が一致することを決めている。この決まりは、ktav の版をまたいだ一致を求めない。

### 前の規則に頼る文

前の規則か「[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則を使う合成設定では」の限定に頼る文は、次の箇所にある。

- `docs/specifications.md:139`〜`140`、`190`〜`192`、`234`、`301`、`324`、`326`〜`327`、`330`、`352`〜`353`
- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「GDEF」の節 (二つの限定)、「区画に属するグリフ」の節、「前の ADR の記録」の節、境界の表の I6 の行、テスト設計の I6 と A3 の行
- [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の「シーケンスの置換」の節の、出力の `GSUB` が `DFLT` だけを持つという決まりと、ほかの構成フォントの `GSUB` は `vert` と `vrt2` だけを受けつけるという決まり
- [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) の「GDEF」の節の、縦書きの置換と `ccmp` で加えるグリフを置換する側のクラスにするという決まり

README に、前の規則に当たる記述は無い (`README.md:83`〜`89` を読んだ)。

## 実装すること

### GSUB の作り方

字形を再構成する合成では、どの合成設定でも、絵文字の書体のほかの構成フォントの `GSUB` を、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則で写す。
一つの書体を既定値で丸ごと使う構成は、今と同じく字形番号とレイアウトを保ち、この ADR の対象ではない。
`GSUB` を持たない書体の区画は、元のルックアップを持たない区画として扱う。
縦向きの写しを作る区画 (ベースラインか中央を基準に伸縮する調整値を持つ区画) は、書体が `GSUB` を持たなくても、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則のとおり向きの置換を持つ。
絵文字の書体の `GSUB` は、今と同じく [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の規則で受けつけて絞り、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「ルックアップの順」で並べる。

出力の `GSUB` は、ルックアップが一つ以上あるときだけ作る。
ルックアップは、構成フォントのルックアップ、向きの置換、[ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の絵文字のルックアップである。
どれも無いときは、出力に `GSUB` を作らない。

構成フォントの `GSUB` を読めないときは、その書体を示して停止する。

次のものを削る。

- `carried` が偽の枝 (`src/compose_ttf.rs:407`〜`416`、`459`〜`505`、`536`〜`541`、`642`〜`654`)。
- `vertical_gsub` と `compose_emoji::write_gsub`。
- 二つを選ぶ `uses_gsub_features` の判定。

`read_vertical_substitutions` は、絵文字の書体の `vert` と `vrt2` を読むのに使うので残す。

### GDEF

出力の `GDEF` は、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「GDEF」の節の文のとおり、構成フォントのどれかが `GDEF` を持ち、出力が `GSUB` か `GPOS` を持つときに、版 1.2 で作る。
前の規則の合成設定が無くなるので、この条件は、字形を再構成するどの合成にもそのまま当たる。
グリフのクラスの付け方も、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「GDEF」の節の規則を、どの合成にも当てる。

構成フォントのどれも `GDEF` を持たないときは、今と同じく `GDEF` を作らない。
このとき、シェーパーは、どの区画のグリフのクラスも、元の書体を単独で使うときと同じく文字から推し量る。

### 前の規則から変わる停止

次の入力は、この ADR の前は前の規則で合成でき、この ADR の後は停止する。

- `GDEF` を持ち、`GPOS` を持たない書体で、`GDEF` が [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) の停止の条件に当たるもの (ItemVariationStore を持つ、マークの種類のクラスが 255 を超える、壊れているなど)。この ADR の前は、`GPOS` が無ければ `GDEF` を読まなかった。
- `vert` と `vrt2` から届かないルックアップに、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の停止の条件に当たる型や形式を持つ書体。この ADR の前は、`vert` と `vrt2` のルックアップだけを読んだ。
- スクリプトのタグの新旧を別々の書体が使う合成と、二つの区画が必須の機能を持つ合成 (`docs/specifications.md:405`〜`406`)。この ADR の前は、ScriptList を読まなかった。
- 縦向きの写しで、出力のグリフの数が 65,535 を超える合成。縦向きの写しを作る区画は、区画のグリフの集合のすべてのグリフに二つの写しを持つので、この ADR の前より出力のグリフが多い。

逆に、次の停止は、前の規則と一緒に無くなる。

- 前の規則の `vrt2` の対の検査 (`src/compose_ttf.rs:485`〜`488`)。
- 前の規則の `vert` の規則の衝突の検査 (`src/compose_ttf.rs:1894`)。
- 前の規則の縦書きの置換の数の上限 (`src/compose_ttf.rs:2001`)。

### 残す決まりと取り下げる決まり

次の決まりのうち、出力のフォントと `composition.json` のバイト列がこの ADR の前と一致するという部分を、この ADR で取り下げる。

- [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) I1 と A3
- [ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md) I1 と A3
- [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) A3
- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) I6 と A3

バイト列の一致が守っていた中身のうち、次のものは、この ADR の不変条件として残す。

- 絵文字の文字種を使わない合成設定で、各文字の割り当てがこの ADR の前と一致し、`composition.json` に `emoji_unicode_version` が無い ([ADR 0031](0031-add-emoji-class-to-composite-recipes.md) I1 から)。
- カラーグリフのテーブルを持たない合成設定で、出力にカラーグリフのテーブル (`COLR`、`CPAL`、`CBDT`、`CBLC`、`sbix`、`SVG `) が無く、`composition.json` に `color` が無い ([ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md) I1 から)。
- `BASE` と `GPOS` を持たない入力で、出力に `BASE` と `GPOS` が無い ([ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) A3 から)。

### テストの置き換え

「調査した事項」のバイト列を比べる四つのテストは、次のように置き換える。

- `tests/compose_ttf.rs` と `tests/compose_cff.rs` の二つは、バイト列の比較をやめ、この ADR の I1〜I5 のテストに置き換える。
- `tests/compose_color.rs` と `tests/compose_gsub.rs` の二つは、`allocate` の結果の比較と、この ADR の I6 と I7 のテストに置き換える。

`tests/compose_layout.rs:632` のテストは、この ADR の I2 の期待に合わせて書き直す。
置き換えたテストの名前は、この ADR の番号に付け直す。

### 仕様書

`docs/specifications.md` の「前の規則に頼る文」に挙げた行を、この ADR に合わせて直す。
前の規則と、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則を使う合成設定だけに当てる限定を除き、出力の `GSUB` を作る条件と、この ADR の停止の変化を書く。

### 前の ADR の記録

この ADR を採択するときに、前の ADR のステータスに次の変更を記録する。

- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md): 「使う場面」の節と I6 と A3 を、この ADR が置き換える。「GDEF」の節、「区画に属するグリフ」の節、「前の ADR の記録」の節の「この ADR の規則を使う合成設定では」の限定を、この ADR が外す。
- [ADR 0031](0031-add-emoji-class-to-composite-recipes.md): I1 と A3 のバイト列の部分を、この ADR が置き換える。「シーケンスの置換」の節の、出力の `GSUB` が `DFLT` だけを持つ決まりと、ほかの構成フォントの `GSUB` は `vert` と `vrt2` だけを受けつける決まりを、すべての合成設定で、この ADR が置き換える。
- [ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md): I1 と A3 を、この ADR が置き換える。
- [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md): A3 を、この ADR が置き換える。「GDEF」の節の、縦書きの置換と `ccmp` で加えるグリフのクラスの決まりを、すべての合成設定で、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の「GDEF」の節の規則に置き換える。

## 実装しないこと

- 絵文字の書体の `GSUB` の受けつけと絞り方を変えること。
- `GDEF` を持たない書体だけの合成設定で、`GDEF` を作ること。どの書体も `GDEF` を持たないときは、シェーパーが文字から推し量るクラスが元の書体と同じになるためである。
- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) の規則の中身 (区画のグリフの集合、ルックアップの順、スクリプトと機能の作り方) を変えること。
- 一つの書体を既定値で丸ごと使う構成を変えること。

## 不変条件

- I1: 絵文字の書体のほかの構成フォントの `GSUB` が `vert` と `vrt2` のほかの機能を持たない (`GSUB` を持たない書体を含む) 合成設定でも、出力の `GSUB` のスクリプトの一覧は、[ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) の「GPOS」の節の 1〜6 の規則を `GSUB` に当てて作った一覧と等しい。
- I2: 構成フォントのどれかが `GDEF` を持ち、出力が `GSUB` か `GPOS` を持つ合成設定では、出力は版 1.2 の `GDEF` を持つ。
- I3: 構成フォントのどれも `GDEF` を持たない合成設定では、出力は `GDEF` を持たない。
- I4: 出力が `GSUB` を持つのは、構成フォントのルックアップ、向きの置換、絵文字のルックアップのどれかがあるときだけである。
- I5: 単一置換の `vert` だけを持つ書体の区画の文字の並びを、`vert` を入れた縦組みでシェーピングすると、出力のグリフの並びは、元の書体で同じ並びをシェーピングしたグリフの並びの写しの並びと等しい。
- I6: 絵文字の文字種を使わない合成設定では、`compose_ttf::allocate` の結果がこの ADR の前と一致し、`composition.json` は `emoji_unicode_version` を持たない。
- I7: カラーグリフのテーブルを持たない合成設定では、出力はカラーグリフのテーブルを持たず、`composition.json` は `color` を持たない。
- I8: `BASE` と `GPOS` を持たない入力では、出力は `BASE` と `GPOS` を持たない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `latn` と `DFLT` を持ち、単一置換の `vert` だけを持つ書体を構成フォントにする | 出力の `GSUB` は `DFLT` と `latn` を持つ | I1 |
| どの書体も `GSUB` を持たず、ベースラインが 10% の区画がある | 出力の `GSUB` は、その区画の向きの置換を `vert` と `vrt2` に持つ | I1, I4 |
| どの書体も `GSUB` を持たず、縦向きの写しを作る区画も絵文字の書体も無い | 出力に `GSUB` が無い | I4 |
| 一つの書体が `GDEF` を持ち、どの書体も `GPOS` を持たず、`GSUB` は単一置換の `vert` だけ | 出力に版 1.2 の `GDEF` がある | I2 |
| 一つの書体が `GDEF` を持ち、どの書体も `GPOS` と `GSUB` を持たず、縦向きの写しを作る区画も無い | 出力に `GSUB` も `GDEF` も無い | I3, I4 |
| どの書体も `GDEF` を持たず、一つの書体が `GPOS` を持つ | 出力に `GDEF` が無い | I3 |
| 単一置換の `vert` だけを持つ書体の、縦書きの置換の先を持つ文字を縦組みで組む | 元の書体と同じ縦書きの字形の写しになる | I5 |
| 絵文字の文字種もカラーグリフのテーブルも使わない今ある合成のテストの入力 | 割り当ては前と同じ。`emoji_unicode_version`、`color`、カラーグリフのテーブルが無い | I6, I7 |
| `BASE` と `GPOS` を持たない書体だけの合成 | 出力に `BASE` も `GPOS` も無い | I8 |
| `GPOS` を持たず、ItemVariationStore を持つ `GDEF` の書体 | その書体を示して停止する | なし |
| `vert` から届かないルックアップに、決まりにない形式のサブテーブルを持つ書体 | その書体を示して停止する | なし |
| 構成フォントの `GSUB` を読めない | その書体を示して停止する | なし |

## 受けいれ条件

- A1: 今ある合成のテストのうち、「テストの置き換え」に挙げたもののほかを通す。期待を変えたテストがあれば、変えた理由をプルリクエストに書く。
- A2: 手で確かめる。次の二つの合成を sofel の shape で元の書体と比べ、結果をプルリクエストに書く。
  - カタログから、`GSUB` に `vert` と `vrt2` のほかの機能を持たない日本語の書体を一つ選び (選んだ書体の ID を書く)、漢字とかなの区画をベースライン 0%、半角の区画をベースライン 10% にした合成。並びは、縦組みで `vert` を入れた「ー、。「あ」」と、横組みの `Ab12`。
  - [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) A1 と同じ、Zen Kaku Gothic New と M+ 1 の合成。この ADR の前と、グリフの並びと送りが同じであることを見る。

## テスト設計

テスト用の書体は、`tests/support/layout_faces.rs` の書体を使い、テストの中でバイト列として組み立てる。
シェーピングには、開発の依存にある sofel-shape を使う。
自動テストは、実装の前に書いて失敗を確かめる。

- I1: 表の一行めと二行めの合成で、出力の `GSUB` のスクリプトの一覧と、`vert` と `vrt2` のルックアップを確かめる。
- I2、I3、I4: 表の三行めから六行めの合成で、出力の `GSUB` と `GDEF` の有無と、`GDEF` の版を確かめる。`tests/compose_layout.rs:632` のテストは、表の四行めの期待に書き直し、名前を `adr0036_i2_…` に付け直す。
- I5: 表の七行めの合成で、出力と元の書体を縦組みでシェーピングし、グリフの並びを写しの並びと比べる。ベースラインが 0% の区画と 10% の区画の両方を含める。
- I6、I7: `tests/compose_color.rs:117` と `tests/compose_gsub.rs:531` の入力で、`allocate` の結果をこの ADR の前の実装で書き出した値と比べ、`composition.json` と出力の表の一覧を確かめる。
- I8: `BASE` と `GPOS` を持たない書体の合成で、出力の表の一覧を確かめる。
- 停止の行: 表の停止する三つの入力で合成し、エラーの文に書体の ID があることと、出力先が無いことを確かめる。
- A1: `cargo test` で、上のほかの今ある合成のテストを通す。

## トレードオフ

前の規則をやめるので、今ある合成設定の出力のフォントと `composition.json` のバイト列が変わる。
ktav の合成フォントには使用者がいないので、版をまたいだバイト列の一致を保つ必要は無い。
同じ版の中での再現性は、[ADR 0011](0011-compose-font-files.md) I5 が今と同じく保つ。

前の規則で合成できた書体のうち、「前の規則から変わる停止」に挙げたものは、合成できなくなる。
これらは、`vert` と `vrt2` から届かない部分や、`GPOS` が無いときの `GDEF` に、[ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) と [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md) が扱えない内容を持つ書体である。
一つの作り方にまとめると、書体のその部分も読むことになり、扱えない内容を黙って捨てずに停止する。

一つの作り方にまとめると、絵文字の書体の無い前の規則の合成設定でも、出力の `GSUB` が構成フォントのスクリプトと言語システムを持ち、すべてのルックアップを拡張のルックアップで書く。
縦向きの写しを作る区画では、区画のすべてのグリフが二つの写しを持つ。
そのため、出力が前の規則より大きくなる。
代わりに、書体の機能が一つ加わっただけで出力の作り方が切り替わることが無くなり、`GDEF` の条件も一つの文で書ける。

`GDEF` を持つ書体の区画は、`GPOS` が無くても元のクラスを保つ。
前の規則の合成設定では、シェーパーがこれらのグリフのクラスを文字から推し量っていた。
元のクラスと推し量ったクラスが違うグリフでは、マークの扱いが元の書体を単独で使ったときに近づく。

## 参考文献

- [OpenType 仕様: GSUB](https://learn.microsoft.com/en-us/typography/opentype/spec/gsub)
- [OpenType 仕様: GDEF](https://learn.microsoft.com/en-us/typography/opentype/spec/gdef)
- [ADR 0011](0011-compose-font-files.md)、[ADR 0031](0031-add-emoji-class-to-composite-recipes.md)、[ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md)、[ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md)、[ADR 0035](0035-carry-gsub-features-in-composite-fonts.md)
