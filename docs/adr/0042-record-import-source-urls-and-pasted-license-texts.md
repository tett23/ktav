# ADR 0042: 取り込んだフォントの入手元の URL と、貼り付けた許諾の本文を記録する

Status: accepted-pending

## 文脈

Aleph は、利用者がサイトからダウンロードしたフリーフォントを、[ADR 0007](0007-import-local-fonts.md) の `ktav import` で取り込む。
利用者は、取り込みと一緒に、ダウンロード元の URL と許諾の本文を記録したい。
許諾の本文は、ファイルではなく、Aleph の画面に貼り付けた文字列であることがある。
利用者は、取り込んだ後にも、URL を付けたり直したりし、許諾の本文を足したい。
Aleph は、記録を検索の結果と `show` から受け取り、フォントの詳細に出したい。

今の ktav には、入手元の URL を記録する欄が無い。
許諾の文書はファイルのパスでしか渡せない。
この ADR は、URL の記録と、文字列で渡す許諾の本文の扱いを決める。

## 調査した事項

コードは、コミット [728d4e9](https://github.com/tett23/ktav/tree/728d4e974e01924be7106c3eea087e33e06a72d3) で読んだ。

### 取り込みの記録

- `ktav import FONT --license FILE --notice FILE` の CLI は [`src/bin/ktav.rs:78-87`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L78-L87) にある。
- 取り込みは `<state>/local/fonts/import-<SHA-256>/` に置かれ、その中に `font/`、`documents/<番号>/<元のファイル名>`、`record.json` がある ([`src/imports.rs`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs))。
- `record.json` の中身は `struct Record { original, font, faces, documents }` で、版の欄は無い ([`src/imports.rs:42-47`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L42-L47))。
- `original` は、取り込み元のファイルのパスを正規化したものである ([`src/imports.rs:75-77`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L75-L77))。
  検索の行と `show` の `source` の欄には、このパスが入る。
- 文書を読む `Payload::read` は、パスの最後の部分を文書の名前にし、通常のファイルでないものを誤りにする。
- 組を作る `publish` は、取り込んだフォントの排他のロック `<state>/local/fonts/.lock` を取り、組が既にあれば、その組を確かめて返す ([`src/imports.rs:181-248`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L181-L248))。
  組が無ければ、一時ディレクトリに組を書いてから、ディレクトリの名前を変える ([`src/imports.rs:246`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L246))。
  ロックは、書くときに排他、読むときに共有で取る ([`src/imports.rs:273-286`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L273-L286))。
  今は、既にある組の `record.json` を書き換える処理は無い。

### フォント ID

- ID は `<組の鍵>:<フェイスの番号>` である。
- 組の鍵は、`ktav-import-1`、フォントの SHA-256、文書ごとの用途と SHA-256 をつないだ文字列の SHA-256 である ([`src/imports.rs` の `group_key`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L401-L413))。
  文書の名前と取り込み元のパスは、鍵に入らない。
- [ADR 0007](0007-import-local-fonts.md) の I2 は、「フォントの内容と対応文書の内容および用途が同じ取り込みは同じ ID を返し、条件が異なる組は別の ID で選べる」と決めている。
- `local set-license` は、取り込んだフォントでは、今の文書に新しい文書を足した組を新しく作り、その組の ID を返す ([`src/imports.rs:118-141`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L118-L141))。
  前の組は残る。
  取り込んだフォントでは、`--license` と `set-license` で渡した文書の用途は `private` である。
- 登録したフォントでは、`local set-license` は文書を保管せず、文書のパスを用途 `License` の参照として記録する ([`src/local.rs:156-187`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/local.rs#L156-L187))。

### 公開 API

- 取り込みの公開 API は `Imports::import(&self, font: &Path, licenses: &[PathBuf], notices: &[PathBuf]) -> Result<Vec<FontInfo>>` である ([`src/imports.rs:69-74`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L69-L74))。
- 文書を足す公開 API は `Library::set_license(&self, id: &str, path: &Path) -> Result<FontInfo>` で、ID が `import-` で始まるときに取り込んだフォントの処理を、そうでないときに登録したフォントの処理を呼ぶ ([`src/library.rs:120-126`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L120-L126))。
- CLI は、引数を解析した後、コマンドを分ける前に `Library::open` を呼ぶ ([`src/bin/ktav.rs:607`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L607))。
  `Library::open` は、`<state>/local` と `<state>/local/fonts` を作る ([`src/local.rs:56`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/local.rs#L56)、[`src/imports.rs:62`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L62))。

### 配布条件の判定

- [ADR 0006](0006-report-font-license-requirements.md) の判定は、`src/license.rs` の `assess` が行う。
  読むのは `FontInfo` の `available`、`license_unconfirmed`、`licenses` の用途、`license_kind` である。
  `source` は、報告に写すだけである。
- 判定の報告 `FontReport` は、`FontInfo` を丸ごとは含まず、欄を選んで写す ([`src/license.rs:53-76`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/license.rs#L53-L76))。
- 取り込んだフォントの `license_kind` は常に `None`、`license_unconfirmed` は常に `true` である。

### 標準入力と URL の検査

- CLI には、標準入力を読む処理も、`-` をパスとして扱う処理も無い。
- URL の検査は、`src/catalog.rs` の `check_url` にある ([`src/catalog.rs:1196-1216`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog.rs#L1196-L1216))。
  [ADR 0039](0039-reimplement-small-dependencies.md) で、`http` の crate を使わない形に書き直した。
  `check_url` は、`://` の後から最初の `/`、`?`、`#` までをホストの部分とする。
  空白 (U+0020) か ASCII の制御文字を含むもの、ホストの部分に ASCII でない文字か `<>"{}|\^` とバッククォートを含むもの、`https://` でないもの、ホストの部分が空のもの、ホストの部分に `@` を含むものを誤りにする。
  ホストの部分が `:80` のようにポートだけでも、空ではないので受ける。
  カタログの取得のための検査なので、`http://` を受けない。

### 出力の形と保存した `FontInfo`

- `FontInfo` は、欄ごとの `serde` の既定値を持たない ([`src/model.rs:92-107`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/model.rs#L92-L107))。
- `show` と `search --json` は、`FontSearchEntry` を出す。
  `FontSearchEntry` は `FontInfo` を平らに含む ([`src/library.rs:48-60`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L48-L60))。
- `ktav import` と `ktav local set-license` は、`FontInfo` を出す ([`src/bin/ktav.rs:666-673`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L666-L673)、[`src/bin/ktav.rs:1222-1224`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L1222-L1224))。
  `ktav local list` は、`FontInfo` ではなく登録の一覧を出す ([`src/bin/ktav.rs:1213-1215`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L1213-L1215))。
- `FontInfo` は、ほかにも保存されたデータの中にある。
  - 登録したフォントの索引は、ファイルごとに `FontInfo` の列を保存する ([`src/local.rs:41-45`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/local.rs#L41-L45))。
  - カタログの検索用インデックスは、行を `FontInfo` として読む ([`src/catalog/search_index.rs:127`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/search_index.rs#L127))。

## 実装すること

### 入手元の URL

`ktav import` に `--source-url URL` を足す。
取り込んだ後に URL を付けたり直したりするには `ktav local set-source-url FONT_ID URL` を、消すには `ktav local unset-source-url FONT_ID` を使う。
二つのコマンドは、取り込んだフォント (ID が `import-` で始まるもの) にだけ使え、ほかの ID には `not_imported` の誤りを返し、何も変えない。
二つのコマンドは、`local set-license` と同じく、変えた後の `FontInfo` を出す。

URL の検査で使う語を、次のとおり決める。

- ホストの部分: `://` の後から、最初の `/`、`?`、`#` の前までの文字列。
- ホスト: ホストの部分の、最初の `:` より前の文字列。

URL は、次をすべて満たすときに受ける。
満たさないときは `invalid_url` の誤りを返す。

- `https://` か `http://` で始まる。大文字と小文字は区別しない。
- ホストが空でない。
- 空白 (U+0020) と ASCII の制御文字を含まない。
- ホストの部分に、ASCII でない文字と `<>"{}|\^` とバッククォートを含まない。
- ホストの部分に `@` を含まない。
- 長さが 2,048 バイト以下である。

この決まりは、`check_url` の決まりに `http://` と長さの上限を足し、ホストの決まりを厳しくしたものである。
`check_url` はホストの部分が空でなければ受けるので、`https://:80/` を受ける。
この決まりは、ホストが空なので、`https://:80/` を受けない。
`http://` を受けるのは、フリーフォントの配布元に `http://` だけのサイトがあるためである。
受けた URL は、正規化せずに、渡された文字列のまま記録する。
ktav は、この URL を開かない。

URL は、`record.json` の `source_url` の欄に記録する。
欄の無い `record.json` は、URL が無いものとして読む。
URL は組の鍵に入れない。
そのため、URL を付けても、直しても、消しても、フォント ID は変わらない。
同じ組は一つのディレクトリを共有するので、URL も組で一つである。
同じ組を `--source-url` を付けて取り込み直すと URL を置き換え、付けずに取り込み直すと前の URL を残す。

`local set-license` で組を作るときの URL は、次のとおりとする。

- 新しい組ができるときは、元の組の URL を写す。
- できる組が既にあり、URL を持つときは、その URL を残す。
- できる組が既にあり、URL を持たないときは、元の組の URL を写す。

### `record.json` の書き換え

既にある組の `record.json` を書き換える処理は、取り込み直しで URL を置き換えるとき、`set-source-url`、`unset-source-url`、`set-license` で既にある組に URL を写すときである。
これらの処理は、取り込んだフォントの排他のロックを取った中で行う。
書き換えは、同じディレクトリの一時ファイルに書いてから、`record.json` に名前を変える。
そのため、読む処理は、いつも前か後の完全な `record.json` を読む。

### `FontInfo` の `source_url`

`FontInfo` に `source_url: Option<String>` の欄を足し、`#[serde(default)]` を付ける。
この欄は、値が無いときも省かずに `null` として出す。
そのため、検索の行、`show`、`ktav import`、`ktav local set-license`、`set-source-url`、`unset-source-url` の JSON は、いつも `source_url` の欄を持つ。
取り込んだフォントでない行と、URL の無い組の行では、値を `null` にする。
既にある `source` の欄 (取り込み元のパス) は変えない。

欄の無い古い保存データは、`#[serde(default)]` により、`source_url` が `null` のものとして読む。
対象は、登録したフォントの索引と、カタログの検索用インデックスの行である。

人に読ませる `show` の出力では、URL があるときに `Source URL: <URL>` の行を出す。

### 文字列で渡す許諾の本文

`ktav import` の `--license` は、パスとして `-` を受け、標準入力を許諾の文書として読む。
`ktav local set-license` も、取り込んだフォントの ID (`import-` で始まるもの) のときにだけ、パスとして `-` を受ける。
登録したフォントの ID に `-` を渡すと `stdin_requires_import` の誤りを返し、何も変えない。
登録したフォントでは文書を保管せず、元の場所の参照として記録するためである。

取り込んだフォントでは、読んだバイト列を、ファイルから読んだ文書と同じく、`private` の用途の文書として保管する。
保管するときの名前は `license.txt` とする。
組の鍵と ID の決まりは、ファイルから読んだ文書と同じである。

標準入力の本文は、次の決まりで扱う。

- 一回の実行で `--license -` を二度以上渡すと、`stdin_used_twice` の誤りを返す。
- 本文が空のときと、UTF-8 として読めないときは、`invalid_license_text` の誤りを返す。
- 本文は、改行の形を含めて、受けたバイト列のまま保管する。

`--notice -` は、`stdin_not_allowed` の誤りを返す。
`-` という名前のファイルを読むことはしない。
`-` という名前のファイルを渡すときは、`./-` と書く。
配布に添える文書は、成果物にファイルとして置くので、ファイルで渡す。

### 検査の順

CLI は、次の検査を、この順に、`Library::open` の前に行い、最初に当たった誤りを返す。

1. ID の接頭辞。`set-source-url` と `unset-source-url` では、ID が `import-` で始まらなければ `not_imported` を返す。`set-license` に `-` を渡したときは、ID が `import-` で始まらなければ `stdin_requires_import` を返す。
2. URL。`import --source-url` と `set-source-url` で、受けない URL には `invalid_url` を返す。
3. 標準入力。`-` の数と位置を確かめて `stdin_not_allowed` か `stdin_used_twice` を返し、その後に本文を読んで `invalid_license_text` を返す。

そのため、これらの検査に通らない実行は、`--state-dir` の下にファイルもディレクトリも作らず、何も変えない。
`<state>/local/`、`<state>/local/fonts/`、`.lock` も作らない。

`import-` で始まり、組の無い ID は、`Library::open` の後に組を引くときに初めて分かる ([`src/imports.rs:250-270`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L250-L270))。
`set-source-url`、`unset-source-url`、`set-license` は、この ID に今と同じく `unknown_font` を返す。
このとき、今と同じく、`Library::open` が `<state>/local/` と `<state>/local/fonts/` を作ることがある。
`set-license` は、組を引く前に `.lock` を作ることもある ([`src/imports.rs:120`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L120))。
この場合は、「何も作らない」不変条件 (I5、I7、I11) の外とし、I13 で決める。

### 公開 API

今ある公開 API (`Imports::import`、`Library::set_license`) の引数と振る舞いは変えない。
次の型と関数を足す。

- `enum LicenseSource { Path(PathBuf), Text(Vec<u8>) }`: 許諾の文書の出所。ファイルのパスか、本文のバイト列である。
- `Imports::import_with_source(&self, font: &Path, licenses: &[LicenseSource], notices: &[PathBuf], source_url: Option<&str>) -> Result<Vec<FontInfo>>`: URL と本文つきの取り込み。
- `Library::set_license_text(&self, id: &str, text: &[u8]) -> Result<FontInfo>`: 取り込んだフォントにだけ使え、ほかの ID には `stdin_requires_import` を返す。
- `Library::set_source_url(&self, id: &str, url: Option<&str>) -> Result<FontInfo>`: `None` で URL を消す。取り込んだフォントにだけ使え、ほかの ID には `not_imported` を返す。
- `check_source_url(url: &str) -> Result<()>`: 上の URL の決まりの検査。CLI は、`Library::open` の前にこれを呼ぶ。

公開 API も、CLI と同じ検査を行う。
`Imports::import_with_source` と `Library::set_source_url` は、URL を `check_source_url` で確かめ、受けない URL には `invalid_url` を返し、組を作らず、変えない。
本文の検査 (空と UTF-8) は、`Imports::import_with_source` と `Library::set_license_text` の中でも行う。

### 仕様書と README

仕様書の「手元のフォント」の節に、`--source-url`、`local set-source-url`、`local unset-source-url`、`--license -` と、`source_url` の欄を書く。
README の取り込みの説明にも、同じことを書く。

## 実装しないこと

- URL を開いて、内容やライセンスを確かめること。
- 登録したフォント ([ADR 0002](0002-manage-catalog-and-local-fonts.md) の `local register`) に URL を記録すること。
  登録したフォントは元の場所を参照するので、入手元は元の場所の側で管理する。
- 登録したフォントの `set-license` で、標準入力を受けること。
- 許諾の本文を読んで、ライセンスの種類を判定すること。
- `--notice` で標準入力を受けること。
- 貼り付けた許諾の本文を置き換えること。
  `set-license` は、今の文書に文書を足した組を作るだけで、前の本文は新しい組にも残る ([`src/imports.rs:138`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L138))。

## 不変条件

- `I1`: URL を付ける、直す、消すことで、取り込んだフォントの ID は変わらない。
- `I2`: `source_url` の値だけが違う二つの状態では、`ktav license check` の出力が等しい。
- `I3`: 受けた URL は、`show` と検索の行の `source_url` に、最後に渡した文字列のまま出る。
- `I4`: `--source-url` を付けずに同じ組を取り込み直しても、組の `source_url` は変わらない。
- `I5`: 受けない URL を渡した実行は誤りで終わり、`--state-dir` の下にファイルもディレクトリも作らず、変えない。
- `I6`: 標準入力から読んだ許諾の本文は、同じバイト列をファイルで渡したときと、同じ ID と同じ保管のバイト列になる。
- `I7`: 受けない標準入力の指定 (空の本文、UTF-8 でない本文、`--license -` の二度渡し、`--notice -`、登録したフォントの ID への `-`) の実行は誤りで終わり、`--state-dir` の下にファイルもディレクトリも作らず、変えない。
- `I8`: `local set-license` の後のできた組の `source_url` は、その組が前から URL を持っていればその URL、持っていなければ元の組の URL である。
- `I9`: `FontInfo` を出す JSON は、いつも `source_url` の欄を持ち、取り込んだフォントでない行と URL の無い組の行では値が `null` である。
- `I10`: `source_url` の欄の無い保存データ (`record.json`、登録したフォントの索引、カタログの検索用インデックスの行) は誤りなく読め、`source_url` は `null` になる。
- `I11`: 取り込んだフォントでない ID を `set-source-url` か `unset-source-url` に渡すと `not_imported` で終わり、`--state-dir` の下にファイルもディレクトリも作らず、変えない。
- `I12`: `Imports::import_with_source` と `Library::set_source_url` は、受けない URL に `invalid_url` を返し、組を作らず、変えない。
- `I13`: `import-` で始まり組の無い ID を `set-source-url`、`unset-source-url`、`set-license` に渡すと `unknown_font` で終わり、組を作らず、変えない。
- `I14`: CLI は、ID の接頭辞、URL、標準入力の検査をこの順に行い、最初に当たった誤りを返す。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `--source-url https://example.com/font.zip` | 記録し、ID は URL なしのときと同じ | I1, I3 |
| `--source-url HTTP://example.com/` | 記録する | I3 |
| 同じ組を別の `--source-url` で取り込み直す | URL を置き換え、ID は同じ | I1, I3 |
| 同じ組を `--source-url` なしで取り込み直す | 前の URL が残る | I4 |
| `--source-url ftp://example.com/` | `invalid_url`。何も作らない | I5 |
| `--source-url https://` (ホストの部分が空) | `invalid_url`。何も作らない | I5 |
| `--source-url https://:80/` (ホストが空) | `invalid_url`。`check_url` は受ける | I5 |
| `--source-url "https://example.com/a b"` | `invalid_url`。何も作らない | I5 |
| `--source-url https://user@example.com/` | `invalid_url`。何も作らない | I5 |
| 2,048 バイトちょうどの URL | 記録する | I3 |
| 2,049 バイトの URL | `invalid_url`。何も作らない | I5 |
| URL を付けた後に `unset-source-url` | `source_url` は `null`、ID は同じ | I1, I9 |
| URL だけが違う二つの状態で `license check` | 出力が等しい | I2 |
| 標準入力で 1 バイトの本文 | ファイルで渡したときと同じ ID と保管のバイト列 | I6 |
| 標準入力で空の本文 | `invalid_license_text`。何も作らない | I7 |
| 標準入力で UTF-8 でない本文 | `invalid_license_text`。何も作らない | I7 |
| `--license - --license -` | `stdin_used_twice`。何も作らない | I7 |
| `--notice -` | `stdin_not_allowed`。`-` という名前のファイルを読まない | I7 |
| 登録したフォントの ID で `local set-license FONT_ID -` | `stdin_requires_import`。何も変えない | I7 |
| URL を持つ組に `set-license` で新しい組ができる | 新しい組も同じ URL | I8 |
| `set-license` でできる組が既にあり、URL を持つ | その組の URL を残す | I8 |
| `set-license` でできる組が既にあり、URL を持たない | 元の組の URL を写す | I8 |
| システムフォントとカタログのフォントの検索の行 | `source_url` は `null` | I9 |
| `source_url` の欄の無い古い `record.json` | `source_url` は `null` で読める | I10 |
| `source_url` の欄の無い登録したフォントの索引 | 誤りなく読め、`source_url` は `null` | I10 |
| `source_url` の欄の無いカタログの検索用インデックスの行 | 誤りなく読め、`source_url` は `null` | I10 |
| 登録したフォントの ID で `set-source-url` | `not_imported`。何も変えない | I11 |
| カタログの ID で `unset-source-url` | `not_imported`。何も変えない | I11 |
| 登録したフォントの ID と受けない URL で `set-source-url` | `not_imported`。何も変えない | I11, I14 |
| 登録したフォントの ID で、空の標準入力を `local set-license FONT_ID -` に渡す | `stdin_requires_import`。何も変えない | I7, I14 |
| `import-` で始まり組の無い ID で `set-source-url` | `unknown_font`。組を作らない | I13 |
| `import-` で始まり組の無い ID で `local set-license FONT_ID -` | `unknown_font`。組を作らない | I13 |
| `import_with_source` に `ftp://example.com/` | `invalid_url`。組を作らない | I12 |
| `set_source_url` に 2,049 バイトの URL | `invalid_url`。組の `source_url` は変わらない | I12 |

## 受けいれ条件

- `A1`: Aleph が、`import --source-url URL --license -` で、URL と貼り付けた本文を一度に記録できる。
- `A2`: 取り込んだ後に、`local set-source-url` で URL を付けたり直したりでき、`local set-license FONT_ID -` で本文を足せる。
- `A3`: `search --json` と `show --json` の `source_url` に、記録した URL が出る。

## テスト設計

- I1、I3、A1、A3：テスト用のフォントを `--source-url` と `--license -` 付きで取り込み、`show --json` と `search --json` の `source_url` と ID を確かめる。
  同じフォントを URL なしで取り込んだときの ID と比べる。
  同じ組を別の URL で取り込み直し、`source_url` が置き換わり、ID が同じことを確かめる。
- I1、A2：`set-source-url` で直し、`unset-source-url` で消し、そのたびに出力した `FontInfo` の ID と `source_url` を確かめる。
  `set-license FONT_ID -` で本文を足し、新しい ID の行を確かめる。
- I2：URL の有無だけが違う二つの状態で、`license check --json` の出力を比べる。
- I4：URL を付けて取り込んだ組を、URL なしで取り込み直し、`source_url` が前のままであることを確かめる。
- I5：境界の表の受けない URL を一つずつ渡す。
  空の `--state-dir` と、取り込みを済ませた `--state-dir` のそれぞれで、`--state-dir` の下のすべてのファイルとディレクトリのパスと、ファイルの SHA-256 の一覧を、実行の前後で比べる。
- I6：標準入力とファイルで同じ本文を渡し、ID と保管したバイト列を比べる。
- I7：境界の表の受けない標準入力の指定を一つずつ渡し、I5 と同じく `--state-dir` の下の一覧を実行の前後で比べる。
  `--notice -` では、作業ディレクトリに `-` という名前のファイルを置き、そのファイルを読まずに誤りになることも確かめる。
- I8：URL を持つ組と持たない組を用意し、境界の表の三つの場合で `set-license` を動かし、できた組の `source_url` を確かめる。
- I9：取り込んだフォント、登録したフォント、カタログ、システムのフォントの行の JSON に、`source_url` の欄があることと、その値を確かめる。
- I10：`source_url` の欄の無い `record.json`、登録したフォントの索引、カタログの検索用インデックスを置き、`show --json` と `search --json` が誤りなく `null` を返すことを確かめる。
- I11：登録したフォントの ID とカタログの ID に対して `set-source-url` と `unset-source-url` を動かし、`not_imported` と、`--state-dir` の下の一覧が前後で等しいことを確かめる。
- I12：公開 API の単体のテストで、`Imports::import_with_source` と `Library::set_source_url` に境界の表の受けない URL を渡し、`invalid_url` と、`--state-dir` の下の一覧が前後で等しいことを確かめる。
- I13：取り込みを済ませた `--state-dir` で、組の無い `import-` の ID を `set-source-url`、`unset-source-url`、`set-license` に渡し、`unknown_font` と、`local/fonts/` の下の組のディレクトリと `record.json` が前後で等しいことを確かめる。
- I14：境界の表の、二つの検査に当たる行 (登録したフォントの ID と受けない URL、登録したフォントの ID と空の標準入力) を動かし、前の検査の誤りを返すことを確かめる。
- テストの名前は `adr0042_i<番号>_…` と `adr0042_a<番号>_…` の形とする。

## トレードオフ

- URL を組の鍵に入れないので、URL を直しても ID が変わらず、Aleph の側の参照を直さずに済む。
  その代わり、同じフォントと文書を二つのサイトから入手しても、URL は一つしか持てない。
- 許諾の本文を `private` の文書として保管するので、ファイルで渡した文書と同じ扱い (ID、`show`、`copy --local-use`) になる。
  その代わり、本文を足すと、`set-license` と同じく新しい組と新しい ID ができる。
- `http://` を受けるので、古い配布元の URL も記録できる。
  ktav はこの URL を開かないので、`http://` を受けても通信の安全には関わらない。
- `source_url` をいつも出すので、取り込んだフォントでない行の JSON にも `null` の欄が一つ増える。
  その代わり、読む側は欄の有無を分けずに読める。

## 参考文献

- [ADR 0002](0002-manage-catalog-and-local-fonts.md)
- [ADR 0003](0003-cli-commands.md)
- [ADR 0006](0006-report-font-license-requirements.md)
- [ADR 0007](0007-import-local-fonts.md)
- [ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md)
- [ADR 0039](0039-reimplement-small-dependencies.md)
