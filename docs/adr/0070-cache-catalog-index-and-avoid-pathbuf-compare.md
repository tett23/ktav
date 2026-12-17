# ADR 0070: カタログ索引のキャッシュと `PathBuf` 比較の解消

Status: accepted-pending

## 文脈

27 GiB（82,265 フォント）の公開カタログ `current.zip` が存在する環境では、カタログ検索やフォント ID 解決の実行時間のほとんどが `Catalog::open` に費やされている。[プロファイリング調査](../research/2026-12-17-ktav-runtime-profiling.md)では、`search --source catalog --range 0..50`（22.1 秒）と ID 解決を伴う `font inspect`（14.5 秒）の CPU サンプルの 97.6〜99.1% が `Catalog::open` に集中していた。

この遅延は、`current.zip` が更新されていない通常実行でも毎回 `index.json` の展開と全件検証をやり直していること、および検証処理内のキー比較と 16 進変換の計算量が大きいことから生じている。そのため、検証自体の高速化と、未更新カタログに対する検証済み索引のキャッシュを両立させる必要がある。

## 調査した事項

`Catalog::open`（`src/catalog.rs`）のボトルネックは、主に `check_index`（CPU サンプルの 61.3〜63.3%）と `member_bytes` による `sofel_inflate`（同 26.8〜30.9%）の二つに分かれる。

`check_index` 内の 36.7〜40.0% は、`Index.assets: BTreeMap<PathBuf, Asset>` と `referenced_files: BTreeSet<&PathBuf>` の比較で呼ばれる `Path::components` と `compare_components` である。`Index.assets` のキーは `SnapshotWriter::insert` で `format!("{directory}/{identity}/{basename}")` として生成され、`check_member_name` により `\`、`:`、`\0`、空要素、`.`、`..` が拒否された正規化済みの `/` 区切り相対パスである。したがって、JSON 表現上のキーも単なる文字列であり、内部のキー型を文字列にしても出力形式は変わらない。

`check_index` と `load_archive_index` 内の 22.8〜23.3% は、`asset_identity`、`font_identity`、および `sha256::hex`（`src/sha256.rs`）に費やされている。`sha256::hex` は 32 バイトの各要素に対して `format!("{byte:02x}")` を呼び出して文字列を結合しており、82,265 件分の呼び出しでヒープ確保と整形コストが蓄積している。

一方、`src/catalog/search_index.rs` には `current.zip` の `Metadata`（`dev`、`ino`、`len`、`mtime`、`mtime_nsec`、`ctime`、`ctime_nsec`）を用いた `Fingerprint` と、`NamedTempFile` による原子的なキャッシュ更新機構がすでに存在する。`Catalog::open` は `ZipArchive<File>` の構築自体では `index.json` を展開しないため、`load_index` の結果だけを `Fingerprint` に紐づけてキャッシュできる。

## 実装すること

### 文字列キーとハッシュ表への移行

`Index.assets` の型を `BTreeMap<PathBuf, Asset>` から `BTreeMap<String, Asset>` へ変更し、シリアライズ時のキー順序の決定性と JSON フォーマット互換性を維持する。`Catalog::provenance` や `Catalog::bytes` のように外部から `&Path` を受け取るメソッドは、`archive_name(path)` で正規化した `&str` により `Index.assets` を参照する。

さらに、`check_index` 内の重複排除と参照確認に用いる `ids` と `referenced_files` を `BTreeSet` から `HashSet<&str>` へ置き換え、`Path::components` を伴う比較をなくす。`load_archive_index` での `archive.file_names()` と `index.assets` の照合も `&str` キーで行う。

### `sha256::hex` の固定バッファ化

`sha256::hex`（`src/sha256.rs`）の `format!("{byte:02x}")` を廃止し、16 進文字テーブル `b"0123456789abcdef"` を参照して 64 バイトの固定長バッファへ直接書き込む実装へ置換する。これにより、1 回の呼び出しあたりのヒープ確保を最終的な `String` の 1 回のみに抑える。

### 検証済み索引キャッシュの導入

`state_dir/catalog/verified-index.v1` に、検証済み `Index` のキャッシュを保存する仕組みを導入する（非 WASI ターゲット、あるいは `SearchIndex` と同じ対象プラットフォーム）。キャッシュはヘッダと本体から成り、ヘッダにはマジックバイト、フォーマットバージョン、`current.zip` の `Fingerprint`、本体のバイト長および本体の SHA-256 ダイジェストを記録する。

`Catalog::open` は `current.zip` を開いた後、まず `verified-index.v1` を読み取り、マジックバイト・バージョン・サイズ上限・本体 SHA-256 および `current.zip` の `Fingerprint` がすべて一致した場合に限り、`load_archive_index`（`sofel_inflate` と `check_index`、メンバー一覧照合、`upstream.json` 検証）を省略してキャッシュ内の `Index` を採用する。

キャッシュが存在しない、指紋が一致しない、または破損・上限超過を検出した場合は、従来どおり `load_archive_index` を実行して `current.zip` を全件検証する。検証に成功したとき、および `install_with` で新しい `current.zip` を配置したときは、一時ファイル（`NamedTempFile`）経由で `verified-index.v1` を原子的に書き出す。キャッシュの読み書きで I/O エラーが起きた場合は、通常の検証経路へフォールバックし、カタログ利用の妨げにしない。

## 実装しないこと

`index.json` の JSON スキーマ、メンバー配置規約（`directory/identity/basename`）、および `Catalog::from_file` における無条件検証の振る舞いは変更しない。また、`serde_json::from_slice::<Index>` 自体のパーサー変更や、フォントバイナリ取得時（`Catalog::bytes`）のハッシュ検証の省略も行わない。

## 型とデータ構造

`Index.assets` と検証済み索引キャッシュのヘッダ構造を次のように定める。

```rust
// src/catalog.rs
pub(crate) struct Index {
    schema: u32,
    version: String,
    fonts: Vec<FontInfo>,
    assets: BTreeMap<String, Asset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upstream_sha256: Option<String>,
}

