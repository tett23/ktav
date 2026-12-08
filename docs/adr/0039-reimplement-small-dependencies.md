# ADR 0039: 小さな依存を再実装する

Status: accepted-pending

## 文脈

ktav の依存は、`Cargo.lock` で 142 個の crate になる。
メンテナーの全リポジトリの決まりは、ライセンスに問題が無く、再実装が容易な依存を、dependencies に入れずに再実装するとしている。
使う機能が限られているときは、使う機能だけを実装してよい。

メンテナーは、2026-12-08 に、次のことを決めた。

- 再実装しないほうがよいもののほかは、再実装する。
- read-fonts と skrifa は、ktav で再実装せず、sofel に置き換える可能性がある。

この ADR は、再実装する依存、残す依存、再実装の範囲を決める。

## 調査した事項

調べたのは main の `c95fe3e` である。

### 依存と使う範囲

`Cargo.toml` の依存と、`src` と `tests` での使い方は次のとおりである（`git grep` で数えた）。

| 依存 | ライセンス | ktav が使うもの | 主な使用箇所 |
| --- | --- | --- | --- |
| `dirs` 7 | MIT/Apache-2.0 | `data_local_dir()` だけ | `src/library.rs:26` |
| `sha2` 0.10 | MIT/Apache-2.0 | `Sha256`（`new`、`update`、`finalize`、`digest`）と `Digest` | `src/lib.rs:43,52`、`src/catalog.rs:7,756`、`src/catalog/multipart.rs:6,63,69`、`src/system.rs:126-127` |
| `tempfile` 3 | MIT/Apache-2.0 | 下の「`tempfile` の使い方」の表 | `src` に 17 箇所、`tests` に `tempfile::tempdir` が 106 箇所 |
| `zip` 0.6.6 | MIT | 下の「`zip` の使い方」の表 | `src/catalog.rs`、`tests/catalog.rs`、`tests/cli.rs`、`tests/font_probe.rs` |
| `http` 1 | MIT/Apache-2.0 | `http::Uri` の解析だけ | `src/catalog.rs:795`（`check_url`） |
| `clap` 4.6 | MIT/Apache-2.0 | `derive(Parser, Subcommand, ValueEnum)` | `src/bin/ktav.rs` |
| `serde`、`serde_json` | MIT/Apache-2.0 | derive と JSON の読み書き | `src/model.rs`、`src/compose.rs` など |
| `toml` 1.2 | MIT/Apache-2.0 | `from_str` | `src/catalog.rs`、`src/compose.rs` |
| `ureq` 3.5（rustls） | MIT/Apache-2.0 | HTTPS の取得 | `src/catalog.rs` |
| `read-fonts` 0.46、`skrifa` 0.49 | MIT/Apache-2.0 | フォントの表の読みと、輪郭の取得 | `src/sfnt.rs`、`src/compose*.rs` |
| `rustix` 1.1 | Apache-2.0 WITH LLVM-exception など | `renameat_with`、`open`、`openat`、`mkdirat`、`renameat`、`unlinkat` | `src/compose_ttf.rs:2341-2343`、`src/permissions.rs:7-8` |
| `core-foundation` 0.10 | MIT/Apache-2.0 | macOS の同梱フォントの情報 | `src/system.rs` |

ライセンスは `cargo metadata --format-version 1 --offline` の `license` の値である。
`src/lib.rs:51` には、16 進の文字列を返す `pub fn sha256(bytes) -> String` がすでにある。

### `tempfile` の使い方

| 使うもの | 使用箇所 |
| --- | --- |
| `NamedTempFile::new_in` と、`Write` での書き込み | `src/lib.rs:153-154`、`src/local.rs:247-248`、`src/bin/ktav.rs:819`、`src/catalog/search_index.rs:186-188` |
| `as_file`、`as_file_mut` | `src/catalog.rs:329,356,357,498,506,522`、`src/local.rs:249`、`src/catalog/search_index.rs:189` |
| `persist`（上書きする名前の変更）と、戻り値の `File` | `src/catalog.rs:523-525` |
| `persist_noclobber`（上書きしない名前の変更）と、`AlreadyExists` での分岐 | `src/catalog.rs:359`、`src/lib.rs:194-196` |
| `PersistError` の `.error` | `src/bin/ktav.rs:820`、`src/catalog.rs:360,523`、`src/local.rs:251`、`src/lib.rs:196,203` |
| `Builder::new().prefix(..).tempdir_in(..)` | `src/cache.rs:147-149`、`src/compose_ttf.rs:2298-2300` |
| `tempdir_in` | `src/imports.rs:222` |
| `TempDir::path`、`TempDir::keep` | `src/cache.rs:151`、`src/imports.rs:233`、`src/compose_ttf.rs:2336` |
| `tempdir()`（テスト） | `tests` の 106 箇所 |

