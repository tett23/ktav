# ADR 0082: カタログ配置先を指定する `--catalog-dir` を導入する

Status: accepted-pending

## 文脈

現在の `ktav` は、プロジェクトや共有ライブラリ固有の状態データと、約 29 GiB のアクティブなカタログをどちらも `--state-dir <DIR>` の配下に置く。
そのため、たとえば `--state-dir` にプロジェクト固有や共有のディレクトリ（`<shared>/.ktav` など）を指定すると、既定の `~/.local/share/ktav/catalog` や `~/Library/Application Support/ktav/catalog` にある既存の巨大カタログを参照できず、状態ディレクトリごとに 29 GiB のカタログを複製するか手作業でシンボリックリンクを張る必要がある。

[ADR 0041](0041-index-system-fonts-per-machine.md) では、`--state-dir` の共有を前提として端末固有のシステムフォント索引 `system-fonts.json` を OS のキャッシュディレクトリへ分離した。
同様に、端末ローカルや共有マウントに置いた単一のカタログディレクトリを、任意の `--state-dir` と組み合わせて使えるようにする必要がある。

そこで本 ADR は、アクティブなカタログとそのサイドカー索引だけを置く `--catalog-dir <DIR>` オプション（Rust API では `Library::with_catalog_dir` および `catalog_dir` 系関数）を追加し、`local/` と `cache/` を引き続き `--state-dir` に残す設計を定める。

## 調査した事項

現行コード（基準コミット `acc785a`）の `src/` 配下を調査し、`state_dir` が保持するディレクトリ構成と全参照箇所を特定した。

- カタログ本体とサイドカー索引はすべて `<state_dir>/catalog/` 直下に置かれる。
  具体的には、`src/catalog.rs:1215-1217` の `active_path` が `<state_dir>/catalog/current.zip`、`src/catalog/search_index.rs:109-111` の `index_path` が `<state_dir>/catalog/search-index.v2`、`src/catalog/verified_index.rs:22-24` の `cache_path` が `<state_dir>/catalog/verified-index.v2` を指す。
  `ktav` が管理する `snapshots/` サブディレクトリは `src/` 内に存在しない（`catalog build` と `catalog sync` は `--to <FILE>` へ単一 ZIP を出力する）。
- 手元のフォントと抽出キャッシュは `<state_dir>/local/` と `<state_dir>/cache/` に置かれる。
  `LocalStore::open`（`src/local.rs:54-58`）は `<state_dir>/local`、`Imports::open`（`src/imports.rs:69-75`）は `<state_dir>/local/fonts`、`Cache::open`（`src/cache.rs:35-41`）は `<state_dir>/cache/fonts` と `<state_dir>/cache/fonts.lock`、`index_cache_directory`（`src/catalog.rs:888-890`）は `<state_dir>/cache/catalog-index`（`<VERSION>.json`）を使う。
- `Library`（`src/library.rs:35-41, 110-130`）は `state_dir` だけを保持しており、システムフォント索引にはビルダーメソッド `with_system_font_index`（`src/library.rs:121-124`）を持つ。
  `Library` 内で `Catalog::open(&self.state_dir)` または `SearchIndex::open(&self.state_dir)` を呼ぶ箇所は、`visit_search_for`（`src/library.rs:243, 255, 257, 284`、`--source all` 時の `Origin::Local` のライセンス照合を含む）、`probe_target_with_path`（`src/library.rs:355`）、`font`（`src/library.rs:392`）、`copy`（`src/library.rs:406`）、`fetch`（`src/library.rs:414`）、`with_edit_source`（`src/library.rs:540`）、`with_composition_sources`（`src/library.rs:576`）、`resolve`（`src/library.rs:671`）、`check_licenses_for`（`src/library.rs:708`）、`find_project_edition`（`src/library.rs:934`）、`prepare_output_font`（`src/library.rs:959`）である。
