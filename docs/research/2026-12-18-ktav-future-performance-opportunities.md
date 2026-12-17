# ktav の今後の高速化余地の調査（2026-12-18）

## 概要

[ADR 0070〜0072 適用後の計測](2026-12-18-ktav-runtime-optimization-report.md)（`main` コミット `0c60971`）を踏まえ、残余ボトルネックと未計測コマンドにおける今後の高速化余地を調査した。実測とプロファイルの結果、次の 3 点が判明した。第一に、27 GiB の公開カタログ環境では `current.zip` の `ctime`（`changed`）のみが変化したことで `Fingerprint` が不一致となり、`search-index.v1`（61 MiB）が無効化されて毎回 `Catalog::open` へフォールバックしていた。第二に、`search-index.v1` 自体も先頭に 5.5 MB の JSON ヘッダ（82,265 行）を持ち、`verified-index.v1` ヒット時も 61 MiB JSON のデシリアライズとヒープ確保が CPU 時間の約 40% 超を占めている。第三に、システムフォント読み直し（775.7 ms）では `compress_blocks`（64.3%）と `read`（20.8%）に続き `_platform_memmove`（10.1%）が残っており、一方 `font shape` / `font render` は巨大フォントでも 20〜53 ms で十分に高速であった。

## 範囲と方法

基準コミットは `0c60971`（`target/profiling/ktav`、Apple M1 Max / macOS 27.0 / Rust `1.100.1`）とした。調査は以下の 3 経路で行った。

