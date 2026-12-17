# ADR 0081: Rust テストの skip 件数 0 を予算に追加する

Status: accepted-pending

## 文脈

テストの網羅性を保つため、Rust テストの無効化を機械的に検知する必要がある。
現在、このリポジトリの `crates/` 配下には `#[ignore]` を付けたテストは存在しないが、今後の変更でテストが一時的に無効化されても、`cargo test` 自体は終了コード 0 で成功する。
そのため、skip されたテストの増加を通常のテスト成否だけでは見落とすおそれがある。

そこで、Rust テストの skip 件数上限 0 件を [予算の一覧](../budgets.md) に追加し、通常 CI で計測と超過時の GitHub Issue 記録を行う。

## 調査した事項

[予算の一覧](../budgets.md)（1〜6 行目）には現在、`GitHub Actions CI`（`<= 300` 秒）と `GitHub Actions Release CI`（`<= 480` 秒）の 2 行がある。
どちらの行も計測のコマンドに `bin/ci-elapsed-seconds` を指定している。

`bin/check-ci-budget`（8〜38 行目）は、`.dotfiles/bin/budget-check --measure-to "$results" docs/budgets.md` を実行して `docs/budgets.md` の全行を計測する。
その後、`awk` で結果ファイルから引数で指定された予算名の `R` 行だけを抽出し、`$RUNNER_TEMP/ktav-budget-report` に書き出す。
このとき、15 行目の条件 `$1 == "E" && ($2 == name || $2 ~ /^docs\/budgets\.md:/)` により、指定された予算名以外の計測エラー（`E` 行）は無視される。

`.github/workflows/adr.yml` の `adr` ジョブ（76〜79 行目）と `.github/workflows/release.yml` の `publish` ジョブ（325〜329 行目）は、Rust ツールチェーンをセットアップしない状態で `bin/check-ci-budget` または `bin/check-release-ci-budget` を呼ぶ。
一方、`adr.yml` の `rust` ジョブ（163〜165 行目）と `rust-windows` ジョブ（261〜263 行目）は `cargo +stable test --workspace --locked --all-targets` を実行している。

また、`adr.yml` の `report-budget` ジョブ（283〜294 行目）は `main` への `push` 時に `.github/workflows/budget-report.yml` を呼び、`budget: ci` で時間予算の違反と回復を `budget-violation` ラベルの GitHub Issue へ記録する。
`tests/budget-issues.sh` と `tests/release-ci-budget.sh` はそれぞれ Issue 記録と時間予算判定を検証しており、`adr.yml` の `Test budget checks and issue reporting` ステップ（192〜196 行目）で実行される。

## 実装すること

### 予算の追加

[予算の一覧](../budgets.md) に次の行を追加する。

```markdown
| Test Skips | テストの skip 件数（件） | <= | 0 | `bin/test-skip-count` | [ADR 0081 A1](adr/0081-add-test-skip-budget.md#受けいれ条件) |
```

### 計測スクリプト `bin/test-skip-count`

リポジトリのルートに POSIX `sh` スクリプト `bin/test-skip-count` を新設する。
このスクリプトは、Rust テストの出力から `test result:` を含む行の `; <非負整数> ignored;` にある件数を合計し、標準出力の最後の行に整数として出力する。
`test result:` を含む行に `; <非負整数> ignored;` の形式が無い場合も、不正な入力として終了コード 1 で終了する。

環境変数 `KTAV_TEST_OUTPUT_FILE` が空でない値で指定されている場合、スクリプトはそのファイルだけを読み取って集計する。
指定されたファイルが存在しないか読み取れない場合、または `test result:` 行が 1 件も含まれない場合は、エラーメッセージを標準エラー出力に出して終了コード 1 で終了する。

環境変数 `KTAV_TEST_OUTPUT_FILE` が未指定または空の場合、スクリプトはまず `GITHUB_ACTIONS` が `true` であるかを確かめる。
`GITHUB_ACTIONS=true` の環境では、`KTAV_TEST_OUTPUT_FILE` 無しでテストを再実行しないよう、即座にエラーメッセージを標準エラー出力に出して終了コード 1 で終了する。
`GITHUB_ACTIONS` が `true` でないローカル環境では、`cargo` コマンドの有無を確かめる。
`cargo` が存在すれば `cargo +stable test --workspace --locked --all-targets` を実行して出力から同様に集計し、テスト実行が失敗した場合や `test result:` 行が 1 件も無い場合は終了コード 1 で終了する。
`cargo` が存在しなければ、即座にエラーメッセージを標準エラー出力に出して終了コード 1 で終了する。