- `Library::copy`（`src/library.rs:410`）と `Library::fetch`（`src/library.rs:425`）は `Cache::open(&self.state_dir)` を使い、`Library::clear_cache`（`src/library.rs:429-436`）は `Cache::open(&self.state_dir)?.clear()`、`catalog::clear_index_cache(&self.state_dir)`、および `system_font_index` の削除だけを行う（`catalog/search-index.v2` と `catalog/verified-index.v2` は削除対象外である）。
- CLI（`src/bin/ktav.rs:27-38, 651-657, 913-922`）はグローバル引数 `--state-dir <DIR>` のみを受け取り、`execute` で `default_state_dir()`（`src/library.rs:24-28`）または指定値から `Library` を開く。
  `Command::Font` は `execute_font`（`src/bin/ktav.rs:913-922`）内のクロージャ `open_library` で必要なときだけ `Library` を開き、`--file <PATH>` 指定時はライブラリを開かない（[ADR 0071](0071-avoid-catalog-load-for-file-paths-in-font-cli.md)）。
  なお、`ktav` に `doctor` サブコマンドや `copy_searched` メソッドは存在しない。
- 環境変数について、`src/` 内で参照しているのは OS 標準変数（`src/platform/dirs.rs:29-31, 63-65` の `HOME`、`XDG_DATA_HOME`、`XDG_CACHE_HOME`、`LOCALAPPDATA`、`src/system.rs:994-995` の `WINDIR`、`LOCALAPPDATA`）、`src/catalog/sync.rs:146` の `GITHUB_TOKEN`、およびテスト専用の `KTAV_ADR0040_*`（`src/compose_ttf/readback.rs:370, 392`）のみである。
  `KTAV_STATE_DIR` のようなディレクトリ指定用の環境変数は存在しない。

## 実装すること

### `--catalog-dir <DIR>` の契約と既定値

CLI のグローバルオプションに `--catalog-dir <DIR>` を追加する。
`--catalog-dir <DIR>` が指すパスは、末尾に `/catalog` を足さず、それ自体が `current.zip`、`search-index.v2`、および `verified-index.v2` を直接収めるディレクトリとする。

この契約により、利用者は macOS の既定カタログや任意の共有ディレクトリをそのまま指定できる。
たとえば、次のように実行できる。

```text
ktav --state-dir <shared>/.ktav --catalog-dir "$HOME/Library/Application Support/ktav/catalog" search --source all
```

`--catalog-dir` を省略した場合、`catalog_dir` は常に `<state_dir>/catalog`（`state_dir.join("catalog")`）を既定値とする。
したがって、`--state-dir` だけを指定した場合も、両方とも省略した場合も、ファイル配置と振る舞いは従来と完全に一致する。

なお、`--state-dir` を省略して `--catalog-dir` だけを指定した場合、`state_dir` は従来どおり `default_state_dir()` で解決する。
`HOME` 等が未設定で `default_state_dir()` が失敗する環境では、従来どおり `state_dir_unavailable` エラーを返す。

### `catalog_dir` と `state_dir` の責務分離

`catalog_dir` と `state_dir` が保持するファイルは、次のように明確に分ける。

| パス | 配置先 | 理由と主な操作 |
| --- | --- | --- |
| `current.zip` | `<catalog_dir>/current.zip` | 約 29 GiB のアクティブなカタログスナップショット（`search`、`show`、`fetch`、`copy`、`compose`、`license`、`font`、`catalog update`、`catalog index`） |
| `search-index.v2` | `<catalog_dir>/search-index.v2` | `current.zip` の `Fingerprint`（`dev`、`ino`、`size`、`mtime`）に紐づくバイナリ検索索引（[ADR 0074](0074-binary-format-for-catalog-caches.md)） |
| `verified-index.v2` | `<catalog_dir>/verified-index.v2` | `current.zip` の `Fingerprint` に紐づく検証済み索引キャッシュ（[ADR 0070](0070-cache-catalog-index-and-avoid-pathbuf-compare.md)、[ADR 0074](0074-binary-format-for-catalog-caches.md)） |
| `local/`、`local/fonts/` | `<state_dir>/local/` | `local register` と `import` が管理するプロジェクトや共有ライブラリ固有のフォントとライセンス記録 |
| `cache/fonts/`、`cache/fonts.lock` | `<state_dir>/cache/` | `fetch` と `copy` が展開する検証済みバンドルとロック。`catalog_dir` が読み取り専用でも動作させるため `state_dir` に残す |
| `cache/catalog-index/<VERSION>.json` | `<state_dir>/cache/` | `catalog list` が参照する未選択版の公開索引キャッシュ（`current.zip` とは独立） |
| `system-fonts.json` | OS キャッシュディレクトリ | 端末固有のシステムフォント索引（[ADR 0041](0041-index-system-fonts-per-machine.md)） |

