# ADR 0009: GitHub Actions の CI を 300 秒以内に実行する

Status: superseded [{"part":null,"by":["docs/adr/0013-separate-adr-and-rust-ci.md"]}]

## 文脈

コントリビューターが、文書やコードを変更した結果を短時間で確認できるようにする。
メンテナーは、CI 1 回の実行時間の上限を 300 秒とする。

## 調査した事項

既存の GitHub Actions は、`main` への push と pull request で adr-guard を実行する。
このリポジトリには、まだ Cargo のマニフェストがない。
GitHub Actions の `timeout-minutes` は、ジョブを実行できる最大の分数を指定する。
[GitHub Actions のワークフロー構文](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idtimeout-minutes)

## 実装すること

CI の必須検査を一つの Ubuntu ジョブにまとめる。
`main` への push と pull request で、ADR の状態遷移、変更不可の記録、文書の ADR リンクを adr-guard で検査する。
`Cargo.toml` があり、変更が文書だけに限られない場合は、`cargo fmt --all -- --check` と `cargo test --workspace --locked --all-targets` も実行する。
Rust をビルドするときは `Cargo.lock` を使う。
コード、依存、設定、CI のワークフロー、ビルドやテストの入力を変更した場合は Rust の検査を行う。

GitHub がジョブを実行する時間を 5 分に制限する。
最初のステップから必須検査が完了するまでの秒数を記録し、[予算の一覧](../budgets.md) の上限を dotfiles の `bin/budget-check` の計測機能で確かめる。
計測結果と上限を CI ログに表示し、上限超過や計測エラーではジョブを失敗させる。
指標はジョブをランナーに割り当てる前の待ち時間を含まない。

## 実装しないこと

リリース用のビルド、カタログの公開、CI 結果の外部通知は個別の ADR で扱う。

## 不変条件

- I1: Cargo のマニフェストの有無や変更の種類によらず、対象の CI で ADR と記録の検査を行う。
- I2: Cargo のマニフェストがあり、コード、依存、設定、CI、ビルドまたはテストの入力が変更されると、Rust の検査を行う。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| Cargo のマニフェストがない | adr-guard と予算の検査を行う | I1 |
| Cargo のマニフェストがあり、README だけを編集 | adr-guard と予算の検査を行う | I1 |
| Cargo のマニフェストがあり、ソースや CI を編集 | adr-guard、Rust、予算の検査を行う | I1, I2 |

## 受けいれ条件

- A1: CI の必須検査は一回につき 300 秒以内とし、ワークフローのジョブに 5 分の打ち切りを設定する。
- A2: 計測の値が上限以下なら予算検査は成功し、上限を超えるか計測できなければ失敗する。

## テスト設計

- I1、I2: Cargo のマニフェストがない場合、文書のみの差分、コードや設定を含む差分を作り、ワークフローが指定する検査の選択を確かめる。
- A1: ワークフローを開き、必須検査が単一ジョブにあり `timeout-minutes` が `5` であることを確かめる。
- A2: 300 秒、301 秒、計測値が欠けた場合の結果を用意し、予算検査の終了コードを確かめる。GitHub のジョブでも、計測結果と上限がログに出ることを確かめる。

## トレードオフ

必須検査を一つのジョブで行うと、時間の上限を GitHub の設定で適用できる。
検査を追加するときは、同じ時間内に収まることを確認する必要がある。

## 参考文献

- [GitHub Actions のワークフロー構文](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)
- [dotfiles ADR 0128](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0128-budget-check-in-ci.md)
