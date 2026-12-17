# ADR 0073: カタログ指紋から `ctime` を除外し検索インデックスを自動再生成する

Status: accepted-pending

## 文脈

27 GiB（82,265 フォント）の公開カタログ `current.zip` が存在する環境では、検索用の `search-index.v1`（61 MiB）と検証済み索引キャッシュの `verified-index.v1` によって通常検索と `Catalog::open` を高速化している。[今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)（基準コミット `0c60971`）において、ファイル内容と `mtime` が不変であるにもかかわらず `search-index.v1` と `verified-index.v1` の双方が失効し、毎回 `Catalog::open` へフォールバックしている事象が確認された。

この失効の原因は、カタログの一致判定に用いる `Fingerprint` が `ctime`（`changed`）を比較条件に含めていることにある。さらに、`Library::visit_search_for` で `SearchIndex::open` が `None` を返して `Catalog::open` へフォールバックした際に `search-index.v1` を再生成する経路が存在しないため、一度失効すると以降の検索も毎回 `Catalog::open`（321.4〜685.8 ms）を通り続ける。

## 調査した事項

`Fingerprint`（`src/catalog/search_index.rs` L17-L35）は `device`、`inode`、`size`、`modified`（`mtime`, `mtime_nsec`）、および `changed`（`ctime`, `ctime_nsec`）を保持し、`PartialEq` によって全フィールド一致を要求している。調査環境の `current.zip` と `search-index.v1` ヘッダの照合結果は次のとおりである。

| 項目 | `current.zip` の実 `stat` 値 | `search-index.v1` 記録値 | 一致 |
| --- | --- | --- | --- |
| `device` / `inode` | `16777232` / `546495732` | `16777232` / `546495732` | 一致 |
| `size` | `29,404,383,690` | `29,404,383,690` | 一致 |
| `modified` (`mtime`) | `1796649823` s, `685607319` ns | `1796649823` s, `685607319` ns | 一致 |
| `changed` (`ctime`) | `1797097521` s, `416264140` ns | `1796650488` s, `524360671` ns | **不一致** |

バックアップ、拡張属性の付与、権限変更などのメタデータ操作では、ファイル本体と `mtime` を変えずに `ctime` のみが更新される。そのため、`ctime` を比較対象に含めると不要なキャッシュ失効が起きる。一方、`device`、`inode`、`size`、`modified` の 4 項目はファイル置換や内容更新を検知できる。

また、[ADR 0028](0028-index-active-catalog-search.md) は `ktav catalog index` と `catalog update` による検索インデックス生成を定め、切り替え前のカタログや書き込み途中のインデックスを使わないこと、および作成失敗時も検索を失敗させずに ZIP から検索することを規定している。`Library::visit_search_for`（`src/library.rs` L247-L272）は `SearchIndex::open` が `None` のときに `Catalog::open` へフォールバックするが、この経路での `search-index.v1` 再生成は未実装である。

## 実装すること

### `Fingerprint` からの `ctime` 除外と互換デシリアライズ

`Fingerprint`（`src/catalog/search_index.rs`）から `changed` フィールドを削除し、`device`・`inode`・`size`・`modified` の 4 項目のみで生成および比較を行う。`verified-index.v1`（`src/catalog/verified_index.rs`）も `Fingerprint` を共有しているため、同時に `ctime` 変化による失効から解放される。

既存の `search-index.v1` および `verified-index.v1` には `changed` フィールドを含む JSON が保存されているため、`Fingerprint` には `#[serde(deny_unknown_fields)]` を付けない。これにより、旧形式の `changed` を含む JSON も未知フィールドを読み飛ばしてエラーなくデシリアライズでき、`device`・`inode`・`size`・`modified` が一致する既存キャッシュをそのまま再利用できる。

### フォールバック時の `search-index.v1` 自動再生成

`Library::visit_search_for`（`src/library.rs`）で `purpose == FontPurpose::Project && !license_text` の条件を満たし、`SearchIndex::open` が `None` を返して `Catalog::open` へフォールバックしたとき、`current.zip` が存在して `state_dir` が書込可能であれば `search-index.v1` を原子的に再生成する。書き込みは [ADR 0028](0028-index-active-catalog-search.md) と同様に `NamedTempFile`・`sync_all`・`persist` による原子的切り替えで行う。