`search-index.v2` と `verified-index.v2` を `catalog_dir` に残すのは、両者の `Fingerprint` が `current.zip` の `dev` と `ino` と `mtime` に結びついており、異なる `state_dir` 間でも同じ `current.zip` に対する索引を再利用できるためである。
また、`catalog update` による原子的置換（`NamedTempFile::new_in(&catalog_dir)` と `persist`）は、同一ディレクトリ上で同一ファイルシステムになるため、引き続き機能する。

一方、`cache/fonts/`、`cache/fonts.lock`、および `cache/catalog-index/` を `state_dir` に残すことで、`catalog_dir` が読み取り専用であっても `fetch` と `copy` と `catalog list` が失敗しない。
`ktav cache clear`（`Library::clear_cache`）は従来どおり `<state_dir>/cache/fonts/`、`<state_dir>/cache/catalog-index/`、および `system-fonts.json` だけを削除し、`catalog_dir` 配下のファイルには一切触れない。

### サブコマンドと `Library` メソッドごとの振る舞い

`Library` と各 CLI サブコマンドにおける `catalog_dir` と `state_dir` の使い分けは、次のとおりとする。

- `search`（`--source all` を含む）：カタログの検索（`SearchIndex::open_dir` と `Catalog::open_dir`）、および `Origin::Local` の `verified_license` 照合は `catalog_dir` を読む。
  `search-index.v2` や `verified-index.v2` が欠損または期限切れで `catalog_dir` が書き込み可能なら再生成し、読み取り専用なら [ADR 0070](0070-cache-catalog-index-and-avoid-pathbuf-compare.md) と [ADR 0073](0073-exclude-ctime-from-catalog-fingerprint-and-rebuild-search-index.md) と同様に書き込み失敗を無視してフォールバックする。
  `local/` と `local/fonts/` は `state_dir` を読み、`system` は OS とシステムフォント索引を読む。
- `show`、`copy`、`fetch`、`compose`、`license check`、`license permission add`、`font inspect`、`font validate`、`font shape`、`font render`、`font edit`、`font batch`：カタログ由来のフォント解決とアーカイブ読み出しは `catalog_dir` を使い、`copy` と `fetch` の展開先キャッシュは `state_dir/cache/fonts/` を使う。
  `font inspect/validate/shape/render --file <PATH>` は従来どおり `Library` を開かない。
- `catalog update [--from FILE --sha256 DIGEST]`：`catalog_dir` を必要に応じて `create_dir_all` で作成し、`catalog_dir/current.zip` を原子的に更新して `verified-index.v2` と `search-index.v2` を書き出す。
  `--catalog-dir` を明示したとき、`state_dir/catalog/` は作成も更新もしない。
- `catalog index`：`catalog_dir/current.zip` を読み、`catalog_dir/search-index.v2` を書き出す。
- `catalog list`、`catalog build`、`catalog sync`：`catalog_dir` を使わない。
  `catalog list` は従来どおり `state_dir/cache/catalog-index/` だけを使い、`catalog build` と `catalog sync` は `--to <FILE>` へ出力する。
- `cache clear`、`local *`、`import`：`catalog_dir` を使わず、`state_dir` だけを対象とする。

### Rust ライブラリ API の後方互換性

既存の公開 Rust API を壊さずに `catalog_dir` を分離するため、既存の `state_dir` を受け取る関数シグネチャはすべて維持する。
そのうえで、`Library` にはビルダーメソッドと取得メソッドを追加し、`catalog` モジュールには `catalog_dir` を直接受け取る関数を追加する。

