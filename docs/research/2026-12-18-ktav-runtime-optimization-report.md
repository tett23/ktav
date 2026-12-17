# ktav 実行時最適化の前後計測レポート（2026-12-18）

## 概要

[ADR 0070](../adr/0070-cache-catalog-index-and-avoid-pathbuf-compare.md)、[ADR 0071](../adr/0071-avoid-catalog-load-for-file-paths-in-font-cli.md)、および [ADR 0072](../adr/0072-parallelize-system-font-refresh-and-stream-sha256.md) を適用した `main`（コミット `bab731e`）について、[プロファイリング調査（2026-12-17）](2026-12-17-ktav-runtime-profiling.md)と同条件で再計測と Time Profiler 解析を行った。実測の結果、27 GiB の公開カタログ環境における `--range 0..50` カタログ検索は **22,055.7 ms → 321.4 ms（約 68.6 倍高速化、キャッシュミス時でも 4,339.4 ms で約 5.1 倍）**、実ファイルパスを位置引数に渡した `font inspect` は **14,466.8 ms → 10.3 ms（約 1,404 倍高速化）**、システムフォント 689 件（1.77 GiB）の読み直しは **5,944.0 ms → 775.7 ms（約 7.7 倍高速化）** を達成した。

## 測定経路

```mermaid
flowchart LR
  Base["ベースライン bb199f3 (2026-12-17)"] --> Bench["同条件 CLI ベンチマーク (中央値比較)"]
  Opt["最適化後 main bab731e (ADR 0070-0072)"] --> Bench
  Opt --> Trace["xctrace Time Profiler (最適化後 catalog search)"]
  Bench --> Report["前後比較表と残余ボトルネック分析"]
  Trace --> Report
```

## 環境と方法

計測環境は [2026-12-17 調査](2026-12-17-ktav-runtime-profiling.md) と同一の Apple M1 Max（10 コア: Performance 8 / Efficiency 2、メモリ 64 GiB、macOS 27.0 / `26A428`）、Rust `1.100.1`、`[profile.profiling]` でビルドした `./target/profiling/ktav`（`bab731e`）である。各ワークロードはウォームアップ 1 回後に 3〜5 回連続実行し、中央値をベースライン（`bb199f3`）と比較した。カタログ系の計測には 27 GiB の `current.zip`（82,265 フォント）を保持する既定 `state-dir` を使用し、システムフォント系の計測には一時 `HOME` と一時 `state-dir`（689 件 / 263 ファイル / 1.77 GiB）を使用した。

## 結果

### 主要ワークロードの前後比較

| ワークロード | 変更前（`bb199f3`） | 変更後（`bab731e`） | 試行数（後） | 各試行（ms） | 短縮率 / 倍率 |
| --- | ---: | ---: | ---: | --- | ---: |
| `search --source system --refresh-system-index` | 5,944.0 ms | **775.7 ms** | 5 | 937.5, 775.7, 738.2, 801.6, 722.5 | **-86.9%（7.7 倍）** |
| `search --source system`（索引再利用） | 80.6 ms | **58.2 ms** | 5 | 54.5, 58.2, 61.0, 54.7, 59.2 | **-27.8%（1.4 倍）** |
| `search --source catalog --range 0..50`（キャッシュミス） | 22,055.7 ms | **4,339.4 ms** | 1 | 4339.4 | **-80.3%（5.1 倍）** |
| `search --source catalog --range 0..50`（キャッシュヒット） | 22,055.7 ms | **321.4 ms** | 5 | 373.2, 299.5, 301.2, 321.4, 365.5 | **-98.5%（68.6 倍）** |
| `search --source catalog --range 0..50 Noto`（ヒット） | 43,088.8 ms | **518.9 ms** | 5 | 627.3, 573.7, 518.9, 432.5, 453.8 | **-98.8%（83.0 倍）** |
| `search --source catalog`（全 82,265 件、ヒット） | 35,542.3 ms | **685.8 ms** | 3 | 729.2, 685.8, 683.2 | **-98.1%（51.8 倍）** |
| `font inspect`（位置引数: `Hiragino Sans GB.ttc`） | 14,466.8 ms | **10.3 ms** | 5 | 14.8, 7.8, 9.6, 10.6, 10.3 | **-99.9%（1,404 倍）** |
| `font inspect --file`（`Hiragino Sans GB.ttc`） | 19.2 ms（空 state） | **19.9 ms** | 5 | 19.9, 23.2, 21.3, 18.9, 19.1 | カタログ有無に非依存 |
| `font validate`（位置引数: `Hiragino Sans GB.ttc`） | 20,328.8 ms | **10.7 ms** | 5 | 10.8, 8.9, 10.7, 10.3, 11.4 | **-99.9%（1,900 倍）** |

