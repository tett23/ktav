# ADR 0040: フォントの表の読みと輪郭の取得を sofel に置き換える

Status: accepted-pending

## 文脈

ktav は、フォントの表の読みに read-fonts 0.46 を、CFF の輪郭の取得に skrifa 0.49 を使っている。
[ADR 0039](0039-reimplement-small-dependencies.md) は、この二つを ktav で再実装せず、sofel への置き換えをこの ADR で決めるとした。
ktav は、すでに sofel の crate（`sofel-font`、`sofel-outline`、`sofel-shape` など）に依存している。
同じ表を二つの実装で読むと、同じフォントに対して二つの実装の解釈の違いが ktav の中に混ざる。

この ADR は、read-fonts と skrifa の使用を sofel に置き換える範囲と、二つの実装の振る舞いが違う箇所の扱いを決める。

## 調査した事項

調べたのは、ktav の main の `c95fe3e` と、sofel の main の `7a3e4d4c` である。
二つを `git archive origin/main | tar -x` でスクラッチに取り出して調べた。

### ktav が使う箇所

`rg -n "read_fonts|skrifa" --glob '*.rs'` で、`src` の 10 ファイルと `tests` の 8 ファイルが当たった。

| ファイル | 使うもの |
| --- | --- |
| `src/sfnt.rs` | `FileRef::new`（:15）、コレクションの面（:16-20）、name の文字列（:27-63） |
| `src/compose_ttf.rs` | 面を開く（:54、:1113、:1202）、cmap（:55-70、:282-326、:1115-1118、:1265-1268）、hmtx、hhea、vmtx、VORG、maxp、head（:689-693、:1347、:1386-1388、:1463、:1519-1524、:1568、:1724）、glyf と loca（:1571-1661）、GSUB の単一置換（:1780-1825）、name（:1142-1152） |
| `src/compose_identity.rs` | 表の一覧と中身（:44-48）、head、OS/2、post、maxp、hmtx、vmtx（:66-75）、CFF の成否とグリフ数（:88-95）、loca（:104-110）、cmap（:156-234）、name（:245-339） |
| `src/compose_cff.rs` | CFF の部分フォントと FontMatrix（:35-45）、charstring の評価（:57、:92-112）、skrifa の輪郭（:61-68、:118-141） |
| `src/probe.rs`、`src/purpose.rs`、`src/compose_color.rs`、`src/compose_emoji.rs`、`src/compose_layout.rs`、`src/compose_layout/gsub.rs` | 表の読み（`probe.rs:4-6,513-568,592-601`、`purpose.rs:254-256`、`compose_color.rs:11,144-146,1470`、`compose_emoji.rs:4,24-43,146,896`、`compose_layout.rs:16,286`、`compose_layout/gsub.rs:13`） |
| `tests/` の 8 ファイル | 主に、ktav が書いたフォントを読み返して確かめる |

skrifa を使うのは `src/compose_cff.rs` だけである。

### sofel の対応する API

sofel の公開 API は、次の箇所にある。
`sofel-outline` は `sofel-read` に直接依存せず、`sofel_font::read`（`sofel-font/src/lib.rs:48`）で `sofel-read` を再公開し、`sofel-outline` は `sofel_font` を `sofel_outline::font`（`sofel-outline/src/lib.rs:103`）として再公開している。
そのため、`sofel-read` は `sofel_outline::font::read` としても届く。

- 面を開く: `sofel_read::sfnt::{FontFile, Sfnt, Collection}`（`sfnt.rs:307,56,215`）。
- メトリクス: `head`、`hhea`、`maxp`、`hmtx`、`vmtx`、`vorg`、`os2`、`post` の各モジュール。
- name: `Name::records`、`string`、`decode_record`、`format`、`lang_tag`（`name.rs:152,157,165,132,204`）。
- cmap: `Cmap::records`、`find`、`Subtable::glyph`、`mappings`、`mappings_in`（`cmap/mod.rs:83,94,201,226,257`）。
- glyf と loca: `Loca::new`、`offset`（`loca.rs:28,50`）、`Glyph::simple`、`components`（`glyf.rs:117,145`）、`Simple::end_points`、`overlap`、`points`（`glyf.rs:304,314,321`）。
- GSUB: `layout::LayoutTable`（`layout/mod.rs:814`）、`gsub::subtable`、`effective_type`（`gsub.rs:357,371`）。
- CFF: `sofel_font::Cff::new`（`sofel-font/src/cff.rs:298`）、`Cff::num_glyphs`（:525）、`sofel_read::cff::charstring::decode`（`charstring.rs:1136`）と、その入力の `Context`（:241）と `PathSink`（:212）。
  `Context` の欄はすべて公開で、`scale` で座標の倍率を決める。