- `Library::open(state_dir: &Path)` は従来どおり `catalog_dir` を `state_dir.join("catalog")` に初期化する。
- `Library::with_catalog_dir(mut self, dir: impl Into<PathBuf>) -> Self` を追加し、`Library::catalog_dir(&self) -> &Path` を公開する。
- `Catalog::open_dir(catalog_dir: &Path) -> Result<Self>`、`Catalog::build_search_index_in(catalog_dir: &Path) -> Result<usize>`、`catalog::update_dir(catalog_dir: &Path, version: &str) -> Result<String>`、および `catalog::install_dir(catalog_dir: &Path, version: &str, path: &Path, digest: &str) -> Result<String>` を公開し、既存の `Catalog::open(state_dir)` 等は `&state_dir.join("catalog")` を渡してこれらへ委譲する。

### パス検証とセキュリティ規則

`--catalog-dir` に空文字列（`""`）が渡された場合、`Path::new("").join("current.zip")` がカレント作業ディレクトリの `./current.zip` へ解決されるのを防ぐため、`invalid_catalog` エラーで拒否する。
CLI 層（`value_parser` または実行前検査）とライブラリ層（`Catalog::open_dir`、`Catalog::build_search_index_in`、`catalog::update_dir`、`catalog::install_dir`）の双方で空パスを `invalid_catalog` エラーとして拒否し、`SearchIndex::open_dir` も空パスと非ディレクトリを `None` として拒否する。

`catalog_dir` が存在しない場合、読み取り系の操作（`Catalog::open_dir`、`SearchIndex::open`）はディレクトリを新規作成せず、空のカタログまたはキャッシュなしとして扱う。
`catalog_dir` が既に存在する場合、`fs::metadata(catalog_dir)` でディレクトリであることを確認し、通常ファイルやリンク切れシンボリックリンクであれば `invalid_catalog` エラーを返す。
`catalog_dir` 自体が有効なディレクトリへのシンボリックリンクである場合は、macOS の `/tmp` や利用者がマウント先へ張ったリンクを妨げないよう許可する。

`catalog_dir` 内のサイドカーキャッシュ（`verified-index.v2` と `search-index.v2`）を読み取る際は、`fs::symlink_metadata` で通常ファイルであることを確認し、シンボリックリンクであれば読み取らずに無視して通常検証または再構築へフォールバックする。
書き込み時は従来どおり `NamedTempFile::new_in(catalog_dir)` と `persist` により原子的に置換する。
また、`current.zip` 内のメンバー展開時は従来どおり `check_member_name`、シンボリックリンクメンバー拒否（`src/catalog.rs:1193-1200`）、および SHA-256 検証を必ず行う。

### 環境変数 `KTAV_CATALOG_DIR` を設けない理由

`ktav` は `--state-dir` に対応する `KTAV_STATE_DIR` 環境変数を持たず、出力先や作業場所をすべて CLI 引数で明示する設計を採っている。
仮に `KTAV_CATALOG_DIR` だけを環境変数で導入すると、`--state-dir <tmp>` を渡したスクリプトやテストが意図せず利用者の環境変数からカタログを読み込む危険があり、WASI サンドボックス（`wasmtime run --dir ...`）の明示的ディレクトリ公開とも相性が悪い。
そのため、本 ADR では環境変数 `KTAV_CATALOG_DIR` を導入せず、CLI の `--catalog-dir <DIR>` のみを設ける。

## 実装しないこと

- 環境変数 `KTAV_CATALOG_DIR` の追加。
- 複数バージョンのカタログスナップショットを保持する `snapshots/` ディレクトリ管理の導入。
- `cache/fonts/`、`cache/fonts.lock`、または `cache/catalog-index/` の `catalog_dir` 側への移動。
- `--catalog-dir` 未指定時に、既存の `<state_dir>/catalog` と OS 既定ディレクトリを自動でフォールバック探索すること（既定値は常に `<state_dir>/catalog` に固定する）。

## 型とデータ構造

`src/library.rs` の `Library` に `catalog_dir: PathBuf` フィールドを追加し、構成メソッドを追加する。

```rust
// src/library.rs
pub struct Library {
    state_dir: PathBuf,
    catalog_dir: PathBuf,
    system_font_index: Option<PathBuf>,
    refresh_system_font_index: bool,
    local: LocalStore,
    imports: Imports,
}

impl Library {
    pub fn open(state_dir: &Path) -> Result<Self> { /* catalog_dir: state_dir.join("catalog") */ }
    pub fn with_catalog_dir(mut self, dir: impl Into<PathBuf>) -> Self { /* ... */ }
    pub fn catalog_dir(&self) -> &Path { &self.catalog_dir }
}
```