今の `persist_noclobber` は、`renameat_with(NOREPLACE)` を使い、使えないときは `hard_link` と削除に落ちる（`tempfile-3.27.0/src/file/imp/unix.rs:94-134`）。
今の `NamedTempFile` は、Unix では権限 0o600 で作られ、`persist` の後もその権限が残る（`unix.rs:20-24`）。
`src/cache.rs:154` は `TempDir` の中身を `fs::rename` で移すので、`TempDir` の `Drop` は、無いパスを消すときの誤りを捨てる必要がある。

`tempfile` は WASI でも通る経路で使われる（`src/catalog.rs:497`、`src/lib.rs:153`、`src/local.rs:247`、`src/imports.rs:222`、`src/cache.rs:147` に cfg は無い）。
`wasm32-wasip1` の `std::process::id()` はパニックする（std の `sys/process/unsupported.rs:331-333`）。

### `zip` の使い方

| 使うもの | 使用箇所 |
| --- | --- |
| `ZipArchive<File>` を `Mutex` に入れて持つ、`ZipArchive<Cursor<Vec<u8>>>`、`impl Read + Seek` | `src/catalog.rs:116,199,529,712` |
| `file_names()`、`len()`、`by_index()`、`name()`（名前の重複の検出） | `src/catalog.rs:546-573` |
| `by_name()`、`is_file()`、`unix_mode()`（シンボリックリンクの拒否） | `src/catalog.rs:716-727` |
| 書き（`ZipWriter`、deflate、水準 6、`DateTime::default()`、`unix_permissions(0o644)`）と、`serde_json::to_writer` での `Write` | `src/catalog.rs:325-352` |
| テストの書き（`ZipWriter::new(Cursor::new(Vec::new()))`、`FileOptions::default()`、`Write`、`finish().into_inner()`） | `tests/catalog.rs:51-56`、`tests/cli.rs:188-197`、`tests/font_probe.rs:356-361` |
| テストの読み（`by_name`、メンバーの `Read`、`header_start()`、`data_start()`） | `tests/catalog.rs:304,365,389,547-551,639-643` |

今の書きは、外部属性に `0o100644 << 16` を入れ、作成元を Unix にする（`zip-0.6.6/src/write.rs:380,397`）。
名前が ASCII でないときは UTF-8 のフラグを立てる（`write.rs:1095-1099`）。
ZIP64 の記録は、位置と大きさが `0xFFFFFFFF` を超えるとき、または個数が `0xFFFF` を超えるときに書く（`write.rs:839-840`）。
個数がちょうど 65,535 のときは、個数の欄に `0xFFFF` を書き、ZIP64 の記録は書かない。
今の読みは、ディレクトリの判定を名前の末尾の `/` か `\` で決める（`read.rs:935-941`）。
UTF-8 のフラグの無い名前は CP437 として復号する（`read.rs:694-695`）。
同じ名前のメンバーが二つあるとき、`by_name` は後ろのメンバーを返す（`read.rs:430`）。
`tests/catalog.rs:547-557` は、メンバーのローカルヘッダーの署名を 0 にした ZIP で、カタログを開くことは成功し、そのメンバーの読みは誤りになることを確かめている。
[ADR 0005](0005-build-and-update-catalog.md) は、同じ入力からバイト列が一致するスナップショットを作ると決めている（`0005:43-44`）。

### `http` と WASI

`ureq` は `ureq::http` として `http` を再公開する（`ureq-3.5.0/src/lib.rs:583`）。
しかし、`ureq` は WASI の依存に無い（`Cargo.toml:29-30`）。
`check_url` は cfg が無く WASI でもコンパイルされるので、`ureq::http::Uri` には置き換えられない。
`check_url` は、`http::Uri` として解析できないときに「Invalid upstream URL」を返し、scheme が `https` でないか、authority が無いか `@` を含むときに「An upstream archive requires an HTTPS URL」を返す（`src/catalog.rs:794-806`）。
`http::Uri` は、scheme を大文字と小文字を区別せずに読み、空白と制御文字を誤りにし、authority では `<` などの URL に使えない文字と ASCII のほかの文字を誤りにする。
パスと query の ASCII のほかの文字と、fragment は確かめない。
テストの upstream の URL（`tests/catalog.rs:13,135,236,526`、`tests/cli.rs:209`、`tests/cache.rs:71`、`src/catalog/multipart_tests.rs:207`）は、どれも `https://` と ASCII の文字だけから成る。