この振る舞いにより、ランナーに `cargo` がプリインストールされている場合でも、`KTAV_TEST_OUTPUT_FILE` を持たない `adr` ジョブや `release.yml` の `publish` ジョブでは `bin/test-skip-count` が即座に `E` 行となる。
`bin/check-ci-budget` は指定された予算名以外の `E` 行を無視するため、既存の時間予算計測の実行時間と結果に影響しない。

### CI 統合

`.github/workflows/adr.yml` の `rust` ジョブにある `Run Rust tests` ステップで、`set -o pipefail` を有効にしたうえで `cargo +stable test --workspace --locked --all-targets` の標準出力を `tee "$RUNNER_TEMP/ktav-test-output.log"` で保存する。
`Test budget checks and issue reporting` ステップには `sh tests/test-skip-budget.sh` を追加する。

時間予算の計測と成果物保存を行う `Check CI budget` と `Save the CI budget result` の後に、`Check test skip budget` ステップと `Save the test skip budget result` ステップを追加する。
時間予算のステップの後に配置するのは、`bin/check-ci-budget` が同じ `$RUNNER_TEMP/ktav-budget-report` と `$GITHUB_OUTPUT` の `report_ready` を上書きするためである。
`Check test skip budget` は `Run Rust tests` と `Check out budget checker` が成功した後に実行し、`KTAV_TEST_OUTPUT_FILE="$RUNNER_TEMP/ktav-test-output.log" sh bin/check-ci-budget 'Test Skips'` を呼ぶ。
`Save the test skip budget result` では、`report_ready == 'true'` のときに `$RUNNER_TEMP/ktav-budget-report` を `ktav-ci-test-skip-budget-${{ github.run_attempt }}` としてアップロードし、`rust` ジョブの `outputs.test_skip_budget_artifact` にアーティファクト名を出力する。

さらに、`adr.yml` に `report-test-skip-budget` ジョブを追加する。
このジョブは `needs: [rust]` とし、`main` への `push` かつ `needs.rust.outputs.test_skip_budget_artifact != ''` のときに `./.github/workflows/budget-report.yml` を `budget: test-skips` で呼び出す。
これにより、skip 件数が 0 を超えたときと 0 に戻ったときに `budget-violation` ラベルの GitHub Issue へ記録される。

`.github/workflows/adr.yml` の `rust-windows` ジョブにある `Run Rust tests` ステップでも、`set -o pipefail` と `tee "$RUNNER_TEMP/ktav-test-output.log"` で標準出力を保存する。
続くステップで `KTAV_TEST_OUTPUT_FILE="$RUNNER_TEMP/ktav-test-output.log" sh bin/test-skip-count` を実行し、出力された skip 件数が `0` であることを検証する。

## 実装しないこと

配布 CI（`.github/workflows/release.yml`）での `Test Skips` の計測と Issue 記録は行わない。
また、定期の fuzz ワークフローでの skip 件数計測も行わない。

## 不変条件

