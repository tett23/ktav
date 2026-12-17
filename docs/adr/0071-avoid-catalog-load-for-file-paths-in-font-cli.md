# ADR 0071: `ktav font` サブコマンドで実ファイルパスが渡された際の不要なカタログ読み込みの回避

Status: accepted-pending

## 文脈

`ktav font inspect`、`validate`、`shape`、`render` は、位置引数 `FONT_ID` で管理フォントを指定するか、`--file PATH` でフォントファイルを指定する。[プロファイリング調査](../research/2026-12-17-ktav-runtime-profiling.md)では、`--file` を付けずに位置引数へ `Hiragino Sans GB.ttc` を渡した場合、実フォント解析自体は 19.2 ms（`validate` は 19.0 ms）であるにもかかわらず、27 GiB の公開カタログが存在する環境では 14.5 秒（`validate` は 20.3 秒）を要していた。

この遅延は、位置引数が管理 ID でないにもかかわらず無条件で `Catalog::open` が呼ばれるために発生している。実ファイルパスが渡された場合やカタログ以外の管理フォントが指定された場合に、不要なカタログ展開を回避する経路を整える必要がある。

## 調査した事項

`src/bin/ktav.rs` の `execute_font` 内にある `load` クロージャ（933〜937 行）は、`target.file` が `Some(path)` のときだけ `Target::from_file` を呼び、`None` で位置引数 `Some(id)` が渡されたときは `open_library()?.probe_target_with_path(&id)` を呼ぶ。

`Library::probe_target_with_path`（`src/library.rs` 352〜367 行）は、`let font = self.font(id)?;` でフォントを解決した後、**`font.origin` の種別を問わず無条件で `Catalog::open(&self.state_dir)?` を実行している**。そのため、`system-`、`import-`、`local-` の各管理 ID を渡したときも毎回カタログが開かれる。

さらに、`Library::font`（`src/library.rs` 369〜384 行）は `system-`、`import-`、`local-` の接頭辞を持たない文字列に対して、`Catalog::open(&self.state_dir)?` でカタログを検索してから `self.local.font(id)`（プレフィックスなしのローカル ID）へフォールバックする。公開カタログが割り当てるフォント ID は `src/catalog.rs`（1079〜1082 行）のとおり常に `catalog:` で始まるが、プレフィックスなしのローカル ID 互換や将来のプレフィックスなし ID を考慮しつつも、実在するファイルパスが位置引数に渡されたケースでは `Catalog::open` の前に切り分ける余地がある。

## 実装すること

### `probe_target_with_path` におけるカタログ読み込みの限定

`Library::probe_target_with_path`（`src/library.rs`）では、`self.font(id)?` で得た `font.origin` が `Origin::Catalog` である場合に限り `Catalog::open(&self.state_dir)?` を呼び出す。`Origin::System`、`Origin::Import`、`Origin::Local` のフォントに対しては、カタログを開かずに `font.path` から直接バイト列を読み込む。

### 位置引数に実ファイルパスが渡された場合の早期判定

`execute_font` の `load`（`src/bin/ktav.rs`）および `Library::font`（`src/library.rs`）において、位置引数 `id` が `system-`、`import-`、`local-`、`catalog:` のいずれの接頭辞も持たない場合の解決順序を次のように変更する。

1. まず `self.local.font(id)` を確認し、プレフィックスなしのローカルフォント ID に一致すれば `Catalog::open` を呼ばずに即座に返す。
2. 一致せず、かつ `Path::new(id).is_file()` が真である（ファイルシステム上に実在する通常ファイルが指定された）場合、`Catalog::open` を呼ばずに `--file <PATH>` の使用を案内する明確なエラー（例: `Error::new("file_target_requires_flag", ...)`）を返す。
3. 上記のいずれにも該当しない場合のみ、プレフィックスなしカタログ ID のフォールバックとして `Catalog::open` を呼び、見つからなければ従来の `unknown_font` エラーを返す。

この順序により、`FONT_ID` と `--file PATH`（および `--file` に紐づく `--face N`）の CLI 契約を維持したまま、誤って実ファイルパスを位置引数に渡した際の 14.5 秒の待機を数ミリ秒へ短縮できる。

