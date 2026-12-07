# ADR 0033: フォントファイルを調べるコマンドと API を足す

Status: superseded [{"part":"不変条件","by":["docs/adr/0037-settle-font-probe-details.md"]},{"part":"shape","by":["docs/adr/0037-settle-font-probe-details.md"]},{"part":"公開 API","by":["docs/adr/0037-settle-font-probe-details.md"],"kind":"supplement"},{"part":"inspect","by":["docs/adr/0037-settle-font-probe-details.md"],"kind":"supplement"}]

## 文脈

ktav には、フォントファイルの中身を確かめる手段が無い。
`ktav show` が返すのは、ライブラリの記録 (出所、版、パス) とライセンスの情報である ([ADR 0003](0003-cli-commands.md)、[ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md))。
公開 API の `read_faces` が返すのは、フェイスの番号、ファミリー名、スタイル名、版だけである。

そのため、合成フォントの出力や絵文字のフォントを確かめるときに、ktav の外の道具が要る。
今は、sofel の CLI を別に入れ、ktav のフォント ID からファイルのパスを自分で引き直す必要がある。

この ADR は、フォントファイルを調べる四つの操作を、CLI と公開 API に足す。
四つの操作は、メタデータの取得、検証、シェーピング、描画である。
この ADR では、フォントファイルのバイト列と、省けるフェイスの番号の組を「調べる対象」と呼ぶ。

四つの操作は、sofel のライブラリの API で行う。
sofel の v1.0.0-rc2 までは、検証のまとめ、文字列の描画、PNG の書き出しが公開されていなかった。
v1.0.0-rc3 で、これらが型のある API になった。

## 調査した事項

### ktav の今の実装

この節は、コミット 4c5d3a0 (origin/main) のソースを読んで確かめた。

- ktav のライブラリのクレートの名前は `ktav-fonts` で、Rust のパスは `ktav_fonts` である (`Cargo.toml:2`、`src/bin/ktav.rs:7`)。
- `FontInfo` は、フォントファイルのパス `path`、フェイスの番号 `face`、ファイルが手元にあるかを表す `available` を持つ (`src/model.rs:93`、`100`、`101`、`106`)。
- `Library::font` は、フォント ID から `FontInfo` を返す (`src/library.rs:246`)。
- `edition_bytes` (`src/library.rs:993`) は、フォントのバイト列を読み、SHA-256 が記録と合うかを確かめて返す。カタログのフォントでは、カタログのアーカイブから読む。ほかのフォントでは、`checked_file` (`src/library.rs:979`) が、`available` が偽なら `font_unavailable` で止まり、ファイルを読み、SHA-256 が合わなければ `font_changed` で止まる (`src/library.rs:969`)。
- `read_faces` は、ファミリー名かスタイル名が無いフェイスがあると `invalid_font` で止まる (`src/sfnt.rs:30`、`33`)。
- ktav は、sofel の `sofel-font` をタグ `v1.0.0-rc2` で使い (`Cargo.toml:16`)、`sofel_font::inspect::FontInspection` で埋め込みのライセンスを読んでいる (`src/embedded_license.rs:3`)。
- CLI は、通常の出力を人が読める形にし、`--json` で JSON に切り替える。終了コードは `0` (成功)、`1` (操作を完了できなかった)、`2` (使い方の誤り) である ([ADR 0003](0003-cli-commands.md) の「出力と終了コード」)。[ADR 0003](0003-cli-commands.md) I4 は、`--json` で操作に失敗したとき、標準出力が空で、標準エラー出力にエラーの JSON オブジェクトが一つ出ることを決めている。
- ktav は WASI 版の CLI を配る ([ADR 0025](0025-package-the-wasi-cli.md))。`src/bin/ktav.rs` は、WASI で使えないコマンドを `cfg(not(target_os = "wasi"))` で分けている。

### sofel の v1.0.0-rc3

sofel のタグ `v1.0.0-rc3` は、コミット 2f5230cd を指す (`git ls-remote --tags origin 'v1.0.0-rc3*'` の出力は `bf5a964e… refs/tags/v1.0.0-rc3` と `2f5230cd… refs/tags/v1.0.0-rc3^{}`)。
GitHub のリリースは、この ADR を書いた時点でまだ無い。
この節のパスは、sofel のリポジトリの `crates/` からの相対で、このコミットのソースを読んで確かめた。

v1.0.0-rc2 からの変更のうち、この ADR が使うものは次のとおりである。

- 新しいクレートは `sofel-validate` だけである。
- `sofel-font` は、`validate` のモジュールを足しただけである (`sofel-font/src/lib.rs` の差分は `pub mod validate;` の一行)。
- `sofel-glyph-render` に、文字列を一枚に描く関数が足された (`git diff --stat v1.0.0-rc2 v1.0.0-rc3 -- crates` で `sofel-glyph-render/src/text.rs` が 749 行の追加)。
- `sofel-raster` に、乗算していない RGBA の画像 `RgbaImage` が足された (同じく `sofel-raster/src/blend.rs` が 59 行の追加)。
- `sofel-png` に、PNG を書く関数が足された。
- `sofel-shape` と `sofel-inflate` は変わっていない。

sofel のどのクレートも serde に依存しない (`rg -l serde crates` は 0 件)。
そのため、sofel の型は `Serialize` を持たない。

#### メタデータ