sofel に無いものは、次のとおりである。

- `best_subtable` の公開版（`sofel-font/src/lib.rs:364` は非公開）。
- name の符号化の判定の公開版（`name.rs:48` は非公開）と、`NameId` の定数。
- cmap の format 12 と 13 のグループの欄と、format 14 の UVS のレコードを読む公開の関数（`Groups::group` は `pub(crate)`、`cmap/formats.rs:439,561`）。
- head の `checkSumAdjustment` の位置、loca の昇順の判定、loca の生の値。
- glyf の合成の `Anchor` 列挙と、フラグの bitflags の型（sofel は生の整数を返す）。

### 実測で比べた結果

read-fonts 0.46、skrifa 0.49 と sofel を同じフォントで読み、値を比べた。
比べたプログラムは、スクラッチの `adr39/cmp/src/main.rs` である。

入力は二組である。

- テストのフォント: ktav の `tests` はフォントをコードで組み立てるので、スクラッチの写しの `FontRef` と `FileRef` を作る箇所に書き出しを挟み、`cargo +1.99.1 test --offline --no-fail-fast -- --skip adr0020 --skip adr0023` で集めた（228 件が通り、0 件が失敗）。
  252 ファイル、read-fonts で開ける面は 266 である。
- システムのフォント: macOS の `/System/Library/Fonts` と `Supplemental` の 369 ファイル、786 面。
  輪郭だけは、面ごとに約 2000 グリフに間引いた。

| 項目 | テストのフォント（比べた数 / 不一致） | システムのフォント |
| --- | --- | --- |
| 表のタグとバイト列、sfnt の版 | 266 面 / 0 | 786 / 0 |
| head、hhea、maxp | 213 / 0 | 786 / 0 |
| hmtx の advance と lsb（グリフ ID が numGlyphs 未満） | 242,821 / 0 | 2,357,308 / 0 |
| vmtx、VORG | 99,602 / 0、6 / 0 | 1,575,048 / 0、995,820 / 0 |
| cmap のレコードと subtable の成否 | 213 / 0、376 / 0 | 786 / 0、2141 / 0 |
| cmap の対 | 376 subtable / 0 | 2141 / 60 |
| glyf の点、終点、overlap、部品 | 242,768 / 0 | 1,299,834 / 0 |
| GSUB の単一置換の対 | 276 対 / 0 | 378,750 / 0 |
| GSUB の単一置換の lookup の番号 | 71 面 / 4 | 498 / 9 |
| name のレコードの欄 | 1149 / 0 | 32,814 / 0 |
| CFF の成否とグリフ数 | 135 面 / 0、134 面 / 0 | （左に含む） |
| CFF の点（`decode` の `scale` を `0x10000`） | 16 グリフ / 0（小数を持つ 6 グリフを含む） | 26,232 / 0 |

### 振る舞いが違う箇所

実測と、コードの読みで、次の違いを見つけた。