再生成は `Catalog::open` で開いた有効なカタログ（`current.fonts()`）を用いて実行し、読み取り専用ディレクトリなどの I/O エラーで失敗しても検索処理自体はエラーにせず続行する。これにより、[ADR 0028](0028-index-active-catalog-search.md) の「書き込み途中のインデックスは使わない」「作成失敗時も検索を失敗させない」という不変条件と完全に整合する。

## 実装しないこと

`search-index.v1` と `verified-index.v1` の JSON 形式からバイナリ形式への変更は行わない（別 ADR で扱う）。また、システムフォント索引（`src/system.rs`）の `Stamp` 判定変更や、バックグラウンドスレッドでの非同期再生成も導入しない。

## 型とデータ構造

`Fingerprint` の定義を次のように変更する。

```rust
// src/catalog/search_index.rs
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub(super) struct Fingerprint {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}
```

## 不変条件

- I1: `Fingerprint` は `device`・`inode`・`size`・`modified`（秒・ナノ秒）が同一であれば `ctime`（`changed`）が異なっていても等価と判定し、この 4 項目のいずれかが異なれば非等価と判定する。
- I2: 旧形式の `changed` フィールドを含む `search-index.v1` および `verified-index.v1` は、`device`・`inode`・`size`・`modified` が一致する限りエラーなくデシリアライズされ有効と判定される。
- I3: `Library::visit_search_for` で `SearchIndex::open` が `None` を返して `Catalog::open` へフォールバックしたとき、`state_dir` が書込可能かつ `current.zip` が存在すれば `search-index.v1` が原子的に再生成されて次回検索で `SearchIndex::open` が成功し、書込不能な場合は検索結果に影響を与えずに完了する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `device`・`inode`・`size`・`modified` が同一で `ctime` のみ異なるメタデータ | `Fingerprint` が等価と判定される | I1 |
| `size` または `modified` が 1 単位でも異なるメタデータ | `Fingerprint` が非等価と判定される | I1 |
| `changed` フィールドを含む旧形式の `search-index.v1` / `verified-index.v1` | `device` 等 4 項目一致時に有効なキャッシュとして読み込まれる | I2 |
| `search-index.v1` 欠損状態での `visit_search_for`（書込可 / 読取専用 `state_dir`） | 書込可では再生成され次回 `SearchIndex` がヒットし、読取専用では失敗せず検索を完了する | I3 |

## 受けいれ条件

- A1: 27 GiB カタログ環境で `ctime` のみが異なる状態から `search --source catalog` を実行して `SearchIndex` がヒットすること、および `search-index.v1` 欠損時のフォールバック後に自動再生成され 2 回目以降が `SearchIndex` 経由になることを実測で確認する。
- A2: `I1`〜`I3` を検証する単体・結合テストがすべて通過する。

## テスト設計

`adr0073_i1_fingerprint_ignores_ctime` は、同一ファイルに対して拡張属性や権限変更などで `ctime` のみを更新した場合に `Fingerprint` が一致し、`size` や `modified` の変更で不一致となることを確かめる。`adr0073_i2_legacy_fingerprint_json_deserializes` は、`changed` フィールドを含む旧形式の `search-index.v1` と `verified-index.v1` ヘッダがデシリアライズでき、4 項目一致時にヒットすることを確かめる。`adr0073_i3_visit_search_for_rebuilds_missing_search_index` は、`search-index.v1` を削除した状態で `visit_search_for` を実行すると `search-index.v1` が再生成されること、および読み取り専用 `state_dir` でも検索が成功することを確かめる。

## トレードオフ

`ctime` を比較から外すことで、権限や拡張属性のみが変化する環境での不要なキャッシュ失効と再検証スパイクを防げる。一方で、`mtime` を意図的に元の時刻へ戻した上で同一サイズ・同一 inode のまま内容を書き換えるような特殊な操作に対しては、`ctime` による検知ができなくなる。ただし、通常のカタログ更新は一時ファイルからの原子的置換（新しい `inode` の割り当て）で行うため、実運用上の安全性は保たれる。

## 参考文献

- [ktav の今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)
- [ADR 0028: 使用中のカタログに検索用インデックスを作る](0028-index-active-catalog-search.md)
- [ADR 0070: カタログ索引のキャッシュと `PathBuf` 比較の解消](0070-cache-catalog-index-and-avoid-pathbuf-compare.md)
- `src/catalog/search_index.rs`、`src/catalog/verified_index.rs`、`src/library.rs`
