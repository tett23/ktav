# ADR 0074: カタログキャッシュのコンパクトなバイナリ形式への移行

Status: accepted-pending {"depends":["docs/adr/0073-exclude-ctime-from-catalog-fingerprint-and-rebuild-search-index.md"]}

## 文脈

[ADR 0073](0073-exclude-ctime-from-catalog-fingerprint-and-rebuild-search-index.md) により `ctime` 変化によるキャッシュ失効は解消されるが、キャッシュヒット時であっても JSON デシリアライズと大量のヒープ確保が依然としてボトルネックとして残る。[今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)（基準コミット `0c60971`）では、`search-index.v1` の先頭ヘッダが 5.5 MB（82,265 行）の JSON であり、`verified-index.v1` ヒット時も 61 MiB JSON のパースと構築が CPU 時間の約 40% 超を占めていることが判明している。

キャッシュヒット時の応答時間を数十ミリ秒級へ短縮するためには、`verified-index` と `search-index` の内部直列化を JSON からコンパクトなバイナリ形式へ移行し、`serde_json` スキャンと過剰な文字列・木構造構築コストを削減する必要がある。

## 調査した事項

[プロファイリング調査（2026-12-18）](../research/2026-12-18-ktav-runtime-optimization-report.md)の `verified-index.v1` ヒット時（287 サンプル）では、SHA-256 整合性検査（20.6%）に加えて `serde_json` スキャン（14.3%）・UTF-8 検証（9.8%）・アロケータ（16.0%）・`BTreeMap<String, Asset>` 挿入（3.5%）が合計 40% 超を占めていた。`verified-index.v1`（`src/catalog/verified_index.rs`）は `VerifiedIndexHeader` と `Index`（`src/catalog.rs`）の双方を `serde_json` で読み書きしており、`search-index.v1`（`src/catalog/search_index.rs`）も `Header`（82,265 件の `Row`）と各行の `FontInfo` をすべて `serde_json` で読み書きしている。

これらのキャッシュファイルは `state_dir/catalog/` 配下の内部キャッシュ専用であり、外部ツールとの交換形式ではない。また、[ADR 0039](0039-reimplement-small-dependencies.md) は小さな依存のために外部クレートを増やさない方針を定めているため、標準ライブラリ（`std`）のみを用いたリトルエンディアン固定長整数および長さプレフィックス付きレコードで十分に実装できる。

## 実装すること

### バイナリキャッシュ形式（`verified-index.v2` と `search-index.v2`）

`verified-index` と `search-index` の内部直列化を JSON から `std` のみの長さプレフィックス付きバイナリ形式へ移行し、ファイル名・バージョンを `verified-index.v2`（`FORMAT_VERSION = 2`）および `search-index.v2` へ更新する。外部クレートは追加せず、`std` の `u8` / `u32` / `u64` / `i64`（リトルエンディアン）とバイトスライス操作のみでエンコード・デコードを行う（[ADR 0039](0039-reimplement-small-dependencies.md) 準拠）。

`verified-index.v2` は、固定長ヘッダ（マジックバイト `KTAVVIDX`、`format_version = 2`、`Fingerprint`、`payload_sha256`、`payload_len`）に続けて、`Index`（`schema`、`version`、`fonts`、`assets`、`upstream_sha256`）をバイナリレコードとして格納する。`assets` 数は先頭に記録するため、デコード時にキー順や要素数を把握した上で処理でき、エスケープ解除や JSON 字句解析を省ける。

`search-index.v2` は、先頭にマジックバイトとバージョン、`Fingerprint`、行数を記録し、各 `Row`（`name` のバイト長と UTF-8 バイト列、`offset`、`length`）を連続配置する。データ領域の各行（`FontInfo`）も同じく長さプレフィックス付きバイナリレコードとして格納し、`SearchIndex::visit` 時の単一行デコードから `serde_json` を排除する。

### 安全性とフォールバック

デコード時はすべての長さプレフィックスに対して残余バイト数と上限（`MAX_HEADER_BYTES`、`MAX_PAYLOAD_BYTES`、`MAX_ROW_BYTES` 等）を検査し、文字列フィールドは `std::str::from_utf8` で検証する。`v1` 形式の残存ファイル、マジックバイトやバージョン不一致、切り詰め、不正 UTF-8、または `payload_sha256` 不一致を検出した場合は、パニックせず `None` またはエラーを返して無視し、通常の `Catalog::open` と再構築経路へ安全にフォールバックする。

書き込みは引き続き `NamedTempFile`・`sync_all`・`persist` による原子的置換で行い、書き込み失敗時も検索やカタログ利用を妨げない。

## 実装しないこと

外部との交換形式であるカタログ ZIP 内の `index.json` および `upstream.json` の JSON スキーマは変更しない。また、`bincode` などの外部シリアライズクレートの追加や、`v1` 形式への読み取りフォールバック互換の維持も行わない（`v1` ファイルは無視して `v2` を再生成する）。

