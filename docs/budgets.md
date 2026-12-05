# 予算

| 名前 | 指標と単位 | 比較 | 値 | 計測のコマンド | ADR |
| --- | --- | --- | --- | --- | --- |
| GitHub Actions CI | 実行したジョブごとの最初のステップから予算検査までの経過時間の合計（秒） | <= | 300 | `bin/ci-elapsed-seconds` | [ADR 0013 A2](adr/0013-separate-adr-and-rust-ci.md) |