| 箇所 | read-fonts と skrifa | sofel | 根拠 |
| --- | --- | --- | --- |
| 面を開く | head の無い面を開く | `sofel_font::Font::new` は head を要する。`Sfnt` は開く | テストの 53 面（name だけ、OS/2 だけの面）が `Font::new` で失敗し、`Sfnt` で 53 面とも開いた |
| ファイルの形 | sfnt とコレクションだけ | `FontFile::new` は dfont と、sfnt の版が `typ1` のものも受ける | `sfnt.rs:10,319-327`（コードの読み） |
| hmtx のグリフ ID が numGlyphs 以上 | 最後の advance を返す（read-fonts の `hmtx.rs:179-183`） | `None` を返す | 426 件と 1570 件が全件不一致 |
| cmap の対の上限 | グリフ数の上限を format 12 と 13 にだけ掛ける（read-fonts の `cmap.rs:220-221,634`） | 全 format に掛ける | Arial の format 4 で、read-fonts の 2792 対のうちグリフ ID 500 以上の 2294 対を除くと一致 |
| cmap の format 2 | 対を返さない | 対を返す | AppleSDGothicNeo.ttc の format 2 で、read-fonts 0 対、sofel 9495 対。システムのフォントの不一致 60 件のうち最初の 4 件。残りの 56 件の format は未確認 |
| `map_codepoint` | 全レコードを順に引き、format 6 の明示の 0 で止まる（read-fonts の `cmap.rs:53-63`） | `Font::nominal_glyph`（`lib.rs:786`）は選び方が違う | テストのフォントで 192 / 11,960、システムで 14,273 / 3,262,123 が不一致。レコードの順に `Subtable::glyph` で引き直しても、4 / 11,960 と 429 / 3,262,123 が残った。残った原因は未確認 |
| name の文字列 | 符号化が分からないレコードは空の文字列 | `decode_record` は誤りを返す | テストのフォントで 5 / 1149、システムで 1441 / 32,814 が不一致 |
| 合成グリフのフラグ | 未定義の `0x10` を落とす | 生の値 | `0x10` を除くと 1,299,834 グリフで不一致 0 |
| GSUB の lookup type 9 | lookup の読み出しで誤り | `Lookup` を返し、型は呼ぶ側で調べる | システムのフォントの lookup の番号の不一致の最初の例（`rf=[1,4,5,7,9,12] sofel=[1,4,5,7,9]`、lookup 12 が type 9）。テストのフォントの 4 件と、システムのほかの件の原因は未確認 |
| GSUB の LookupList のオフセットが null | 誤り | `Ok(None)` | Noto の 9 面 |
| 誤りの文言 | `An offset was out of bounds` など | `truncated: 10 bytes needed, 6 available` など | ktav は、誤りの文字列を、`read_error` と `invalid_font`（`compose_ttf.rs:1742`、`compose_identity.rs:408`、`compose_color.rs:1470`、`compose_emoji.rs:896`、`sfnt.rs:73`）と、`compose_ttf.rs:1779` の `format!` でメッセージに入れる |
| CFF の輪郭（`sofel_outline::draw`） | 16.16 の小数を保つ | 整数に丸める（`Scale::Scaled` で 64 倍にしても、400.5 は 400.0 になる） | 105.5 が 105、400.5 が 400 になった |

CFF の小数は、[ADR 0011](0011-compose-font-files.md) のテスト `adr0011_a1_exports_two_cff_faces_without_losing_fractional_controls`（`tests/compose_cff.rs:244`）が確かめている。
`sofel_outline::draw` に置き換えると小数を失う。
`charstring::decode` に `scale` が `0x10000` の `Context` を渡すと、上の表のとおり read-fonts の値と一致した。

### sofel の版

sofel を v1.0.0-rc3 から main（`7a3e4d4c`）に上げた写しで、`cargo +1.99.1 check --all-targets --offline` はエラーと警告なしで終わった。
同じ写しで、`tests` の 23 のテストバイナリの 228 件が通った。
`adr0020_i1_i2_i3_a1_pdf_license_check_uses_macos_system_evidence` と `adr0023_i1_i2_i3_prepare_macos_pdf_uses_the_checked_edition`（`tests/cli.rs:1171,1338`）は、サンドボックスの中で rc3 のままでも 9 分以上終わらず、確かめていない。

## 実装すること

### 範囲

`src` と `tests` の read-fonts と skrifa の使用を、すべて sofel に置き換え、`Cargo.toml` から二つを外す。
sofel の版は、main の `7a3e4d4c` を含むタグのうち、置き換えを実装するときの最新のタグとし、`Cargo.toml` では今と同じくタグで指定する。
ktav の出力（合成したフォントのバイト列、`probe` と `search` の出力、終了コード）は、置き換えの前後で変えない。
ただし、下の「変える振る舞い」に挙げたものは変える。

### 読み方

面は `sofel_read::sfnt::Sfnt` で開く。
`sofel_font::Font::new` は head の無い面を開けないので、面を開く入口には使わない。
ファイルの形は、今と同じく sfnt（版が `0x00010000`、`OTTO`、`true`）とコレクションだけを受け、dfont と版が `typ1` の sfnt は、今と同じ誤りにする。

read-fonts と sofel で振る舞いが違う箇所は、次のとおりに ktav の側で今の振る舞いを保つ。

- hmtx と vmtx: グリフ ID が numGlyphs 以上のときは、最後の advance を返す。
- cmap の subtable の選択: read-fonts 0.46 の `Cmap::best_subtable`（`cmap.rs:73`）と同じ選び方を、`Cmap::records` から ktav で組む。
  次の (platform, encoding) の順に探し、各組ではレコードの順に、format 0、4、6、10、12、13 のどれかで読めた最初の subtable を選ぶ: (3, 0)、(3, 10)、(0, 6)、(0, 4)、(3, 1)、(0, 3)、(0, 2)。
  どれも無ければ、選ばない。