`src/catalog.rs` には `catalog_dir` を直接受け取る公開関数群を追加する。

```rust
// src/catalog.rs
impl Catalog {
    pub fn open(state_dir: &Path) -> Result<Self> {
        Self::open_dir(&state_dir.join("catalog"))
    }
    pub fn open_dir(catalog_dir: &Path) -> Result<Self> { /* ... */ }
    pub fn build_search_index(state_dir: &Path) -> Result<usize> {
        Self::build_search_index_in(&state_dir.join("catalog"))
    }
    pub fn build_search_index_in(catalog_dir: &Path) -> Result<usize> { /* ... */ }
}

pub fn update(state_dir: &Path, version: &str) -> Result<String> {
    update_dir(&state_dir.join("catalog"), version)
}
pub fn update_dir(catalog_dir: &Path, version: &str) -> Result<String> { /* ... */ }

pub fn install(state_dir: &Path, version: &str, path: &Path, digest: &str) -> Result<String> {
    install_dir(&state_dir.join("catalog"), version, path, digest)
}
pub fn install_dir(catalog_dir: &Path, version: &str, path: &Path, digest: &str) -> Result<String> { /* ... */ }
```

内部の `active_path(catalog_dir)`、`search_index::index_path(catalog_dir)`、および `verified_index::cache_path(catalog_dir)` は、いずれも受け取った `catalog_dir` の直下に `current.zip`、`search-index.v2`、`verified-index.v2` を配置する。

## CLI の呼び出しとヘルプ

`src/bin/ktav.rs` の `Cli` 構造体にグローバルオプション `--catalog-dir <DIR>` を追加する。

```text
ktav [--state-dir <DIR>] [--catalog-dir <DIR>] [--json] <COMMAND>
```

`ktav --help` の出力は次のようになる。

```text
$ ktav --help
Find and manage project fonts

Usage: ktav [OPTIONS] <COMMAND>

Commands:
  search   Search catalog, registered, imported and system fonts
  show     Show details and license documents for a font
  copy     Copy a font and its license documents into a project or shared library
  import   Store a local font and its documents in the private ktav library
  fetch    Extract a verified catalog font and its documents into the cache
  cache    Manage files extracted from the catalog
  local    Manage fonts at their existing local paths
  catalog  Build and select font catalog snapshots
  license  Report font license requirements for a deliverable
  compose  Generate a composite font and its required license documents
  font     Inspect, validate, shape, or render a font file
  help     Print this message or the help of the given subcommand(s)

Options:
      --state-dir <DIR>    Use this directory for the state, cache, and local font index
      --catalog-dir <DIR>  Use this directory for the active catalog and its indexes
      --json               Write operation results or errors as JSON
  -h, --help               Print help
  -V, --version            Print version
```

`--catalog-dir` は全サブコマンドで共通のグローバルオプションとして受け付ける。
サブコマンド前後のどちらの位置に書いても有効であり、実行例は次のとおりである。

```text
$ ktav --state-dir /path/to/project/.ktav --catalog-dir "$HOME/Library/Application Support/ktav/catalog" search --source all
$ ktav --catalog-dir /Volumes/Fonts/ktav-catalog catalog update 2 --from /tmp/catalog-2.zip --sha256 <DIGEST>
$ ktav --state-dir /path/to/project/.ktav --catalog-dir /Volumes/Fonts/ktav-catalog copy catalog:<ID> --to ./project-fonts
```

## 不変条件