### sofel にある代わり

- `sofel-inflate` は、deflate、zlib、gzip の伸長と CRC-32 を公開する（ktav が依存する sofel の `v1.0.0-rc3` の `crates/sofel-inflate/src/lib.rs:37` の `deflate`、`wrappers.rs:4` の `crc32`、`:26` の `zlib`、`:92` の `gzip`）。
  `v1.0.0-rc3` の `sofel-inflate` は、`wasm32-wasip1` でもビルドできる（`cargo +1.99 build --offline --target wasm32-wasip1`）。
  どれもバイト列の全体と伸長後の上限を取り、続きから計算する API は無い。
  ktav は、すでに `sofel-inflate` に依存している（Linux と Apple の対象だけ、`Cargo.toml:32-34`）。
- `sofel-inflate` には、deflate の圧縮が無い。
- sofel の `tools/font-gallery/src/derive.rs:92` に、SHA-256 の関数がある。
  これはツールの中の関数で、crate として公開されていない。

### 配布の対象

配布のネイティブの対象は `x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin` である（[ADR 0024](0024-retire-intel-mac-release-artifacts.md)）。
WASI の CLI も配布する（[ADR 0025](0025-package-the-wasi-cli.md)）。
全件のカタログ（ローカルの名前は `all-1`）は 29,404,398,009 バイトで、4 GiB を超え、カタログ版 `2` として分割して配布している（[ADR 0026](0026-distribute-large-catalogs-in-parts.md)）。
CLI の `catalog` のサブコマンドは `index`、`build`、`update` で、`build` と `update` は WASI に無い（`src/bin/ktav.rs:318-334,623,634`）。

## 実装すること

### 再実装する依存

次の依存を外し、ktav の中に使う機能だけを実装する。

| 依存 | 置き換え | 範囲 |
| --- | --- | --- |
| `dirs` | `src/platform/dirs.rs` の `data_local_dir()` | macOS は `$HOME/Library/Application Support`、Linux は `$XDG_DATA_HOME`（絶対パスのときだけ）か `$HOME/.local/share`。ほかの OS と、`HOME` が無いか空のときは `None`。`getpwuid_r` でホームを引くことはしない |
| `sha2` | `src/sha256.rs` の `Sha256`（`new`、`update`、`finalize`）と `digest(bytes) -> [u8; 32]` | FIPS 180-4 の SHA-256 だけ。今の `ktav::sha256(bytes) -> String` は、これを使って残す |
| `tempfile` | `src/tempfile.rs` | 上の「`tempfile` の使い方」の表のものだけ。下の「`tempfile` の作り」に従う |
| `zip` | `src/zip.rs` の読みと書き | 上の「`zip` の使い方」の表のものだけ。下の「`zip` の作り」に従う |
| deflate の圧縮 | `src/deflate.rs` | LZ77（ウィンドウ 32 KiB、ハッシュチェーン）と動的ハフマン符号（RFC 1951）。全体の出力が、入力を 65,535 バイトごとの格納のブロックで書いた列より長くなるときは、その格納のブロックの列を出力にする。出力は `sofel-inflate` で伸長できること |
| `http` | `check_url` の中の自前の確かめ | 下の「`check_url` の作り」に従う |

ZIP の読みは WASI でも使うので、`sofel-inflate` は、すべての対象の依存にする。
テストも、ktav の `tempfile` と `zip` を使う。
テストから使えるように、`tempfile` と `zip` のモジュールはライブラリで公開する。

### `tempfile` の作り

- 名前は、接頭辞、時刻、プロセスの中の呼び出しごとの番号から作る。
  Unix ではプロセス ID も入れる。
  WASI では `std::process::id()` がパニックするので、プロセス ID を入れない。
- ファイルは `create_new` で作り、Unix では権限 0o600 で作る。
  ディレクトリは `create_dir` で作る。
  名前が重なったら番号を変えて、最大 100 回やり直す。