- cmap の対: format 4 などで、グリフ ID が numGlyphs 以上の対を含め、今と同じ対を返す。
  format 2 は、今と同じく対を返さない。
  `compose_identity.rs:235` の「ほかの format は扱わない」という判定は、sofel の列挙の型ではなく、format の番号で書く。
- `map_codepoint`: レコードを順に引き、format 6 の明示の 0 で止まる。
  実測で残った不一致（テストのフォントで 4 件）は、実装のときに原因を確かめ、今と同じ値を返すように直す。
  直せないときは、実装を止めて、新しい ADR で扱いを決める。
- cmap のグループと UVS のレコード（`compose_identity.rs:187-243`）: sofel に公開の関数が無いので、ktav が subtable のバイト列から読む。
  `sofel_read::cmap::validate_subtable` は、今の ktav より多くの欠陥を誤りにするので使わない。
- name の文字列: 符号化の判定は今と同じく、platform 0 のすべてと、platform 3 の encoding 0、1、10 を UTF-16BE、platform 1 の encoding 0 を Mac Roman とし、ほかは空の文字列とする。
  UTF-16BE の文字列は、2 バイトずつ読み、奇数の長さのときは最後の 1 バイトを捨てる。
  対の無いサロゲートは U+FFFD にし、続く 2 バイトを次の文字として読む。
  Mac Roman は、Mac OS Roman の文字の表で読む。
- 合成グリフのフラグ: `0x10` を落として比べる。
- GSUB: lookup type 9 と、null の LookupList のオフセットは、今と同じく誤りにする。
  テストのフォントで lookup の番号が違った 4 件は、実装のときに原因を確かめ、今と同じ値を返すように直す。
  直せないときは、実装を止めて、新しい ADR で扱いを決める。
- CFF の成否とグリフ数（`compose_identity.rs:88-95`）: `Sfnt` の `CFF ` の表を、`sofel_font::Cff::from_table`（`sofel-font/src/cff.rs:351`）に、CFF の版、head の unitsPerEm、fvar の軸の数を渡して開き、`Cff::num_glyphs` で読む。
  `Cff::new`（:298）は `sofel_font::Font` を要り、`CFF2` を先に探すので使わない。
- 表を読めたかどうか: read-fonts で読めずに `probe` が `null` にした表は、置き換えの後も `null` にする。
  片方の実装だけで読める表の数は実測していないので、I1 と I3 の期待値で確かめる。

CFF の輪郭は、`sofel_read::cff::charstring::decode` に、`scale` が `0x10000` の `Context` を渡して得る。
`Context` は、sofel-outline の `cff.rs:324-343` と同じく、`Cff`、`Subfont`、`PrivateDict`、`TopDict` の公開の欄と、`sofel_read::cff::ft::low32`（`sofel-read/src/cff/ft.rs:74`）から ktav が組み、`scale` だけを `0x10000` にする。
FontMatrix は、`Subfont::matrix`（Top DICT の行列と連結したもの、`sofel-font/src/cff.rs:181-190`）から係数を作って点に掛ける。
今の `compose_cff.rs:43-45` は skrifa の `transform` を使っており、`Subfont::matrix` と等しいかは確かめていない。
恒等でない FontMatrix を持つグリフの点が置き換えの前と等しいことは、I1 で確かめる。

### 変える振る舞い

ktav が表示する誤りの文言のうち、read-fonts の誤りの文字列を含むものは、sofel の誤りの文字列に変わる。
誤りになる入力と終了コードは変えない。

### 仕様書

仕様書には、read-fonts と skrifa の記述が無い（`rg -n "read-fonts|skrifa" docs/specifications.md README.md` は 0 件）。
`docs/specifications.md` の合成の節に、フォントの表の読みと CFF の輪郭の取得が sofel によることと、誤りの文言が sofel のものになることを書き足す。

## 実装しないこと

- sofel への API の追加。
  上で ktav の側で組むとしたもの（`best_subtable` の選び方、グループの読み、name の符号化の判定、`Context`）が sofel に公開されたら、別の ADR で使うかを決める。
- dfont と版が `typ1` の sfnt を受けること。
- CFF の輪郭の FontMatrix が恒等でないフォントの扱いを変えること。
- 合成の出力の形の変更。

## 不変条件