- `sofel_font::inspect::FontInspection::new(&[u8])` は、外側のコンテナを展開していない単体の sfnt かコレクションを読む。dfont は `Unsupported` を返す (`sofel-font/src/inspect.rs:68`〜`76`)。`face_count` (`inspect.rs:80`) と、フェイスの番号から `FaceInfo` を返す `inspect_face` (`inspect.rs:89`) を持つ。
- `FaceInfo` は、`face_index`、名前の ID 4 と 5 のレコード、ライセンスの情報、`gsub` と `gpos` の `LayoutInfo` を持つ (`inspect.rs:123`)。units per em、グリフ数、テーブルの一覧は持たない。
- `LayoutInfo` は、`table_status` (`Missing`、`Unreadable`、`Present`)、`admission`、`features`、`scripts`、`damage`、`enumeration_complete` を持つ (`sofel-font/src/inspect/features.rs:21`〜`36`、`inspect.rs:218`)。`ScriptInfo` は `tag` と `languages` を、`LanguageInfo` は `language` (`Default` か `Tagged(tag)`)、`required`、`optional` を持つ (`features.rs:69`〜`95`)。機能の参照 `FeatureRef` は、番号 `index` と、番号から引けたときだけのタグ `tag` を持つ (`features.rs:61`〜`66`)。
- 失敗は、ファイルの `FileError` とフェイスの `FaceError` で返る。`FaceError` は `IndexOutOfRange` と `Unreadable` を持つ (`inspect.rs:20`〜`48`)。
- sofel の sfnt の読み手は、版 `typ1` の sfnt も受けつける (`sofel-read/src/sfnt.rs:8`〜`9`)。read-fonts 0.46.0 は、TrueType、`OTTO`、`true` の三つの版だけを受けつける (read-fonts の `src/lib.rs:452`〜`465`)。

#### 検証

- `sofel_validate::validate(&[u8]) -> FileValidation` は、外側のコンテナ (gzip、WOFF など) を展開してからファイルを検証する (`sofel-validate/src/lib.rs:22`、`27`〜`29`)。展開できないときも止まらず、`InvalidFontContainer` の指摘を一つ持つ結果を返す (`lib.rs:27`〜`48`)。
- `FileValidation` は、指摘の `diagnostics`、フェイスごとのレイアウトの損傷のまとめ `layout_damage`、コレクションの合計 `total_layout_damage` を持ち、`has_errors`、`error_count`、`warning_count` を持つ (`sofel-font/src/validate.rs:104`〜`141`)。
- 指摘は、フェイスの番号 `font` (ファイル全体の指摘では無い) と、`table`、`offset`、`severity` (`Error` か `Warning`)、`kind` を持つ (`validate.rs:86`、`sofel-read/src/diag.rs:7`〜`26`)。
- `Kind::id` は、安定した snake_case の名前 (`truncated` など) を返す (`sofel-read/src/diag.rs:894`〜`898`)。`Kind::details` は、指摘の詳しい値を名前と値 (符号無し整数、整数、タグ) の組で渡す (`diag.rs:39`〜`46`、`1016`)。sofel は、この二つを `sofel-validate --json` の出力の契約としている (`diag.rs:50`〜`53`)。`Kind` は、人が読む文を `Display` で返す (`diag.rs:1342`)。
- フェイスのまとめは損傷の数と、調べ終えたかを返し (`damage_count`、`complete`)、コレクションの合計は `face_count`、`damage_count`、`complete` を持つ (`validate.rs:30`〜`47`、`115`)。
- 手元にインストールした sofel の CLI (版は未確認) で、10 バイトのファイルを `sofel validate --json` にかけると、`severity` が `error`、`kind` が `truncated` の指摘を一つ出して、終了コード 1 で終わった。

#### シェーピング

- `sofel_shape::shape` は、グリフの箱を `glyf` からだけ引く。`shape_with_extents` は、箱を引く関数を引数に取る。CFF のアウトラインやカラーのグリフでは、こちらを使う (`sofel-shape/src/shape.rs:31`〜`54`)。
- 文字列の描画の `render_text_color` は、`glyf_extents`、カラーのグリフの箱、`Outlines::glyph_extents` の順に箱を引く関数を `shape_with_extents` に渡す (`sofel-glyph-render/src/text.rs:637`〜`646`)。
- sofel の CLI は、既定ではフォントのユニットで結果を出す。そのために、拡大率を units per em にした `HbScale::for_font` と、ppem が 0 の `Scale::new` を使う (`sofel-cli/src/shape.rs:1149`〜`1155`)。
- `GlyphInfo` は `glyph` と `cluster` を、`GlyphPosition` は `x_advance`、`y_advance`、`x_offset`、`y_offset` を持つ (`sofel-shape/src/glyph.rs:34`〜`54`)。
- `UnicodeBuffer::push_utf32` は、文字の添字をクラスターにする (`sofel-shape/src/buffer.rs:1745`〜`1750`)。
- `Outlines::glyph_extents` は、グリフの `x_bearing`、`y_bearing`、`width`、`height` をフォントのユニットで返す (`sofel-outline/src/lib.rs:616`)。sofel の CLI が出す範囲は、これとは別の `HbExtents::scaled_glyph_extents` で求める (`sofel-cli/src/shape.rs:968`〜`970`)。
- 方向は `Direction::from_bytes` が読む。これは最初の一文字だけを見るので、`rabbit` も右から左になる (`sofel-shape/src/direction.rs:46`)。スクリプトは、英字 4 文字を `Script::from_iso15924` が読む。実在しないスクリプトのタグも受けつける (`sofel-unicode/src/lib.rs:162`〜`165`)。言語は `Language::new` が読み、空の文字列では `None` を返す (`sofel-shape/src/language.rs:27`)。
- sofel の CLI は、読めない方向、スクリプト、言語を黙って捨て、推し量った値を使う (`sofel-cli/src/shape.rs:1356`〜`1363`)。
- 機能の一つの項目は、`Feature::parse(&[u8]) -> Option<Feature>` が読む (`sofel-shape/src/feature.rs:62`)。
- `sofel_font::Font::new(data, index)` は、sfnt のフェイスを開く。読めないときは `Read` を、`head` を読めないときは `NoHead` を、範囲の外の番号では `IndexOutOfRange` を返す (`sofel-font/src/lib.rs:115`〜`121`、`553`〜`563`)。

