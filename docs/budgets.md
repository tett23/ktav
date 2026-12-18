# 予算

| 名前 | 指標と単位 | 比較 | 値 | 計測のコマンド | ADR |
| --- | --- | --- | --- | --- | --- |
| GitHub Actions CI | 通常 CI の対象ジョブの計測時間の合計（秒） | <= | 300 | `bin/ci-elapsed-seconds` | [ADR 0013 A2](adr/0013-separate-adr-and-rust-ci.md)、[ADR 0030 I4](adr/0030-report-ci-budget-violations-in-github-issues.md) |
| GitHub Actions Release CI | 配布 CI の対象ジョブの計測時間の合計（秒） | <= | 480 | `bin/ci-elapsed-seconds` | [ADR 0056 I1](adr/0056-raise-the-release-ci-budget.md#不変条件)、[ADR 0030 I4](adr/0030-report-ci-budget-violations-in-github-issues.md) |
| Test Skips | テストの skip 件数（件） | <= | 0 | `bin/test-skip-count` | [ADR 0081 A1](adr/0081-add-test-skip-budget.md#受けいれ条件) |