1. `~/Library/Application Support/ktav/catalog/` にある `current.zip`（27 GiB）の `stat` 情報と `search-index.v1` のヘッダ（先頭 8 バイトの長さ＋JSON）を直接照合し、`SearchIndex::open`（[search_index.rs](../../src/catalog/search_index.rs#L17-L81)）が `None` を返す原因を特定した。
2. 最適化後の `search --source system --refresh-system-index`（1.77 GiB / 689 件）を `xcrun xctrace`（Time Profiler）で採取し、1,884 サンプルの内訳を集計した。
3. 未計測であった `font shape` と `font render` を、`Hiragino Sans GB.ttc`（22 MiB）と `Apple Color Emoji.ttc`（183 MiB）に対してウォームアップ 1 回＋ 5 試行計測した。

## 詳細

### 1. `ctime` 変化による `SearchIndex` と `verified-index.v1` の失効

| 項目 | `current.zip` の実 `stat` 値 | `search-index.v1` 記録値 | 一致 |
| --- | --- | --- | --- |
| `device` / `inode` | `16777232` / `546495732` | `16777232` / `546495732` | 一致 |
| `size` | `29,404,383,690` | `29,404,383,690` | 一致 |
| `modified` (`mtime`) | `1796649823` s, `685607319` ns | `1796649823` s, `685607319` ns | 一致 |
| `changed` (`ctime`) | `1797097521` s, `416264140` ns | `1796650488` s, `524360671` ns | **不一致** |

`Fingerprint`（[search_index.rs](../../src/catalog/search_index.rs#L17-L35)）は `ctime`（`changed`）を比較条件に含めているため、バックアップや拡張属性・権限操作などで `ctime` のみが更新されると、ファイル内容と `mtime` が不変でも `SearchIndex::open` と `verified-index.v1` の双方が失効する。また、`SearchIndex::open` が `None` を返して `Catalog::open` へフォールバックした後も、`search-index.v1` を再生成する経路がないため、以降の検索も毎回 `Catalog::open`（321.4〜685.8 ms）を通り続ける。

### 2. 索引ファイルの JSON デシリアライズとヒープ確保コスト

`search-index.v1` の先頭ヘッダ長は **5,499,010 バイト（約 5.5 MB）** であり、82,265 件の `{name, offset, length}` を JSON として格納している。また、`verified-index.v1` ヒット時の Time Profiler（287 サンプル、[2026-12-18 計測報告](2026-12-18-ktav-runtime-optimization-report.md)）でも、SHA-256 整合性検査（20.6%）に加えて `serde_json` スキャン（14.3%）・UTF-8 検証（9.8%）・アロケータ（16.0%）・`BTreeMap<String, Asset>` 挿入（3.5%）が合計 40% 超を占めていた。バイナリ直列化（長さプレフィックス付きレコードまたはオンデマンド検索可能な構造）へ移行すれば、毎回 82,265 件分のヒープ確保を行わずに済む余地がある。

### 3. `system refresh` の残余プロファイル（1,884 サンプル）と `font shape` / `render`

| ワークロード / 関数 | 計測値 / サンプル数 | 比率 / 備考 |
| --- | ---: | --- |
| `system refresh` 内 `sha256::compress_blocks` | 1,212 サンプル | 64.3%（並列 SHA-256 計算本体） |
| `system refresh` 内 `read` | 392 サンプル | 20.8%（カーネルからのファイル読み出し） |
| `system refresh` 内 `_platform_memmove` | 191 サンプル | 10.1%（128 KiB チャンクから `Vec` へのコピー等） |
| `font shape`（`Hiragino Sans GB.ttc`） | 中央値 **20.7 ms** | 5 試行: 28.4, 17.0, 16.9, 21.7, 20.7 ms |
| `font render`（`Hiragino Sans GB.ttc`, 64 ppem） | 中央値 **23.1 ms** | 5 試行: 18.5, 23.1, 26.7, 25.1, 17.3 ms |
| `font shape`（`Apple Color Emoji.ttc`） | 中央値 **53.2 ms** | 5 試行: 49.4, 56.8, 53.2, 53.7, 48.4 ms |
| `font render`（`Apple Color Emoji.ttc`, 64 ppem, `--color`） | 中央値 **50.5 ms** | 5 試行: 45.6, 58.4, 50.2, 60.7, 50.5 ms |

`font shape` と `font render` は 183 MiB のカラー絵文字フォントでも約 50 ms で完了しており、現時点での最適化優先度は低い。`system refresh` の `_platform_memmove`（10.1%）は、`read_open_font_file` で固定バッファから `Vec::extend_from_slice` しているコピーを `Vec` の直接 `read`（または `mmap`）へ変えることで削減できる余地がある。

## 今後の改善候補（優先度順）

| 優先度 | 対象 | 改善案 | 期待効果と妥当性 |
| --- | --- | --- | --- |
| **1（高）** | `Fingerprint` と `SearchIndex` 再構築（[search_index.rs](../../src/catalog/search_index.rs)） | `Fingerprint` の比較から `changed`（`ctime`）を外す（`device`・`inode`・`size`・`modified` のみ、または内容確認との併用）。加えて、`SearchIndex::open` ミス時に `Catalog::open` へフォールバックした際は `search-index.v1` をバックグラウンドまたは同処理内で再生成する。 | `ctime` 変化による 4.3 秒スパイクを防ぎ、通常検索を `Catalog::open` 経由（321〜685 ms）から `SearchIndex` 経由へ戻せる。 |
| **2（中）** | `verified-index.v1` / `search-index.v1` 形式（[verified_index.rs](../../src/catalog/verified_index.rs)、[search_index.rs](../../src/catalog/search_index.rs)） | 内部キャッシュのペイロードを JSON からコンパクトなバイナリ形式（または単一 ID 検索向けの索引オフセット構造）へ変更する。 | `serde_json` パースと 82,265 件分の `String` / `BTreeMap` 構築コスト（`321.4 ms` の約 40% 超）を削減し、数十 ms 級を狙える。 |
| **3（低）** | `system::read_open_font_file`（[system.rs](../../src/system.rs)） | 128 KiB 中間バッファからの `extend_from_slice` をやめ、事前確保した `Vec` スライスへの直接 `read`（または `mmap`）にする。 | `system refresh`（775.7 ms）の `_platform_memmove`（10.1%）を削減（短縮幅は数十 ms 程度）。 |

## 限界

- `SearchIndex` が `Fingerprint` 一致時に 5.5 MB の JSON ヘッダをパースする単独の所要時間は、今回 `ctime` 不一致のため実測していない（改善候補 1 適用後に計測可能）。
- 本調査は Apple M1 Max（macOS 27.0）の単一環境での観測に基づく。

## 参考文献

- `[P1]` [ktav 実行時最適化の前後計測レポート（2026-12-18）](2026-12-18-ktav-runtime-optimization-report.md)
- `[P2]` `src/catalog/search_index.rs`（`Fingerprint`、`Header`、`SearchIndex::open`、コミット `0c60971`）
- `[P3]` `src/catalog/verified_index.rs`、`src/system.rs`（コミット `0c60971`）
- `[P4]` 本調査の `xcrun xctrace` Time Profiler XML（`ktav-after-sys.xml` 1,884 サンプル、集計後に一時ファイルを削除）および `search-index.v1` ヘッダ実測値