#### 描画

- 一つのグリフのアウトラインを描くのは `sofel_glyph_render::render` で、`left`、`top`、`width`、`rows`、被覆率の `pixels` を持つ `Bitmap` を返す (`sofel-glyph-render/src/lib.rs:112`、`sofel-raster/src/lib.rs:128`〜`139`)。
- 一つのグリフをカラーで描くのは `render_glyph_color` で、引数でビットマップのストライクを使うかを選ぶ (`sofel-glyph-render/src/text.rs:125`)。結果はグレースケールの `FaceImage` か、RGBA の `RgbaImage` である (`text.rs:25`)。
- 文字列をシェーピングして一枚に描くのは、グレースケールでは `render_text_gray_sfnt` (`text.rs:318`)、カラーでは `render_text_color` (`text.rs:615`) である。どちらも機能と `SegmentProperties` を受け取る。`render_text_color` は、フォントにカラーのグリフが無くても `RgbaImage` を返す (`text.rs:615`〜`623`)。
- `FaceImage` と `RgbaImage` は、`left`、`top`、`width`、`rows`、`pixels` を持つ (`sofel-glyph-render/src/face.rs:14`〜`25`、`sofel-raster/src/blend.rs:32`〜`44`)。`RgbaImage` の画素は、乗算していない RGBA である (`blend.rs:29`、`41` の文書)。グレースケールの画素は被覆率で、0 が地、255 がインクである (sofel の `docs/adr/0158-expose-bitmap-strike-and-text-image-apis.md:59`)。
- パレットは `PaintOptions` の `Palette::Font(u16)` で選ぶ。範囲の外の番号ではパレット 0 を使う (`sofel-color/src/palette.rs:12`〜`46`)。
- `Outlines` は、`Font::new` のフェイスの `default_instance` から作る (`sofel-font/src/var.rs:2141`、`sofel-outline/src/lib.rs:578`)。

#### PNG

- `sofel_png::encode_gray(width, height, pixels)` と `encode_rgba(width, height, pixels)` が PNG のバイト列を返す (`sofel-png/src/lib.rs:202`、`213`)。`encode_gray` の値 0 は黒、255 は白である (`lib.rs:194` の文書)。
- 幅か高さが 0 のとき、長さが合わないとき、寸法が `i32::MAX` を超えるときは `Error::Invalid` を、画素のバッファの大きさが桁あふれするときは `Error::Limit` を返す (`lib.rs:197`〜`200` の文書)。

### 確かめていないこと

- `render_text_color` に空の文字列を渡したときの結果。
- 文字列の描画が、グリフの無い文字をどう描くか。
- 壊れたフォントで、sofel のシェーピングがグリフ数以上のグリフ ID を返すことがあるか。
- 一時ファイルからの名前の変更が、WASI 版の CLI で動くか。

## 実装すること

### 言葉

この ADR では、次の言葉を使う。

- クラスター: シェーピングの結果の各グリフが、文字列のどの文字から来たかを表す番号。
- ペンの原点: 文字列の最初のグリフを置く点。シェーピングでは、送りの和だけペンが進む。
- 配置位置: ペンの原点から、グリフを置く点までの距離。前にあるすべてのグリフの送りの和に、そのグリフのずれを足した値である。
- 地: 画像のインクの無い画素。グレースケールでは被覆率が 0 の画素、RGBA ではアルファが 0 の画素である。

### コマンドと調べる対象

`ktav font` の下に四つのコマンドを足す。

| コマンド | 内容 |
| --- | --- |
| `ktav font inspect TARGET` | フェイスのメタデータを出す |
| `ktav font validate TARGET` | フォントファイルを検証し、指摘を出す |
| `ktav font shape TARGET --text TEXT [オプション]` | 文字列をシェーピングし、グリフ ID と配置位置を出す |
| `ktav font render TARGET --ppem P 描くもの --output FILE` | グリフか文字列を PNG に描く |

`TARGET` は、`FONT_ID` か `--file PATH [--face N]` のどちらか一つである。
`--face` の値は 0 以上 4,294,967,295 以下の整数である。

調べる対象は、次のように決める。

- `FONT_ID` では、`edition_bytes` と同じ手順で読み、記録と SHA-256 を確かめたバイト列と、`Library::font` が返す `face` を使う。カタログのフォントは、カタログのアーカイブから読み、キャッシュに取り出さない。
- `--file PATH` では、`PATH` のバイト列と `--face` の値を使う。`--face` を省くとフェイスの番号は無い。
- フェイスの番号が無いとき、`inspect` はすべてのフェイスを対象にし、`shape` と `render` はフェイス 0 を対象にする。

四つのコマンドは、入力を次の順に確かめ、最初に当たったところで止まる。

1. 使い方の誤り。終了コード `2` で止まる。この段で調べる誤りは、次の「使い方の誤り」の節に並べる。
2. 文字列とシェーピングのオプション。`invalid_text` か `invalid_shape_option` で止まる (`shape` と `render`)。
3. 調べる対象の読み出し。`--file` のファイルを読めないとき (無い、ディレクトリである、権限が無い) は、`font_file_unreadable` で止まる。`FONT_ID` では、ライブラリの今のエラー (`unknown_font`、`unknown_system_font`、`font_unavailable`、`font_changed`、カタログの読み出しのエラー) のまま止まる。
4. フォントの形式。`inspect`、`shape`、`render` は、バイト列を `FontInspection::new` で読めないとき、`invalid_font` で止まる。
5. フェイスの番号。`inspect`、`shape`、`render` は、フェイスの番号がファイルのフェイスの数以上のとき、`invalid_font` で止まる。
6. フェイスを開くこと。`shape` と `render` は、`Font::new` がフェイスを開けないとき (`head` が無いときなど)、`invalid_font` で止まる。
7. 描くグリフ。`render` は、`--glyph` のグリフ ID がグリフ数以上のとき、`--char` の符号位置が `cmap` に無いとき、`render_failed` で止まる。

