# ADR 0078: WASI Preview 1 (`wasm32-wasip1`) のオフライン機能拡張

Status: accepted-pending {"depends":["docs/adr/0076-support-windows-and-ci-builds.md"]}

## 文脈

`ktav` は WASI Preview 1（`wasm32-wasip1`、`ktav.wasm`）向けに CLI バイナリを配布している。しかし、現行実装では `Cargo.toml` や `src/lib.rs`、`src/bin/ktav.rs`、`src/library.rs` などに `cfg(any(target_vendor = "apple", target_os = "linux"))` や広範な `cfg(not(target_os = "wasi"))` が掛かっており、WASI バイナリで利用できるコマンドが `search`・`show`・`copy`・`import`・`fetch`・`cache`・`local`・`license check`（非プロジェクト）・`font inspect/validate/shape/render` に制限されている。

一方で、`compose` や `font build`・`font edit`・`font batch`、`catalog list --from`（ローカル ZIP 指定）などの多くは Pure Rust・`sofel` クレート群・標準のファイル I/O のみで完結する。そのため、本 ADR では [ADR 0076](0076-support-windows-and-ci-builds.md) による非 Unix ファイルシステム抽象化を前提とし、ネットワーク通信と OS 固有機能を除くすべてのオフライン機能を `wasm32-wasip1` で有効化する。

## 調査した事項

WASI 環境における各モジュール・コマンドの依存関係を調査した結果は次のとおりである。

| 対象 | 現行の `cfg` 制限 | 実装上の依存と WASI での可否 |
| --- | --- | --- |
| `compose`（`src/compose.rs`・`src/compose_*`・`src/bin/ktav.rs`） | `cfg(any(target_vendor = "apple", target_os = "linux"))` | Pure Rust + `sofel` + `publish_directory`（`rustix` 依存は [ADR 0076](0076-support-windows-and-ci-builds.md) で抽象化）。WASI で実行可能 |
| `font build` / `edit` / `batch`（`src/glyphs.rs`・`src/glyphs/*`・`src/bin/ktav.rs`） | `cfg(any(target_vendor = "apple", target_os = "linux"))` | Pure Rust + `sofel` + 一時ファイル/ディレクトリ公開。WASI で実行可能 |
| `license check --project` / `license permission`（`src/permissions.rs`・`src/bin/ktav.rs`） | `cfg(any(target_vendor = "apple", target_os = "linux"))` | `rustix` のディレクトリ操作を [ADR 0076](0076-support-windows-and-ci-builds.md) の `std::fs` 抽象化に置き換えれば WASI で実行可能 |
| `import`・`local`・`copy`・`fetch`・`license check` | 既に WASI で有効（一部内部パスに `cfg` 残存） | ローカルファイル I/O のみで完結。WASI で実行可能 |
| `catalog build` / `catalog list --from` / `catalog update --from`（`src/catalog.rs`・`src/bin/ktav.rs`） | `CatalogCommand` 全体が `cfg(not(target_os = "wasi"))` | `build` と `--from`（ローカルパス版）はファイル I/O のみで WASI 実行可能。`sync` とリモート `list`/`update` は `ureq`（HTTPS）に依存し WASI 不可 |
| `system` フォント走査・`--backend core-text`（`src/system.rs`・`src/probe.rs`） | `macos`/`linux`（[ADR 0076](0076-support-windows-and-ci-builds.md) で `windows` 追加） | OS フォント API（CoreText / `fc-list` / `%WINDIR%\Fonts`）に依存し、WASI サンドボックス内では物理的に実行不可 |

## 実装すること

### 1. Pure Rust + ファイル I/O 機能の `cfg` 制限解除

`src/lib.rs`、`src/bin/ktav.rs`、`src/library.rs`、`src/compose.rs`、`src/glyphs.rs`、`src/license.rs` に残っている `cfg(any(target_vendor = "apple", target_os = "linux"))` を解除し、`wasm32-wasip1` でもコンパイル・実行できるようにする。これにより、`compose`、`font build`、`font edit`、`font batch`、`import`、`local`、`copy`、`fetch`、`license check`（`--project` 含む）、および `license permission` を WASI バイナリで利用可能にする。

また、`src/bin/ktav.rs` および `src/catalog.rs` で `CatalogCommand` 全体に掛かっている `cfg(not(target_os = "wasi"))` を細分化し、ローカルファイルのみで完結する `catalog build`・`catalog list --from <FILE> --sha256 <DIGEST>`・`catalog update --from <FILE> --sha256 <DIGEST>` を WASI で有効化する。WASI の標準ディレクトリ（`--state-dir` 未指定時）は `src/platform/dirs.rs` が `None` を返すため、引き続き `--state-dir` の明示指定で動作させる。

### 2. WASI 不可機能の明示的な限定

WASI Preview 1 で物理的に不可能な機能のみを、対象プラットフォーム限定または `cfg(not(target_os = "wasi"))` として明示的に残す。具体的には次の 3 領域とする。

