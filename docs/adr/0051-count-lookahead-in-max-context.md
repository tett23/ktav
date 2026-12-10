# ADR 0051: 語の合字の先読みを usMaxContext に数える

Status: accepted-pending

## 文脈

`ktav font build` は、出力のフォントの OS/2 の `usMaxContext` を、[ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」の表と、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) の「OS/2 の `usMaxContext`」の決まりで決める。
[ADR 0045](0045-build-fonts-from-svg.md) の表の `usMaxContext` の行は、合字の `components` の最大の長さである。
[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) は、`[[kerning]]` があれば、その値と 2 の大きい方にする。

この ADR では、仕様書の語に合わせて、`boundary = "word"` の合字を「語の合字」、`boundary = "none"` の合字 (`boundary` を書かないときを含む) を「ふつうの合字」と呼ぶ。
[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) は、語の合字を、型 6 の lookup の三つの部分表にする。
そのうちの部分表 2 は、合字の `components` を入力に持ち、後ろに、[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) の「語の字形」の集合 `W` の字形を一つ見る。
ところが、[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) は `usMaxContext` を変えていない。
そのため、今の `ktav font build` は、語の合字の後ろの一字を `usMaxContext` に数えない。

OpenType の仕様は、`usMaxContext` を、機能が見る字形の列の最大の長さとし、文脈つきの連鎖の lookup では先読みの列も数えると定める (「調査した事項」)。
今の値は、この定めより 1 小さくなることがある。
この ADR は、語の合字があるときの `usMaxContext` を、この定めに合わせる。

## 調査した事項