`validate` は、壊れたファイルの指摘を出すための操作なので、4 から 6 を行わない。
外側のコンテナ (WOFF、WOFF2、gzip など) と dfont は、`validate` だけが受けつけ、`inspect`、`shape`、`render` では 4 の `invalid_font` で止まる。
出力の `source` には、`FONT_ID` ではフォント ID を、`--file` ではパスを書く。

### 使い方の誤り

次の入力は、使い方の誤り (終了コード `2`) とする。

- `FONT_ID` と `--file` の両方を書いたとき、どちらも書かないとき、`FONT_ID` と `--face` を併せたとき、`validate` に `--face` を書いたとき。
- `--face`、`--ppem`、`--glyph`、`--palette`、`--char` の値が、各節の表の型と範囲に合わないとき。
- `render` で、`--text`、`--glyph`、`--char` がちょうど一つでないとき、`--color` なしで `--palette` を書いたとき、シェーピングのオプションを `--text` なしで書いたとき。
- `shape` で `--text` を書かないとき、`render` で `--ppem` か `--output` を書かないとき。

CLI が型と範囲で解く値 (整数と `U+` の形の符号位置) の誤りは、使い方の誤りとする。
文字列で受け取って中身を確かめる値 (テキスト、機能、方向、スクリプト、言語) の誤りは、公開 API も同じ値を受け取って確かめるので、操作の失敗 (終了コード `1`) とする。

### inspect

`inspect` は、フェイスごとに次の値を返す。
`gsub` と `gpos` を除く値は、`read-fonts` で読む。
出どころのテーブルが無いとき、読めないとき、`read-fonts` がフェイスを開けないとき (版 `typ1` の sfnt など) は、配列の値を空の配列、ほかの値を `null` とし、操作は続ける。
`read_faces` と違い、ファミリー名やスタイル名が無くても止まらない。

| キー | 値 | 出どころ |
| --- | --- | --- |
| `face` | フェイスの番号 | ファイルの中の順 |
| `family`、`style`、`version` | `read_faces` と同じ ID の順で選んだ名前と版 | `name` |
| `postscript_name` | PostScript 名 | `name` の ID 6 |
| `units_per_em` | units per em | `head` |
| `glyph_count` | グリフ数 | `maxp` |
| `ascender`、`descender`、`line_gap` | 横組みの行の寸法 | `hhea` |
| `fs_type` | `fsType` の値 | `OS/2` |
| `character_count` | Unicode の `cmap` がグリフに結ぶ符号位置の数 | `cmap` |
| `outlines` | `glyf`、`CFF `、`CFF2` のうち、あるテーブルのタグの配列 | テーブルの一覧 |
| `color` | `COLR`、`CBDT`、`sbix`、`SVG ` のうち、あるテーブルのタグの配列 | テーブルの一覧 |
| `axes` | 軸ごとの `tag`、`min`、`default`、`max` の配列 | `fvar` |
| `tables` | テーブルごとの `tag` と `length` の配列。テーブルの一覧の順 | テーブルの一覧 |
| `gsub`、`gpos` | 下のレイアウトの値 | sofel の `LayoutInfo` |

レイアウトの値は、次のキーを持つオブジェクトである。
機能の参照は、`index` (番号) と `tag` (番号から引けたタグで、引けないときは `null`) を持つオブジェクトである。

| キー | 値 |
| --- | --- |
| `status` | `missing`、`unreadable`、`present` のどれか |
| `complete` | sofel がスクリプトと機能をすべて列挙し終えたか (`enumeration_complete`) |
| `scripts` | スクリプトごとの `script` (タグ) と `languages` の配列。sofel の順 |
| `languages` の要素 | `language` (タグ。既定の言語システムでは `null`)、`required` (必須の機能の参照。無いときは `null`)、`features` (機能の参照の配列) |

sofel がフェイスを読めないとき (`inspect_face` が `Unreadable` を返す) は、`gsub` と `gpos` を `null` とし、操作は続ける。

`--json` の出力は、`source` と `faces` を持つ一つのオブジェクトである。
`faces` は、上のオブジェクトをフェイスの番号の順に並べた配列である。

人が読める出力は、フェイスごとに `Face N` の行で始める。
続く行に、`gsub` と `gpos` を除く上のキーを、表の順に `  <キー>: <値>` の形で一つずつ書く。
`null` は `none`、配列は `, ` で区切った一行、`tables` の要素は `<tag> (<length>)` とする。
続いて、`gsub` と `gpos` のそれぞれについて、次の行を書く。

- `  gsub: <status>` の一行。`complete` が `false` なら、行の終わりに ` (incomplete)` を足す。値が `null` なら `  gsub: none` と書く。
- 言語システムごとに `  gsub <script>/<language>: <機能>` の一行。既定の言語システムは `dflt` と書く。`<機能>` は、必須の機能があれば `required <tag>; ` を前に置き、機能のタグを `, ` で区切って並べる。引けないタグは `#<index>` と書く。

### validate

`validate` は、`sofel_validate::validate` の結果を、次のキーを持つ一つのオブジェクトにする。

| キー | 値 |
| --- | --- |
| `source` | 検証したフォント ID かパス |
| `valid` | `error` の指摘が無ければ `true` |
| `errors`、`warnings` | `error` の指摘の数と、`warning` の指摘の数 |
| `findings` | 指摘の配列。sofel の順 |
| `layout` | フェイスごとのまとめの配列。sofel の順。各要素は `font`、`damage_count`、`complete` を持つ |
| `layout_total` | コレクションの合計。`face_count`、`damage_count`、`complete` を持つ。sofel が返さないときは `null` |

`findings` の各要素は、次のキーを持つ。