- I1: `KTAV_TEST_OUTPUT_FILE` に有効な `test result:` 行が 1 件以上あるとき、`bin/test-skip-count` はすべての行の `ignored` 件数の合計を標準出力の最後の行に非負整数で出力し、終了コード 0 で終わる。
- I2: `KTAV_TEST_OUTPUT_FILE` に `test result:` 行が 1 件も無いとき、指定ファイルが存在しないとき、`GITHUB_ACTIONS=true` かつ `KTAV_TEST_OUTPUT_FILE` が未指定のとき、またはローカル環境で `KTAV_TEST_OUTPUT_FILE` が未指定かつ `cargo` が存在しないとき、`bin/test-skip-count` は非ゼロの終了コードで終わる。
- I3: `bin/check-ci-budget 'Test Skips'` は `Test Skips` の値だけを合否判定（0 なら成功、1 以上なら失敗）とレポート出力の対象とし、他の予算の `E` 行を無視する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `ignored` が `0` の `test result:` 行が 1 行 | 最終行に `0` を出力し、終了コード 0 で終わる | I1 |
| `ignored` が `0` と `2` の `test result:` 行が 2 行 | 最終行に `2` を出力し、終了コード 0 で終わる | I1 |
| `test result:` 行が 0 件の空ファイル | 非ゼロの終了コードで終わる | I2 |
| 存在しないファイルを `KTAV_TEST_OUTPUT_FILE` に指定 | 非ゼロの終了コードで終わる | I2 |
| `KTAV_TEST_OUTPUT_FILE` 未指定かつ `GITHUB_ACTIONS=true` または `cargo` 不在 | 非ゼロの終了コードで終わる | I2 |
| `Test Skips` が `0` で他予算が `E` 行 | `bin/check-ci-budget 'Test Skips'` が成功し、`Test Skips` だけをレポートに出力する | I3 |
| `Test Skips` が `1` | `bin/check-ci-budget 'Test Skips'` が失敗し、レポートに `1` を出力する | I3 |

## 受けいれ条件

- A1: [予算の一覧](../budgets.md) の `Test Skips` 予算を `<= 0` 件とし、`main` への `push` の `rust` ジョブで計測値が `0` を超えた場合および `0` に回復した場合に、`report-test-skip-budget` ジョブが `budget-violation` ラベルの GitHub Issue へ記録する。
- A2: `.github/workflows/adr.yml` の `rust` ジョブと `rust-windows` ジョブで実行する全 Rust テストの `ignored` 件数が `0` であり、`adr` ジョブおよび `.github/workflows/release.yml` の時間予算計測が `Test Skips` のエラー行で失敗しない。

## テスト設計

- I1、I2、I3、A1: `tests/test-skip-budget.sh` を作成し、`adr0081_i1_`、`adr0081_i2_`、`adr0081_i3_`、`adr0081_a1_` の接頭辞を持つテスト関数で、`ignored = 0`、`ignored > 0`、`test result:` 欠如、ファイル不在、`cargo` 不在、他予算の `E` 行共存時の `bin/check-ci-budget 'Test Skips'` 判定、およびスタブ `gh` を用いた `.dotfiles/bin/budget-check --report-from` による Issue 作成と回復コメントを検証する。
- I3、A1: `tests/budget-issues.sh` にも `Test Skips` と他予算が混在するケースを組み込み、`adr.yml` の `Test budget checks and issue reporting` ステップで `tests/test-skip-budget.sh` とあわせて実行する。
- A2: `.github/workflows/adr.yml` の実行で `rust` ジョブと `rust-windows` ジョブの skip 件数検証が成功し、`adr` ジョブおよび `.github/workflows/release.yml` の時間予算計測に影響が出ないことを CI の実行結果で確認する。

## トレードオフ

`docs/budgets.md` に `Test Skips` を追加すると、`adr` ジョブや `release.yml` で `budget-check --measure-to` を実行した際に `bin/test-skip-count` も毎回呼ばれる。
しかし、`GITHUB_ACTIONS=true` かつ `KTAV_TEST_OUTPUT_FILE` 未指定のとき（およびローカルで `cargo` 不在のとき）に即座にエラー終了し、`bin/check-ci-budget` が他予算の `E` 行を無視する仕組みを使うことで、時間予算への悪影響と二重のテスト実行を避けられる。

この方式では `adr` ジョブと `release.yml` の時間予算へ影響を与えずに済む一方、CI 上の `Test Skips` 計測は `Run Rust tests` が生成する `$RUNNER_TEMP/ktav-test-output.log` に依存する。

## 参考文献

- [ADR 0009: GitHub Actions の CI を 300 秒以内に実行する](0009-ci-and-time-budget.md)
- [ADR 0030: CI の予算超過を GitHub Issue に記録する](0030-report-ci-budget-violations-in-github-issues.md)
- [dotfiles ADR 0128](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0128-budget-check-in-ci.md)
- [dotfiles ADR 0132](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0132-budget-check-separate-measure-and-report.md)