- `persist` は、上書きする名前の変更をし、`File` を返す。
- `persist_noclobber` は、行き先があれば `AlreadyExists` の誤りを返し、上書きしない。
  Linux と macOS は `rustix` の `renameat_with(NOREPLACE)` を使い、それが使えないときと、ほかの OS では、`hard_link` と元の名前の削除を使う。
- `persist` と `persist_noclobber` は、失敗したとき、`io::Error` を `.error` に持ち、一時ファイルを返す `PersistError` を返す。
- `TempDir::keep` は、消さずにパスを返す。
- `Drop` は、ファイルかディレクトリを消し、消すときの誤り（無いパスを含む）は捨てる。

### `zip` の作り

- 読みは、終端の記録を後ろから探し、中央ディレクトリを読む。
  格納（stored）と deflate を扱い、ほかの方式と暗号化したメンバーは誤りにする。
- 読みは、メンバーの圧縮した列を中央ディレクトリの圧縮後の大きさだけ読み、`sofel-inflate` の `deflate` に、中央ディレクトリの伸長後の大きさを上限として渡す。
  メンバーごとに、圧縮した列と伸長した列の両方がメモリに載る。
- 読みは、伸長した列の CRC-32 を中央ディレクトリの値と比べ、違えば誤りにする。
- 読みは、名前の一覧（重複を除く）、重複を含む個数、番号での取得、名前での取得、名前、Unix のモード、ディレクトリの判定、ローカルヘッダーの位置、データの位置と、メンバーの中身の `Read` を公開する。
- 読みの振る舞いは、今の `zip` 0.6.6 に合わせる。
  - ディレクトリの判定は、名前の末尾の `/` か `\` で決める。
  - UTF-8 のフラグの無い名前は CP437 として復号する。
  - 同じ名前のメンバーが二つあるとき、名前での取得は後ろのメンバーを返す。
  - 開くときはローカルヘッダーを読まない。メンバーを読むときにローカルヘッダーの署名を確かめ、違えば誤りにする。
  - 終端の記録、中央ディレクトリの記録、ローカルヘッダーの欄が印の値（`0xFFFF` か `0xFFFFFFFF`）で、対応する ZIP64 の記録か拡張の欄が無いときは、欄の値をそのまま使う。
- 書きは、`ZipWriter::new(W)`（`W: Write + Seek`）で始め、`start_file(name, options)` でメンバーを始め、`Write` で中身を受け、次の `start_file` か `finish` で、そのメンバーの全体を圧縮して書く。
  `finish(&mut self) -> Result<W>` は、中央ディレクトリと終端の記録を書いて `W` を返す。
  `finish` を呼ばずに `Drop` したときは、何も足さない。
  誤りの型は `ZipError` で、`Display` を持つ。
  メンバーの中身は、書くまでメモリに持つ。
  ローカルヘッダーに CRC-32 と大きさを書き、データ記述子は使わない。
- 書きは、deflate の圧縮（`src/deflate.rs`）か格納を選べる。
  `FileOptions` は、`default()`（deflate）、`compression_method`、`compression_level`、`last_modified_time`、`unix_permissions` を持つ。
  `compression_level` と `last_modified_time` は受けて捨て、`unix_permissions` は 0o644 だけを受けいれる。
  時刻は 1980-01-01 00:00、外部属性は `0o100644 << 16`、作成元は Unix とする。
  名前が ASCII でないときは、UTF-8 のフラグを立てる。
- 書きは、メンバーの位置を、渡された `Write + Seek` の位置（`stream_position`）で記録する。
- 読みと書きの両方で ZIP64 を扱う。
  書きは、メンバーのローカルヘッダーの位置が `0xFFFFFFFF` 以上のとき、そのメンバーの中央ディレクトリの記録に ZIP64 の拡張の欄を書く。
  書きは、どれかのメンバーが拡張の欄を持つか、中央ディレクトリの位置か大きさが `0xFFFFFFFF` 以上か、メンバーの個数が `0xFFFF` 以上のとき、ZIP64 の終端の記録と、その位置の記録を書く。
  APPNOTE は、これらの欄の `0xFFFFFFFF` と `0xFFFF` を ZIP64 の記録を見よという印にしているためである。
  今の `zip` 0.6.6 は、どの欄も値が印を超えるときだけ ZIP64 を書く（`write.rs:839-840`）ので、値がちょうど印のときの振る舞いが違う。
  一つのメンバーの伸長後か圧縮後の大きさが `0xFFFFFFFF` 以上のときは、書きの誤りにする。

### `check_url` の作り

- URL の全体に空白か制御文字があるか、authority に ASCII のほかの文字か `<`、`>`、`"`、`{`、`}`、`|`、`\`、`^`、`` ` `` のどれかがあれば、「Invalid upstream URL」を返す。
- scheme を、大文字と小文字を区別せずに `https` と比べる。
  `https://` で始まらないか、その後の `/`、`?`、`#` の前までの authority が空か `@` を含むときは、「An upstream archive requires an HTTPS URL」を返す。