| キー | 値 |
| --- | --- |
| `font` | フェイスの番号。ファイル全体の指摘では `null` |
| `table` | テーブルのタグ |
| `offset` | テーブルの中の位置 |
| `severity` | `error` か `warning` |
| `kind` | `Kind::id` の名前 |
| `message` | `Kind` の文 |
| `details` | `Kind::details` の名前と値のオブジェクト。整数は数、タグは文字列にする |

`--json` の出力は、この一つのオブジェクトである。
人が読める出力は、指摘ごとに `<source>[#<font>]: <table>+0x<offset>: <severity>: <message>` の一行を書く。
`#<font>` は、`font` が `null` でないときだけ書く。
`<offset>` は 16 進の小文字で書く。
続いて、`damage_count` が 1 以上か `complete` が `false` のまとめごとに、`<source>[#<font>]: layout damage: <damage_count>` の一行を書く。
`complete` が `false` なら、行の終わりに ` (incomplete)` を足す。
最後の行は `<errors> errors, <warnings> warnings` とする。

`valid` が `false` のとき、コマンドは結果を標準出力に書いたうえで、終了コード `3` を返す。
このとき、標準エラー出力には何も書かない。
終了コード `3` は「操作は終わり、フォントに `error` の指摘があった」を表し、この ADR で足す。
[ADR 0003](0003-cli-commands.md) の終了コードの表への追加は、この ADR を採択するときに、[ADR 0003](0003-cli-commands.md) のステータスの行に補足として記録する。
補足の中身は、終了コードの表に `3` を足すことと、終了コード `3` を [ADR 0003](0003-cli-commands.md) I4 の「操作に失敗したとき」に含めないことである。

### shape

`shape` のオプションは次のとおりである。

| オプション | 意味 |
| --- | --- |
| `--text TEXT` | シェーピングする文字列。必ず書く |
| `--features LIST` | カンマで区切った機能 (`kern,-liga` など)。各項目を `Feature::parse` で読む |
| `--direction ltr\|rtl\|ttb\|btt` | 方向。小文字の四つのどれか。省くと推し量る |
| `--script TAG` | ISO 15924 のスクリプト。ASCII の英字 4 文字。省くと推し量る |
| `--language BCP47` | 言語。省くと言語を指定しない |

sofel の CLI と違い、ktav は読めない値を捨てずに止まる。
`--features` の項目を `Feature::parse` が読めないとき、`--direction` が表の四つのどれでもないとき、`--script` が ASCII の英字 4 文字でないとき、`--language` が空のときは、`invalid_shape_option` で止まる。
実在しないスクリプトのタグ (`Zzzq` など) は止めない。
文字列に U+0000、U+000A、U+000D のどれかがあるときは、`invalid_text` で止まる。
空の文字列は、グリフが 0 個の結果を返す。

シェーピングは、sofel の CLI の既定と同じく、フォントのユニットで行う。
フェイスは `Font::new` で開き、既定のインスタンスを使う。
文字列は `UnicodeBuffer::push_utf32` で渡し、クラスターを文字の符号位置の番号 (0 始まり) にする。
シェーピングは `shape_with_extents` で行い、グリフの箱は `render_text_color` と同じく、`glyf_extents`、カラーのグリフの箱、`Outlines::glyph_extents` の順に引く。

結果は、`source`、`face`、`units_per_em`、`glyphs` を持つ一つのオブジェクトである。
`glyphs` は、sofel が返した順のグリフの配列で、各要素は次のキーを持つ。
長さの単位は、どれもフォントのユニットである。

| キー | 値 | sofel の値 |
| --- | --- | --- |
| `glyph_id` | グリフ ID | `GlyphInfo::glyph` |
| `cluster` | クラスター | `GlyphInfo::cluster` |
| `x_advance`、`y_advance` | 送り | `GlyphPosition` |
| `x_offset`、`y_offset` | ペンの位置からのずれ | `GlyphPosition` |
| `x`、`y` | 配置位置 | (ktav が計算する) |
| `extents` | `x_bearing`、`y_bearing`、`width`、`height`。範囲を返さないグリフでは `null` | `Outlines::glyph_extents` |

人が読める出力は、グリフごとの一行で、`glyph_id`、`cluster`、`x`、`y`、`x_advance`、`y_advance`、`x_offset`、`y_offset` の値を、この順にタブで区切って書く。
最初の行は、同じ順のキーの名前をタブで区切った見出しとする。

### render

`render` のオプションは次のとおりである。

| オプション | 意味 |
| --- | --- |
| `--ppem P` | 1 em あたりのピクセル数。1 以上 65,535 以下の整数。必ず書く |
| `--text TEXT` | 文字列を一行に描く。`--features`、`--direction`、`--script`、`--language` を、`shape` と同じ意味で併せて書ける |
| `--glyph GID` | グリフ ID のグリフを一つ描く。0 以上 4,294,967,295 以下の整数 |
| `--char U+XXXX` | 符号位置を `cmap` で引いたグリフを一つ描く。`XXXX` は 1 桁から 6 桁の 16 進で、Unicode のスカラー値とする |
| `--color` | カラーのグリフと、ビットマップのストライクのグリフを描く |
| `--palette N` | `--color` で使うパレットの番号。0 以上 65,535 以下の整数。省くと 0 |
| `--output FILE` | PNG を書く先。必ず書く |

`--text` の文字列とシェーピングのオプションは、`shape` と同じく確かめ、空の文字列も `invalid_text` で止める。
sofel が描けなかったとき (`RenderError`、`TextImageError`) は、sofel の文を付けて `render_failed` で止まる。
描いた画像の幅か高さが 0 のとき、すべての画素が地のとき (空のグリフなど) も、`render_failed` で止まる。

描き方は次のとおりである。