- `ureq` を用いる HTTPS 取得（`catalog sync`、および `--from` を指定しないリモートの `catalog list` / `catalog update`）は `cfg(not(target_os = "wasi"))` に限定する。WASI で `catalog list` または `catalog update` を `--from` なしで呼び出した場合は、ローカルスナップショット指定を促す明確なエラーを返す（または CLI 引数で `--from` を必須とする）。
- `system` フォント走査（`src/system.rs`）は対象 OS 限定とし、WASI では従来どおり `system_fonts_unavailable` エラーを返す。
- `--backend core-text`（`src/probe.rs`）は `#[cfg(target_os = "macos")]` のままとする。

### 3. `release.yml` の WASI スモークテスト拡張

[`.github/workflows/release.yml`](../../.github/workflows/release.yml) の `Run WASI release tests` ステップに、従来の `--version` および `search --source catalog` に加えて、オフライン構築機能（`ktav font build` または `ktav compose`）の実行検証を追加する。最小限の SVG グリフと TOML マニフェスト（またはレシピ）をワークフロー内の一時ディレクトリに生成し、`wasmtime run --dir . "$wasm"` で実際にフォントファイルが出力されることを確認する。

## 実装しないこと

- WASI Preview 2（`wasm32-wasip2`）や `wasi-http` による WASI 上でのネットワーク通信対応。
- WASI ランタイム外（ホスト OS）のシステムフォントディレクトリへの自動アクセス。
- `rustix` クレート自体の WASI 対応。

## 不変条件

- I1: `wasm32-wasip1` ビルドにおいて、`compose`・`font build`・`font edit`・`font batch`・`import`・`local`・`copy`・`fetch`・`license check`・`catalog build`・`catalog list --from`・`catalog update --from` がすべてコンパイルされ、ネイティブ環境と同一の出力フォーマット（JSON 含む）で動作する。
- I2: `wasm32-wasip1` ビルドは `ureq` に依存せず、ネットワークを必要とする `catalog sync` は CLI から除外され、リモートの `catalog list` / `catalog update` を `--from` なしで呼び出した場合はネットワーク通信を試みずエラーで終了する。
- I3: `wasm32-wasip1` 上の `wasmtime` スモークテストにおいて、従来の `search --source catalog` に加えて `font build`（または `compose`）が正常終了し、有効な OpenType フォントバイナリを生成する。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `ktav.wasm` での `font build` / `compose` 実行（最小マニフェスト） | 出力ディレクトリに OpenType フォントと JSON メタデータが生成される | I1, I3 |
| `ktav.wasm` での `catalog list <VER> --from <ZIP> --sha256 <HASH>` | ハッシュ検証後にローカル ZIP 内のフォント一覧が出力される | I1 |
| `ktav.wasm` での `catalog list <VER>`（`--from` なし）または `catalog sync` | ネットワークアクセスを行わず、非対応エラーまたは CLI 引数エラーで終了する | I2 |
| `ktav.wasm` での `--source system` 検索 | `system_fonts_unavailable` エラーを返す | I2 |

## 受けいれ条件

- A1（成否の条件）: `cargo +stable build --locked --target wasm32-wasip1 --bin ktav` および `cargo +stable check --locked --target wasm32-wasip1 --tests`（対象テスト含む）が警告・エラーなく通過する。
- A2（成否の条件）: [`.github/workflows/release.yml`](../../.github/workflows/release.yml) の `wasm32-wasip1` ジョブで、拡張された `wasmtime` スモークテスト（`search` および `font build` または `compose`）が 480 秒の配布 CI 予算内で成功する。

## テスト設計

`adr0078_i1_wasi_supports_offline_compose_and_font_build` は、`wasm32-wasip1` ターゲット（または共通単体テスト＋`wasmtime` 実行）において、最小のマニフェストと SVG グリフから `font build` および `compose` が OpenType フォントを生成できることを確かめる。`adr0078_i1_wasi_catalog_list_from_local_zip` は、ローカルのカタログ ZIP と SHA-256 を指定した `catalog::list_from` が WASI 上で動作することを確かめる。

`adr0078_i2_wasi_rejects_remote_catalog_and_system_fonts` は、WASI 環境で `--from` なしの `catalog list` / `catalog update` およびシステムフォント走査がネットワークや OS API を呼ばずにエラーを返すことを確かめる。`adr0078_i3_release_wasi_smoke_verifies_offline_build` は、`release.yml` の `Run WASI release tests` で `wasmtime` を用いた `font build`（または `compose`）のスモーク検証が通過することで確認する。

## トレードオフ

WASI 上でローカル版 `catalog list --from` や `compose`・`font build` を有効化すると、`ktav.wasm` のバイナリサイズは若干増加する。しかし、ブラウザやエッジランタイム、サンドボックス環境でフォントのサブセット生成・合成・検証を完結できる利点が大きく、純粋なオフライン処理とネットワーク依存処理の境界が `cfg` 上も明確になる。

## 参考文献

- `Cargo.toml`、`src/lib.rs`、`src/bin/ktav.rs`、`src/library.rs`、`src/compose.rs`、`src/glyphs.rs`、`src/catalog.rs`
- [`.github/workflows/release.yml`](../../.github/workflows/release.yml)
- [ADR 0076: Windows (`x86_64-pc-windows-msvc`) 対応と CI ビルド・配布の整備](0076-support-windows-and-ci-builds.md)
