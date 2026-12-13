# 予算

| 名前 | 指標と単位 | 比較 | 値 | 計測のコマンド | ADR |
| --- | --- | --- | --- | --- | --- |
| GitHub Actions CI | 通常 CI の対象ジョブの計測時間の合計（秒） | <= | 300 | `bin/ci-elapsed-seconds` | [ADR 0013 A2](adr/0013-separate-adr-and-rust-ci.md)、[ADR 0030 I4](adr/0030-report-ci-budget-violations-in-github-issues.md) |
| GitHub Actions Release CI | 配布 CI の対象ジョブの計測時間の合計（秒） | <= | 300 | `bin/ci-elapsed-seconds` | [ADR 0029 A1](adr/0029-limit-release-ci-and-cache-rust-builds.md)、[ADR 0030 I4](adr/0030-report-ci-budget-violations-in-github-issues.md) |

[ADR 0056](adr/0056-raise-the-release-ci-budget.md) の配布 CI の上限 480 秒は未実装である。
予算検査と境界テストを切り替えるまで、上の表の 300 秒を適用する。