| 描くもの | `--color` なし | `--color` あり |
| --- | --- | --- |
| `--glyph`、`--char` | `sofel_glyph_render::render` でアウトラインを描く | `render_glyph_color` で、ビットマップのストライクを許して描く |
| `--text` | `render_text_gray_sfnt` で描く | `render_text_color` で、ビットマップのストライクを許して描く |

そのため、`--color` を付けない画像は、必ずグレースケールになる。
`--color` を付けた `--text` の画像は、必ず RGBA になる。
`--color` を付けた `--glyph` と `--char` の画像は、sofel が `RgbaImage` を返せば RGBA、`FaceImage` を返せばグレースケールになる。
`--palette N` は `Palette::Font(N)` として渡す。

画像は、`sofel-png` で PNG にする。

- グレースケールの画像は、被覆率を `255 - 被覆率` に変えて `encode_gray` に渡す。インクが黒、地が白になる。
- RGBA の画像は、乗算していない画素を変えずに `encode_rgba` に渡す。

`FILE` があれば上書きする。
画像は、`FILE` と同じディレクトリの一時ファイルに書き終えてから、`FILE` に名前を変える。
書けないときは、`output_error` で止まり、`FILE` は前のままとする。

結果は、`source`、`output`、`width`、`height`、`left`、`top`、`color` を持つ一つのオブジェクトである。
`left` と `top` は、画像の左上の画素の、ペンの原点からの位置 (sofel の値) である。
`color` は、画像が RGBA なら `true` である。
人が読める出力は、`Wrote <output> (<width>x<height>)` の一行である。

### 公開 API

`ktav_fonts::probe` モジュールに、CLI と同じ操作を足す。
CLI は、この API だけを呼ぶ。

```rust
pub struct Target { pub source: String, pub bytes: Vec<u8>, pub face: Option<u32> }

impl Target {
    pub fn from_file(path: &Path, face: Option<u32>) -> Result<Target>;
}

impl Library {
    pub fn probe_target(&self, id: &str) -> Result<Target>;
}

pub fn inspect(target: &Target) -> Result<Inspection>;
pub fn validate(target: &Target) -> Validation;
pub fn shape(target: &Target, request: &ShapeRequest) -> Result<Shaping>;
pub fn render(target: &Target, request: &RenderRequest) -> Result<Image>;

impl Image {
    pub fn width(&self) -> u32;
    pub fn height(&self) -> u32;
    pub fn left(&self) -> i32;
    pub fn top(&self) -> i32;
    pub fn is_color(&self) -> bool;
    pub fn png(&self) -> Vec<u8>;
}
```

- `Inspection`、`Validation`、`Shaping` は `Serialize` を持ち、JSON にすると CLI の `--json` の出力と同じになる。
- `validate` は、ファイルを読めた後は失敗しない。sofel の `validate` が失敗を指摘として返すためである。
- `ShapeRequest` は、`text` と、省ける `features`、`direction`、`script`、`language` を、文字列で持つ。読めない値の検査は `shape` が行う。
- `RenderRequest` は、`ppem` (0 でない `u16`)、描くもの (文字列とシェーピングの値、グリフ ID、`char` のどれか)、`color` (`--color` なしでは `None`、ありではパレットの番号の `Some`) を持つ。
- `Image` の欄は非公開で、`render` だけが作る。`render` は幅と高さが 1 以上で、地でない画素を持つ画像だけを返すので、`png` は失敗しない。`render` はファイルを書かない。CLI は、`Image::png` のバイト列を `--output` に書き、`Image` の値から結果のオブジェクトを作る。

### 依存と WASI

`sofel-font` のタグを `v1.0.0-rc3` に上げ、同じタグの `sofel-shape`、`sofel-outline`、`sofel-validate`、`sofel-glyph-render`、`sofel-raster`、`sofel-color`、`sofel-png` を依存に足す。
どれも sofel のリポジトリの中のクレートだけに依存する。

四つのコマンドは、WASI 版の CLI にも入れる。
どのコマンドもファイルの読み書きだけを使い、ネットワークを使わないためである。

### 文書

実装と同じ変更で、`docs/specifications.md` に「フォントファイルを調べる」の節を足し、README にコマンドの例を足す。

## 実装しないこと

- 複数のフォントでの文字列の組み、グリフの無い文字のフォールバック、行の分割。
- ヒンティングの指定、可変フォントのインスタンスの指定。既定のインスタンスだけを扱う。
- 外側のコンテナ、dfont、sfnt でないフォント (Type 1、PFR など) の `inspect`、`shape`、`render`。`validate` は sofel が受けつける形式をすべて受けつける。
- `inspect` での、sofel の `LayoutInfo` の `admission`、`features` (FeatureList の一覧)、`damage` の出力。損傷は `validate` が出す。
- PNG のほかの画像の形式と、標準出力への画像の書き出し。
- `--color` を付けない描画での、埋め込みのビットマップの使用。
- フォントファイルの修復。
- sofel の指摘の中身の作り直し。ktav は sofel の値を JSON の形に移すだけである。
- `ktav show` と `read_faces` の変更。

## 不変条件

