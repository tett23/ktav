# ADR 0043: `font inspect` で絵文字の覆い方と、絵文字の書体として使えるかを返す

Status: superseded-pending [{"part":"A1 のテスト設計（Apple Color Emoji を表示する候補）","by":["docs/adr/0057-preview-apple-color-emoji-on-macos.md"],"kind":"replace"}]

## 文脈

Aleph は、合成フォントの絵文字の書体 ([ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の `emoji`) を選ぶ画面で、候補を絵文字を持つ書体に絞りたい。
また、`compose` が受け付けない書体を、合成を始める前に断りたい。

今の `ktav font inspect` は、`cmap` の文字数と、アウトラインとカラーの表の有無を返す。
どの文字を持つかと、絵文字を何字持つかは返さない。
表の有無はフェイスの単位なので、アウトラインとカラーの両方の表を持つ書体では、絵文字がどちらで描けるかが分からない。
この ADR は、`font inspect` に絵文字の覆い方の要約と、絵文字の書体として `compose` が受け付けるかの判定を足す。

## 調査した事項

コードは、コミット [728d4e9](https://github.com/tett23/ktav/tree/728d4e974e01924be7106c3eea087e33e06a72d3) で読んだ。

### 絵文字の文字種

- [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の「絵文字の文字種の対象」は、Unicode 18.0.0 の `emoji-data.txt` で `Emoji` か `Emoji_Component` を持ち、六つの文字種の分類表に無い符号位置を対象とし、1,521 個の符号位置を版を固定した表としてソースに持つと決めている。
- その表は [`src/compose/emoji_18.rs`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose/emoji_18.rs) の `TARGETS` で、`in_emoji_class` が引く。
  版は同じファイルの `UNICODE_VERSION` (`"18.0.0"`) である。
- `TARGETS` の範囲の大きさを足すと 1,521 になった。
  確かめたコマンドは次のとおりである。

  ```sh
  $ awk '/^const TARGETS/{f=1;next} f&&/^\];/{exit} f' src/compose/emoji_18.rs | rg -o '0x[0-9A-F]+, 0x[0-9A-F]+' | awk -F', ' '{s+=strtonum($2)-strtonum($1)+1} END{print s}'
  1521
  ```

- 文字種は一つの符号位置の単位で決まる。
  ZWJ の並び、異体字セレクター、キーキャップ、国旗などの並びは、合成の GSUB の側で扱う ([ADR 0035](0035-carry-gsub-features-in-composite-fonts.md)、[ADR 0036](0036-unify-composite-gsub-construction.md))。
- 合成の記録の `emoji_unicode_version` には、この `UNICODE_VERSION` を書く ([`src/compose_ttf.rs:2348`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L2348))。

### 合成のモジュールと WASI

- 合成のモジュール (`compose_color`、`compose_emoji`、`compose_ttf` など) は、Apple と Linux の対象でだけコンパイルする ([`src/lib.rs:7-18`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/lib.rs#L7-L18))。
- `font inspect` は、WASI 版の CLI でも使える ([`docs/specifications.md:620`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L620))。
- そのため、WASI では、合成の検査と `ColorFace` を `font inspect` から呼べない。

### `compose` が絵文字の書体に行う検査

`compose` は、`compose_ttf::allocate` を呼んだ後に `compose_ttf::export` を呼ぶ ([`src/library.rs:381-382`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L381-L382))。
そのため、書体の検査は、次の `allocate` の検査、`open_face` の検査、`ColorFace::read` の順に行われ、最初に当たったものが誤りになる。

`allocate` ([`src/compose_ttf.rs:46-63`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L46-L63)) は、合成の設定の書体ごとに、次の順に検査する。

- フェイスを開けないか、`cmap` の表を読めない。
  code は `invalid_composition_font` で、文は読みの誤りの文である。
- `compose` の選び方で、使える Unicode のサブテーブルが無い。
  code は `unsupported_composition_cmap` で、文は `The selected face has no supported Unicode cmap.` である。

`allocate` の誤りの文の前には、`edition_error` が `<フォント ID> (edition <版>): ` を付ける ([`src/library.rs:1249-1254`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L1249-L1254))。

次に、`export` は、合成の設定の書体ごとに `open_face(source, emoji)` を呼ぶ ([`src/compose_ttf.rs:230-236`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L230-L236))。
`open_face` ([`src/compose_ttf.rs:1201-1279`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1201-L1279)) は、書体について、次の順に検査する。

- フェイスを開けない (`FontRef::from_index` の誤り)。
- モノクロのビットマップの表 (EBDT、EBLC、EBSC、bdat、bloc) がある。
- 合成が扱わない表か、重複した表がある。
- COLR があって CPAL が無い。CBDT と CBLC の片方だけがある。
- 必須の表が欠けている。glyf と loca がそろった組と `CFF ` が、両方あるか両方無い (CBDT か sbix を持ち、アウトラインの表を持たない書体は除く) ([`src/compose_ttf.rs:1257`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1257))。`vhea` と `vmtx` の片方だけがある。
- `cmap` の表か、そのサブテーブルを読めない。
- `emoji` が真のときに、`compose_emoji::check_variation_sequences` ([`src/compose_emoji.rs:22-55`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_emoji.rs#L22-L55)) が、受けない異体字の並びを見つける。
  `emoji` が偽のときは、format 14 のサブテーブルを誤りにする。
- head の表を読めないか、`unitsPerEm` が 16 から 16384 の外にある (`head_units`、[`src/compose_ttf.rs:1277`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1277)、[`src/compose_ttf.rs:1717-1723`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1717-L1723))。

`open_face` の誤りの code は、どれも `unsupported_composite_font` である ([`src/compose_ttf.rs:1730-1736`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1730-L1736))。
表の検査の文は `Face <フォント ID> has …` の形で、フォント ID を含む。
異体字の並び、`unitsPerEm`、読みの誤りの文は、フォント ID を含まない。
`unitsPerEm` の誤りの文は `The face has invalid units per em.` である ([`src/compose_ttf.rs:1717-1723`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1717-L1723))。
`compose` は、`open_face` の誤りに `attributed_error` でフォント ID を付けるが、文は変えない ([`src/compose_ttf.rs:1106-1112`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L1106-L1112))。
これらの検査は `Source` を受け取る内部の関数の中にあり、書体を一つだけ調べる形では呼べない。

`open_face` の後に、`export` は二つのカラーの検査を行う。

- カラーの表を持つ書体が二つ以上あれば、誤りにする ([`src/compose_ttf.rs:245-250`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L245-L250))。
  この検査は、合成の設定に依る。
- カラーの表を持つ書体では、`ColorFace::read` ([`src/compose_color.rs:141`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_color.rs#L141)) でカラーの表を読み、読めなければ誤りにする ([`src/compose_ttf.rs:251-258`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L251-L258))。
  code は `unsupported_composite_font` である ([`src/compose_color.rs:1464-1470`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_color.rs#L1464-L1470))。

絵文字の書体だけを使う設定では、`allocate` は、選んだサブテーブルにある文字のうち、`in_emoji_class` が真のものを集める ([`src/compose_ttf.rs:69`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L69))。

### `compose` のサブテーブルの選び方と、`character_count` との違い

`compose` は、`best_unicode_characters` ([`src/compose_ttf.rs:128-143`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L128-L143)) で文字を集める。

- `Cmap::best_subtable` ([`src/font_data.rs:558-576`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/font_data.rs#L558-L576)) は、(3, 0)、(3, 10)、(0, 6)、(0, 4)、(3, 1)、(0, 3)、(0, 2) の順に、format が 0、4、6、10、12、13 のサブテーブルを一つ選ぶ。
- 選んだものが記号 (3, 0) か Mac Roman のときは、使えるサブテーブルが無いとする。
- 対からグリフ 0 を除く。
- `numGlyphs` 以上のグリフ ID の対は、format 12 と 13 では除き、format 0、4、6、10 では残す ([`src/font_data.rs:630-653`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/font_data.rs#L630-L653))。

今の `font inspect` の `character_count` ([`src/probe.rs:580-602`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/probe.rs#L580-L602)) は、選び方が違う。

- (3, 10)、(0, 6)、(0, 4)、(3, 1)、(0, 3)、(0, 1)、(0, 0) の順に、読めるサブテーブルを一つ選ぶ。format は絞らない。
- 記号 (3, 0) と (0, 2) を選ばず、(0, 1) と (0, 0) を選ぶ。
- グリフ ID の上限を渡さないので、format 12 と 13 でも `numGlyphs` 以上の対を残す。
- サブテーブルが無いときは 0 を返し、`cmap` を読めないときは `null` を返す ([`src/probe.rs:554-557`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/probe.rs#L554-L557))。

`character_count` がグリフ 0 への対を数えるかは、未確認である。
`font_data` の `pairs` の注釈と、sofel の `mappings` の注釈は、グリフ 0 を除くと書いている。

### 今の `font inspect`

- フェイスごとの結果は `FaceInspection` ([`src/probe.rs:59-79`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/probe.rs#L59-L79)) で、`character_count`、`outlines`、`color` を持つ。
- `outlines` は glyf、`CFF `、CFF2 の、`color` は COLR、CBDT、sbix、`SVG ` の、表の有無だけを返す。
- 字形ごとのカラーの読みは、合成の [`src/compose_color.rs`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_color.rs) の `ColorFace` にある。
  COLR の v0 と v1 のベースの字形、CBDT と sbix のビットマップ、SVG の文書を、グリフ ID ごとに引ける。
- 人が読める出力は、フェイスごとに `Face N` の行の後に、`  <キー>: <値>` の行を表の順に書き、`character_count`、`outlines`、`color` の行が続く ([`src/bin/ktav.rs:988-1002`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L988-L1002))。
  この形は [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) が決め ([`docs/adr/0033-inspect-validate-shape-and-render-font-files.md:201-203`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/adr/0033-inspect-validate-shape-and-render-font-files.md#L201-L203))、[ADR 0037](0037-settle-font-probe-details.md) I5 が、値の無いキーを `none` と書き、行を空白で終えないと決めている ([`docs/adr/0037-settle-font-probe-details.md:160`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/adr/0037-settle-font-probe-details.md#L160))。

### 実行した例

ktav を 728d4e9 でビルドし、macOS の Apple Color Emoji を調べた。

```sh
$ ktav font inspect --file "/System/Library/Fonts/Apple Color Emoji.ttc" --face 0 --json
```

出力の一部は `"glyph_count":3844`、`"character_count":1469`、`"outlines":["glyf"]`、`"color":["sbix"]` だった。
この書体は glyf と sbix の両方の表を持つので、今の出力からは、絵文字がアウトラインとカラーのどちらで描けるかが分からない。

## 実装すること

### `emoji` の欄

`font inspect` のフェイスごとの結果に、`emoji` の欄を足す。
値は次の欄を持つ。

| 欄 | 値 |
| --- | --- |
| `unicode_version` | 数えた文字種の表の Unicode の版。今は `"18.0.0"` |
| `class_size` | 絵文字の文字種の符号位置の数。今は 1,521 |
| `mapped` | 絵文字の文字種の符号位置のうち、`compose` の選び方で選んだサブテーブルの対にあるものの数 |
| `outline` | `mapped` に数えた符号位置のうち、字形がアウトラインを持つものの数。アウトラインの表を読めないときは `null` |
| `color` | `mapped` に数えた符号位置のうち、字形がカラーの字形を持つものの数。カラーの表を読めないときは `null` |
| `composable` | `compose` が、この書体を絵文字の書体として受け付けるかの判定 |

`mapped` は、`compose` と同じ `best_unicode_characters` で集めた文字を数える。
`character_count` の選び方は使わない。
そのため、`mapped` は、絵文字の書体だけを使う設定で、`compose` が絵文字の書体から集める文字の数に等しい ([`src/compose_ttf.rs:69`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L69))。

`emoji` の値は、次のときに `null` にする。

- フェイスを開けない。
- `cmap` の表を読めない。
- `compose` の選び方で、使える Unicode のサブテーブルが無い。
- WASI 版で動いている。

`cmap` の表を読めないときに `character_count` は `null`、サブテーブルが無いときに `character_count` は 0 になるが、どちらのときも `emoji` は `null` である。

WASI の分岐は、合成の検査を呼ぶ部分と、その結果から `emoji` の欄を決める純粋な関数に分ける。
純粋な関数は、合成の検査の結果を `Option` で受け、無いときはどの書体でも `null` を返す。
`cfg(target_os = "wasi")` の分岐は、WASI でこの関数に無しを渡すことだけを受け持つ。
純粋な関数は WASI に依らないので、どの対象でもコンパイルしてテストできる。

字形がアウトラインを持つとは、次のどれかである。

- glyf の字形で、データの長さが 0 でなく、輪郭の数が 0 でない。
- `CFF ` か CFF2 の字形で、輪郭を一つ以上描く。

アウトラインの表を読めないときは、`outline` を `null` にする。
読めないとは、次のどれかである。

- glyf の表を持ち、loca の表を持たない。
- head の表を読めず、loca の形式が分からない。
- `CFF ` か CFF2 の表を読めない。

字形がカラーの字形を持つとは、次のどれかである。
判定は、合成と同じく `ColorFace` の読みを使う。

- COLR の v0 でレイヤーを一つ以上持つベースの字形か、v1 のベースの字形である。
- CBDT か sbix のどれかのストライクに、その字形のビットマップがある。
- `SVG ` の文書が、その字形を含む。

`numGlyphs` 以上のグリフ ID の字形は、アウトラインもカラーの字形も持たないとする。
一つの符号位置が、`outline` と `color` の両方に数えられることがある。
どちらにも数えられないこともある (空の字形)。

カラーの表を持つ書体で `ColorFace::read` が誤りを返したときは、`color` を `null` にする。
このとき、`composable` の `reason` は、下の `composable` の欄の順で最初に当たった検査のものである。
`reason` が `unsupported_color` になるのは、それより前の検査に当たらないときだけである。
ほかの欄は、続けて数える。

### `composable` の欄

`composable` は、`accepted` (真か偽)、`reason`、`message` を持つ。
受け付けるときは、`reason` と `message` を `null` にする。
受け付けないときは、`reason` に次のどれかを入れる。
表は、`allocate` の検査、`open_face` の検査、`ColorFace::read` の順に並べた。

| `reason` | 当たる検査 |
| --- | --- |
| `unreadable` | フェイスを開けないか、`cmap` の表、サブテーブル、head の表を読めない |
| `unsupported_cmap` | `compose` の選び方で、使える Unicode のサブテーブルが無い |
| `monochrome_bitmap` | モノクロのビットマップの表がある |
| `unsupported_table` | 合成が扱わない表か、重複した表がある |
| `missing_companion_table` | COLR と CPAL、CBDT と CBLC の組の片方だけがある |
| `incomplete_tables` | 必須の表、アウトラインの表、縦の寸法の表の組が欠けている |
| `variation_sequence` | 受けない異体字の並びがある |
| `invalid_units_per_em` | head の `unitsPerEm` が 16 から 16384 の外にある |
| `unsupported_color` | カラーの表を持ち、`ColorFace::read` が誤りを返す |

`unreadable` は、`allocate` の検査 (フェイスを開けない、`cmap` の表を読めない) と、`open_face` の検査 (サブテーブル、head の表を読めない) の両方で当たる。

`emoji` が `null` になる場合には、`composable` も出ない。
そのため、`unsupported_cmap` と、フェイスを開けないときと `cmap` の表を読めないときの `unreadable` は、`font inspect` の出力には出ず、`compose` の誤りにだけ出る。

判定には、書体だけで決まる `compose` の検査を一つの関数に切り出し、`compose` と `font inspect` の両方から呼ぶ。
関数は、書体のバイト列とフェイスの番号を受け取り、今の `compose` と同じ次の順に検査する。

1. `allocate` の検査。フェイスを開けないか `cmap` の表を読めないときは `unreadable`、使える Unicode のサブテーブルが無いときは `unsupported_cmap` とする。
2. `open_face` の、`emoji` が真のときの検査。`open_face` と同じ順に行い、`check_variation_sequences` と `head_units` を含む。
3. カラーの表を持つ書体の `ColorFace::read`。誤りを返すときは `unsupported_color` とする。

カラーの表を持つ書体の数の検査 ([`src/compose_ttf.rs:245-250`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/compose_ttf.rs#L245-L250)) は、合成の設定に依るので切り出さない。
関数は、最初に当たった検査の `reason` と文と、今の `compose` がその検査に付ける code を返す。
`compose` は、`allocate` が絵文字の書体を開く箇所で、この関数を呼ぶ。
そのため、絵文字の書体だけが誤りを持つ設定では、`compose` の誤りは今と同じである。
ほかの書体も誤りを持つ設定では、どの書体の誤りを返すかが今と変わることがある。

関数の文は、今の文が `Face <フォント ID>` で始まる表の検査では、その頭を `The face` に替えたものとする。
例えば、EBDT を持つ書体では、関数の文は `The face has the monochrome bitmap table EBDT, which composite fonts do not carry.` である。
ほかの検査では、関数の文は今の `compose` の文と同じである。
`font inspect` の `message` は、関数が返した文そのものである。

`compose` の誤りの code と文は、今と同じにする。
表の検査では、`compose` は関数の文の頭の `The face` を `Face <フォント ID>` に替える。
例えば、フォント ID が `noto-emoji` の EBDT を持つ書体では、`compose` の文は `Face noto-emoji has the monochrome bitmap table EBDT, which composite fonts do not carry.` で、今と同じである。
ほかの検査では、`compose` は関数の文をそのまま使う。
`allocate` の検査の文には、今と同じく `edition_error` が `<フォント ID> (edition <版>): ` を前に付ける。

`composable` は、書体を一つだけ見て決まる検査だけを判定する。
合成の設定に依る検査 (ほかの書体との組み合わせ、カラーの書体の数、字形の数の上限など) は含まない。

### 人が読む出力

`--json` の無い出力では、各フェイスの `  color:` の行の直後に、`  emoji:` の行を足す。
形は [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の `  <キー>: <値>` と、[ADR 0037](0037-settle-font-probe-details.md) I5 に従う。
受け付けるときは、`  emoji: 1400 of 1521 (Unicode 18.0.0), outline 0, color 1400, composable` のように書く。
数に桁の区切りを入れない。
受け付けないときは、`composable` の代わりに `not composable (<reason>)` と書く。
`outline` が `null` のときは `outline none` と書く。
`color` が `null` のときは `color none` と書く。
`emoji` が `null` のときは `  emoji: none` と書く。

### 仕様書と README

仕様書の `inspect` の節に、`emoji` の欄と、数え方と、`composable` の範囲と、WASI で `null` になることを書く。
README に `font inspect` の説明があれば、そこにも書く。

## 実装しないこと

- 並び (ZWJ、異体字セレクター、キーキャップ、国旗) の覆い方を数えること。
- 絵文字の文字種の表を、Unicode の新しい版に変えること。
- 字形を描いて、見た目が空でないかを確かめること。
- 合成の設定に依る検査を、`font inspect` で行うこと。
- WASI で絵文字の覆い方を数えること。
- `character_count` の選び方を、`compose` の選び方に揃えること。

## 不変条件

I1 から I8 と I10 は、macOS と Linux で成り立つ性質である。
I9 は、どの対象でも成り立つ。

- `I1`: `emoji` が `null` でないとき、`outline` は `null` か `mapped` 以下で、`color` は `null` か `mapped` 以下で、`mapped` は `class_size` 以下である。
- `I2`: `emoji` が `null` でないとき、`mapped` は、同じ書体とフェイスの `best_unicode_characters` の文字のうち、`in_emoji_class` が真のものの数に等しい。
- `I3`: `emoji` が `null` でないとき、同じバイト列とフェイスでは、切り出した関数が返す `reason` (受け付けるときは無し) と、`font inspect` の `composable.reason` が等しい。`emoji` が `null` のとき、切り出した関数の `reason` は `unreadable` か `unsupported_cmap` である。
- `I4`: `emoji` が `null` でなく `composable.accepted` が偽の書体を絵文字の書体にし、ほかの書体を受け付けるものにした `compose` は誤りで終わる。その文は、今の文が `Face <フォント ID>` で始まる表の検査では `composable.message` の頭の `The face` を `Face <フォント ID>` に替えたものに等しく、ほかの検査では `composable.message` に等しい。
- `I5`: `emoji` の欄を足しても、`font inspect` の既にある欄の値は変わらない。
- `I6`: `unicode_version` は、合成の記録の `emoji_unicode_version` と等しい。
- `I7`: `emoji` が `null` であることと、フェイスを開けないか、`cmap` の表を読めないか、`compose` の選び方で使える Unicode のサブテーブルが無いことは、同値である。
- `I8`: `emoji` が `null` でなく、カラーの表を持つ書体で `ColorFace::read` が誤りを返すとき、`color` は `null`、`mapped` は数、`outline` は数か `null` で、`composable.reason` は、それより前の検査に当たらないときに限り `unsupported_color` である。
- `I9`: `emoji` の欄を決める純粋な関数は、合成の検査の結果を受けないとき (WASI 版)、どの書体でも `null` を返す。
- `I10`: 人が読める出力では、各フェイスの `  color:` の行の直後の行が `  emoji: ` で始まり、空白で終わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 絵文字の文字種の符号位置を持たない書体 | `mapped`、`outline`、`color` が 0 | I1, I2 |
| 絵文字の文字種の符号位置を一つだけ持つ glyf の書体 | `mapped` が 1、`outline` が 1、`color` が 0 | I1, I2 |
| 一つの符号位置をグリフ 0 に対応させる書体 | `mapped` に数えない | I2 |
| format 12 で、符号位置を `numGlyphs` 以上のグリフ ID に対応させる | `mapped` に数えない | I2 |
| format 4 で、符号位置を `numGlyphs` 以上のグリフ ID に対応させる | `compose` と同じく `mapped` に数え、`outline` と `color` に数えない | I1, I2 |
| 輪郭が 0 の glyf の字形に対応する符号位置 | `mapped` に数え、`outline` に数えない | I1, I2 |
| glyf と sbix の両方を持ち、glyf の字形が空の書体 | `outline` が 0、`color` が `mapped` と等しい | I1 |
| COLR の v0 と glyf の輪郭を両方持つ字形 | `outline` と `color` の両方に数える | I1 |
| 六つの文字種の分類表にある `©` (U+00A9) だけを持つ書体 | `mapped` が 0 | I2 |
| EBDT を持つ書体 | `accepted` が偽、`reason` が `monochrome_bitmap`、`message` が `The face has the monochrome bitmap table EBDT, which composite fonts do not carry.`。`compose` の文は、`message` の頭の `The face` を `Face <フォント ID>` に替えたもの | I3, I4 |
| COLR があって CPAL が無い書体 | `reason` が `missing_companion_table` | I3, I4 |
| 既定でない異体字の並びを持つ書体 | `reason` が `variation_sequence`。`compose` の文は `message` に等しい | I3, I4 |
| `unitsPerEm` が 8 の書体 | `reason` が `invalid_units_per_em`。`compose` の文は `message` に等しい | I3, I4 |
| CBDT と CBLC を持ち、アウトラインの表が無い書体 | `accepted` が真 | I3 |
| COLR と CPAL を持ち、COLR が壊れていて、ほかの検査に当たらない書体 | `color` が `null`、`reason` が `unsupported_color`、`mapped` と `outline` は数 | I1, I3, I4, I8 |
| COLR と CPAL と EBDT を持ち、COLR が壊れている書体 | `color` が `null`、`reason` が `monochrome_bitmap` | I1, I3, I8 |
| glyf を持ち、loca を持たない書体 | `outline` が `null`、`reason` が `incomplete_tables` | I1, I3 |
| head の表を読めない glyf の書体 | `outline` が `null`、`reason` が `unreadable` | I1, I3 |
| `CFF ` の表が壊れている書体 | `outline` が `null` | I1 |
| `cmap` の表が無い書体を、切り出した関数で調べる | `reason` が `unreadable` | I3 |
| 記号 (3, 0) のサブテーブルだけを持つ書体を、切り出した関数で調べる | `reason` が `unsupported_cmap` | I3 |
| `cmap` の表が無い書体 | `emoji` が `null`、ほかの欄は今と同じ | I5, I7 |
| 記号 (3, 0) のサブテーブルだけを持つ書体 | `emoji` が `null` | I7 |
| (0, 1) のサブテーブルだけを持つ書体 | `emoji` が `null`。`character_count` は今と同じく数を返す | I5, I7 |
| 表の目録が壊れていて開けないフェイス | `emoji` が `null` | I7 |
| 純粋な関数に、合成の検査の結果を渡さない (WASI 版) | `emoji` が `null` | I9 |
| 人が読める出力で、受け付ける書体 | `  color:` の行の直後が `  emoji: … composable` | I10 |
| 人が読める出力で、`outline` が `null` | `  color:` の行の直後の `  emoji:` の行が `outline none` を含む | I10 |
| 人が読める出力で、`emoji` が `null` | `  color:` の行の直後が `  emoji: none` | I10 |

## 受けいれ条件

- `A1`: Aleph が、`font inspect --json` の `emoji.mapped` と `emoji.composable.accepted` で、絵文字の書体の候補を絞れる。
- `A2`: macOS の Apple Color Emoji で、`color` が 0 より大きい。手で確かめる。

## テスト設計

- I1、I2：境界の表の書体をテストの中で作り、`emoji` の欄を確かめる。
  `mapped` は、同じ書体の `best_unicode_characters` の文字を `in_emoji_class` で数え直した値と比べる。
  `outline` が `null` になる行では、`outline` が `null` であることを確かめる。
- I3：境界の表の書体のそれぞれで、`emoji` が `null` でないときは、切り出した関数の `reason` と、`font inspect` の `composable.reason` を比べる。
  `emoji` が `null` になる書体では、切り出した関数の `reason` が `unreadable` か `unsupported_cmap` であることを確かめる。
- I4：境界の表の受け付けない書体のそれぞれを絵文字の書体にし、ほかの書体をカラーの表を持たない受け付けるものにした設定で `compose` を動かす。
  誤りの文が、表の検査では `font inspect` の `message` の頭の `The face` を `Face <フォント ID>` に替えたものに等しく、ほかの検査では `message` に等しいことを確かめる。
  今ある `compose` のテストの誤りの code と文の期待値を変えずに通す。
- I5：今あるテストの `font inspect` の期待値を、`emoji` の欄を除いて変えずに通す。
- I6：`emoji` を書いた合成の `composition.json` の `emoji_unicode_version` と、`font inspect` の `unicode_version` を比べる。
- I7：境界の表の `emoji` が `null` になる書体と、そうでない書体で、`emoji` の有無を確かめる。
- I8：COLR を壊した書体で、`color`、`composable.reason`、`mapped`、`outline` を確かめる。
  COLR を壊し、EBDT も持つ書体で、`composable.reason` が `monochrome_bitmap` であることも確かめる。
- I9：`emoji` の欄を決める純粋な関数に、合成の検査の結果を渡さずに呼び、`null` を返すことを確かめる。
  この単体テストは、WASI に依らず、どの対象でも動かす。
  WASI の対象でテストを動かす仕組みは足さない。
- I10：人が読める出力の行を分け、`  color:` の行の直後の行の形と、行の終わりに空白が無いことを確かめる。
- A1：実装の後に、Aleph の側で、合成フォントの絵文字の書体を選ぶ画面を開く。
  候補に、`emoji.mapped` が 0 より大きく `emoji.composable.accepted` が真の書体だけが出ることと、Apple Color Emoji が候補に出ることを、目で確かめる。
- A2：実装の後に、macOS で `ktav font inspect --file "/System/Library/Fonts/Apple Color Emoji.ttc" --face 0 --json` を動かし、`emoji.color` が 0 より大きいことを確かめる。
- テストの名前は `adr0043_i<番号>_…` と `adr0043_a<番号>_…` の形とする。

## トレードオフ

- 字形ごとにアウトラインとカラーを確かめるので、表の有無だけを見る今の `inspect` より時間がかかる。
  その代わり、glyf とカラーの表を両方持つ書体で、絵文字がどちらで描けるかを分けられる。
- `composable` は書体を一つだけ見て決まる検査に限る。
  そのため、`accepted` が真の書体でも、合成の設定に依る理由でだけ、`compose` が誤りを返すことがある。
  合成の設定に依る検査まで含めると、`inspect` が合成の設定を受け取ることになり、`inspect` の役割が広がる。
- `mapped` は `compose` の選び方に従うので、同じ書体の `character_count` と選ぶサブテーブルが違うことがある。
  その代わり、`mapped` は `compose` が引く文字の数と食い違わない。
- 数えるのは一つの符号位置の単位なので、並びの絵文字 (国旗など) を持つかは分からない。
- WASI では `emoji` が `null` なので、WASI 版の利用者は絵文字の覆い方を `font inspect` で調べられない。

## 参考文献

- [ADR 0031](0031-add-emoji-class-to-composite-recipes.md)
- [ADR 0032](0032-carry-color-glyphs-in-composite-fonts.md)
- [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md)
- [ADR 0035](0035-carry-gsub-features-in-composite-fonts.md)
- [ADR 0036](0036-unify-composite-gsub-construction.md)
- [ADR 0037](0037-settle-font-probe-details.md)
- [Unicode Technical Standard #51: Unicode Emoji](https://www.unicode.org/reports/tr51/)