## 実装しないこと

位置引数 `FONT_ID` で `--file` なしのまま直接ファイル検査を実行する暗黙のフォールバックは採用しない。`FaceTarget` では `--face N` が `requires = "file"` として定義されており、位置引数とファイル指定の境界を保つため、実ファイルには `--file` を使う契約を維持する。また、`tests/cli.rs` の既存コマンド構文や JSON 出力形式も変更しない。

## CLI の呼び出しとヘルプ

`ktav font inspect`、`validate`、`shape`、`render` の位置引数と `--file` オプションの構文は従来どおりであり、`--help` の出力は変更しない。実在ファイルを位置引数に渡した際のエラー出力のみ、カタログを開かずに `--file` の利用を案内する。

```text
ktav font inspect Hiragino\ Sans\ GB.ttc
-> error: file_target_requires_flag: "Hiragino Sans GB.ttc" is a file path; pass it with --file
```

## 不変条件

- I1: `Origin::System`、`Origin::Import`、`Origin::Local` の管理フォントに対する `probe_target_with_path` および `ktav font inspect/validate/shape/render` は、`current.zip` の有無や内容に依存せず `Catalog::open` を実行しない。
- I2: プレフィックスなしのローカルフォント ID が指定された場合、カレントディレクトリに同名ファイルが存在してもローカル管理フォントとして解決される。
- I3: 管理 ID（`system-`、`import-`、`local-`、`catalog:`、およびローカル登録済み ID）に一致せず、かつ `Path::new(id).is_file()` が真である位置引数が渡された場合、`Catalog::open` を実行せずに `--file` を案内するエラーを返す。
- I4: `--file PATH` によるファイル指定および `catalog:` ID によるカタログフォント指定の挙動と出力は従来と一致する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `system-` / `import-` / `local-` の管理 ID | カタログを開かずにフォントを解決する | I1 |
| プレフィックスなしのローカルフォント ID | 同名ファイルの有無にかかわらずローカルフォントを返す | I2 |
| 実在するフォントファイルパスを位置引数に指定 | カタログを開かずに `--file` 案内エラーを即座に返す | I3 |
| `--file PATH` または `catalog:...` ID | 従来と同じ検査結果・出力を返す | I4 |

## 受けいれ条件

- A1: `tests/cli.rs` の既存テストがすべて変更なしで通過する。
- A2: 27 GiB カタログ（または破損・遅延模擬カタログ）が存在する状態で、位置引数に実ファイルパスを渡した `font inspect` / `font validate` および `local-` / `import-` ID 指定が数十ミリ秒以内で完了することをテストまたは計測で確認する。

## テスト設計

`adr0071_i1_non_catalog_probe_skips_catalog_open` は破損した `current.zip` を配置した状態で `local-`・`import-`・`system-` ID の `probe_target_with_path` が成功することを確かめる。`adr0071_i2_unprefixed_local_id_takes_precedence_over_file` は同名ファイルが存在してもローカル ID が優先されることを確かめる。`adr0071_i3_existing_file_positional_arg_fails_without_catalog_open` は破損した `current.zip` 環境で実ファイルパスを位置引数に渡し、カタログエラーではなく `--file` 案内エラーが返ることを確かめる。`adr0071_i4_explicit_file_and_catalog_id_unchanged` は `--file` 指定と `catalog:` ID 指定の互換性を確かめる。

## トレードオフ

位置引数に実ファイルを渡した際に自動検査へフォールバックせずエラー案内を返す選択は、1 回目の入力を拒否する代わりに `--face` オプションとの整合性および「ローカル ID とファイル名の衝突」の曖昧さを防ぐ。エラーメッセージで `--file` を明示するため、利用者は即座に正しい呼び出しへ修正できる。

## 参考文献

- [プロファイリング調査（2026-12-17）](../research/2026-12-17-ktav-runtime-profiling.md)
- `src/bin/ktav.rs`、`src/library.rs`、`src/catalog.rs`、`tests/cli.rs`