- I1: `FONT_ID` で決まる調べる対象のフェイスの番号は、`Library::font` が返す `face` に等しく、バイト列の SHA-256 は `Library::font` が返す `sha256` に等しい。
- I2: `inspect` の `faces` の長さは、フェイスの番号が無いときファイルのフェイスの数に等しく、あるとき 1 である。
- I3: `inspect` の各フェイスで、`outlines` と `color` のどのタグも、`tables` の `tag` にある。
- I4: `validate` の `errors` と `warnings` は、`findings` のうち `severity` が `error` のものの数と、`warning` のものの数に等しく、`valid` は `errors` が 0 のときだけ `true` である。
- I5: `ktav font validate` の終了コードは、`valid` が `true` なら `0`、`false` なら `3` である。`--json` の有無で変わらない。
- I6: `shape` のどのグリフでも、`x` は前にあるすべてのグリフの `x_advance` の和に `x_offset` を足した値に等しく、`y` は `y_advance` の和に `y_offset` を足した値に等しい。
- I7: `shape` のどのグリフでも、`cluster` は文字列の符号位置の数より小さい。
- I8: `Image::png` の出力を PNG として読み戻すと、幅、高さ、画素の値が `Image` と等しい。グレースケールでは、読み戻した値は `255 - 被覆率` である。
- I9: `ktav font render` が失敗したとき、`--output` のパスにあったファイルは変わらず、無かったならファイルは作られない。
- I10: 四つのコマンドは、`--output` のファイルを除いて、フォントファイル、ライブラリの記録、状態のディレクトリのファイルを変えない。
- I11: `--json` を付けた四つのコマンドは、終了コードが `0` か `3` のとき、標準出力に一つの JSON の値を書き、標準エラー出力に何も書かない。終了コードが `1` のとき、標準出力は空で、標準エラー出力はエラーの JSON オブジェクト一つである。
- I12: `--color` を付けない `render` の画像はグレースケールで、`--color` を付けた `--text` の画像は RGBA である。
- I13: 二つ以上の誤りを持つ入力では、「コマンドと調べる対象」の節の確かめの順で最初に当たる誤りのコードで止まる。
- I14: `inspect` は、出どころのテーブルが無いか読めないフェイスでも止まらず、その値を `null` か空の配列にする。
- I15: 「使い方の誤り」の節の入力では、終了コードが `2` で、調べる対象を読まない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| フェイスが一つのファイルを `--file` で `inspect` | `faces` の長さは 1 | I2 |
| フェイスが二つのコレクションを `--file` で `inspect` | `faces` の長さは 2 | I2 |
| 上のコレクションを `--file --face 1` で `inspect` | `faces` の長さは 1、`face` は 1 | I2 |
| 上のコレクションを `--file --face 2` で `inspect`、`shape`、`render` | `invalid_font` で止まる | I11, I13 |
| 10 バイトのファイルを `validate` | `valid` は `false`、`errors` は 1 以上、終了コード `3` | I4, I5 |
| 指摘が無いフォントを `validate` | `valid` は `true`、`errors` は 0、終了コード `0` | I4, I5 |
| 無いパスとディレクトリを `--file` で渡す (四つの操作) | `font_file_unreadable`、終了コード `1` | I11, I13 |
| 10 バイトのファイルと、WOFF のファイルを `inspect`、`shape`、`render` | `invalid_font` で止まる | I11, I13 |
| `name` テーブルだけのフォントを `inspect` | `units_per_em` と `glyph_count` は `null`、`axes` と `outlines` は空の配列、`gsub` の `status` は `missing` | I3, I14 |
| `name` テーブルだけのフォントを `shape`、`render` | `invalid_font` で止まる | I13 |
| ファミリー名が無いフェイスを `inspect` | `family` は `null`。止まらない | I2, I14 |
| 取り出していないカタログのフォント ID を `inspect` | 状態のディレクトリのファイルは変わらない | I1, I10 |
| `--script toolongscript`、`--direction rabbit`、`--features '!!!'` で `shape` | `invalid_shape_option` で止まる | I11, I13 |
| 無いパスと `--direction rabbit` を併せて `shape` | `invalid_shape_option` で止まる | I13 |
| U+0000 を含む文字列と、改行を含む文字列を `shape`、`render` | `invalid_text` で止まる | I11, I13 |
| `--ppem 0`、`--ppem 65536`、`--char 41`、`validate --face 0` | 終了コード `2` | I15 |
| 空の文字列を `shape` | `glyphs` は空の配列 | I6, I7 |
| 一文字を `shape` | `glyphs` の最初の要素の `x` は `x_offset` に等しい | I6 |
| 空の文字列を `render` | `invalid_text` で止まり、`--output` のファイルは作られない | I9 |
| `cmap` に無い符号位置を `render --char` | `render_failed` で止まり、`--output` のファイルは変わらない | I9 |
| アウトラインの無いグリフ (スペース) を `render --glyph` | `render_failed` で止まる | I9 |
| 幅 1、高さ 1 の画像を描く | `png` を読み戻すと 1×1 で同じ値 | I8 |
| COLR のフォントの文字列を `--color` で `render` | RGBA の画像が書かれる | I8, I12 |

## 受けいれ条件

- A1: `ktav font inspect FONT_ID` と `ktav --json font inspect FONT_ID` が、ライブラリのフォントのメタデータを、人が読める形と JSON で出す。
- A2: `ktav font validate` が、壊れたファイルで指摘を出して終了コード `3` を返し、指摘が無いフォントで終了コード `0` を返す。
- A3: `ktav --json font shape` が、グリフ ID、クラスター、送り、ずれ、配置位置を JSON で出す。
- A4: `ktav font render` が、グリフと文字列を PNG に書き、カラーのグリフと文字列を `--color` で RGBA の PNG に書く。
- A5: `ktav_fonts::probe` の四つの関数が、CLI を通さずに同じ結果を返す。
- A6: `ktav compose` が書いた合成フォントを `--file` で渡して、四つのコマンドが動く。
- A7: 手で確かめる。手元の日本語のフォントと絵文字のフォントを `ktav font shape` と `ktav font render` に当て、`sofel shape` の結果とグリフ ID と送りが同じになること、描いた PNG の文字が読めることを見る。確かめたフォントと結果を、プルリクエストに書く。

## テスト設計

自動テストは、実装の前に書いて失敗を確かめる。
テストのフォントは、今のテストと同じくテストの中で組み立てる (`tests/cli.rs` の `write_font`、`tests/architecture.rs` の `append_face`)。
`shape` と `render` のテストには、`head`、`maxp`、`hhea`、`hmtx`、`cmap`、`glyf`、`loca` を持つフォントを新しく組み立てる。
このフォントは、送りが違う二つのグリフと、アウトラインの無いスペースのグリフを持つ。
カラーのグリフのテストには、COLR v0 のレイヤーを一つ持つフォントをテストの中で組み立てる。
WOFF のテストには、上のフォントを WOFF の入れ物に包んだバイト列を使う。

