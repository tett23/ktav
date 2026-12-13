# ADR 0041: システムフォントの検索のために、端末ごとの索引を持つ

Status: superseded-pending [{"part":"I1（索引の出力と読み直した出力が一致する範囲）","by":["docs/adr/0062-allow-an-uncached-system-font-search.md"],"kind":"replace"}]

## 文脈

`ktav search --source system` は、OS が返したシステムフォントのファイルを、実行のたびにすべて読む。
Aleph は、フォントの検索の画面を開くたびに、空の語でこの検索を動かす。
Aleph の ktav の呼び出しは一つのロックで順に動くので、この検索の後ろで、見本の描画や `font inspect` も待つ。
Aleph のセッションは、手元の Mac で、空の語の検索に 12 秒ほどかかると報告している。

ファイルの中身から作る値は、ファイルが変わらない限り変わらない。
この ADR は、その値を端末ごとの索引に残し、変わったファイルだけを読み直す決まりを決める。

## 調査した事項

コードは、コミット [728d4e9](https://github.com/tett23/ktav/tree/728d4e974e01924be7106c3eea087e33e06a72d3) で読んだ。

### 今の読み方

- システムフォントの一覧は、macOS では Core Text の `CTFontManagerCopyAvailableFontURLs`、Linux では `fc-list --format '%{file}\n'` から取る ([`src/system.rs`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs))。
- `visit_selected` ([`src/system.rs:41-123`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L41-L123)) は、次の順に動く。
  - パスを正規化して `BTreeSet` に入れ、その順に一つずつ処理する。
  - パスごとに `fs::metadata` を取る。
    メタデータを読めないパスと、通常のファイルでないパスは、読まずに `available` が偽の行になる ([`src/system.rs:59-71`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L59-L71))。
  - 同じデバイスと inode のファイルは、二度目のパスを飛ばし、行を出さない。
  - ファイルを `fs::read` で丸ごと読み、`FontInspection::new` と `FontFile::new` で解析する。
    読めないか解析できないファイルは、`available` が偽の行になる ([`src/system.rs:72-92`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L72-L92))。
  - フェイスごとに、name の表から名前を作り、検索の語と比べる。
  - 語に合ったフェイスについてだけ、ファイル全体の SHA-256 を一度取り、`EmbeddedLicense::inspect` で埋め込みライセンスを判定する。
  - 行を作るたびに、すぐに行の callback を呼ぶ。
    callback が誤りを返すと、そこで誤りを返す。
    範囲の終わりに達すると、残りのパスを処理せずに戻る ([`src/system.rs:116-119`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L116-L119))。
- ID を指定した引きでは、解析できたファイルごとに、ID が合うまで SHA-256 を取る ([`src/system.rs:95-99`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L95-L99))。
  この引き (`font`) は、範囲を `0..1` として `visit_selected` を呼ぶので、合った行で止まる ([`src/system.rs:25-39`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L25-L39))。
- 行の ID は、正規化したパス、ファイルの SHA-256、フェイスの番号から作る (`identity`、[`src/system.rs:125-131`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/system.rs#L125-L131))。
- 行の順は、正規化したパスの順で、その中はフェイスの番号の順である。
  並べ替えの処理は無い。
- 選択の可否は `system_search_entry` ([`src/library.rs:972-990`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L972-L990)) が決める。
  入力は、行の `available`、埋め込みライセンス、`fsType`、実行の用途、ファイルが macOS の同梱のフォントか (`is_macos_bundled`) である。
  `is_macos_bundled` は、実行のたびにファイルシステムを調べる。
- 埋め込みライセンスの判定には、規則の版を表す定数が無い。
  判定は、ktav に入れた OFL 1.1 の本文などに依る。
- `EmbeddedLicense` には、JSON に出さない欄 (`os2_version`、`reserved_names_known`、`multiple_faces`) もある ([`src/embedded_license.rs:82-98`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/embedded_license.rs#L82-L98))。
- 埋め込みライセンスの URL の記録は、`--license-text` の有無に関わらず、いつも返す。
  `--license-text` を付けたときにだけ返すのは、説明と著作権表示の本文である ([`src/embedded_license.rs:183-185`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/embedded_license.rs#L183-L185)、[`docs/specifications.md:227`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L227))。

### `--state-dir` への書き込みとロック

- `ktav search` は `Library::open` を呼ぶ ([`src/library.rs:104-110`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L104-L110))。
  `Library::open` は、`LocalStore::open` と `Imports::open` を通して、`<state>/local` と `<state>/local/fonts` を `create_dir_all` で作る ([`src/local.rs:56`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/local.rs#L56)、[`src/imports.rs:62`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L62))。
- キャッシュのロック `<state>/cache/fonts.lock` は、`fetch`、`copy`、`cache clear` が取る ([`src/cache.rs:46`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/cache.rs#L46)、[`src/cache.rs:62`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/cache.rs#L62)、[`src/cache.rs:82-113`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/cache.rs#L82-L113))。
- 登録したフォントのロック `<state>/local/references.lock` ([`src/local.rs:223-236`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/local.rs#L223-L236)) と、取り込んだフォントのロック `<state>/local/fonts/.lock` ([`src/imports.rs:273-286`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/imports.rs#L273-L286)) もある。
  出所を絞らない検索は、登録したフォントと取り込んだフォントを列べるときに、この二つを共有のロックで取る ([`src/library.rs:232-266`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L232-L266))。
- システムフォントを列べる処理 ([`src/library.rs:267-276`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L267-L276)) は、どのロックも取らない。
- 調べを任せたサブエージェントは、空の `--state-dir` で `search --source system` を動かした後に、`local/` と `local/fonts/` だけができたと報告した。

### キャッシュの置き場所

- 今のキャッシュは、すべて `--state-dir` の下にある。
  取り出したフォントの組は `<state>/cache/fonts/` にある。
  `catalog list` が検査した索引のキャッシュは、[ADR 0014](0014-list-published-catalog-fonts.md) が決めた `<state>/cache/catalog-index/` にある ([`src/catalog.rs:821`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog.rs#L821))。
- [ADR 0028](0028-index-active-catalog-search.md) のカタログの検索用インデックスは、`<state>/catalog/search-index.v1` にあり、`cache/` の下ではない。
  `ktav cache clear` は、このインデックスを消さない。
- `ktav cache clear` は、取り出したフォントの組と、`<state>/cache/catalog-index/` を消す ([`src/library.rs:349-355`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/library.rs#L349-L355))。
  `<state>/cache/catalog-index/` があって消せないときは、誤りで終わる ([`src/catalog.rs:843-848`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog.rs#L843-L848))。
  出力する数は、消した組の数だけで、索引のキャッシュを数えない ([`src/bin/ktav.rs:681-682`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/bin/ktav.rs#L681-L682))。
- 端末ごとのディレクトリを返す関数は、`platform::dirs::data_local_dir` だけである ([`src/platform/dirs.rs:23`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/platform/dirs.rs#L23))。
  `HOME` と `XDG_DATA_HOME` だけを読む。
  `HOME` が無いか空のときと、OS が macOS でも Linux でもないときは、`None` を返す ([`src/platform/dirs.rs:31-47`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/platform/dirs.rs#L31-L47))。
  キャッシュのディレクトリ (`~/Library/Caches`、`XDG_CACHE_HOME`) を返す関数は無い。
- カタログの索引のキャッシュは、読めないか検査に通らないときに黙って捨て、作り直す。

### 計測

調べを任せたサブエージェントが、728d4e9 の ktav をリリースでビルドし、この Mac で次を動かした。
同じ Mac では、別のビルドが同時に動いていた。

```sh
$ /usr/bin/time -p target/release/ktav --state-dir "$STATE" --json search --source system > out.json
```

- 空の語の検索は、3 回で 118.19 秒、78.42 秒、54.53 秒だった。行は 689 だった。
- `-- Helvetica` を付けた検索は 0.73 秒で、行は 20 だった。
- 行のパスは 263 ファイルで、合計 1,901,935,736 バイトだった。
- 空の語と語つきの差が、SHA-256 と埋め込みライセンスの判定によるのか、ディスクのキャッシュによるのかは、切り分けていない (未確認)。
- Aleph が報告した 12 秒と、ここで計った 54 秒から 118 秒の差が何によるかは、未確認である。
  計ったときは、同じ Mac で別のビルドが動いていた。

## 実装すること

### 索引

システムフォントの検索のために、端末ごとの索引を持つ。
索引は、ファイルごとに、鍵と、そのファイルから作った値を持つ。

鍵は、正規化したパス、デバイス、inode、サイズ、更新時刻、状態の変更時刻 (ctime) の組とする。
時刻はナノ秒まで持つ。
更新時刻を変えずにファイルを置き換えても、状態の変更時刻が変わるので、読み直す。

値は、検索の行を作るのに要る、ファイルの中身から作るものをすべて持つ。

- ファイル全体の SHA-256。
- フェイスごとの、名前、版、フェイスが開けたか。
- フェイスごとの埋め込みライセンスの判定の結果。JSON に出さない欄と、URL の記録も含める。

埋め込みライセンスの説明と著作権表示の本文は、索引に持たない。
`--license-text` を付けた検索では、語に合った行のファイルだけを読み、本文を作る。

索引の値は、検索の行と、ID の引きを作るためにだけ使う。
ほかの処理は、索引を読まない。

### 索引に入れないファイル

次のパスは、索引に入れず、検索のたびに今と同じく調べる。

- メタデータを読めないパス。
- 通常のファイルでないパス。
- 読めないか解析できないファイル。
- 同じデバイスと inode のファイルの、二度目のパス。
  このパスは、今と同じく飛ばす。

### 引き方

検索のたびに、OS から一覧を取り直す。
一覧のファイルごとに、鍵が索引と同じなら索引の値を使い、違えば読み直して値を作る。
読み直すときは、語に合うかどうかに関わらず、SHA-256 と埋め込みライセンスを作る。
鍵を比べる処理は、索引の項目とメタデータを受け取る純粋な関数にする。

行は、今と同じ時点で返す ([ADR 0027](0027-stream-font-search-and-select-a-range.md) I2)。
つまり、行を作るたびにすぐ行の callback を呼び、後のファイルを処理するのを待たない。
範囲の終わりや ID の一致で止まる検索は、今と同じ所で止まる。

`is_macos_bundled` と用途による選択は、索引に持たず、検索のたびに今と同じく決める。
フォント ID を指定する `show` などの引きも、同じ索引を使う。

### 書き直す決まり

索引は、この実行が処理したファイルについてだけ書き直す。
書き直した索引の項目は、次のとおりとする。

- この実行が処理したファイルの項目は、この実行で作った値に置き換える。
- 今の一覧にあり、この実行が止まったために処理しなかったファイルの項目は、そのまま残す。
  次の検索で、鍵を比べて確かめる。
- 今の一覧に無いパスの項目は、消す。

書き直した後の項目の集まりが、今の索引の項目の集まりと違うときにだけ、索引を書き直す。
等しいときは、索引のファイルを書かない。
行の callback が誤りを返したとき (閉じたパイプなど) は、索引を書かない。
書くときは、同じディレクトリの一時ファイルに書いてから名前を変える。
二つの ktav が同時に書いても、どちらかの完全な索引が残る。
索引にロックは使わない。

### 置き場所

索引は、`--state-dir` の下に置かない。
索引の鍵のデバイスと inode は、端末ごとに違うためである。
Aleph は、`--state-dir` をほかの端末と共有することを求めている。

索引は、端末ごとのキャッシュのディレクトリの `ktav/system-fonts.json` に置く。
キャッシュのディレクトリは、macOS では `~/Library/Caches`、Linux では `XDG_CACHE_HOME` が絶対パスならそれ、そうでなければ `~/.cache` とする。
`XDG_CACHE_HOME` が無いときと、空のときと、相対パスのときは、`~/.cache` を使う。
`platform::dirs` に、このディレクトリを返す関数を足す。
`HOME` が無いか空のときと、OS が macOS でも Linux でもないときは、この関数は `None` を返し、検索は索引を使わずに今と同じく読む。
この決まりは、`data_local_dir` が `XDG_DATA_HOME` を扱う決まりと同じ形である ([`src/platform/dirs.rs:31-47`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/platform/dirs.rs#L31-L47))。

`Library` は、索引のパスを選択肢として受け取る。
既定は索引なしで、索引のパスを渡さない `Library` は、今と同じく、実行のたびにすべてのファイルを読む。
そのため、公開の API の振る舞いは今と変わらない。
CLI は、キャッシュのディレクトリを返す関数から索引のパスを作り、`Library` に渡す。
関数が `None` を返すときは、CLI は索引のパスを渡さない。

`Library` の検索は、フォントの一覧と索引のパスを引数で受ける crate の中の関数に分ける。
公開の検索は、この関数に、OS から取った一覧と、`Library` が受け取った索引のパスを渡す。

### 今あるテスト

今ある `Library` の単体のテストは、索引のパスを渡さないので、索引を使わず、変えずに通す。
今ある CLI のシステムフォントの検索のテスト ([`tests/cli.rs:1051`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1051)、[`tests/cli.rs:1130`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1130)、[`tests/cli.rs:1179`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1179)) は、`HOME` と `XDG_CACHE_HOME` を、`CARGO_TARGET_TMPDIR` の下の一つの共有の一時ディレクトリに向けて動かすように変える。
CLI は索引を使うので、テストごとに別のディレクトリにすると、テストのたびにすべてのシステムフォントを読み直すためである。

### 作り直す決まり

索引の頭には、形式の番号と、索引を書いた ktav の版 (`CARGO_PKG_VERSION`) を持つ。
次のときは、索引の全体を捨てて、すべてのファイルを読み直す。

- 索引を読めないか、JSON として解析できない。
- 形式の番号が、今の ktav の形式の番号と違う。
- ktav の版が、今の ktav の版と違う。

埋め込みライセンスの判定の規則と、名前の読み方は、ktav の版が変わるときにだけ変わる。
そのため、ktav の版を比べれば、規則が変わったときに読み直せる。
同じ版の番号で中身の違う開発中のビルドでは、`ktav cache clear` で索引を消す。

索引を読めないことと、書けないことは、検索の誤りにしない。
索引を書けないときも、検索は今と同じ結果を返す。
このとき、標準エラーには何も書かない。

### `ktav cache clear`

`ktav cache clear` は、今消すものに加えて、システムフォントの索引を消す。
索引が無いときは、索引については何もせず、誤りなく終わる。
索引があって消せないときは、ほかのキャッシュを消せないときと同じく、誤りで終わる。
出力する数は、今と同じく消した組の数で、索引を数えない。
索引のパスを渡さない `Library` (キャッシュのディレクトリが `None` のときの CLI を含む) では、索引を消す処理をしない。

### `--state-dir` への書き込み

システムフォントだけの検索も、今と同じく `<state>/local` と `<state>/local/fonts` を作る。
この ADR は、この振る舞いを変えない。
索引は `--state-dir` の下に書かず、システムフォントの検索はロックを取らない。
仕様書には、この三つを書く。

### 仕様書と README

仕様書の検索の節に、索引の置き場所、作り直す決まり、`cache clear` で消すこと、`--state-dir` への書き込みを書く。
README では、システムフォントの検索を説明する段落 ([`README.md:39`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/README.md#L39)) に、索引の置き場所を書く。

## 実装しないこと

- OS の一覧の取得 (Core Text、`fc-list`) を省くこと。
- ファイルの変更を監視して、索引を前もって作り直すこと。
- 登録したフォントと取り込んだフォントの索引。
- 索引を端末の間で共有すること。
- 索引の値を、検索の行と ID の引きのほかに使うこと。

## 不変条件

- `I1`: どの検索 (語、出所、用途、範囲、`--license-text`、ID の指定) でも、索引がある状態の出力は、索引が無い状態の出力とバイト列で等しい。
- `I2`: 鍵を比べる関数は、索引にそのパスの項目があり、項目の鍵の要素がすべて今のメタデータと等しいとき、かつそのときに限り、索引の値を使うと返す。
- `I3`: 索引を読めないとき (読めない、空、壊れた、形式の番号か ktav の版が違う) と、書けないとき、検索は誤りにならず、I1 の出力を返し、標準エラーに何も書かない。
- `I4`: 書き直した後の索引の項目は、この実行が処理して索引に入れられるファイルの新しい値と、今の一覧にあってこの実行が処理しなかったファイルの元の項目だけである。
- `I5`: 行の callback は、その行のファイルを処理した後、次のファイルを処理する前に呼ばれる。
- `I6`: 行の callback が誤りを返した検索の後には、索引のファイルは検索の前と同じである。
- `I7`: キャッシュのディレクトリを返す関数は、`HOME` が無いか空のときと、OS が macOS でも Linux でもないときに `None` を返す。そのほかのときは、macOS では `<HOME>/Library/Caches` を、Linux では `XDG_CACHE_HOME` が絶対パスならそれを、そうでなければ `<HOME>/.cache` を返す。
- `I8`: システムフォントの検索は、`--state-dir` の下に `local/` と `local/fonts/` のほかのファイルもディレクトリも作らず、ロックを取らない。
- `I9`: 誤りなく終わった `ktav cache clear` の後には、システムフォントの索引が無く、出力する数は消した組の数に等しい。
- `I10`: 索引があって消せないとき、`ktav cache clear` は誤りで終わる。
- `I11`: 書き直した後の項目の集まりが今の索引の項目の集まりと等しい検索の後には、索引のファイルは検索の前と同じで、書かれていない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 索引が無い | すべて読み、索引を書く。出力は、索引の仕組みを持たない今の実装の出力と等しい | I1, I4 |
| 索引があり、どのファイルも変わっていない | 鍵が等しく、索引の値を使う。出力は同じ | I1, I2 |
| 索引を書いた後に、何も変えずに二度目の検索をする | 索引のファイルを書かない | I11 |
| 中身を同じサイズで上書きした | 鍵が違い、読み直す | I2 |
| `touch -m` で更新時刻を変えた | 鍵が違い、読み直す | I2 |
| `chmod` で状態の変更時刻だけを変えた | 鍵が違い、読み直す | I2 |
| 別のファイルを `rename` で同じパスに置き換えた | 鍵が違い、読み直す | I2 |
| 索引にそのパスの項目が無い | 読む | I2 |
| 一覧からファイルが一つ消えた | 索引からその項目を消す | I4 |
| 一覧にファイルが一つ増えた | そのファイルを読み、索引に足す | I2, I4 |
| メタデータを読めないパス | 今と同じ行。索引に入れない | I1, I4 |
| 通常のファイルでないパス | 今と同じ行。索引に入れない | I1, I4 |
| 読めないか解析できないファイル | `available` が偽の行。索引に入れない | I1, I4 |
| 同じデバイスと inode の二度目のパス | 今と同じく飛ばす。索引に入れない | I1, I4 |
| 索引に項目があったファイルが、解析できなくなった | `available` が偽の行。索引からその項目を消す | I1, I4 |
| 索引に項目があったパスが、通常のファイルでなくなった | 今と同じ行。索引からその項目を消す | I1, I4 |
| 索引が空のファイル | 全体を読み直す。誤りにしない | I3 |
| 索引が途中で切れた JSON | 全体を読み直す。誤りにしない | I3 |
| 索引の形式の番号が違う | 全体を読み直す | I3 |
| 索引の ktav の版が違う | 全体を読み直す | I3 |
| キャッシュのディレクトリに書けない | 索引なしで同じ出力。標準エラーに何も書かない | I1, I3 |
| `--license-text` 付きの検索 | 本文を含めて同じ出力 | I1 |
| 範囲 (`--range 2..5`) を指定した検索 | 同じ行 | I1 |
| 索引が無い状態で `--range 0..1` | 一行目を今と同じ時点で返す。索引には処理したファイルだけが入る | I1, I4, I5 |
| 索引があり、`--range 0..1` | 処理しなかったファイルの項目は元のまま残る | I1, I4 |
| 索引が無い状態で `show` | 今と同じ行。索引には ID が合うまでに処理したファイルだけが入る | I1, I4 |
| 行の callback が誤りを返す (閉じたパイプ) | 索引を書かない | I6 |
| `HOME` が空 | 関数は `None` を返す。索引を使わずに同じ出力 | I1, I7 |
| `HOME` が無い | 関数は `None` を返す | I7 |
| OS が macOS でも Linux でもない | 関数は `None` を返す | I7 |
| macOS で、`HOME` が `/h` | 関数は `/h/Library/Caches` を返す | I7 |
| Linux で、`HOME` が `/h`、`XDG_CACHE_HOME` が `/x` | 関数は `/x` を返す | I7 |
| Linux で、`HOME` が `/h`、`XDG_CACHE_HOME` が無い | 関数は `/h/.cache` を返す | I7 |
| Linux で、`HOME` が `/h`、`XDG_CACHE_HOME` が空 | 関数は `/h/.cache` を返す | I7 |
| Linux で、`HOME` が `/h`、`XDG_CACHE_HOME` が相対パス | 関数は `/h/.cache` を返す | I7 |
| 空の `--state-dir` でシステムだけを検索 | `local/` と `local/fonts/` だけができる | I8 |
| 索引がある状態で `cache clear` | 索引が無い。出力する数は組の数 | I9 |
| 索引が無い状態で `cache clear` | 索引については何もせず、誤りなく終わる | I9 |
| 索引を消せない | `cache clear` が誤りで終わる | I10 |

## 受けいれ条件

- `A1`: この Mac で、索引がある状態の `ktav --json search --source system` (空の語) の時間が、索引が無い状態の時間の 1/10 以下である。
  手で、索引が無い状態と、ある状態で 3 回ずつ動かし、時間を比べる。
- `A2`: Aleph の検索の画面を二度目に開くとき、システムフォントの検索を待たずに画面が出る。
  Aleph の側で手で確かめる。

## テスト設計

I1 は、`Library` の検索を、フォントの一覧と索引のパスを引数で受ける crate の中の関数として呼ぶ単体のテストとする。
この関数を通すので、出所、用途、範囲、`--license-text`、ID の指定を変えて確かめられる。
テストは、`FontSearchEntry` の行を JSON にしたバイト列を比べる。
I2 から I6 と I11 は、フォントの一覧と索引のパスを引数で渡す、system のモジュールの単体のテストとする。
ただし、I3 の、キャッシュのディレクトリに書けない行だけは、標準エラーを見るために CLI のテストとする。
一覧を渡すための、隠した CLI のオプションと環境変数は作らない。
I7 は、`platform::dirs` の単体のテストとする。
`data_local_dir` のテスト ([`src/platform/dirs.rs:49-91`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/platform/dirs.rs#L49-L91)) と同じく、OS と環境変数の値を引数で渡す。
I8 から I10 は、CLI のテストとする。

今ある `Library` の単体のテストは、索引のパスを渡さないので、変えずに通す。
今ある CLI のシステムフォントの検索のテスト ([`tests/cli.rs:1051`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1051)、[`tests/cli.rs:1130`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1130)、[`tests/cli.rs:1179`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/tests/cli.rs#L1179)) は、`HOME` と `XDG_CACHE_HOME` を、`CARGO_TARGET_TMPDIR` の下の一つの共有の一時ディレクトリに向けて動かす。
そのため、索引は一度だけ作られ、後のテストは索引を使う。
索引の書き込みは一時ファイルからの名前の変更なので、テストが同時に書いても、どちらかの完全な索引が残る。

- I1：テスト用のフォントを置いた一覧を作り、索引の無い状態と、索引がある状態で、境界の表の検索をそれぞれ動かし、行のバイト列を比べる。
  出所、用途、範囲、`--license-text`、ID の指定を、それぞれ変えて比べる。
- I2：テストのファイルに、次の操作を一つずつ行い、操作の前の索引の項目と操作の後のメタデータを、鍵を比べる関数に渡す。
  - 同じサイズの別の中身で上書きする。
  - `touch -m` で更新時刻だけを変える。
  - `chmod` で状態の変更時刻だけを変える。
  - 別のファイルを `rename` で同じパスに置き換える。

  どの操作の後も、関数が読み直すと返すことを確かめる。
  操作をしないときと、項目が無いときの結果も確かめる。
  鍵の要素ごとの違いは、この関数に要素を一つだけ変えた鍵を渡して確かめる。
- I3：空の索引、途中で切れた索引、形式の番号の違う索引、ktav の版の違う索引、書けないディレクトリで、検索が誤りにならず、I1 の出力を返すことを確かめる。
  書けないディレクトリの行は、CLI のテストで、`XDG_CACHE_HOME` と `HOME` を書き込みの権限の無いディレクトリに向けて動かし、標準エラーが空であることも確かめる。
- I4：一覧からファイルを除いた検索、一覧にファイルを足した検索、範囲を `0..1` にした検索、ID を指定した引きの後に、索引の項目を読み、処理したファイル、処理しなかったファイル、一覧に無いパスの項目を確かめる。
  メタデータを読めないパス、ディレクトリ、解析できないファイル、同じファイルへのハードリンクが索引に無いことも確かめる。
  索引に項目があったファイルを解析できない中身で上書きした検索と、そのパスをディレクトリに置き換えた検索の後に、その項目が消えたことも確かめる。
- I11：索引を作った後に、何も変えずに二度目の検索をし、索引のファイルの更新時刻と inode が検索の前と等しいことを確かめる。
- I5：ファイルの読み込みを記録する仕組みを入れ、各行の callback の時点で読み終えたファイルが、その行のファイルまでであることを確かめる。
- I6：索引を作った後にファイルを一つ変え、最初の行で誤りを返す callback で検索し、索引のファイルのバイト列が検索の前と等しいことを確かめる。
- I7：キャッシュのディレクトリを返す関数に、OS、`HOME`、`XDG_CACHE_HOME` を引数で渡し、境界の表の I7 の行の値を返すことを確かめる。
- I8：空の `--state-dir` でシステムだけの検索を動かし、できたファイルとディレクトリの一覧を確かめる。
- I9：索引を作った後と、索引の無いときに `cache clear` を動かし、索引のファイルが無いことと、出力する数を確かめる。
- I10：索引のディレクトリの書き込みの権限を外して `cache clear` を動かし、誤りで終わることを確かめる。
- A1：実装の後に、この Mac で `/usr/bin/time -p ktav --state-dir "$STATE" --json search --source system` を、索引を消した状態と、索引がある状態で 3 回ずつ動かし、索引がある状態の時間が 1/10 以下かを比べる。
- A2：実装の後に、Aleph の側で、Aleph を起動し、検索の画面を一度開いて閉じ、もう一度開く。
  二度目にシステムフォントの検索を待たずに画面が出ることを、目で確かめる。
- I8 から I10 の CLI のテストは、`HOME` と `XDG_CACHE_HOME` を、テストごとの一時ディレクトリに向けて動かす。
- テストの名前は `adr0041_i<番号>_…` と `adr0041_a<番号>_…` の形とする。

## トレードオフ

- 索引が無いとき、この実行が読むファイルには、語に合うかどうかに関わらず SHA-256 と埋め込みライセンスを作る。
  そのため、ktav の版が変わった後や `cache clear` の後の、最初の語つきの検索と `show` は、今の 0.73 秒より遅くなる。
  その代わり、二度目からは、語の有無に関わらず、変わったファイルだけを読む。
- 鍵にファイルの中身を入れないので、鍵の要素をすべて保ったまま中身を変えたファイルは、読み直さない。
  ctime を鍵に入れるので、ふつうの書き込みと置き換えでは、この状態にならない。
- 判定の規則を ktav の版で見分けるので、同じ版の番号の開発中のビルドでは、規則の違いを見分けない。
  規則ごとの識別子を作ると、規則を変えるたびに識別子を変える手間が要る。
- 索引を `--state-dir` の外に置くので、`--state-dir` を消しても索引は残る。
  `cache clear` で消せる。

## 参考文献

- [ADR 0014](0014-list-published-catalog-fonts.md)
- [ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md)
- [ADR 0019](0019-assess-macos-fonts-by-search-purpose.md)
- [ADR 0027](0027-stream-font-search-and-select-a-range.md)
- [ADR 0028](0028-index-active-catalog-search.md)
- [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir-spec/latest/)
