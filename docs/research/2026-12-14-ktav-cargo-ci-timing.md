# Cargo を一度だけ呼ぶ CI のビルド計測

## 概要

[ADR 0067](../adr/0067-avoid-redundant-cargo-ci-builds.md) では、全ターゲットのテストが通常の CLI もビルドするため、通常 CI とネイティブ配布 CI から先行のビルドを除いた。
成果物がある環境で、Cargo がテスト実行の準備を完了するまでの中央値は 0.44 秒から 0.26 秒になった。
コールドビルドでは同じ150単位がビルドされ、今回の試行の経過時間からクリーンビルド自体の短縮は確認できなかった。

## 測定経路

```mermaid
flowchart LR
    Source["同じ Rust ソースとプロファイル"] --> Old["cargo build の後に cargo test"]
    Source --> New["cargo test"]
    Old --> Result["ビルド単位・経過時間・通常 CLI を比較"]
    New --> Result
```

## 環境と方法

ktav `cc249be` の Rust ソースを Apple M1 Max、macOS 27.0、Rust 1.100.1 でビルドした。
通常 CI 相当の試験では Cargo のジョブ数を4とし、インクリメンタルコンパイルと dev/test のデバッグ情報を無効にした。
依存ソースは取得済みで、変更前後のコールド計測にはそれぞれ空の Cargo ターゲットディレクトリを用意した。
復元時に相当する比較では、同じローカルターゲットに揃った成果物を使った。
この比較では `cargo test --no-run` を使い、Cargo コマンドを呼び出してテストを準備する時間を測った。

## 結果

| 初回のコンパイル | 単位数 | Cargo のコンパイル完了まで（秒） |
| --- | ---: | ---: |
| `cargo build --all-targets` | 150 | 125.7 |
| `cargo test --all-targets` | 150 | 147.8 |

`cargo build` 後の `cargo test` では、既存のビルド成果物を再利用した。
コールド時のタイミングには、ktav ライブラリの通常ビルドとテスト用ビルド、そもそも必要な依存のコンパイルが含まれる。
たとえば変更前の Cargo タイミングでは、ktav ライブラリの通常ビルドが47.82秒、テスト用が50.89秒、`rustls` が17.05秒だった。
これらの単位は並列に動くため、足し合わせた値は全体の経過時間にならない。

| 再利用する成果物があるとき | 全5試行（秒、実行順） | 中央値（秒） |
| --- | --- | ---: |
| ビルドとテストの準備 | 0.69, 0.44, 0.46, 0.37, 0.41 | 0.44 |
| テストの準備 | 0.26, 0.31, 0.22, 0.15, 0.26 | 0.26 |

macOS の `aarch64-apple-darwin` では、空の Cargo ターゲットで最適化した全ターゲットのテストを実行し、621件が通過した。
追加のビルドを呼ばずに、テストが作った通常の CLI の版を照合し、配布ステップが作ったアーカイブの SHA-256 検査を通した。
Linux の通常 CI でも Clippy と Rust テストが通過した。
Linux を含む配布マトリックスの追試は [タグを使わない手動 CI](https://github.com/tett23/ktav/actions/runs/49127567785) に記録する。

## 再現と限界

コールド測定では、一時ターゲットを二つ用意し、次の旧手順と新手順をそれぞれ別のターゲットで実行する。
復元時の比較では、同じターゲットを使って、テストのコマンドに `--no-run` を加える。
配布相当の実行では `--release --target aarch64-apple-darwin` を加える。

```sh
export CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
CARGO_TARGET_DIR="$old_target" cargo +stable build --locked --offline --workspace --all-targets --timings
CARGO_TARGET_DIR="$old_target" cargo +stable test --locked --offline --workspace --all-targets
CARGO_TARGET_DIR="$new_target" cargo +stable test --locked --offline --workspace --all-targets --timings
```

生ログと Cargo のタイミングは計測機の `/tmp/ktav-opt-0064-0067/ci/` にある。
コールド測定中もホストで別のコンパイルが走っており、コールドの時間差をワークフロー変更の効果として扱わない。
macOS の debug の比較は前後ともコンパイル時間を記録した後、長時間実行中のテストを打ち切った。
テスト全体の実行と配布バイナリの照合には、別に macOS の release ビルドを使った。
キャッシュからの復元時間と、Linux AArch64 および Linux x86-64 の配布ワークフロー全体の時間はこの比較では測っていない。