- I1: 手元のフォントとカタログのフォントで、`probe_target` の `face` を `Library::font` の `face` と、`bytes` の SHA-256 を `sha256` と比べる。
- I2、I3、I14: フェイスが一つのファイル、二つのコレクション、`name` テーブルだけのフォント、ファミリー名が無いフォントで、`faces` の長さと、`outlines`、`color`、`tables`、`null` の値を確かめる。
- I4、I5: 10 バイトのファイルと、指摘が無いフォントで、数と終了コードを確かめる。`--json` ありとなしの両方で確かめる。
- I6、I7: 二つのグリフのフォントで二文字をシェーピングし、`x` と `y` を足し算で確かめる。空の文字列と一文字でも確かめる。
- I8: 幅 1、高さ 1 の画像と、幅と高さが違う画像を、グレースケールと RGBA で `render` から作り、`png` を `sofel_png::decode_rgba` で読み戻して比べる。
- I9: 先にファイルを置いた `--output` と、置かない `--output` で、失敗する `render` の後のファイルを確かめる。
- I10: 手元のフォントとカタログのフォントで、四つのコマンドの前と後の、フォントファイルと状態のディレクトリのファイルの一覧と SHA-256 を比べる。
- I11: 境界の表の止まる入力で、標準出力が空で、標準エラー出力がエラーの JSON 一つであることを確かめる。終了コード `3` の `validate` で、標準エラー出力が空であることを確かめる。
- I12: COLR v0 のフォントを `--color` なしで描いて画像がグレースケールであることを、`--color` を付けた `--text` で RGBA であることを確かめる。
- I13: 境界の表の、誤りを二つ持つ入力で、コードを確かめる。
- I15: 境界の表の使い方の誤りで、終了コードが `2` であり、`--file` に置いた読めないパスでも `font_file_unreadable` にならないことを確かめる。
- A1 から A3、A5: 上のテストに加えて、`ktav_fonts::probe` の `inspect`、`validate`、`shape` の結果を JSON にしたものが、CLI の `--json` の出力と等しいことを確かめる。
- A4、A5: `ktav_fonts::probe::render` の `Image::png` のバイト列が `--output` のファイルと等しく、幅、高さ、`left`、`top` が CLI の結果と等しいことを確かめる。COLR v0 のフォントで `--color` を付け、`color` が `true` で、レイヤーの色の画素があることを確かめる。
- A6: `ktav compose` のテストの出力に、四つのコマンドを当てる。

## トレードオフ

sofel のライブラリの型を直接使う形を選んだ。
sofel の CLI の関数を呼んで出力を読み直す形にすると、ktav の結果は `sofel` のコマンドと同じになる。
しかし、ktav が sofel の出力の文字列の形 (JSON のキー、PGM と PAM のヘッダー) に依存し、`sofel-cli` とその依存をすべて取り込むことになる。
v1.0.0-rc3 では、必要な操作がすべてライブラリの型で公開されたので、この形を取る理由が無くなった。
代わりに、sofel の型は `Serialize` を持たないので、ktav が JSON の形を決めて移す。
そのため、ktav の JSON は `sofel` の `--json` の出力と同じではなく、`extents` の値も sofel の CLI と違う関数で求める。

ktav は、sofel の CLI が黙って捨てる読めないシェーピングのオプションを、エラーにする。
`sofel shape` と同じ結果にはならないが、打ち間違いを推し量った値で隠さない。

カタログのフォントを、キャッシュに取り出さずにアーカイブから読む。
調べるだけでキャッシュが増えないが、大きなフォントでは、呼ぶたびにアーカイブから展開する。

コマンドを `ktav font` の下にまとめた。
トップレベルに `validate` や `render` を置くと短く書けるが、`validate` がレシピやカタログの検証と紛れる。

`validate` の `error` の指摘に、終了コード `3` を足した。
終了コード `1` を使うと、ファイルを読めなかった失敗と、検証を終えて指摘があった結果を、呼び出す側が分けられない。
代わりに、[ADR 0003](0003-cli-commands.md) の終了コードの表が一つ増える。

`render` は `--output` を必ず取り、標準出力に画像を書かない。
パイプでつなげなくなるが、標準出力を結果の報告だけに使う今の決まり ([ADR 0003](0003-cli-commands.md)) を保てる。
`--output` に調べる対象のファイルを渡すと、そのファイルを上書きする。
これを止める決まりは置かず、I10 から `--output` のファイルを除いた。

## 参考文献

- [sofel v1.0.0-rc3 のソース](https://github.com/tett23/sofel/tree/v1.0.0-rc3/crates)
- [sofel の ADR 0157 (検証とレイアウトの損傷のまとめの API)](https://github.com/tett23/sofel/blob/v1.0.0-rc3/docs/adr/0157-expose-font-validation-and-damage-summary.md)
- [sofel の ADR 0158 (ビットマップのストライクと文字列の画像の API)](https://github.com/tett23/sofel/blob/v1.0.0-rc3/docs/adr/0158-expose-bitmap-strike-and-text-image-apis.md)
- [sofel の ADR 0159 (グレースケールと RGBA の PNG の書き出し)](https://github.com/tett23/sofel/blob/v1.0.0-rc3/docs/adr/0159-add-grayscale-and-rgba-png-encoder.md)
- [PNG (Portable Network Graphics) Specification (Third Edition)](https://www.w3.org/TR/png-3/)
- [HarfBuzz の `hb-shape` の出力の形](https://harfbuzz.github.io/utilities.html#utilities-command-line-hbshape)