// 検証済み索引キャッシュのヘッダ（verified-index.v1）
struct VerifiedIndexHeader {
    magic: [u8; 8],
    format_version: u32,
    catalog: Fingerprint,
    payload_sha256: [u8; 32],
    payload_len: u64,
}
```

## 不変条件

- I1: `sha256::hex` は任意の 32 バイト配列に対して、従来の `format!("{byte:02x}")` と同一の 64 文字小文字 16 進文字列を返す。
- I2: 文字列キー化した `check_index` と `load_archive_index` は、正常なカタログ、不正なメンバー名（`\`、`:`、`\0`、`.`、`..`、空要素）、未参照ファイル、余剰または欠損メンバー、およびハッシュ不一致について、従来と同一の成否とエラー判定を返す。
- I3: 検証済み索引キャッシュが有効なとき、`Catalog::open` はキャッシュを使わずに `load_archive_index` を実行した場合と同一の `Index`（`version`、`fonts`、`assets`、`upstream_sha256`）を返す。
- I4: キャッシュの不在、指紋不一致、ヘッダや本体の破損、または書き込み不能な `state_dir` のいずれにおいても、`Catalog::open` は `current.zip` からの全件検証へフォールバックし、改ざんされた `current.zip` を受け入れない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 最小・最大バイトを含む 32 バイト配列 | 64 文字の小文字 16 進文字列が従来実装と一致する | I1 |
| 不正なメンバー名・未参照ファイル・欠損メンバーを含むカタログ | それぞれ対応する検証エラーで拒否される | I2 |
| 正常な `current.zip` に対する初回と 2 回目の `Catalog::open` | 初回でキャッシュが生成され、2 回目も同じ `Index` を返す | I3 |
| 破損したキャッシュまたは `current.zip` 差し替え後の `Catalog::open` | キャッシュを破棄し、`current.zip` から再検証する | I4 |

## 受けいれ条件

- A1: 27 GiB カタログ環境で `Catalog::open` を計測し、キャッシュ無効（ミス）時は `PathBuf` 比較と `sha256::hex` の解消により従来比で有意に短縮し、キャッシュ有効（ヒット）時は数十ミリ秒級へ短縮されることを実測で確認する。
- A2: `I1`〜`I4` を検証する単体・結合テストがすべて通過する。

## テスト設計

`adr0070_i1_hex_matches_lowercase_formatting` はゼロ埋め・境界値を含む 32 バイト配列で `sha256::hex` の出力一致を確かめる。`adr0070_i2_string_key_index_preserves_validation` は正常なカタログと不正パス・未参照・欠損・ハッシュ不一致の各ケースを確かめる。`adr0070_i3_verified_index_cache_matches_archive_index` はキャッシュヒット時とミス時の `Catalog::open` の結果を比較する。`adr0070_i4_corrupted_or_stale_cache_falls_back_to_archive` はキャッシュ破損・指紋不一致・読み取り専用 `state_dir` でのフォールバックと改ざん検出を確かめる。A1 は `docs/research/2026-12-17-ktav-runtime-profiling.md` と同等の計測条件で前後を比較する。

## トレードオフ

`verified-index.v1` は `current.zip` の全件検証結果をディスク上に保持するため、カタログ規模に応じた数十 MB 程度のディスク容量を追加で消費する。また、キャッシュヒット時は `index.json` 自体の再展開を行わない代わりに、`Fingerprint` とキャッシュ本体の SHA-256 によって整合性を担保する。これは `SearchIndex`（`src/catalog/search_index.rs`）と同じ信頼境界であり、キャッシュファイルのみが書き換えられた場合も SHA-256 不一致により安全にフォールバックできる。

## 参考文献

- [プロファイリング調査（2026-12-17）](../research/2026-12-17-ktav-runtime-profiling.md)
- `src/catalog.rs`、`src/catalog/search_index.rs`、`src/sha256.rs`
