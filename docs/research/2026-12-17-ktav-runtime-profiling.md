# ktav 実行時性能のプロファイリングと高速化調査（2026-12-17）

## 概要

`main`（コミット `bb199f3`）の `ktav` CLI について、`profiling` ビルドと Xcode Instruments `xctrace`（Time Profiler）を用いて主要ワークロードの CPU ボトルネックを調査した。実測の結果、27 GiB の公開カタログ（`current.zip`）が存在する環境では、カタログ検索（`--range 0..50` で 22.1 秒）や ID 解決を伴う `font inspect`（14.5 秒）の **97.6〜99.1%** が `Catalog::open` による ZIP 展開と全件索引検証（特に `PathBuf` の比較と `sha256::hex`）に費やされていた。一方、システムフォント 689 件（1.77 GiB）の読み直し（5.9 秒）では **87.4%** が `Sha256::update_with::compress_blocks` の直列処理に集中していた。本調査ではこれら実測結果に基づく具体的な高速化案を整理した（改善実装後の効果測定は未実施）。

## 測定経路

```mermaid
flowchart LR
  Bin["ktav profiling ビルド (bb199f3)"] --> Refresh["システムフォント読み直し (689件 / 1.77 GiB)"]
  Bin --> CatSearch["カタログ検索 --range 0..50 (82,265件中50件)"]
  Bin --> Inspect["font inspect (カタログあり vs 空 state-dir)"]
  Refresh --> Trace["xctrace Time Profiler 採取 & XML 解析"]
  CatSearch --> Trace
  Inspect --> Trace
  Trace -.-> Plan["高速化案: 索引キー/キャッシュ化・並列SHA-256・ID解決最適化"]
```

## 環境と方法

計測は Apple M1 Max（10 コア: Performance 8 / Efficiency 2、メモリ 64 GiB、macOS 27.0 / `26A428`）上で行った。対象ソースは `ktav` コミット `bb199f3`（`sofel` `v1.0.0-rc5` / `cec71815`）、ツールチェインは Rust `1.100.1`、`Cargo.toml` の `[profile.profiling]`（`release` 継承、`debug = "line-tables-only"`、`strip = "none"`）でビルドした `target/profiling/ktav` を使用した。CPU プロファイルは `xcrun xctrace record --template 'Time Profiler'` で採取し、`xctrace export` の `time-profile` スキーマ（`tagged-backtrace`）から自己時間（leaf）と包括時間（inclusive）を集計した。経過時間のベースラインは、ウォームアップ 1 回を除いた 3〜5 試行の中央値を用いた（テスト中、バックグラウンドで他プロセスの実行負荷が存在した回もあるため、絶対時間に加えサンプル比率を主根拠とした）。

## 結果

### 主要ワークロードの経過時間ベースライン

| ワークロード | 条件・入力 | 試行数 | 各試行（ms） | 中央値（ms） |
| --- | --- | ---: | --- | ---: |
| `search --source system --refresh-system-index` | 一時 `HOME`、689 件 / 263 ファイル（1.77 GiB） | 3 | 5944.0, 5566.2, 5948.7 | **5,944.0** |
| `search --source system`（索引再利用） | 同上（構築済み索引使用） | 5 | 67.4, 123.9, 80.6, 74.7, 82.9 | **80.6** |
| `search --source catalog`（全件） | 既定 `state-dir`（`current.zip` 27 GiB、82,265 件） | 3 | 22846.9, 35542.3, 39778.1 | **35,542.3** |
| `search --source catalog --range 0..50` | 既定 `state-dir`（先頭 50 件のみ出力） | 3 | 20964.6, 22055.7, 22967.4 | **22,055.7** |
| `search --source catalog --range 0..50 Noto` | 既定 `state-dir`（クエリあり、最大 50 件） | 3 | 25928.4, 43088.8, 43994.4 | **43,088.8** |
| `font inspect`（`Hiragino Sans GB.ttc`、位置引数） | 既定 `state-dir`（`current.zip` 27 GiB あり） | 3 | 22839.7, 8805.6, 14466.8 | **14,466.8** |
| `font inspect`（`Hiragino Sans GB.ttc`、空 `state-dir`） | 一時空 `state-dir` | 3 | 19.9, 12.7, 19.2 | **19.2** |
| `font validate`（`Hiragino Sans GB.ttc`、位置引数） | 既定 `state-dir`（`current.zip` 27 GiB あり） | 3 | 20342.4, 15298.4, 20328.8 | **20,328.8** |
| `font validate`（`Hiragino Sans GB.ttc`、空 `state-dir`） | 一時空 `state-dir` | 3 | 12.9, 19.0, 23.7 | **19.0** |
| `font inspect`（`Apple Color Emoji.ttc`、空 `state-dir`） | 一時空 `state-dir`（183 MiB） | 3 | 15.1, 18.1, 15.5 | **15.5** |