- 今の `http::Uri` とは、次の点で違う。
  - 受けいれるようになる：authority の `%`、対にならない `[` と `]`、port の二つめの `:`、65,535 バイト以上の URL。
  - 誤りになる：fragment の空白と制御文字。
  - 文言が「Invalid upstream URL」から「An upstream archive requires an HTTPS URL」に変わる：authority が空の URL（`https:///a.zip`、`https://`、空文字列など）と、authority が `@` だけを含む URL。
  ktav の upstream の URL は、公開の配布元の URL だけなので、この違いを受けいれる。

### 0014〜0017 を載せるときの依存

提案中の [ADR 0014](0014-list-published-catalog-fonts.md)〜0017（カタログの一覧と、配布元からの同期）の作業中の実装は、`base64`、`flate2`、`tar`、`lzma-rust2` を足している。
この実装を main に載せるときは、次のとおりにする。

- `base64` は足さず、`STANDARD.encode` と `STANDARD.decode` だけを実装する（RFC 4648 の標準のアルファベット、`=` のパディング）。
  復号は、アルファベットのほかの文字と、パディングの誤りを誤りにする。
- `flate2` は足さず、gzip の伸長に `sofel-inflate` の `gzip` を使う。
  入力の全体を読んでから伸長し、伸長後の上限は 1 GiB とする。
  上限を超える入力は誤りにする。
- `tar` は足さず、ustar と pax の拡張ヘッダー（`path` のキー）と GNU の長い名前（`L` の種類）の読みだけを実装する。
  通常のファイルとディレクトリのほかの種類（リンクなど）は、中身を読まずに飛ばす。
  ヘッダーのチェックサムが合わないときと、名前に `..` の要素か絶対パスがあるときは、誤りにする。
- `lzma-rust2`（xz）は残す。

### 残す依存

次の依存は再実装しない。

| 依存 | 理由 |
| --- | --- |
| `clap` | derive のマクロと、使い方の文の生成を含み、使う範囲が広い |
| `serde`、`serde_json` | derive のマクロに頼り、型の数が多い |
| `toml` | serde と組み合わせた TOML の読みで、規模が大きい |
| `ureq` | HTTPS と TLS を含む |
| `lzma-rust2` | LZMA2 と xz のコンテナで、規模が大きい |
| `rustix`、`core-foundation` | 再実装すると、OS の関数を呼ぶ `unsafe` のコードが ktav に増える |
| `read-fonts`、`skrifa` | ktav では再実装しない。sofel への置き換えは、ktav [ADR 0040](0040-read-fonts-with-sofel.md) で決める |

### 文書

- [docs/specifications.md](../specifications.md) に、依存の方針（再実装したもの、残したもの）を書く。
- README の依存の記述があれば直す。

## 実装しないこと

- 残す依存の再実装。
- read-fonts と skrifa を sofel に置き換えること。ktav [ADR 0040](0040-read-fonts-with-sofel.md) で決める。
- 暗号化した ZIP、deflate と格納のほかの圧縮の方式。
- 伸長後か圧縮後が `0xFFFFFFFF` バイト以上の一つのメンバーの書き。
- ZIP と gzip のストリームのままの伸長。
- `tempfile` の名前に暗号論的な乱数を使うこと。名前の重なりは `create_new` で検出する。
- `HOME` が無いときに、`getpwuid_r` でホームを引くこと。
- Windows の対応。配布の対象に無い。

## 不変条件