- `I1`: 置き換えの前の ktav で記録した値と、置き換えの後の ktav の値は、テストのフォントのすべてで等しい。
  記録する値は、合成したフォントのバイト列、`probe` の JSON、cmap の対、hmtx と vmtx の advance、name の文字列、GSUB の単一置換の対、CFF と glyf の輪郭の点である。
- `I2`: CFF の輪郭の点の小数は、16.16 の固定小数点の精度で保たれる。
- `I3`: 置き換えの前に誤りになった入力は、置き換えの後も誤りになり、終了コードは同じである。
- `I4`: `Cargo.lock` に read-fonts と skrifa が無い。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| head の無い面（name だけの面） | 今と同じく開き、同じ値を返す | I1 |
| hmtx でグリフ ID が numGlyphs と等しい | 最後の advance を返す | I1 |
| vmtx でグリフ ID が numGlyphs と等しい | 最後の advance を返す | I1 |
| 恒等でない FontMatrix を持つ CFF のグリフ | 置き換えの前と同じ点 | I1 |
| 切り詰めた head を持つ面の `probe` | 置き換えの前と同じ JSON（head は `null`） | I1, I3 |
| format 4 でグリフ ID が numGlyphs 以上の対 | 今と同じく対に含める | I1 |
| format 2 の cmap | 対を返さない | I1 |
| format 6 で明示の 0 を持つコードポイント | グリフ 0 を返して止まる | I1 |
| platform 1、encoding 1 の name | 空の文字列 | I1 |
| 奇数の長さの UTF-16BE の name（`00 41 00`） | `A`（最後の 1 バイトを捨てる） | I1 |
| 対の無い上位サロゲートの name（`D8 00 00 41`） | U+FFFD と `A` | I1 |
| 小数の制御点を持つ CFF のグリフ（105.5、400.5） | 105.5、400.5 を保つ | I2 |
| lookup type 9 を持つ GSUB | 誤りにする | I3 |
| null の LookupList のオフセット | 誤りにする | I3 |
| dfont のファイル | 誤りにする | I3 |

## 受けいれ条件

- `A1`: `cargo test` がすべて通り、`tests/compose_cff.rs:244` の `adr0011_a1_exports_two_cff_faces_without_losing_fractional_controls` を含む。
- `A2`: `cargo tree` に read-fonts と skrifa が出ない。
- `A3`: WASI の CLI のビルドと、[ADR 0025](0025-package-the-wasi-cli.md) の確かめが通る。

## テスト設計

- I1: 置き換えの前に、今の ktav で、テストのフォントの上の値を書き出す試験用の手順を作り、結果をテストの期待値として `tests` に置く。
  置き換えの後に、同じ手順の値が期待値と等しいことを確かめる。
  テストのフォントは、`tests` が組み立てるフォントと、`tests` に置いたフォントとする。
- I1 の境界: 上の表の各行の入力を組み立て、置き換えの前の値を期待値として書いてから置き換える。
- I2: `adr0011_a1_exports_two_cff_faces_without_losing_fractional_controls` を、置き換えの前と後で通す。
- I3: 表の誤りの行の入力で、置き換えの前と後の終了コードが同じことを確かめる。
- I4、A2: `cargo tree -i read-fonts` と `cargo tree -i skrifa` が見つからずに終わることを CI で確かめる。
- テストの名前は `adr0040_i<番号>_…` の形とする。
- 実測で見つかった違いのうち、システムのフォントでだけ出たもの（cmap の不一致の残り 56 件、`map_codepoint` の 429 件、GSUB の lookup の番号の 9 件）は、メンテナーが置き換えの後に macOS で同じ比較を一度動かし、差を仕様書に書く。

## トレードオフ

- 依存が二つ減り、同じ表を一つの実装で読む。
- read-fonts の振る舞いを保つために、ktav の側に組み直しの処理（subtable の選択、グループの読み、name の符号化、CFF の `Context`）が要る。
- CFF の `Context` は、sofel の FreeType に合わせた内部の欄を ktav が組むので、sofel の版を上げるたびに `Context` の欄の変化を確かめる。
- 誤りの文言が変わるので、文言に頼る利用者は影響を受ける。

## 参考文献

- [ADR 0011](0011-compose-font-files.md)
- [ADR 0025](0025-package-the-wasi-cli.md)
- [ADR 0039](0039-reimplement-small-dependencies.md)
- read-fonts 0.46.0 のソース（`src/tables/cmap.rs`、`src/tables/hmtx.rs`）
- sofel の main の `7a3e4d4c` のソース（`crates/sofel-read`、`crates/sofel-font`、`crates/sofel-outline`）