### 最適化後の Time Profiler 分布（`search --source catalog --range 0..50`）

`verified-index.v1` キャッシュが有効な状態で `search --source catalog --range 0..50` を `xctrace` で計測したところ、総 CPU サンプル数は変更前の **4,186 サンプル**から **287 サンプル（-93.1%）** へ減少した。

| 関数・処理（Self / Leaf） | サンプル数 | 比率 | 役割 |
| --- | ---: | ---: | --- |
| `ktav_fonts::sha256::digest` | 59 | 20.6% | `verified-index.v1` ペイロードの SHA-256 整合性検査 |
| `serde_json::read::SliceRead::skip_to_escape` / `parse_str` | 41 | 14.3% | キャッシュ済み `Index` JSON の文字列スキャン |
| `core::str::converts::from_utf8` | 28 | 9.8% | UTF-8 検証 |
| `xzm_free_tc` / `xzm_malloc_tc` 等（アロケータ） | 46 | 16.0% | 82,265 件分の `String`・`FontInfo` 確保と解放 |
| `BTreeMap<String, Asset>::insert` | 10 | 3.5% | `Index.assets` マップの再構築 |

変更前に支配的だった `PathBuf` のコンポーネント比較（40.0%）および `sofel_inflate` による ZIP 解凍（21.2%）は完全に解消された。キャッシュミス時（`4,339.4 ms`）も、`PathBuf` 比較と `sha256::hex` の最適化によって従来の `22,055.7 ms` から約 5 分の 1 へ短縮している。

## 残余ボトルネックと今後の余地

今回の 3 本の ADR により主要ボトルネックは解消したが、さらに高速化が必要になった場合の次の改善余地も観測された。`verified-index.v1` ヒット時の `321.4 ms` は、61 MiB 規模の JSON を毎回 `serde_json` で `Index` 全体へデシリアライズしている点（および 82,265 件のヒープ確保）に起因する。検索用途（`visit_search_for`）では、既存の `SearchIndex`（`search-index.v1`）と `current.zip` の指紋一致を保つことで、`Catalog::open` 自体を呼ばずに済む範囲を広げられる。

## 限界

- 計測は単一実機（Apple M1 Max、macOS 27.0）での観測値であり、Linux 環境での `search --refresh-system-index` や異なるカタログ規模での短縮倍率は環境依存である。
- `catalog search --range 0..50` のキャッシュミス時は 1 試行のみの計測である。

## 参考文献

- `[P1]` [プロファイリング調査（2026-12-17）](2026-12-17-ktav-runtime-profiling.md)（ベースライン `bb199f3` の計測値）
- `[P2]` [ADR 0070: カタログ索引のキャッシュと `PathBuf` 比較の解消](../adr/0070-cache-catalog-index-and-avoid-pathbuf-compare.md)
- `[P3]` [ADR 0071: `ktav font` サブコマンドで実ファイルパスが渡された際の不要なカタログ読み込みの回避](../adr/0071-avoid-catalog-load-for-file-paths-in-font-cli.md)
- `[P4]` [ADR 0072: システムフォント索引更新の並列化と SHA-256 のストリーミング計算](../adr/0072-parallelize-system-font-refresh-and-stream-sha256.md)
- `[P5]` 本計測の `xcrun xctrace`（Instruments `27.3 / 27C47`）Time Profiler XML 出力（`ktav-after-cat.xml` 287 サンプル、集計後に一時ファイルを削除）