- I1: `--catalog-dir` を省略したとき（または `Library::open(&state_dir)` のみを使ったとき）、`catalog_dir` は常に `<state_dir>/catalog` と等しく、すべてのコマンドと API は変更前と同一のパスを読む。
- I2: `--catalog-dir <DIR>` を指定したとき、カタログ操作（`search`、`show`、`fetch`、`copy`、`compose`、`license check`、`font`、`catalog update`、`catalog index`）は `<DIR>/current.zip`、`<DIR>/search-index.v2`、`<DIR>/verified-index.v2` のみを読み書きし、`<state_dir>/catalog/` を参照も作成も更新もしない。
- I3: `--catalog-dir <DIR>` を指定しても、`local/`、`local/fonts/`、`cache/fonts/`、`cache/fonts.lock`、および `cache/catalog-index/` は常に `<state_dir>` 配下に置かれ、`ktav cache clear` は `<DIR>` 配下のファイルを削除しない。
- I4: `<DIR>` に空パス（`""`）を指定したとき、および存在する非ディレクトリ（通常ファイルまたはリンク切れシンボリックリンク）を指定したときは、ファイルを破壊せず `invalid_catalog` エラーで失敗する。
- I5: `<DIR>` が存在しないときは、読み取り操作（`search`、`show`）が `<DIR>` を新規作成せず、`<DIR>` が読み取り専用であっても有効な `current.zip` があれば `search`、`show`、`fetch`、`copy`、`compose`、`license check` が成功する。
- I6: `<DIR>/verified-index.v2` または `<DIR>/search-index.v2` がシンボリックリンクであるとき、`ktav` はそのリンク先を読まずに無視し、`current.zip` の通常検証へフォールバックする。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `--state-dir S` のみ（`--catalog-dir` なし）で `catalog update` と `search` | `S/catalog/current.zip` と同ディレクトリの索引が使われる | I1 |
| `--state-dir S --catalog-dir C` で `catalog update` と `search --source all` | `C/current.zip` と `C/*.v2` が作られ、`S/catalog` は作られず、`S/local` が維持される | I2, I3 |
| `--state-dir S --catalog-dir C` で `fetch`、`copy`、`cache clear` | `S/cache/fonts/` へ展開および削除され、`C/` 配下の 3 ファイルは変わらない | I3 |
| `--catalog-dir ""` または既存ファイルを `--catalog-dir` に指定 | `invalid_catalog` エラーで失敗し、カレントディレクトリや指定ファイルを壊さない | I4 |
| 存在しない `--catalog-dir C` に対する `search --source catalog` | 0 件で成功し、ディレクトリ `C` を作成しない | I5 |
| 読み取り専用 `--catalog-dir C`（索引なし `current.zip` のみ）に対する `search`、`fetch`、`copy` | 索引書き込み失敗を無視して成功し、`copy` 出力と `S/cache/fonts/` が生成される | I3, I5 |
| `C/verified-index.v2` または `C/search-index.v2` にシンボリックリンクを配置 | リンク先を読まず、ZIP 本体の検証結果から正しいフォント一覧を返す | I6 |

## 受けいれ条件

- A1: `ktav --state-dir <S> --catalog-dir <C> search --source all`、`show`、`copy`、`fetch`、`compose`、`license check`、`font inspect`、`catalog index`、`catalog update` が、`<C>` 直下の `current.zip`、`search-index.v2`、`verified-index.v2` と `<S>` 配下の `local/` と `cache/` を正しく分離して動作する。
- A2: `--catalog-dir` を省略した全既存テストと CLI 操作が、既存の `<state_dir>/catalog` レイアウトで無修正のまま通過する。
- A3: 不変条件 `I1`〜`I6` を検証する単体テストおよび CLI 結合テストがすべて通過する。

## テスト設計