- `I1`: 任意のバイト列について、`digest(bytes)` は FIPS 180-4 の SHA-256 の値と等しい。`update` を任意に分けて呼んでも、結果は一度に与えたときと等しい。
- `I2`: 任意のバイト列について、`deflate` で圧縮した列を `sofel-inflate` の `deflate` で伸長すると、元の列と等しい。元の長さを n とすると、圧縮した列の長さは n + 5 × ⌈n / 65,535⌉ + 5 以下である。
- `I3`: ktav の `zip` で書いた ZIP を ktav の `zip` で読むと、すべてのメンバーの名前と中身が書いたものと等しく、`unzip -t`（Info-ZIP）がエラーを出さない。
- `I4`: ktav の `zip` の読みは、伸長した列の CRC-32 が中央ディレクトリの値と合わないか、ローカルヘッダーの署名が違うとき、そのメンバーの読みを誤りにし、ZIP を開くことは誤りにしない。
- `I5`: `NamedTempFile` と `TempDir` は、`Drop` の後にファイルやディレクトリを残さない。`persist`、`persist_noclobber`、`keep` で残したものは残る。
- `I6`: `data_local_dir()` は、macOS では `$HOME/Library/Application Support` を、Linux では絶対パスの `$XDG_DATA_HOME` を、それが無いか相対パスなら `$HOME/.local/share` を返し、`HOME` が無いか空なら `None` を返す。
- `I7`: メンバーのローカルヘッダーの位置が `0xFFFFFFFF` 以上か、メンバーが 65,535 個以上の ZIP を書くと、ktav は ZIP64 の終端の記録を書き、ktav の読みはすべてのメンバーを読める。位置が `0xFFFFFFFF` 以上のメンバーは、ZIP64 の拡張の欄を持つ。
- `I8`: `persist_noclobber` は、行き先があるとき `AlreadyExists` の誤りを返し、行き先の中身を変えない。
- `I9`: Unix で `NamedTempFile` が作るファイルの権限は 0o600 である。
- `I10`: 同じメンバーの列を二度書くと、二つの ZIP のバイト列は等しい。
- `I11`: 任意のバイト列について、`STANDARD.decode(STANDARD.encode(bytes))` は元の列と等しく、RFC 4648 の例の値と一致する。
- `I12`: `check_url` は、上の「`check_url` の作り」の条件を満たす URL だけを受けいれ、条件ごとに決めた文言の誤りを返す。
- `I13`: ktav の `zip` の読みは、`zip` 0.6.6 で書いたカタログの ZIP（ZIP64 の記録の無い、個数の欄が `0xFFFF` のものを含む）と、Info-ZIP で書いた ZIP（データ記述子つき、コメントつき）のすべてのメンバーを、`zip` 0.6.6 と同じ名前と中身で読む。
- `I14`: ktav の tar の読みは、ustar、pax の `path`、GNU の長い名前で書いた同じファイルの列を、同じ名前と中身で読む。
- `I15`: gzip の伸長は、伸長後の長さが 1 GiB を超える入力を誤りにする。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空のバイト列 | SHA-256 は `e3b0c442…b855` | I1 |
| `abc` | SHA-256 は `ba7816bf…15ad` | I1 |
| `abcdbcdecdefdefg…nopq`（56 バイト、448 ビット） | SHA-256 は `248d6a61…06c1` | I1 |
| `a` を 55、56、63、64、65 個（パディングの境界） | `sha2` で求めた値と等しい | I1 |
| 1,000,000 個の `a` を 1 バイトずつ `update` | `cdc76e5c…2cd0` | I1 |
| 空の列を圧縮 | 伸長すると空 | I2 |
| 1 バイト、32 KiB ちょうど、32 KiB + 1 | 伸長すると元と等しい | I2 |
| 1 MiB の乱数 | 伸長すると元と等しく、長さは上限以下 | I2 |
| 同じ 1 バイトを 1 MiB | 伸長すると元と等しい | I2 |
| メンバーが 0 個の ZIP | 読める | I3 |
| 空のメンバー、1 MiB のメンバー、ASCII でない名前 | 名前と中身が等しい | I3 |
| 中央ディレクトリの CRC-32 を 1 ビット変えたメンバー | 開くことは成功し、そのメンバーの読みが誤り | I4 |
| 署名を 0 にしたローカルヘッダーのメンバー | 開くことは成功し、そのメンバーの読みが誤り | I4 |
| `NamedTempFile` を作って `Drop` | ファイルが残らない | I5 |
| `TempDir` を作って `Drop` | ディレクトリが残らない | I5 |
| `persist` と `keep` で残したもの | `Drop` の後も残る | I5 |
| `TempDir` の中身を `fs::rename` で移してから `Drop` | パニックしない | I5 |
| `HOME=/h`（macOS） | `/h/Library/Application Support` | I6 |
| `XDG_DATA_HOME=/x`（Linux） | `/x` | I6 |
| `XDG_DATA_HOME=relative`（Linux） | `$HOME/.local/share` | I6 |
| `HOME` が無い、`HOME` が空 | `None` | I6 |
| 65,534 個の空のメンバー | ZIP64 の記録が無く、すべて読める | I7 |
| 65,535 個の空のメンバー（個数が `0xFFFF`） | ZIP64 の終端の記録があり、すべて読める | I7 |
| ローカルヘッダーの位置が `0xFFFFFFFE` のメンバー | 拡張の欄が無く、読める | I7 |
| ローカルヘッダーの位置が `0xFFFFFFFF` のメンバー | 拡張の欄と ZIP64 の終端の記録があり、読める | I7 |
| 行き先があるときの `persist_noclobber` | `AlreadyExists`、行き先は変わらない | I8 |
| 作ったばかりの `NamedTempFile` | 権限は 0o600 | I9 |
| 同じ三つのメンバーを二度書く | バイト列が等しい | I10 |
| 空、`f`、`fo`、`foo`、`foob`、`fooba`、`foobar` | RFC 4648 の 10 節の値 | I11 |
| `Zg=`、`Zg`、`Z!==` の復号 | 誤り | I11 |
| `https://example.com/a.zip`、`HTTPS://example.com/a.zip` | 受けいれる | I12 |
| `http://example.com/a.zip`、`https:///a.zip`、`https://u@example.com/a.zip` | 「An upstream archive requires an HTTPS URL」 | I12 |
| `https://example.com/a b`、`https://exémple.com/`、`https://exa<mple.com/` | 「Invalid upstream URL」 | I12 |
| `zip` 0.6.6 で書いた、65,535 個のメンバーの ZIP | すべて読める | I13 |
| `zip` 0.6.6 で書いた、ASCII でない名前と重複した名前の ZIP | 名前と、名前での取得の結果が `zip` 0.6.6 と等しい | I13 |
| UTF-8 のフラグを消し、`0x80` 以上のバイトを名前に持つメンバー | CP437 で復号した名前 | I13 |
| `\` で終わる名前のメンバー | ディレクトリと判定する | I13 |
| Info-ZIP で、標準入力から書いたデータ記述子つきの ZIP と、コメントつきの ZIP | すべて読める | I13 |
| 100 文字ちょうどの名前と、101 文字の名前（pax と GNU の両方） | 名前と中身が等しい | I14 |
| 伸長後がちょうど上限の gzip、上限 + 1 バイトの gzip | 前は読め、後は誤り | I15 |

## 受けいれ条件

- `A1`: `Cargo.toml` から `dirs`、`sha2`、`tempfile`、`zip`、`http` が消える。
- `A2`: 不変条件の I1 から I10、I12、I13 のテストと、既存のテストがすべて通る。I11、I14、I15 のテストは、0014〜0017 の実装を main に載せるときに足し、通る。
- `A3`: `catalog/inputs.toml` を `catalog build` で作った ZIP の大きさが、置き換える前の `zip` の水準 6 の大きさの 1.10 倍以下である。メンテナーの手元で両方を作り、二つの大きさを実装の PR に書く。
- `A4`: 置き換える前の ktav の `catalog update 2` で入れたカタログ（`catalog/current.zip`、29 GB）を、置き換えた後の ktav の `search --source catalog` と `fetch` で読める。
- `A5`: `Cargo.lock` の crate の数が減り、前と後の数を実装の PR に書く。
- `A6`: `wasm32-wasip1` の CLI のビルドが通り、Wasmtime で、[ADR 0025](0025-package-the-wasi-cli.md) の確かめ（公開したディレクトリのカタログの検索）が通る。

## テスト設計

- I1 は、NIST の SHA-256 の例（空、`abc`、448 ビットの例、100 万個の `a`）は NIST の値と比べ、パディングの境界の長さ（`a` を 55、56、63、64、65 個）は、`sha2` を外す前に `sha2` で求めた値と比べる。
  分けた `update` は、同じ入力を 1 バイトずつと 7 バイトずつで与えて比べる。
- I2 は、境界の表の入力と、固定のシード値で作った乱数の列を使う。
- I3 は、ktav で書いた ZIP を ktav で読み、Info-ZIP の `unzip -t` があるときはそれでも確かめる。
- I4 は、書いた ZIP の中央ディレクトリの CRC-32 と、ローカルヘッダーの署名を書き換えて読む。
- I5、I8、I9 は、作った名前の存在、中身、権限を、操作の前と後で確かめる。
- I6 は、環境変数を差し替えられる内部の関数（`HOME` と `XDG_DATA_HOME` の値を引数に取る）でテストする。
- I7 の位置のテストは、一時ファイルの位置を `0xFFFFFFFE` と `0xFFFFFFFF` へ進めてから書き手に渡す（ファイルの頭は疎のまま残る）。
  個数のテストは、`Cursor` に書く。
- I10 は、同じメンバーを二つの `Cursor` に書いて比べる。
- I11 は、RFC 4648 の 10 節の例を使う。
- I12 は、境界の表の URL を `check_url` に渡して、受けいれと誤りの文言を確かめる。
- I13 は、`zip` を外す前に `zip` 0.6.6 で書いた小さな ZIP をテストのデータに置き、ktav の読みの結果を、外す前に `zip` 0.6.6 で読んだ結果と比べる。
  65,535 個のメンバーで ZIP64 の記録の無い ZIP は、ktav で書いた ZIP から、ZIP64 の終端の記録とその位置の記録を除き、終端の記録の位置を直して作る。
  CP437 と `\` の行は、書いた ZIP の名前とフラグのバイトを書き換えて作る。
  Info-ZIP の ZIP は、テストのデータに置く。
- I14 は、GNU tar で書いた三つの形式の tar をテストのデータに置く。
- I15 は、上限を引数に取る内部の関数で、上限を 1 MiB にしてゼロの列で確かめる。gzip のデータは、ktav の deflate の出力に gzip のヘッダーと末尾を付けて作る。
- A3 と A4 は手で確かめる。
  A4 は、メンテナーが、置き換える前の ktav で `catalog update 2` を済ませた管理データのディレクトリで、置き換えた後の ktav の `search --source catalog` と `fetch` を動かし、結果を実装の PR に書く。
- A6 は、`wasm32-wasip1` でビルドし、Wasmtime で [ADR 0025](0025-package-the-wasi-cli.md) の確かめの手順を動かす。
- テストの名前は `adr0039_i<番号>_…` の形とする。
- 自動テストは、実装の前に失敗することを確かめてから実装する。

## トレードオフ

- 依存を減らすと、ビルドの時間と、サプライチェーンの攻撃面が小さくなる。
  その代わり、SHA-256、deflate の圧縮、ZIP の読み書きの正しさを ktav が受け持つ。
  そのため、不変条件を既存の実装と標準の値で確かめる。
- 自前の deflate の圧縮は、`zip` が使う圧縮器より出力が大きくなりうる。
  上限を A3 で 1.10 倍とする。
- ZIP64 を扱うので、ZIP の実装は大きくなる。
  その代わり、4 GiB を超える公開のカタログを読み書きできる。
- ZIP と gzip の読みは、圧縮した列と伸長した列の両方をメモリに載せる。
  今の `zip` は伸長した列だけを載せるので、メンバーごとのメモリの使用は増える。
  `sofel-inflate` にストリームの API が無いためである。
- ZIP の書きは、メンバーの中身を書くまでメモリに持つ。
  今の `zip` は書きながら圧縮するので、メンバーごとのメモリの使用は増える。
- `check_url` の自前の確かめは、`http::Uri` と一部の誤りの入力で振る舞いが違う。
- `HOME` の無い環境（launchd、cron など）では、今は `getpwuid_r` でホームを引くが、置き換えた後は状態のディレクトリを使えない誤りになる。
  `unsafe` のコードと libc の呼び出しを ktav に足さないためである。
- read-fonts と skrifa を残すので、ktav の依存の多くはまだ残る。
  sofel への置き換えは、ktav [ADR 0040](0040-read-fonts-with-sofel.md) で決める。

## 参考文献

- FIPS 180-4, Secure Hash Standard。
- RFC 1951, DEFLATE Compressed Data Format Specification version 1.3。
- RFC 4648, The Base16, Base32, and Base64 Data Encodings。
- PKWARE, APPNOTE.TXT（.ZIP File Format Specification）。
- XDG Base Directory Specification。
