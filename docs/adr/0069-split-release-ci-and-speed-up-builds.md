# ADR 0069: 配布 CI の責務分離とビルド・テストの高速化

Status: accepted-pending

## 文脈

配布 CI（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）の予算は合計 480 秒以下と定めている（[予算一覧](../budgets.md)、[ADR 0056](0056-raise-the-release-ci-budget.md)）。
しかし、キャッシュが欠落した `v1.0.0-rc8` のタグ実行では 605 秒となり予算超過の [Issue #77](https://github.com/tett23/ktav/issues/77) が発生した。
さらに、[ADR 0067](0067-avoid-redundant-cargo-ci-builds.md) を適用してキャッシュが一致した実行でも合計 424 秒であり、上限までの余裕が 56 秒しかない。

この原因を特定するため、`cargo --timings` と GitHub Actions の実行ログを用いた[プロファイル・CI 分割・キャッシュ調査](../research/2026-12-17-release-ci-budget-analysis.md)を実施した。
その結果、最大のボトルネックは配布 CI のネイティブ 3 ターゲットで毎回 `ktav-fonts` のテスト群 34 単位を `--release` ビルドしている点にあると分かった。
そのため、配布 CI と通常 CI の責務を分離し、Linux での `mold` リンカ採用、キャッシュ強化、および結合テスト統合によってビルドとテストを高速化する。

## 調査した事項

ローカル環境（Apple M1 Max、macOS 27.0、Rust `1.100.1`、`CARGO_INCREMENTAL=0`）で基準コミット `33e0d9e` に対し `cargo --timings` を計測した（[調査報告](../research/2026-12-17-release-ci-budget-analysis.md)）。
コールド状態の `--all-targets --no-run`（全 150 単位、累積ユニット時間 2,522.64 秒）では、依存クレート 114 単位が 862.30 秒（34.2%）にとどまり、`ktav-fonts` 自身 36 単位が 1,660.34 秒（65.8%）を占めた。
さらに、`ktav-fonts` 内の内訳は本体（`lib` と `bin ktav` の 2 単位）が 371.46 秒（22.4%）、テスト群（`lib (test)`、`bin (test)`、および `tests/*.rs` の 32 本の結合テストの計 34 単位）が 1,288.88 秒（77.6%）であった。

依存キャッシュを利用した状態で対象を `--bin ktav` のみに絞ると、`ktav_fonts lib` と `ktav bin` の 2 単位のみで完了し、実時間は `--all-targets --no-run` の 369.47 秒から 60.73 秒（約 6.1 分の 1）へ短縮した。
一方、ビルド済み状態での全テスト実行は 56.86 秒であり、そのうち `tests/cli.rs` が 39.55 秒（69.6%）を占めた。

GitHub Actions の現行設定では、[`.github/workflows/release.yml`](../../.github/workflows/release.yml) の `build` ジョブがネイティブ 3 ターゲット（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`）で `cargo +stable test --release --workspace --locked --all-targets` を実行している。
加えて、同ワークフローの `Restore Rust build cache` ステップは `key` のみを指定し `restore-keys` を持たない。
また、`tests/` 配下には 32 本の結合テストファイル（`tests/*.rs`）が個別に存在し、それぞれが独立したバイナリとしてリンクされる構成になっている。

なお、施策適用後の GitHub Actions 各ランナー（`ubuntu-22.04`、`ubuntu-22.04-arm`、`macos-15`）における `mold` や `sccache` 単体の実測時間は、本 ADR 作成時点では未確認である。

## 実装すること

### 1. 配布 CI と通常 CI の責務分離

配布 CI（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）のネイティブ 3 ターゲット（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`）は、`cargo +stable build --locked --release --bin ktav --target "$RUST_TARGET"` のみで配布バイナリを構築する。
構築後は従来のとおり、`--version` が `ktav ${RELEASE_TAG#v}` と一致することと `--help` が成功することをスモーク検査で確認してからアーカイブとチェックサムを作成する。
WASI ターゲット（`wasm32-wasip1`）の `ktav.wasm` ビルドと `wasmtime` スモーク検査は従来どおり維持する。

全ターゲットの単体テストと結合テストのビルド・実行は配布 CI から外し、通常 CI（[`.github/workflows/adr.yml`](../../.github/workflows/adr.yml)）が担う。
これにより、[ADR 0067](0067-avoid-redundant-cargo-ci-builds.md) のうち配布 CI のテスト実行を前提とする部分（`I2` および関連記述）を本 ADR で置き換える。
本 ADR が採択された時点で、[ADR 0067](0067-avoid-redundant-cargo-ci-builds.md) のステータスを `superseded`（配布 CI のテスト実行部分）へ更新する。
配布 CI の予算上限（480 秒以下）と計測区間（[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md)、[ADR 0056](0056-raise-the-release-ci-budget.md)）は変更しない。

### 2. Linux での `mold` リンカ採用

配布 CI の Linux 2 ターゲット（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`）および通常 CI の `ubuntu-latest` ジョブで、`mold` リンカを使用する。
Ubuntu 22.04 環境で確実に動作するよう、`mold` と `clang` を導入したうえで `clang` + `-fuse-ld=mold`（または `mold -run`）によりリンクを行う。
macOS（`aarch64-apple-darwin`）および WASI（`wasm32-wasip1`）は従来のリンカを維持する。

### 3. キャッシュ強化

配布 CI（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）の `Restore Rust build cache` ステップに `restore-keys` を追加し、`Cargo.lock` 更新直後のタグ実行でも同一ターゲット・コンパイラ系の直近キャッシュから差分ビルドできるようにする。

加えて、配布 CI と通常 CI の双方に `sccache`（GitHub Actions Cache バックエンド）を導入し、`RUSTC_WRAPPER=sccache` かつ `CARGO_INCREMENTAL=0` でビルドする。
これにより、従来の `target` ディレクトリ単位のキャッシュ保存（`cargo clean --package ktav-fonts` 後に依存クレートのみ保存）では再利用できなかった `ktav-fonts` 本体のコンパイル単位もキャッシュ対象に含める。

### 4. 結合テストの統合

`tests/*.rs` の 32 本の結合テストファイルを、機能領域または実行特性に応じた少数（1〜3 本程度）の結合テストエントリに統合する。
統合にあたっては、各テスト関数の既存の `adrNNNN_iM_...` 形式のテスト名をすべて維持し、アサーションと検証対象を落とさない。
これにより、通常 CI の `cargo clippy --all-targets` および `cargo test --all-targets` における重複コンパイル・リンク時間を削減する。

### 5. 文書と受けいれ条件の接続

実装時に、仕様書（[docs/specifications.md](../specifications.md)）のリリース節と CI 節を更新し、配布 CI の責務分離とリンカ・キャッシュ・テスト統合の構成を反映して本 ADR へリンクする。
本 ADR の自動で確かめる条件は、[予算一覧](../budgets.md) の `bin/budget-check`（`budget-report.yml`）と `release.yml` の既存の報告仕組みへ接続し、採択後の計測結果で検証する。

## 実装しないこと

- 配布 CI の予算上限（480 秒）および通常 CI の予算上限（300 秒）の変更。
- 予算の計測区間や `bin/check-release-ci-budget` の計算方式の変更。
- 配布バイナリ（`--release`）の最適化レベルや機能仕様の変更。
- macOS および WASI ターゲットのリンカ変更。
- 結合テストの統合に伴うテストケースの削除や `adrNNNN_iM_...` テスト名の改変。

## 不変条件

- I1: 配布 CI のネイティブ 3 ターゲット（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`）は、`cargo +stable build --locked --release --bin ktav --target "$RUST_TARGET"` のみで配布バイナリを構築し、`--version` と `--help` のスモーク検査に成功した後にのみアーカイブを作成する。
- I2: 配布 CI の予算上限（合計 480 秒以下）と計測区間、および WASI ターゲット（`wasm32-wasip1`）の `ktav.wasm` ビルドと `wasmtime` スモーク検査は従来どおり維持される。
- I3: 通常 CI（[`.github/workflows/adr.yml`](../../.github/workflows/adr.yml)）は、Rust 変更時に `cargo fmt`、`cargo clippy --all-targets`、および全単体・統合後結合テストを実行し、統合前のすべての `adrNNNN_iM_...` テスト名を維持する。
- I4: `actions/cache`（`restore-keys` 含む）または `sccache` のキャッシュが欠落・失効した場合でも、配布 CI と通常 CI は失敗せずロック済みのビルドと検査を完了する。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| ネイティブ 3 ターゲットの配布 CI 実行 | `--bin ktav` のみビルドし、スモーク検査後にパッケージを作成する | I1 |
| ビルドした `ktav --version` がタグ版と不一致 | パッケージを作成せずジョブが失敗する | I1 |
| WASI ターゲットの配布 CI 実行 | `ktav.wasm` をビルドし、`wasmtime` スモーク検査後にパッケージを作成する | I2 |
| 配布 CI の合計計測時間が 480 秒 / 481 秒 | 480 秒で予算検査に成功し、481 秒で失敗する | I2 |
| Rust ソースを変更した PR の通常 CI | すべての `adrNNNN_iM_...` テストと Clippy が実行され成功する | I3 |
| キャッシュも `sccache` も空の初回実行 | ミスをエラーにせず、ロック済みビルドと検査を完了する | I4 |

## 受けいれ条件

- A1（成否の条件）: 通常 CI（[`.github/workflows/adr.yml`](../../.github/workflows/adr.yml)）で、`mold` リンカ・`sccache`・統合後の結合テスト群を用いた全検査（`fmt`、依存検査、`clippy`、全テスト、予算スクリプトテスト）が成功し、統合前と同数の `adrNNNN_iM_...` テストが実行される。
- A2（数の条件）: 通常 CI の予算検査（`GitHub Actions CI <= 300` 秒）が、[予算一覧](../budgets.md) と `bin/budget-check` で合格する。
- A3（成否の条件）: 配布 CI（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）の `main` 手動実行または新規タグ実行で、全 4 ターゲットのビルド・スモーク検査・SHA-256 検証が完了し、`restore-keys` と `sccache` の動作がログで確認できる。
- A4（数の条件）: 配布 CI の予算検査（`GitHub Actions Release CI <= 480` 秒）が、`bin/check-release-ci-budget` および `budget-report.yml` で合格する。

## テスト設計

- I1、I2: 配布 CI の `workflow_dispatch` を実行し、ネイティブ 3 ターゲットで `cargo test` が呼ばれず `--bin ktav` のビルドと `--version`・`--help` のスモーク検査のみが行われることをログで確認する。WASI ターゲットの `wasmtime` スモークと、既存の `sh tests/release-ci-budget.sh` による 480 秒/481 秒の境界検査も確認する。
- I3、A1: 結合テスト統合の前後で `cargo test --workspace --locked --all-targets -- --list` のテスト一覧を比較し、すべての `adrNNNN_iM_...` テスト名が保持されていることを確認する。PR 上の通常 CI で `mold` と `sccache` が有効化され全ジョブが成功することを確認する。
- I4、A2、A3、A4: キャッシュ未保存状態と保存後の状態で通常 CI と配布 CI を実行し、ミス時もビルドが完了すること、2 回目以降に `restore-keys` または `sccache` がヒットすること、および各予算検査が上限内に収まることを `budget-report.yml` の結果で確認する。

## トレードオフ

- 利点:
  - 配布 CI からテスト 34 単位のビルドと実行を外すことで、ネイティブ各ターゲットの配布ビルド時間を大幅に短縮し、480 秒予算に対する構造的な余裕を確保できる。
  - `restore-keys` と `sccache` により、`Cargo.lock` 更新直後のタグ実行や `ktav-fonts` 本体の差分ビルドでもキャッシュ欠落による遅延を抑えられる。
  - Linux での `mold` 採用と結合テスト統合により、通常 CI のリンク時間と重複ビルドも同時に削減できる。
- 欠点:
  - 配布 CI で `--release` の全テストを動かさなくなるため、リリース最適化固有の不具合は通常 CI または事前検証で補う必要がある。
  - `tests/*.rs` を統合すると、`cargo test --test <旧ファイル名>` による個別ファイル指定の呼び出し方が変わる。
  - `sccache` の導入により GitHub Actions キャッシュ容量の消費が増えるため、必要に応じて容量や eviction の監視が必要になる。

## 参考文献

- [配布 CI の予算違反解消に向けたプロファイル・CI 分割・キャッシュ調査（2026-12-17）](../research/2026-12-17-release-ci-budget-analysis.md)
- [予算一覧](../budgets.md)
- [ADR 0029: 配布 CI に300秒の予算を適用し、Rust のビルドをキャッシュする](0029-limit-release-ci-and-cache-rust-builds.md)
- [ADR 0056: 配布 CI の予算を480秒に上げる](0056-raise-the-release-ci-budget.md)
- [ADR 0067: CI で Rust のビルドとテストをまとめる](0067-avoid-redundant-cargo-ci-builds.md)
- [Issue #77: 予算違反: GitHub Actions Release CI](https://github.com/tett23/ktav/issues/77)