### Time Profiler によるホットスポット分析

#### 1. `Catalog::open`（`search --source catalog --range 0..50` および `font inspect`）

2 つの独立したトレース（`font inspect` 6,441 サンプル、`search --source catalog --range 0..50` 4,186 サンプル）で、CPU 時間の **97.6〜99.1%** が同一経路（`Catalog::open` → `Catalog::from_file` → `load_archive_index`）に集中していた。なお、通常検索では `SearchIndex::open`（`search-index.v1` 61 MiB）が存在する場合でも、ヘッダの指紋不一致等で `None` を返した際に `Catalog::open` へフォールバックする（[library.rs](../../src/library.rs#L247-L253)、[search_index.rs](../../src/catalog/search_index.rs#L61-L81)）。また、`font inspect`（`--file` なしのパス位置引数）では、ファイル検査前に `Library::probe_target_with_path` が管理 ID として `Catalog::open` を呼ぶため（[ktav.rs](../../src/bin/ktav.rs#L933-L937)）、実フォント解析自体は **19.2 ms** なのに全体で **14.5 秒** を要していた。

| 処理段階 / 関数 | `font inspect` (6,441) | `search --range 0..50` (4,186) | 主な要因（コード箇所） |
| --- | ---: | ---: | --- |
| **`Catalog::open` / `load_archive_index` 全体** | **99.1% / 98.1%** | **98.4% / 97.6%** | カタログ ZIP からの索引展開と全件検証（[catalog.rs](../../src/catalog.rs#L907-L947)） |
| └ `check_index` 全体 | **61.3%** | **63.3%** | 82,265 フォント分の整合性検証（[catalog.rs](../../src/catalog.rs#L959-L1011)） |
| 　├ `Path::components` + `Components::next` + `compare_components` | **36.7%** | **40.0%** | `Index.assets: BTreeMap<PathBuf, Asset>` と `referenced_files: BTreeSet<&PathBuf>` のパス比較 |
| 　├ `serde_json::from_slice::<Index>` | **14.9%** | **11.4%** | 数十 MB 規模の `index.json` デシリアライズ |
| 　└ `asset_identity` + `font_identity` + `sha256::hex` | **14.6% + 8.7%** | **15.4% + 7.4%** | 82,265 件ごとの ID 再計算と `format!("{byte:02x}")` による 16 進変換 |
| └ `member_bytes` + `sofel_inflate::blocks::compressed` | **30.9% (25.2%)** | **26.8% (21.2%)** | `index.json` / `upstream.json` の ZIP 解凍（[catalog.rs](../../src/catalog.rs#L908-L945)） |

#### 2. `search --source system --refresh-system-index`（1,267 サンプル）

| 処理段階 / 関数 | サンプル数 | 比率 | 主な要因（コード箇所） |
| --- | ---: | ---: | --- |
| **`Sha256::update_with::compress_blocks`** | **1,107** | **87.4%** | 263 ファイル（計 1.77 GiB）を単一スレッドで直列にハッシュ化（[system.rs](../../src/system.rs#L178-L239)、[sha256.rs](../../src/sha256.rs#L150-L165)） |
| OS ファイル読み込み・メタデータ (`read`, `__getattrlist`, `__open`, `stat`) | 131 | 10.3% | `std::fs::read` による全ファイル一括ヒープ読み込み |
| その他（索引構築、`sofel_read` 等） | 29 | 2.3% | 埋め込みライセンス正規化、`BTreeMap` 挿入等 |

1.77 GiB の入力に対し、CPU 時間が約 5.2 秒（実効約 340 MiB/s）かかっており、単体ベンチマーク（256 MiB / 129.6 ms ≒ 1.98 GiB/s、[2026-12-14 調査](2026-12-14-ktav-native-sha256.md)）と比べ約 5.8 分の 1 のスループットに留まっている。各ファイルごとに `std::fs::read` で全量バッファを確保して直列実行している点、および `compress_blocks` 内で `Backend::detect()` を都度呼び出している点が影響している。

## 高速化案と期待効果

| 優先度 | 対象箇所 | 改善案 | 期待される効果 |
| --- | --- | --- | --- |
| **P0** | `Catalog::check_index`（[catalog.rs](../../src/catalog.rs)） | `Index.assets` と `referenced_files` のキー型を `PathBuf` から `String` / `&str`（または `HashMap` / `HashSet`）へ変更し、`sha256::hex`（[sha256.rs](../../src/sha256.rs#L109-L111)）を `format!` から 64 バイト固定配列ルックアップへ置換する。 | `check_index` の約 40% を占める `PathBuf::cmp` と `sha256::hex` のアロケーションを解消し、`Catalog::open` 単独でも **50% 以上の短縮**が見込める。 |
| **P0** | `Catalog::open`（[catalog.rs](../../src/catalog.rs)） | `current.zip` のファイル指紋（サイズ・mtime 等、または `index.json` の CRC32）に紐づく「検証済み索引キャッシュ」を保存し、一致時は `sofel_inflate` と `check_index` を省略する（`SearchIndex` と同様に管理）。 | カタログが更新されない通常コマンド実行時の `Catalog::open`（14〜22 秒）を **数十ミリ秒級（数百倍高速化）** へ削減できる。 |
| **P1** | `execute_font` / `Library::font`（[ktav.rs](../../src/bin/ktav.rs#L933-L937)、[library.rs](../../src/library.rs#L369-L384)） | `system-` / `import-` / `local-` 以外の文字列でも、既存ファイルパスが存在する場合や明らかにファイルパス形式の場合はカタログを開く前に案内または切り分けを行う（あるいは `--file` なしでも実在ファイルパスならファイル検査を優先する設計を ADR で検討）。 | 位置引数で実ファイルを渡した `font inspect` / `font validate`（14.5 秒 → **19 ms**）の不要な待機を解消できる。 |
| **P1** | `system::visit_selected` / `Sha256`（[system.rs](../../src/system.rs)、[sha256.rs](../../src/sha256.rs)） | 263 ファイルの SHA-256 計算と検査を `std::thread::scope` で並列化し、`std::fs::read` の全量確保を固定バッファ（64〜256 KiB）のストリーミング `Sha256::update` に置き換える（`Backend` は `Sha256::new` 時に 1 回だけ判定）。 | M1 Max（Performance 8 コア）でシステムフォント読み直し（5.9 秒）を **1 秒前後**まで短縮できる見込み。 |

## 限界

- 本計測はすべて単一実機（Apple M1 Max、macOS 27.0）での観測値であり、Linux 環境および改修後の実測比較は未実施である。
- `Catalog::open` の各測定は 27 GiB（82,265 フォント）の公開カタログ `current.zip` が存在する環境での値であり、小規模カタログでは比率が異なる。
- `SearchIndex::open` が今回 `None` を返した具体的要因（`current.zip` と `search-index.v1` の生成時刻差による指紋不一致など）の切り分けは範囲外とした。

## 参考文献

- `[P1]` `src/catalog.rs`（`Catalog::open`、`load_archive_index`、`check_index`、コミット `bb199f3`）
- `[P2]` `src/catalog/search_index.rs`（`SearchIndex::open`、コミット `bb199f3`）
- `[P3]` `src/library.rs`（`visit_search_for`、`probe_target_with_path`、`font`、コミット `bb199f3`）
- `[P4]` `src/bin/ktav.rs`（`execute_font`、コミット `bb199f3`）
- `[P5]` `src/sha256.rs`、`src/sha256/aarch64.rs`、`src/system.rs`（コミット `bb199f3`）
- `[P6]` 既存調査: [2026-12-14-ktav-native-sha256.md](2026-12-14-ktav-native-sha256.md)、[2026-12-14-ktav-performance-analysis.md](2026-12-14-ktav-performance-analysis.md)
- `[P7]` 本調査時の `xcrun xctrace`（Instruments `27.3 / 27C47`）による Time Profiler XML 出力（`ktav-refresh-profile.xml` 1,267 サンプル、`ktav-inspect-profile.xml` 6,441 サンプル、`ktav-cat-search-profile.xml` 4,186 サンプル。採取後に一時ファイルを削除）