- `adr0082_i1_omitted_catalog_dir_defaults_to_state_catalog`: `Library::open(&state)` および CLI で `--catalog-dir` を省略した場合に `library.catalog_dir() == state.join("catalog")` となり、`state/catalog/current.zip` を読むことを検証する。
- `adr0082_i2_i3_explicit_catalog_dir_isolates_catalog_and_preserves_state_caches`: 別々の `state` と `catalog` ディレクトリに対して `catalog::install_dir`、`search`、`fetch`、`copy`、`compose`、`license check`、`catalog index`、`cache clear` を実行し、`catalog` 直下に `current.zip`、`search-index.v2`、`verified-index.v2` だけが置かれ、`state/catalog` が作成されないこと、ならびに `state/cache/fonts/` が `cache clear` で消え `catalog` 側が維持されることを検証する。
- `adr0082_i4_rejects_empty_and_non_directory_catalog_dir`: 空の `PathBuf::from("")` および通常ファイルパスを `Catalog::open_dir`、`catalog::install_dir`、`Catalog::build_search_index_in`、CLI `--catalog-dir` へ渡し、`invalid_catalog` エラーとなることを検証する。
- `adr0082_i5_missing_and_readonly_catalog_dir`: 存在しない `catalog_dir` での `search --source catalog` がディレクトリを作成せず成功すること、および Unix 環境で索引なしで読み取り専用にした `catalog_dir` に対して `search`、`fetch`、`copy` がすべて成功し、`state/cache/fonts/` へ展開されることを検証する。
- `adr0082_i6_ignores_symlinked_catalog_sidecar_caches`: `catalog_dir/verified-index.v2` と `catalog_dir/search-index.v2` に別のファイルを指すシンボリックリンクを置いた状態で `Catalog::open_dir` と `Library::visit_search_for` を実行し、リンク先の内容を使わず `current.zip` 本体の検証結果を返すことを検証する。
- `adr0082_a1_a2_cli_separate_state_and_catalog_dir`: `ktav` バイナリを `--state-dir` のみ、および `--state-dir` と `--catalog-dir` の併用で起動し、`search --source all`、`show`、`fetch`、`copy`、`compose`、`license check`、`font inspect`、`catalog update --from`、`catalog index`、`cache clear` の出力とディレクトリ構造を検証する。

## トレードオフ

`--catalog-dir` に `current.zip` を直接配置する契約にすると、`<state_dir>/catalog` とディレクトリ名の階層が 1 段ずれる（`--state-dir` は `catalog/` の親を指し、`--catalog-dir` は `catalog/` 自体を指す）。
しかし、利用者が共有したい対象は常に `~/Library/Application Support/ktav/catalog` や任意の単一ディレクトリであり、2 段構造を要求すると二重の `catalog/catalog/current.zip` を参照する誤用が起きやすいため、直接指す契約の方が誤用を防げる。

また、`cache/fonts/` を `state_dir` 側に残すため、複数のプロジェクト別 `--state-dir` から同じ巨大カタログを参照して `copy` や `fetch` を実行すると、各プロジェクトが実際にコピーしたフォントの展開キャッシュだけは `state_dir` ごとに生成される。
ただし、29 GiB を占めるのは全フォントを含む `current.zip` であり、`cache/fonts/` に展開されるのは実際に使ったフォントだけであるため容量影響は小さく、読み取り専用 `catalog_dir` の共有や `state_dir` 単位での `cache clear` 分離を保てる利点が上回る。

環境変数 `KTAV_CATALOG_DIR` を設けないことで、対話シェルで毎回の指定が必要になる手間は残る。
しかし、`--state-dir` と同じく明示的引数に統一することで、スクリプトやテスト、WASI 実行環境における意図しない環境汚染を防げる（将来必要になれば別の ADR で追加できる）。

## 参考文献

- [ADR 0003: CLI コマンドと終了コード](0003-cli-commands.md)
- [ADR 0004: カタログのフォントをローカルに取得してキャッシュする](0004-fetch-and-cache-fonts.md)
- [ADR 0005: 配布元と版を固定してカタログを作成、更新する](0005-build-and-update-catalog.md)
- [ADR 0028: 使用中のカタログに検索用インデックスを作る](0028-index-active-catalog-search.md)
- [ADR 0041: システムフォントの検索のために、端末ごとの索引を持つ](0041-index-system-fonts-per-machine.md)
- [ADR 0070: カタログ索引のキャッシュと `PathBuf` 比較の解消](0070-cache-catalog-index-and-avoid-pathbuf-compare.md)
- [ADR 0071: フォントコマンドにファイルパスを渡したときにカタログを読まない](0071-avoid-catalog-load-for-file-paths-in-font-cli.md)
- [ADR 0073: カタログ指紋から `ctime` を除外し検索インデックスを自動再生成する](0073-exclude-ctime-from-catalog-fingerprint-and-rebuild-search-index.md)
- [ADR 0074: カタログキャッシュのコンパクトなバイナリ形式への移行](0074-binary-format-for-catalog-caches.md)
- `src/bin/ktav.rs`、`src/library.rs`、`src/catalog.rs`、`src/catalog/search_index.rs`、`src/catalog/verified_index.rs`、`src/cache.rs`、`src/local.rs`、`src/imports.rs`、`src/platform/dirs.rs`