ktav のコードは、コミット [52d3465](https://github.com/tett23/ktav/tree/52d34657297e0c472baf9fa9b45953d033462fd7) で読んだ。

### OpenType の仕様の `usMaxContext`

OpenType 1.9.1 の OS/2 の表の頁 (https://learn.microsoft.com/en-us/typography/opentype/spec/os2) は、`usMaxContext` を次のように定める。

- フォントのどの機能についても、対象の字形の文脈の最大の長さである。
- 行分けのエンジンは、行分けに関わる変化を調べるために、どこまで先を見るかを決めるのにこの値を使える。
- 二字の組のカーニングだけを持つフォントは 2 にし、`f f i` を合字にする機能も持てば 3 にする。
- 文脈つきの連鎖の lookup では、覆われた字形と入力の列と先読みの列の長さを数える。

仕様は、後ろ読み (backtrack) の列を数えるとは書いていない。

連鎖の lookup の「覆われた字形と入力の列」は、部分表の入力の字形の数と等しい。
format 1 と 2 の部分表の `InputGlyphCount` は 1 字目を含む入力の字形の数で、入力の列には 2 字目からを書くからである。
format 3 の部分表は、入力の 1 字目の Coverage を入力の Coverage の列の 0 番目に含む。
この形は、fontTools の [`Lib/fontTools/ttLib/tables/otData.py:1271-1284`](https://github.com/fonttools/fonttools/blob/af032c141b452f47f35e93f1c5ca2004f133cdcf/Lib/fontTools/ttLib/tables/otData.py#L1271-L1284) (format 2 の `InputGlyphCount` の説明 "includes the first class" と `Input` の "start with second class") と [`otData.py:1327-1338`](https://github.com/fonttools/fonttools/blob/af032c141b452f47f35e93f1c5ca2004f133cdcf/Lib/fontTools/ttLib/tables/otData.py#L1327-L1338) (format 3 の `InputCoverage`) で確かめた。
そのため、仕様の数え方は、入力の字形の数と先読みの字形の数の和になる。

### ktav の今の計算

`glyphs::build` ([`src/glyphs.rs:172`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs.rs#L172)) が呼ぶ `build_with` ([`src/glyphs.rs:191`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs.rs#L191)) は、`usMaxContext` を次のとおりに計算する ([`src/glyphs.rs:358-366`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs.rs#L358-L366))。

1. マニフェストのすべての `[[ligature]]` の `components` の長さの最大をとる。
   `boundary` は見ない。
2. 合字が無ければ、`[[alternate]]` があるとき 1、無いとき 0 にする。
3. `[[kerning]]` があれば、2 との大きい方にする。

### 実際の出力の値

`ktav font build` を 52d3465 で release でビルドし、次のマニフェストでフォントを作った。

- `space` (U+0020)、`a` (U+0061)、`n` (U+006E)、`w_an` の四つの `[[glyph]]`。
- `components = ["a", "n"]`、`glyph = "w_an"`、`boundary = "word"` の `[[ligature]]` を一つ。

出力のフォントを fontTools の `TTFont` (コミット [af032c1](https://github.com/fonttools/fonttools/tree/af032c141b452f47f35e93f1c5ca2004f133cdcf) の `Lib`) で読んだ結果は、次のとおりである。

- OS/2 の版は 4 で、`usMaxContext` は 2 だった。
- GSUB の lookup 0 は拡張の lookup で、中身は型 6 の format 3 の部分表が三つだった。
  後ろ読み、入力、先読みの字形の数は、順に (1, 2, 0)、(0, 2, 1)、(0, 2, 0) だった。
- lookup 1 は、拡張の lookup の中の型 4 だった。
- fontTools の `maxCtxFont` は、このフォントに 3 を返した。

`maxCtxFont` ([`Lib/fontTools/otlLib/maxContextCalc.py`](https://github.com/fonttools/fonttools/blob/af032c141b452f47f35e93f1c5ca2004f133cdcf/Lib/fontTools/otlLib/maxContextCalc.py)) は、GSUB と GPOS のすべての lookup の部分表について、次の値の最大をとる。

| lookup | 値 |
| --- | --- |
| GPOS の型 1、GSUB の型 1 から 3 | 1 |
| GPOS の型 2 | 2 |
| GSUB の型 4 | 合字の成分の数 |
| GPOS の型 7、GSUB の型 5 | 入力の字形の数 |
| GPOS の型 8、GSUB の型 6 | 入力の字形の数と先読みの字形の数の和 |
| GSUB の型 8 | 1 と先読みの字形の数の和 |
| 拡張の lookup | 中の lookup の値 |

表に無い型 (GPOS の型 3 から 6) は、数えない。
型 6 の後ろ読みの字形の数は、この計算に入らない。
これは、仕様の数え方と同じである。

### ktav のほかの経路

- `ktav font edit` ([ADR 0047](0047-edit-glyphs-of-existing-fonts.md)) は、`[[alternate]]` があるときだけ 1 を `max_context` にする ([`src/glyphs/edit.rs:1037`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs/edit.rs#L1037))。
  OS/2 の版が 2 以上で表の長さが 96 バイト以上のときだけ、元のフォントの `usMaxContext` とこの値の大きい方を書く ([`src/glyphs/edit/tables.rs:224-225`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs/edit/tables.rs#L224-L225))。
  編集のマニフェストは、合字を足すキーを持たない ([ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) の「実装しないこと」)。
- `usMaxContext` を確かめる今のテストは、`tests/glyph_variants.rs` と `tests/svg_kerning.rs` (`adr0050_i9_*`) にある。
  どちらも語の合字を含まない。

### 前の ADR の実装の状態

[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) と [ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) のステータスは `accepted-pending` である。
どちらも実装は main にあり (52d3465 の [`src/glyphs.rs`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/src/glyphs.rs) の `Boundary::Word` の分岐と、`tests/word_ligatures.rs`、`tests/svg_kerning.rs`)、手で確かめる受けいれ条件だけが残っている。
この ADR は、その実装の出力を前提にする。

### 推測

`usMaxContext` を何に使うかは、組版のエンジンによる。
InDesign がこの値を使うかどうかは、確かめていない。

## 実装すること

### `usMaxContext` の値

`ktav font build` の出力の OS/2 の `usMaxContext` は、次の値の最大にする。
どれにも当たらなければ 0 にする。

| 当たるもの | 値 |
| --- | --- |
| ふつうの合字 | その `components` の長さ |
| 語の合字 | その `components` の長さに 1 を足した値 |
| `[[alternate]]` が一つでもある | 1 |
| `[[kerning]]` が一つでもある | 2 |

語の合字の値は、[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) の「lookup の作り方」の部分表 2 の入力と先読みの字形の数の和である。
この表の値は、ktav が書く GSUB と GPOS の lookup に、「調査した事項」の fontTools の表の計算を当てた値と等しい。

### 仕様書

仕様書の「SVG からフォントを作る」の `usMaxContext` の二つの段落 ([ADR 0046](0046-add-glyph-variants.md) のリンクを持つ段落と、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) のリンクを持つ段落) を、上の表のとおりの一つの段落にまとめる。
まとめた段落には、[ADR 0046](0046-add-glyph-variants.md)、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md)、この ADR へのリンクを付ける。
README は `usMaxContext` を書いていないので、変えない。

### テストの名前

[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) I9 は、この ADR の I1 に置き換わる。
そのため、I9 を確かめる今のテスト (`adr0050_i9_*`) の名前を、`adr0051_i1_*` に付け直す。
テストの中身と期待の値は変えない。

## 実装しないこと

- 出力の GSUB と GPOS を読んで `usMaxContext` を計算すること。
  ktav が書く lookup の形は、マニフェストから決まるからである。
- `ktav font edit` の `usMaxContext` の変更。
  編集のマニフェストは語の合字を足せないので、この ADR の場合が起きない。
- 型 6 の後ろ読みの字形を数えること。
  仕様は数えると書いていないからである。

## 前の ADR のステータス

この ADR は、[ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」の表の `usMaxContext` の行と、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) の「OS/2 の `usMaxContext`」を置き換える。
[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) の決まりは [ADR 0045](0045-build-fonts-from-svg.md) の行を参照するので、片方だけを置き換えると、二つの語の合字と `[[kerning]]` を持つマニフェストで値が二通りに読めるからである。
[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) は `usMaxContext` を決めていないので、変えない。

[ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」の節は `usMaxContext` 以外の行も持つ。
置き換えるのは一行だけなので、`part` を「OS/2 の値（usMaxContext の行）」とする。

この ADR を採択したら、[ADR 0045](0045-build-fonts-from-svg.md) のステータスの配列の最後に、次の要素を足す。
[ADR 0045](0045-build-fonts-from-svg.md) のステータスは今 `superseded [...]` なので、足した後も `superseded [...]` である。

```json
{"part":"OS/2 の値（usMaxContext の行）","by":["docs/adr/0051-count-lookahead-in-max-context.md"],"kind":"replace"}
```

同じく、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) のステータスを、`accepted-pending` から次の値にする。
[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) の手で確かめる受けいれ条件が残っているので、`superseded-pending` を使う。

```text
superseded-pending [{"part":"OS/2 の `usMaxContext`","by":["docs/adr/0051-count-lookahead-in-max-context.md"],"kind":"replace"}]
```

この変更の実装は、この ADR の `accepted-pending` と `accepted` で表す。

## 不変条件

- I1: `ktav font build` の出力の OS/2 の `usMaxContext` は、「`usMaxContext` の値」の表の当たる行の値の最大で、当たる行が無ければ 0 である。
- I2: `ktav font build` の出力の OS/2 の `usMaxContext` は、出力の GSUB と GPOS のすべての lookup に「調査した事項」の fontTools の表の計算を当てた値と等しい。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 合字も `[[alternate]]` も `[[kerning]]` も無い | 0 | I1, I2 |
| `[[alternate]]` だけ | 1 | I1, I2 |
| `components` が二つの、`boundary` を書かないふつうの合字だけ | 2 | I1, I2 |
| `components` が二つの、`boundary = "none"` と書いたふつうの合字だけ | 2 | I1, I2 |
| `components` が二つの語の合字だけ | 3 | I1, I2 |
| `components` が三つの語の合字だけ | 4 | I1, I2 |
| `components` が二つの語の合字と、`components` が三つのふつうの合字 | 3 | I1, I2 |
| `components` が二つの語の合字と、`components` が四つのふつうの合字 | 4 | I1, I2 |
| `components` が二つの語の合字と `[[kerning]]` | 3 | I1, I2 |
| `[[kerning]]` だけ | 2 | I1, I2 |

## 受けいれ条件

- A1: 不変条件 I1 と I2 のテストが通る。
- A2: 仕様書の `usMaxContext` の段落が、この ADR の表のとおりの一つの段落で、[ADR 0046](0046-add-glyph-variants.md)、[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md)、この ADR へのリンクを持つ。

## テスト設計

- I1: 境界の入力の表の各行のマニフェストで `ktav font build` を動かし、出力の OS/2 の 94 バイト目からの `usMaxContext` を読んで、期待の値と比べる。
- I2: 同じ出力の GSUB と GPOS を、結合テストの中で読む。
  読み方は、[`tests/word_ligatures.rs`](https://github.com/tett23/ktav/blob/52d34657297e0c472baf9fa9b45953d033462fd7/tests/word_ligatures.rs) の `lookups` と同じく、テストのコードで表のバイトを読む。
  クレートの非公開の読み取り (`compose_layout` の `read_layout`) は使わない。
  lookup の型と、拡張の lookup の中の型、型 4 の成分の数、型 6 の入力と先読みの字形の数から、「調査した事項」の表の値の最大を計算し、`usMaxContext` と比べる。
  fontTools は使わない。
- 今の `adr0050_i9_*` は、「テストの名前」のとおりに `adr0051_i1_*` に付け直し、中身はそのままで通す。
  `glyph_variants.rs` の `usMaxContext` のテストは、期待の値が変わらないので、そのまま通る。
- A2: 仕様書の段落を読み、表とリンクを確かめる。

テストの名前は、`adr0051_i<番号>_<内容>` とする。

## トレードオフ

- 利点: 語の合字を持つフォントの `usMaxContext` が、OpenType の仕様と fontTools の計算に合う。
- 利点: マニフェストから計算するので、今の計算の形を変えずに一行を足すだけで済む。
- 欠点: 後で ktav が別の形の lookup を書くと、この表もその ADR で直さなければならない。
  I2 のテストが、表と書いた lookup の食い違いを見つける。
- 欠点: `usMaxContext` を使う組版のエンジンが、この値の違いで振る舞いを変えるかは確かめていない。
  仕様の使い方どおりなら、先を見る字数が 1 増えるだけと見込む (推測)。

## 参考文献

- [ADR 0045](0045-build-fonts-from-svg.md)
- [ADR 0046](0046-add-glyph-variants.md)
- [ADR 0047](0047-edit-glyphs-of-existing-fonts.md)
- [ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md)
- [ADR 0050](0050-kern-pairs-in-svg-built-fonts.md)
- OpenType 1.9.1, OS/2 — OS/2 and Windows metrics table, `usMaxContext`: https://learn.microsoft.com/en-us/typography/opentype/spec/os2
- fontTools `Lib/fontTools/ttLib/tables/otData.py` (af032c1): https://github.com/fonttools/fonttools/blob/af032c141b452f47f35e93f1c5ca2004f133cdcf/Lib/fontTools/ttLib/tables/otData.py
- fontTools `Lib/fontTools/otlLib/maxContextCalc.py` (af032c1): https://github.com/fonttools/fonttools/blob/af032c141b452f47f35e93f1c5ca2004f133cdcf/Lib/fontTools/otlLib/maxContextCalc.py
