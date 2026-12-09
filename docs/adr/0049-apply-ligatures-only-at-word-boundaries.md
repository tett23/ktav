# ADR 0049: 語の境界でだけ当てる合字

Status: accepted-pending

## 文脈

[ADR 0045](0045-build-fonts-from-svg.md) の `ktav font build` は、`[[ligature]]` を GSUB の合字の置換 (lookup type 4) にする。
合字の置換は、前後の字形を見ずに、字形の並びが一致すればどこでも当たる。

人工言語のフォントでは、頻度の高い機能語を一字で表す専用の字形を作りたい。
機能語の綴りは、ほかの語の中にも部分の文字列として現れる。
そのため、機能語の合字は、その綴りが一つの語として立っているとき (前と後ろが語の文字でないとき) にだけ当てなければならない。
[ADR 0045](0045-build-fonts-from-svg.md) は、文脈つきの置換を実装しないことに挙げている ([ADR 0045](0045-build-fonts-from-svg.md) の「実装しないこと」)。

この ADR は、`[[ligature]]` に、語の境界でだけ当てる指定を足す。
[ADR 0045](0045-build-fonts-from-svg.md) はまだ実装していないので、この ADR は [ADR 0045](0045-build-fonts-from-svg.md) の実装の後に実装する。

## 調査した事項