## 型とデータ構造

`verified-index.v2` と `search-index.v2` で扱う基本エンコーディング規約と主なレコード構造は次のとおりである。

- 整数: すべてリトルエンディアン（`u32`、`u64`、`i64`）で表現する。
- 文字列・パス: 長さ `u32`（バイト数）＋ UTF-8 バイト列。`Option<T>` は 1 バイトタグ（`0 = None`、`1 = Some`＋本体）で表す。
- 列挙型（`Origin`、`DocumentRole`、`LicenseKind`）: 1 バイトタグ（`0..` の固定対応）で表す。
- `Fingerprint`: `device: u64`、`inode: u64`、`size: u64`、`modified_sec: i64`、`modified_nsec: i64` の 40 バイト固定長。
- `verified-index.v2` ヘッダ: `magic: [u8; 8]`（`b"KTAVVIDX"`）、`format_version: u32`（`2`）、`catalog: Fingerprint`、`payload_sha256: [u8; 32]`、`payload_len: u64` の 92 バイト固定長。
- `search-index.v2` ヘッダ: `magic: [u8; 8]`（`b"KTAVSIDX"`）、`format_version: u32`（`2`）、`catalog: Fingerprint`、`row_count: u64`、続いて `row_count` 件の `(name_len: u32, name_bytes, offset: u64, length: u32)`。

## 不変条件

- I1: 任意の有効な `Index` と `Fingerprint` に対して、`verified-index.v2` の書き出しと読み込みの往復は元の `Index` と完全に等価な値を復元する。
- I2: 任意の有効な `FontInfo` 列と `Fingerprint` に対して、`search-index.v2` の書き出し、読み込み、および `visit`（クエリ・範囲指定）は、元の `Catalog` から直接検索した場合と同一の結果と順序を返す。
- I3: 旧版（`v1`）、バージョンやマジックバイトの不一致、ヘッダやペイロードの切り詰め、長さ上限超過、不正 UTF-8 バイト列、および SHA-256 不一致のいずれにおいても、パニックせず `None` またはエラーを返して安全にフォールバックする。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空の `fonts` / `assets` および `upstream_sha256` が `None` / `Some` の `Index` | 往復後に全フィールドが一致する | I1 |
| 複数フォント（任意文字列・`LicenseDocument` 含む）に対する `search-index.v2` 検索と範囲指定 | `Catalog` 直接検索と同一の `FontInfo` と順序を返す | I2 |
| 1 バイト欠損・長さフィールド改ざん・不正 UTF-8・SHA-256 不一致を含むキャッシュファイル | パニックせず拒否され、再構築または全件検証へフォールバックする | I3 |

## 受けいれ条件

- A1: 27 GiB カタログ環境で `verified-index.v2` ヒット時および `search-index.v2` ヒット時の実行時間を計測し、`v1` JSON 形式比で有意に短縮されることを実測で確認する。
- A2: `I1`〜`I3` を検証する単体・結合テストがすべて通過する。

## テスト設計

`adr0074_i1_verified_index_binary_roundtrip` は、`Option` フィールドの有無や複数アセットを含む `Index` を `verified-index.v2` へ書き出して読み込み、元の `Index` と一致することを確かめる。`adr0074_i2_search_index_binary_matches_catalog` は、`search-index.v2` の作成・再オープン・クエリおよび範囲指定 `visit` の結果が `Catalog` からの直接検索と一致することを確かめる。`adr0074_i3_corrupt_or_legacy_binary_cache_falls_back` は、旧版 `v1` ファイル、不正マジック、バージョン不一致、切り詰め、長さ上限超過、不正 UTF-8、SHA-256 不一致の各境界入力でパニックせずフォールバックすることを確かめる。

## トレードオフ

自前のバイナリエンコーディングを持つことで `serde_json` パースと UTF-8・エスケープ処理の負荷を大きく削減でき、外部クレート依存も増えない。一方で、キャッシュ構造体のフィールドを追加・変更するたびに `FORMAT_VERSION` の更新とエンコード・デコード処理の同期が必要になる。内部キャッシュ専用であるため、バージョン不一致時は単に旧キャッシュを無視して再生成する運用で管理コストを抑えられる。

## 参考文献

- [ktav の今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)
- [ktav 実行時最適化の前後計測レポート（2026-12-18）](../research/2026-12-18-ktav-runtime-optimization-report.md)
- [ADR 0039: 小さな依存を自前実装で置き換える](0039-reimplement-small-dependencies.md)
- [ADR 0070: カタログ索引のキャッシュと `PathBuf` 比較の解消](0070-cache-catalog-index-and-avoid-pathbuf-compare.md)
- [ADR 0073: カタログ指紋から `ctime` を除外し検索インデックスを自動再生成する](0073-exclude-ctime-from-catalog-fingerprint-and-rebuild-search-index.md)
- `src/catalog/verified_index.rs`、`src/catalog/search_index.rs`、`src/catalog.rs`、`src/model.rs`
