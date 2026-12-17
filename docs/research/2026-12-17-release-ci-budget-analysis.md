# 配布 CI の予算違反解消に向けたプロファイル・CI 分割・キャッシュ調査（2026-12-17）

## 概要

配布 CI（`.github/workflows/release.yml` [P2]）の予算 `<= 480` 秒（[予算一覧](../budgets.md) [P1]）に対し、キャッシュ欠落時の実行で `605` 秒の違反（[Issue #77](https://github.com/tett23/ktav/issues/77)）が発生し、キャッシュが一致した最新の成功実行でも `424` 秒（余裕 `56` 秒）にとどまる原因を調査した。プロファイラ（`cargo --timings` [P9] と時間計測）および GitHub Actions の実行ログ（[P6]–[P8]）を分析した結果、最大のボトルネックは `ktav-fonts` 自身（特に 32 本の結合テストバイナリを含むテストターゲット 34 単位）を毎回 `--release` で再ビルドしている点にあることが分かった。一方で、施策適用後の各ターゲット（Linux x86-64、Linux AArch64、WASI、macOS）での実機効果測定は未確認である。

## 測定経路

```mermaid
flowchart LR
  Input["基準コミット 33e0d9e の ktav ソース"] --> Cold["コールドビルド (--all-targets --no-run --timings)"]
  Input --> CachedAll["依存キャッシュ利用 (--all-targets --no-run)"]
  Input --> CachedBin["依存キャッシュ利用 (--bin ktav --timings)"]
  Input --> TestRun["ビルド済みバイナリでテスト実行のみ"]
  Cold --> Analysis["ユニット単位時間・リンク構成の特定"]
  CachedAll --> Analysis
  CachedBin --> Analysis
  TestRun --> Analysis
  GH["GitHub Actions ログ (48456366832 / 49091196297 / 49127567785)"] --> Analysis
  Analysis -.-> Proposal["仮説: CI 分割・テスト統合・sccache による短縮案"]
```

## 環境と方法

ローカル計測は基準コミット `33e0d9e41ea93c43d5a095ac2fb23ce037670fef`（`sofel` `v1.0.0-rc5` / `cec71815`）を対象に、Apple M1 Max（10 コア、メモリ 64 GiB、macOS 27.0 / `26A428`）、Rust・Cargo `1.100.1` で実施した。`CARGO_INCREMENTAL=0` を指定し、一時ターゲットディレクトリ `/tmp/ktav-prof-target` を用いてコールド状態と依存キャッシュ利用状態（`cargo clean --locked --release --package ktav-fonts` 後）を比較した。各条件は 1 試行であり、ローカル環境では他プロセスのバックグラウンド負荷が存在したため、絶対秒数ではなく構成間の比率と `cargo --timings` のユニット内訳を主根拠とした。

GitHub Actions 側の実測は、`gh run view` により失敗実行（`48456366832` attempt 1）、`ADR 0067` 前の `main` 実行（`49091196297`）、`ADR 0067` 適用後の手動実行（`49127567785`）の各ジョブ・ステップ所要時間と予算判定ログを採取した。

## 結果

### GitHub Actions 配布 CI の実行実績

`bin/check-release-ci-budget` [P4] は `version` ジョブ、4 ターゲット（`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`、`wasm32-wasip1`）の `build` ジョブ、および `publish` ジョブの計測秒数を**合計（直列和）**して予算と比較する。そのため、マトリックスを並列実行しても合計値には全ターゲットの時間が加算される。

| 実行 ID | 条件 | x86_64 Linux | aarch64 Linux | aarch64 macOS | WASI | 予算合計（判定） |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `48456366832` (attempt 1) [P6] | `v1.0.0-rc8`、キャッシュなし | 176s（ビルド 166s） | 151s（ビルド 135s） | 254s（ビルド 218s） | 41s（ビルド 29.37s） | **605s**（超過） |
| `48456366832` (attempt 3) [P6] | `v1.0.0-rc8`、キャッシュ一致 | 130s（ビルド 115s） | 87s（ビルド 76s） | 159s（ビルド 122s + テスト 24s） | 28s（ビルド 11s） | **384s**（[ADR 0056](../adr/0056-raise-the-release-ci-budget.md) [P5]） |
| `49091196297` [P7] | `main`、`ADR 0067` 前 | 125s（ビルド 115s） | 107s（ビルド 92s） | 232s（ビルド 170s + テスト 43s） | 27s（ビルド 15s） | 504s（ジョブ壁時計合計） |
| `49127567785` [P8] | `codex/ktav-adr-0067`、キャッシュ一致 | 111s（テスト内ビルド+実行 93s） | 79s（テスト内ビルド+実行 60s） | 238s（テスト内ビルド+実行 219s） | 23s（ビルド 12s） | **424s**（`<= 480s` 合格） |

### ローカル `--release` ビルドとテストの比較

| ケース | 指標（実時間 `real`） | ユーザー CPU | ビルド単位数 | 備考 |
| --- | ---: | ---: | ---: | --- |
| コールド `--all-targets --no-run` | 499.98s | 627.32s | 150 | 全体ビルド（ベースライン） |
| 依存キャッシュ利用 `--all-targets --no-run` | 369.47s | 445.57s | 36+1 | コールド比 -26.1%（73.9% が残存） |
| 依存キャッシュ利用 `--test cli` 単体 | 125.38s | — | — | `lib (test)` + `cli` のみで 2 分超 |
| 依存キャッシュ利用 `--bin ktav` のみ | **60.73s** | 117.69s | 2+1 | `--all-targets` 比 **-83.6%（約 6.1 分の 1）** |
| 全テスト実行のみ（ビルド済み） | 56.86s | 20.79s | — | うち `tests/cli.rs` が 39.55s |

### `cargo --timings` によるコンパイル単位の内訳

コールド `--all-targets --no-run`（全 150 単位）[P9] の累積ユニット時間は合計 `2,522.64s` であった。このうち依存クレート（114 単位）は `862.30s`（**34.2%**）にとどまり、`ktav-fonts` 自身（36 単位）が `1,660.34s`（**65.8%**）を占めた。

| 対象グループ | 単位数 | 累積時間（秒） | `ktav-fonts` 内の比率 | 主な上位ユニット |
| --- | ---: | ---: | ---: | --- |
| `ktav-fonts` 本体（`lib` + `bin ktav`） | 2 | 371.46s | 22.4% | `ktav_fonts lib` (254.44s), `ktav bin` (117.02s) |
| `ktav-fonts` テスト群（`lib (test)` + `bin (test)` + 32 結合テスト） | 34 | **1,288.88s** | **77.6%** | `lib (test)` (287.11s), `cli` (106.12s), `glyph_edit` (103.92s), `compose_gsub` (99.35s) |
| 依存クレート（キャッシュ対象） | 114 | 862.30s | — | `sofel-read` (78.15s), `clap_builder` (58.95s), `sofel-font` (58.10s), `rustls` (51.48s) |

依存キャッシュ利用時（`cargo clean --package ktav-fonts` 相当）で `--bin ktav` のみをビルドした場合、`ktav_fonts lib`（49.91s）と `ktav bin`（9.54s）の計 2 単位のみで完了し、実時間は `60.73s` まで短縮した。

### テスト実行時間の内訳

ビルド済み状態での全テスト実行（`56.86s`）では、`tests/cli.rs`（45 件）が **`39.55s`（69.6%）** を占めた。残りの 31 本の結合テストは各 `0.00s`〜`0.54s`、単体テスト（141 件）は `4.84s` であった。`tests/cli.rs` のうち macOS システムフォントを参照する 4 件を個別に計測したところ、`adr0023_i1_i2_i3_prepare_macos_pdf_uses_the_checked_edition` 1 件だけで実行に **`58.67s`**（単独実行時）を要していた。同テストは空の一時ディレクトリで `Library::open` し、`search_details_for`、`check_licenses`、`prepare_output_font`、および `/System/Library/Fonts/Helvetica.ttc` の `import` を複数回呼び出している。

## 解消策の検討

現状の配布 CI は `ADR 0067` 適用後でも合計 `424s / 480s` であり、`Cargo.lock` や Rust 版が更新された直後のタグ実行ではキャッシュが欠落し `600s` 前後に悪化する構造的な余裕不足を抱えている。以下の 4 軸で対策を整理した。

| 施策案 | 対象ボトルネック | 期待効果（見込み） | 実装コスト・トレードオフ | ADR 要否 |
| --- | --- | --- | --- | --- |
| **1. CI 分割: 配布 CI から全ターゲットの `--release` テストを分離** | `ktav-fonts` テスト 34 単位の重複ビルド（全時間の 77.6%） | ネイティブ各ターゲットのビルドを `--bin ktav` + 最小スモーク（`--version` / `--help` 等）に絞ることで、macOS/Linux の合計ビルド時間を **約 1/3〜1/6**（`424s` → 推定 `150s〜200s` 台）へ削減。検証は通常 CI（`.github/workflows/adr.yml` [P3]）側へ集約するか、予算外の検証ジョブへ分離する。 | ターゲット固有バグのリリース直前検知は別途 `adr.yml` のマトリックス拡充等で補う必要がある。 | **要**（`ADR 0029` / `0056` / `0067` [P5] の変更） |
| **2. 結合テストバイナリの統合・システムフォントテストの軽量化** | 32 本の結合テストの個別リンクと `tests/cli.rs`（`adr0023` の 58.67s） | `tests/*.rs` を少数のテストバイナリ（例: 1〜3 本）にまとめリンク回数を 1/10 以下に削減。`adr0023` 等のフィクスチャ共有またはスモーク分離により macOS テスト実行を数十秒短縮。 | テストファイル構成の整理が必要（`cargo test --test <名>` の指定単位が変わる）。 | テスト構成のみなら軽微（CLI 仕様に影響なし） |
| **3. キャッシュ戦略の強化（`restore-keys` + `sccache`）** | タグ実行時のキャッシュ全損（605s）と `ktav-fonts` 本体の毎回フルビルド | `.github/workflows/release.yml` に `restore-keys` を追加し、`Cargo.lock` 更新直後のタグ実行でも旧キャッシュから差分ビルド可能にする。加えて `sccache`（Actions cache バックエンド）を導入すれば `ktav-fonts` 自体のコンパイル単位もキャッシュ可能。 | `restore-keys` は `release.yml` の数行修正で即適用可能。`sccache` はツール導入とキャッシュ容量管理が加わる。 | `restore-keys` は既存 `ADR 0029` の範囲内、`sccache` は記録推奨 |
| **4. ビルド設定・リンカ最適化** | テストの `opt-level=3` コード生成とリンク時間 | `[profile.test]`（release テスト時は影響しないため dev/release 分離が前提）や Linux ターゲットへの `lld` / `mold` 導入でリンク時間を短縮。 | `ktav` 本体の配布バイナリ性能を落とさずにテストのみ高速化するには、結局「施策 1（`--bin ktav` とテストの分離）」と組み合わせるのが最も効く。 | リンカ変更のみなら小規模 |

実務上の優先度としては、まず **施策 3a（`release.yml` への `restore-keys` 追加とタグ時キャッシュ保存/フォールバック）** によりキャッシュ欠落時の `605s` 級スパイクを抑え、根本解決として **施策 1（配布 CI の `--bin ktav` ビルド特化とテストの `adr.yml` 側への分割）** および **施策 2（32 本の結合テスト統合と `adr0023` の実行高速化）** の採択を検討するのが最も効果的である。

## 限界

- ローカルの実測値は他プロセスの負荷がある Apple M1 Max での単発実行であり、GitHub Actions の各ランナー（`ubuntu-22.04`、`ubuntu-22.04-arm`、`macos-15`）の絶対時間とは異なる。
- 施策 1〜4 を適用した状態での実際の GitHub Actions 計測は未実施であり、効果欄の数値はローカルの `--bin ktav`（`60.73s`）と `--all-targets`（`369.47s`）の比率に基づく推定である。
- Linux ターゲットでの `mold` / `lld` や `sccache` 単体の計測はローカル macOS 環境のため未計測である。

## 参考文献

- `[P1]` `docs/budgets.md`: `GitHub Actions Release CI <= 480`（コミット `33e0d9e`）
- `[P2]` `.github/workflows/release.yml`: 配布 CI のジョブ構成・キャッシュキー・計測手順（コミット `33e0d9e`）
- `[P3]` `.github/workflows/adr.yml`: 通常 CI の `restore-keys`・キャッシュ手順（コミット `33e0d9e`）
- `[P4]` `bin/check-release-ci-budget`: 4 ターゲットと `version`・`publish` の合計計算ロジック（コミット `33e0d9e`）
- `[P5]` `docs/adr/0029-limit-release-ci-and-cache-rust-builds.md`、`docs/adr/0056-raise-the-release-ci-budget.md`、`docs/adr/0067-avoid-redundant-cargo-ci-builds.md`
- `[P6]` GitHub Actions Run `48456366832`（Issue #77、605s 違反）: https://github.com/tett23/ktav/actions/runs/48456366832
- `[P7]` GitHub Actions Run `49091196297`（`main`、504s）: https://github.com/tett23/ktav/actions/runs/49091196297
- `[P8]` GitHub Actions Run `49127567785`（`ADR 0067` 適用後、424s）: https://github.com/tett23/ktav/actions/runs/49127567785
- `[P9]` ローカル `cargo --timings` 計測ログ（本調査時に `/tmp/ktav-prof-target/cargo-timings/` へ出力した `cargo-timing-20261217T053535981Z-0939e06935400363.html` および `cargo-timing-20261217T054504511Z-0939e06935400363.html`、検証後に作業用ディレクトリを整理）