ktav のコードは、コミット [26fad62](https://github.com/tett23/ktav/tree/26fad6237adbc2419d8d2ba70fff875df172b00d) で読んだ。

### 機能語の綴りがほかの語に現れる数

人工言語 (tett23/prose の `trapahi/conlang`) の字形を作る作業で、頻度の高い機能語 `an`、`ol`、`ar`、`im`、`em`、`un` を専用の字形の候補に選んだ。
その作業の報告によれば、語彙 19169 語のうち、それぞれの綴りを部分に含むほかの語の数は次のとおりだった (`grep -v -x W lex | grep -c W` で数えた)。
この数は報告から写したもので、この ADR を書くときに数え直してはいない (未確認)。

| 語 | 綴りを部分に含むほかの語 |
| --- | --- |
| `an` | 443 |
| `ol` | 189 |
| `ar` | 1262 |
| `im` | 1444 |
| `em` | 642 |
| `un` | 441 |

同じ報告によれば、その言語の語の区切りは空白と行の始めと終わりだけで、句読点は無い。
また、空白を省いた書き方も認められている。

### OpenType の仕様の部分表の処理

OpenType の仕様の Common Table Formats の Lookup table の節は、一つの lookup の部分表の処理を次の二文で決めている (2026-12-09 に curl で取得)。

> If the glyph sequence does match the pattern of a subtable, then the operations of that subtable are performed and processing of the lookup is finished—no further subtables are processed for that position in the glyph sequence.

> To move to the “next” glyph, the client skips all the glyphs that participated in the lookup operation: glyphs that were substituted/positioned as well as any other glyphs in the matched input sequence.

一つ目の文により、ある位置で部分表に一致すれば、同じ lookup の後の部分表はその位置に当たらない。
二つ目の文により、一致した入力の字形は、その lookup ではもう処理されない。
これらは、規則が何を置き換えるかを問わない。

一方、置き換えの記録が 0 個の規則を明示して認める文も、禁じる文も、Common Table Formats と GSUB のページには見つからなかった。
そのため、記録が 0 個の規則が一致として扱われることは、仕様の文では確かめていない (未確認)。
次の二つの節の実測が、この ADR の頼る振る舞いの根拠である。

### 文脈つきの置換で境界を判断する方法

Adobe の feature file の `ignore sub` は、一致しても何も置き換えない文脈つきの規則で、後の規則がその位置に当たるのを防ぐ。
2026-12-09 に、fontTools の feaLib で次の feature を持つフォントを作り、GSUB を読んだ。

```fea
@L = [a n x];
lookup W { sub a n by an; } W;
feature rlig { ignore sub @L a' n'; ignore sub a' n' @L; sub a' lookup W n'; } rlig;
```

`rlig` の lookup は、型 6 の format 3 の三つの部分表になった。
前の二つの部分表の置き換えの数 (`SubstCount`) は 0 で、最後の一つは 1 だった。
`W` は、どの機能にも登録されない型 4 の lookup になった。

そのフォントを、uharfbuzz (HarfBuzz 15.0.0) で `rlig` を有効にして組んだ結果は次のとおりだった。

| 入力 | 出力の字形 |
| --- | --- |
| `an` | `an` |
| `xan` | `x`、`a`、`n` |
| `anx` | `a`、`n`、`x` |
| `x an` | `x`、`space`、`an` |
| `an x` | `an`、`space`、`x` |
| `xanx` | `x`、`a`、`n`、`x` |
| `an an` | `an`、`space`、`an` |

そのため、HarfBuzz では、置き換えの数が 0 の規則に一致した位置に、同じ lookup の後の部分表は当たらない。
一度に組む字形の列の始めと終わりでは前後の字形が無いので、何も置き換えない規則は一致せず、合字が当たる。

### sofel-shape での実測

sofel-shape v1.0.0-rc4 (fd98015) でも、HarfBuzz と同じ結果になった。
2026-12-09 に、fontTools で次の形の三つのフォントを作り、HarfBuzz (uharfbuzz) と `ktav font shape --file` で組んだ。

- 字形の並びは、`.notdef`、`space`、`a`、`n`、`x`、`y`、`an`、`ann`、`anx` である。
- cmap は、U+0020、`a`、`n`、`x`、`y` の符号位置を、同じ名前の字形に対応させる。
- `W` に入る字形は、`.notdef` と `space` のほかの七つである。
- lookup は二つで、0 番は型 6 の lookup で `rlig` に登録し、1 番は型 4 の lookup でどの機能にも登録しない。
- 型 6 の lookup は、合字ごとに「lookup の作り方」の表の三つの部分表を、下に書く合字の順に続けて持ち、部分表 3 は 1 番の lookup を呼ぶ。

三つのフォントとも、`ktav font validate --file` で valid で、指摘は 0 件だった。

一つ目のフォントは、`a n n` と `a n` の二つの合字を、この順に持つ。
このフォントで、`an`、`ann`、`xann`、`annx`、`xan`、`anx`、`an ann`、`ann an`、`anna`、`annn`、`an n`、`x an`、`an x`、`xanx`、`an an` の 15 個を組んだ (上の表の 7 個を含む)。
すべての入力で、sofel-shape の出力は HarfBuzz と同じで、`ann` は合字になった。

二つ目のフォントは、`a n` と `a n n` の二つの合字を、この短い順に持つ。
このフォントで `ann` を組むと、`a n` の部分表 2 が `ann` の二つ目の `n` を後ろの語の字形として一致し、`ann` は合字にならなかった。
HarfBuzz と sofel-shape のどちらでも、この結果は同じだった。
そのため、合字の `components` の一方が他方の先頭を含むときは、部分表の順で結果が変わる。

三つ目のフォントは、区切りの字形を含む `a n space x` (`anx` に置き換える) と `a n` の二つの合字を、この順に持つ。
このフォントで `an xy` を組むと、先頭の `an` は合字にならなかった。
HarfBuzz と sofel-shape のどちらでも、この結果は同じだった。
そのため、区切りの字形を `components` に含む合字は、ほかの語の合字を止める。

sofel-shape のソースでは、次の三か所がこの振る舞いを作る。

- `crates/sofel-shape/src/layout/apply.rs` の 586-588 行目は、lookup の部分表を順に試し、最初に当たった部分表で止める。
- 同じファイルの 1210-1211 行目は、文脈つきの規則に一致すると、置き換えの記録を (0 個でも) 当てて、当たったと返す。
- 同じファイルの 892 行目は、一致した入力の字形の後ろへ進む。

### ktav の GSUB の書き出し

- GSUB の lookup は、`written` ([`src/compose_layout/gsub.rs:458`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout/gsub.rs#L458)) が `compose_emoji::lookup_subtables` で部分表のバイト列にする ([459 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout/gsub.rs#L459))。
  その lookup の列を、`write_layout` に渡して書く ([592 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout/gsub.rs#L592))。
- `lookup_subtables` ([`src/compose_emoji.rs:789`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L789)) は、`Lookup::Context` の規則 `ContextRule` を、一つずつ型 6 の部分表にする ([836-838 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L836-L838))。
- `ContextRule` は、前、入力、後ろの位置ごとの字形の集合と、置き換えの記録の列を持つ ([91-96 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L91-L96))。
- 部分表を書く `chain` ([917-935 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L917-L935)) は、format 3 で、前、入力、後ろの位置ごとに Coverage を一つずつ書き、記録の数と記録の列を書く。
  記録の列が空なら、記録の数に 0 を書き、記録を書かない。
  部分表の中のオフセットが 16 ビットに収まらなければ、`short` ([996 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L996)) が誤りを返し、部分表を分けない。
- Coverage は、format 1 (字形の列) と format 2 (字形番号の範囲の列) の小さい方で書く ([`src/compose_emoji.rs:971`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_emoji.rs#L971))。
  `src/compose_layout.rs` の `coverage` ([2347 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2347)) も、同じ決まりで書く。
- `write_layout` ([`src/compose_layout.rs:2625`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L2625)) は、部分表のバイト列を、拡張の lookup に包んで書く。
- `src/compose_layout.rs` の文脈つきの部分表 `OutSubtable::Chain` は、GPOS の射影でだけ作られる ([1885 行目](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L1885))。
  GSUB の書き出しは、`OutSubtable::Chain` を使わない。
- GSUB の型 6 の format 1 から 3 は、`read_chain` で読める ([`src/compose_layout.rs:1190`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/compose_layout.rs#L1190))。
- ktav は、sofel-shape で文字列を組む `probe::shape` を持つ ([`src/probe.rs:720`](https://github.com/tett23/ktav/blob/26fad6237adbc2419d8d2ba70fff875df172b00d/src/probe.rs#L720))。

そのため、GSUB の今の書き手は、この ADR の型 6 の部分表 (前か後ろに Coverage を一つ持ち、記録が 0 個か 1 個の format 3) を、手を加えずに書ける。

## 実装すること

### マニフェストのキー

`[[ligature]]` に、次のキーを足す。

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `boundary` | 任意 | `none` | `none` なら [ADR 0045](0045-build-fonts-from-svg.md) のとおりどこでも当てる。`word` なら、語の境界でだけ当てる |

`[font]` に、次のキーを足す。

| キー | 必須 | 既定 | 意味 |
| --- | --- | --- | --- |
| `word_separators` | 任意 | `["U+0020"]` | 語の区切りの文字の列。各要素は [ADR 0045](0045-build-fonts-from-svg.md) の `codepoint` と同じ範囲。列の中で一意。空の列でもよい |

次のときは、`invalid_manifest` の誤りにする。

- `boundary` が表に無い値のとき。
- `word_separators` の要素が範囲の外か、重なるとき。
- `boundary = "word"` の合字の `components` に、後の語の字形の集合 `W` に無い字形があるとき。

`word_separators` の文字に対応する字形が無くてもよい。

`components` が `W` に無い字形を含む語の合字を誤りにするのは、その合字が二つ以上の語にまたがり、ほかの語の合字を止めるからである。
その合字の部分表 2 は、同じ位置から始まる短い語の合字の部分表より前に並び、短い語の合字が当たるべき位置で一致する (「調査した事項」の sofel-shape の実測)。
先頭か末尾が `W` に無い字形の合字は、その字形の側の境界を定義できないので、同じく誤りにする。

### 語の字形

語の字形の集合 `W` は、出力のフォントの字形のうち、次のどれでもないものである。

- `.notdef`。
- カラーグリフの層の字形 ([ADR 0045](0045-build-fonts-from-svg.md) の「カラーグリフ」)。
- cmap の format 12 で、`word_separators` の符号位置に対応する字形。
- `word_separators` の符号位置を `base` とする [ADR 0046](0046-add-glyph-variants.md) の異体字シーケンスの字形。
- `W` に入らない字形を `glyph` とする [ADR 0046](0046-add-glyph-variants.md) の `[[alternate]]` の `alternate` の字形。

最後の決まりは、`W` に入らない字形が増えなくなるまで繰り返して当てる。
一つの字形が、`W` に入らない字形と `W` に入る字形の両方の `alternate` であれば、その字形は `W` に入らない。
区切りでない符号位置を持つ字形も、上の決まりに当たれば (空白の字形の `alternate` か、U+0020 を `base` とする異体字シーケンスの字形のとき)、`W` に入らない。
上のどれにも当たらない字形は、cmap の符号位置を持たなくても (合字の字形など)、`W` に入る。

語の境界とは、合字の前の字形と後ろの字形が、どちらも `W` に無いことである。
一度に組む字形の列の始めと終わりで、前か後ろの字形が無いときも、その字形は `W` に無いとみなす。

### lookup の作り方

`boundary = "word"` の合字を持つ機能ごとに、次の二つの lookup を作る。

- 型 6 の lookup を一つ作り、その機能に登録する。
- 型 4 の lookup を一つ作り、どの機能にも登録しない。
  これは、その機能の `boundary = "word"` の合字をすべて持ち、型 6 の lookup から呼ばれる。

`boundary = "none"` の合字が無い機能には、[ADR 0045](0045-build-fonts-from-svg.md) の型 4 の lookup を作らない。

型 6 の lookup は、その機能の `boundary = "word"` の合字ごとに、次の三つの部分表を、この順に続けて持つ。

| 順 | 前 | 入力 | 後ろ | 置き換えの記録 |
| --- | --- | --- | --- | --- |
| 1 | `W` | `components` の各字形 | 無し | 無し |
| 2 | 無し | `components` の各字形 | `W` | 無し |
| 3 | 無し | `components` の各字形 | 無し | 入力の 0 番目に、型 4 の lookup を当てる |

部分表 3 の記録の lookup の番号は、出力の lookup の並びでの、呼ばれる型 4 の lookup の番号である。

部分表 1 と 2 は、合字の前か後ろに語の字形があるとき、その位置で一致して何も置き換えない。
そのため、同じ lookup の後の部分表は、その位置に当たらない。
部分表 3 は、前の二つに一致しなかったとき、つまり語の境界でだけ当たる。

型 6 の lookup の中の合字の順は、次のとおりにする。

1. 先頭の字形の字形番号の小さい順。
2. 先頭の字形が同じなら、`components` の長い順。
3. 長さも同じなら、マニフェストの順。

`components` の長い順に並べるのは、`a n` と `a n n` のように一方が他方の先頭を含むとき、短い方の部分表 2 が長い方の位置で一致し、長い方を止めるからである (「調査した事項」の sofel-shape の実測)。
呼ばれる型 4 の lookup の中の合字の順は、[ADR 0045](0045-build-fonts-from-svg.md) の「合字」の順 (先頭の字形ごとに `components` の長い順、同じ長さはマニフェストの順) に従う。

lookup の並びは次のとおりにする。

1. `boundary = "word"` の型 6 の lookup を、`rlig`、`liga`、`dlig` の順に置く。
2. その後に、[ADR 0045](0045-build-fonts-from-svg.md) の型 4 の合字の lookup と、[ADR 0046](0046-add-glyph-variants.md) の lookup を、それぞれの ADR の順に置く。
3. 最後に、型 6 の lookup から呼ばれる型 4 の lookup を、`rlig`、`liga`、`dlig` の順に置く。

語の合字を音節の合字より先に当てるためである。
語の合字を後に当てると、音節の合字が先に語の綴りの一部を置き換え、語の合字が一致しなくなる。

`components` が同じ合字が二つあれば、`boundary` が同じでも違っても、[ADR 0045](0045-build-fonts-from-svg.md) のとおり `duplicate_ligature` の誤りにする。

### GSUB の書き出し

型 6 の lookup は、GSUB の今の書き手で書く。
つまり、合字ごとの三つの部分表を `compose_emoji::ContextRule` にして `compose_emoji::Lookup::Context` に並べ、`compose_emoji::lookup_subtables` で部分表のバイト列にする。
部分表 1 の `ContextRule` は前の位置に `W` を一つ持ち、部分表 2 は後ろの位置に `W` を一つ持ち、どちらも記録の列が空である。
部分表 3 は前と後ろの位置を持たず、記録を一つ持つ。

その lookup を、型 4 の lookup とともに、[ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」のとおり `write_layout` で書く。
`chain` は前、入力、後ろの Coverage と空の記録の列を書けるので、書き手に足すものは無い。
ただし、`lookup_subtables` が 16 ビットのオフセットのあふれで誤りを返したときも、`write_layout` の誤りと同じく `layout_overflow` の誤りにする。

### 出力の確かめ

[ADR 0045](0045-build-fonts-from-svg.md) の「書き出しと記録」の、公開の前の読み直しで、語の合字も確かめる。
語の合字ごとに、型 6 の lookup の三つの部分表と、呼ばれる型 4 の lookup の合字が、「lookup の作り方」のとおりかを確かめる。
合わなければ、公開せずに `invalid_output` の誤りにする。

### 仕様書と README

仕様書の「SVG からフォントを作る」の節に、`boundary` と `word_separators` のキー、語の字形の集合、lookup の作り方を書き、この ADR へのリンクを付ける。
README の `ktav font build` の例に、`boundary = "word"` の合字を一つ足す。

## 実装しないこと

- 語の境界のほかの文脈 (前の字形が特定の字形のときだけ当てる、など) の指定。
- 空白を省いた書き方での語の判断。
  語の区切りが無いので、どこが語かを字形の並びからは決められない。
- `word_separators` の既定に、句読点や空白のほかの文字を入れること。
  どの文字が語を区切るかは言語で違うからである。
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集のマニフェストへの `boundary` のキー。
  [ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の編集のマニフェストは、合字を足すキーを持たないからである。

## 前の ADR のステータス

この ADR は、[ADR 0045](0045-build-fonts-from-svg.md) の「入力の形」に `boundary` と `word_separators` のキーを、「合字」に型 6 の lookup を足す。
また、[ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」に、型 6 の lookup を `Lookup::Context` で書くことと、`lookup_subtables` の誤りを `layout_overflow` にすることを足す。
[ADR 0045](0045-build-fonts-from-svg.md) の「書き出しと記録」の読み直しに、語の合字の確かめを足す。
[ADR 0045](0045-build-fonts-from-svg.md) の「誤り」の `invalid_manifest`、`layout_overflow`、`invalid_output` に、この ADR の場合を足す。
さらに、[ADR 0045](0045-build-fonts-from-svg.md) の「実装しないこと」の「合字のほかの GSUB の置換 (文脈つきの置換など)」のうち、語の境界の文脈を、実装することに変える。
この ADR を採択したら、[ADR 0045](0045-build-fonts-from-svg.md) のステータスを次のとおりにする。

```json
superseded-pending [{"part":"入力の形","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"合字","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"GSUB の書き出し","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"書き出しと記録","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"誤り","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"},{"part":"実装しないこと","by":["docs/adr/0049-apply-ligatures-only-at-word-boundaries.md"],"kind":"supplement"}]
```

[ADR 0045](0045-build-fonts-from-svg.md) が、この ADR より先にほかの ADR (たとえば [ADR 0050](0050-kern-pairs-in-svg-built-fonts.md)「SVG から作るフォントのカーニング」) で `superseded-pending` になっていれば、その配列の最後にこの ADR の要素を足す。

呼ばれる型 4 の lookup は、[ADR 0046](0046-add-glyph-variants.md) の言う「合字の lookup」に数えないので、[ADR 0046](0046-add-glyph-variants.md) の lookup の並びの決まりは変わらず、[ADR 0046](0046-add-glyph-variants.md) のステータスは変えない。

## 不変条件

- I1: `boundary = "word"` の合字が一つも無ければ、出力の GSUB は型 6 の lookup も、どの機能にも登録されない lookup も持たず、lookup の数、型、機能の登録は [ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0046](0046-add-glyph-variants.md) の決まりのとおりである。
- I2: `boundary = "word"` の合字を持つ機能ごとに、出力の GSUB には、その機能に登録された型 6 の lookup が一つと、どの機能にも登録されない型 4 の lookup が一つある。
- I3: 型 6 の lookup は、`boundary = "word"` の合字ごとに「lookup の作り方」の表の三つの部分表を続けて持ち、合字の並びは「lookup の作り方」の順で、部分表 1 と 2 の置き換えの記録は空で、部分表 3 は入力の 0 番目に呼ばれる型 4 の lookup を当てる記録を一つ持つ。
- I4: 型 6 の lookup の前と後ろの Coverage は、語の字形の集合 `W` と等しい。
- I5: 出力の lookup の並びは、「lookup の作り方」の 1、2、3 の順である。
- I6: 出力のフォントを sofel-shape で組むと、`boundary = "word"` の合字は、前と後ろの字形がどちらも `W` に無いときに当たり、そうでないときには当たらない。
- I7: `boundary` が表に無い値か、`word_separators` の要素が範囲の外か重なるか、`boundary = "word"` の合字の `components` に `W` に無い字形があるとき、`invalid_manifest` の誤りで、出力先を作らない。
- I8: 出力のフォントは、[ADR 0045](0045-build-fonts-from-svg.md) I12 のとおり、`sofel_validate::validate` の所見が 0 件である。
- I9: `lookup_subtables` が誤りを返せば `layout_overflow`、語の合字の読み直しが合わなければ `invalid_output` で、どちらも出力先を作らない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `boundary` を書かない合字だけ | 型 6 の lookup も、登録されない lookup も無く、lookup は [ADR 0045](0045-build-fonts-from-svg.md) のとおり | I1 |
| `boundary = "word"` の合字が一つ (`a n` を `w_an` に) | 型 6 と型 4 の lookup が一つずつ | I2, I3, I5, I8 |
| 同じ機能の `boundary = "word"` の合字が二つで、片方の `components` がもう片方の先頭を含む (`a n` と `a n n`) | `a n n` の三つの部分表が先に並ぶ | I3 |
| 先頭の字形が違う二つの `boundary = "word"` の合字で、マニフェストでは字形番号の大きい先頭の合字が先 | 字形番号の小さい先頭の合字の部分表が先に並ぶ | I3 |
| `rlig` と `liga` の両方に `boundary = "word"` の合字 | 型 6 の lookup が `rlig`、`liga` の順で、型 4 の lookup も同じ順で最後に並ぶ | I2, I5 |
| `boundary = "word"` の合字と、ふつうの合字の両方 | 型 6 の lookup が、ふつうの合字の lookup より前 | I5 |
| `word_separators` を書かない | `W` は空白の字形のほかのすべての字形 (`.notdef` と層を除く) | I4 |
| `word_separators = []` | `W` は `.notdef` と層のほかのすべての字形 | I4 |
| 符号位置を持たない字形 (合字の字形) | `W` に入る | I4 |
| U+0020 を `base` とする異体字シーケンスの字形 | `W` に入らない | I4 |
| 空白の字形を `glyph` とする `[[alternate]]` の `alternate` の字形と、その字形を `glyph` とする `[[alternate]]` の `alternate` の字形 | どちらも `W` に入らない | I4 |
| 空白の字形と `a` の両方を `glyph` とする `[[alternate]]` の、同じ `alternate` の字形 | `W` に入らない | I4 |
| U+00A0 を符号位置に持つ字形が、空白の字形の `alternate` か、U+0020 を `base` とする異体字シーケンスの字形 (`word_separators` は既定) | `W` に入らない | I4 |
| `an` を組む | `w_an` | I6 |
| `xan`、`anx`、`xanx` を組む | 合字は当たらない | I6 |
| `x an`、`an x`、`an an` を組む | 語の `an` だけが `w_an` になる | I6 |
| `a n` と `a n n` の両方があり、`ann` と `an` を組む | `ann` は `w_ann`、`an` は `w_an` | I6 |
| `a n` と `a n n` の両方があり、`xann`、`annx`、`annn` を組む | 合字は当たらない | I6 |
| `a n` と `a n n` の両方があり、`an ann` を組む | `w_an`、`space`、`w_ann` | I6 |
| `feature = "dlig"` の `boundary = "word"` の合字 `a n` で、`dlig` を有効にして `an` と `xan` を組む | `an` は `w_an` で、`xan` には当たらない | I6 |
| `boundary = "words"` | `invalid_manifest` | I7 |
| `word_separators` に同じ符号位置が二つ | `invalid_manifest` | I7 |
| `word_separators` に `U+D800` | `invalid_manifest` | I7 |
| `components` に空白の字形を含む `boundary = "word"` の合字 (`a n space x`) | `invalid_manifest` | I7 |
| マニフェストに `.notdef` の字形があり、`components` に `.notdef` を含む `boundary = "word"` の合字 | `invalid_manifest` | I7 |
| 差し替えの口で、`lookup_subtables` を誤りを返す関数に差し替える | `layout_overflow` | I9 |
| 差し替えの口で、語の合字の確かめを合わない結果を返す関数に差し替える | `invalid_output` | I9 |
| `components` が同じで、`boundary` だけが違う二つの合字 | `duplicate_ligature` | [ADR 0045](0045-build-fonts-from-svg.md) |

## 受けいれ条件

- A1: 不変条件 I1 から I9 のテストが通る。
- A2: 仕様書と README に、`boundary` と `word_separators` が、この ADR へのリンクとともに書かれている。
- A3: `boundary = "word"` の合字を持つフォントを作り、HarfBuzz (uharfbuzz) と InDesign で、境界の表の I6 の入力を組んで、同じ結果になることを、メンテナーが確かめる。

## テスト設計

- I1: [ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0046](0046-add-glyph-variants.md) のテストのマニフェストからフォントを作り、出力の GSUB を `read_layout` で読む。
  型 6 の lookup と、どの機能にも登録されない lookup が無いことと、lookup の数、型、機能の登録が [ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0046](0046-add-glyph-variants.md) の決まりのとおりであることを確かめる。
- I2, I3, I4, I5: 出力の GSUB を `read_layout` で読み、lookup の型、登録、部分表の数と順と中身、Coverage の字形、lookup の並びを確かめる。
- I6: 出力のフォントを `probe::shape` で組み、境界の表の入力ごとに、出力の字形番号の列を、マニフェストの順から求めた字形番号と比べる。
  `dlig` の合字の行は、`dlig` を有効にして組む。
- I7: 誤りのマニフェストで `ktav font build` を動かし、誤りのコードと、出力先が無いことを確かめる。
- I8: 上のどのテストのフォントでも、`sofel_validate::validate` の所見が 0 件であることを確かめる。
- I9: [ADR 0045](0045-build-fonts-from-svg.md) I10 のテストの差し替えの口を、`lookup_subtables` と語の合字の確かめにも通す。
  それぞれを差し替えて `ktav font build` を動かし、誤りのコードと、出力先が無いことを確かめる。
- A3: 手で確かめる。
  HarfBuzz は、uharfbuzz でフォントを組んで出力の字形を比べる。
  InDesign は、境界の表の I6 の入力を組み、字形パネルか画面で合字の有無を見る。

テストの名前は、`adr0049_i<番号>_<内容>` とする。

## トレードオフ

- 利点: 機能語の専用の字形が、ほかの語の中で誤って当たらない。
  合字の字形に空白を含めずに済むので、一度に組む字形の列の終わりの語にも当たる。
- 利点: 文脈つきの置換の書き手は、ktav に既にある GSUB の書き手 (`Lookup::Context` と `chain`) を使える。
- 欠点: 型 6 の lookup の前と後ろの Coverage は、フォントのほとんどの字形を持つ。
  合字の数を `n` とすると、`W` の Coverage が `2n` 個になり、GSUB が大きくなる。
  ただし、Coverage は字形番号の範囲の形式で書かれうるので、一つの Coverage の大きさは字形の数ではなく、区切りの字形と層の字形で `W` の字形番号の並びが切れる数で決まる。
- 欠点: 置き換えの記録が 0 個の規則が後の部分表を止める振る舞いは、仕様の文では確かめきれていない。
  一致した部分表で lookup の処理が終わることは仕様の文にあるが、記録が 0 個の規則を認める文は見つからなかった (未確認)。
  確かめた組版の実装は HarfBuzz と sofel-shape で、InDesign は未確認である。
  ほかの組版の道具で違えば、語の中で合字が当たるか、まったく当たらない。
  A3 で InDesign を確かめる。
- 欠点: 一度に組む字形の列が、フォントの切り替わりなどで語の途中で分かれると、語の途中でも列の端になり、語の合字が当たる。
- 欠点: 空白を省いて書いた文では、語の合字は当たらない。

## 参考文献

- [ADR 0045](0045-build-fonts-from-svg.md)
- [ADR 0046](0046-add-glyph-variants.md)
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md)
- OpenType Common Table Formats, Lookup table: https://learn.microsoft.com/en-us/typography/opentype/spec/chapter2
- OpenType GSUB, Chained Contexts Substitution Format 3: https://learn.microsoft.com/en-us/typography/opentype/spec/gsub
- Adobe OpenType Feature File Specification, `ignore` substitution rules: https://adobe-type-tools.github.io/afdko/OpenTypeFeatureFileSpecification.html
- sofel-shape v1.0.0-rc4 の `crates/sofel-shape/src/layout/apply.rs`: https://github.com/tett23/sofel/blob/fd98015e8fb2399c91abb00666a9c2ee04f02b70/crates/sofel-shape/src/layout/apply.rs
