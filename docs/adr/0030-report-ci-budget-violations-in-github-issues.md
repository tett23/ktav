# ADR 0030: CI の予算超過を GitHub Issue に記録する

Status: superseded [{"part":"実装すること（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"}]

## 文脈

通常 CI と配布 CI は300秒の予算を超えると失敗する。超過が続くときにメンテナーが計測値と実行ログを追えるよう、GitHub Issue に記録する。
[ADR 0013](0013-separate-adr-and-rust-ci.md)、[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md)

## 調査した事項

通常 CI は dotfiles の固定コミットから `bin/budget-check --measure-to` を呼び出し、取得した結果で合否を決める。同じバージョンの `--report-from` は、結果を読み、予算名と一覧のパスで開いている Issue を探す。初めての超過は Issue を作り、継続時に悪化した場合や予算内に戻った場合は既存 Issue にコメントを追加する。
[dotfiles の実装](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/bin/budget-check)

## 実装すること

[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) で通常 CI と配布 CI が共用する予算行を、[予算の一覧](../budgets.md) で二つに分ける。上限はどちらも300秒とする。通常 CI の名前は `GitHub Actions CI`、配布 CI の名前は `GitHub Actions Release CI` とする。計測結果を処理する ktav の予算チェッカーは、実行中のワークフローに対応する予算名で一行を選び、その行を合否判定と通知に使う。該当行が一つに決まらなければ、計測エラーとする。

計測ジョブは、成否を決めた有効な計測結果を Actions のアーティファクトに保存する。通常 CI の通知には、文書のみの実行では `adr` の計測値を使い、Rust の検査を実行した場合は `rust` が算出した合計を使う。途中の `adr` だけで上限を超えた場合は、その値を記録する。配布 CI の通知には、版の確認、四つのターゲット、最終検証を足した [ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) の計測結果を使う。計測エラーや取り消しで合計が分からない場合は Actions の結果で確認する。

通常 CI では `main` への push、配布 CI では配布条件を満たす注釈付きタグの push と `main` の手動実行を通知の対象とする。プルリクエストと作業ブランチの手動実行では、計測結果を Actions のログに表示する。配布物を公開できる条件は [ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) に従う。

Issue には `budget-violation` ラベルを付け、計測値、上限、コミット、Actions 実行へのリンクを残す。予算ごとに開いている Issue を一つ使う。超過が続く間は前回より悪化した場合にコメントする。予算内に戻ったときは一度だけコメントし、再び超過した場合も同じ Issue が開いていればコメントする。Issue を閉じるのはメンテナーが行う。

Issue を更新するジョブは計測の後に実行する。そのジョブだけに `issues: write` を付け、固定した dotfiles の `bin/budget-check --report-from` にアーティファクトを渡す。通知ジョブがチェックアウトするのは dotfiles の固定コミットだけとし、ktav のビルド、テスト、計測スクリプトを実行しない。同じ予算への書き込みはジョブの同時実行制御で直列化する。保留中の通知を後の実行で置き換えないよう、キューを使う。通知に使った時間は300秒の計測値に加えない。

## 実装しないこと

GitHub Issues 以外の宛先への通知。

## 不変条件

- I1: 有効な計測値が300秒を超えた通知対象の実行で、その予算の開いた Issue がなければ一つ作成する。
- I2: 有効な計測値が300秒以内、計測結果が無効、または通知対象外の実行では、超過の Issue を新規作成しない。
- I3: 計測ジョブの計測・合否判定と、Issue の書き込みは別ジョブで実行する。
- I4: 通常 CI と配布 CI で、超過と回復の履歴を別々の Issue に記録する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `main` の通常 CI が301秒、既存 Issue なし | 通常 CI の Issue を一つ作成 | I1、I4 |
| 同じ予算が再び301秒 | 既存 Issue へのコメントを追加しない | I1 |
| 次の実行が302秒、その次が300秒 | 悪化と回復を既存 Issue に一度ずつコメント | I1、I2 |
| 初回の実行が300秒、結果の欠落、または PR が301秒 | 新しい Issue を作成しない | I2 |
| 通常 CI が予算内で配布 CI が301秒 | 配布 CI の Issue だけに超過を記録 | I4 |

## 受けいれ条件

- A1: 通知対象の初回の有効な超過では、Actions 実行へのリンクを含む Issue が作成される。既存 Issue に悪化または回復後の再超過を記録するときも、今回の実行へのリンクを添える。
- A2: Issue 通知に失敗しても、計測結果と予算検査の合否は計測ジョブのログに残る。

## テスト設計

- I1、I2、I4、A1: `gh` をテスト用のスタブに置き換え、300秒、301秒、継続、悪化、回復、通知対象外、計測結果の欠落、通常 CI と配布 CI の両方を確認する。対象イベントの Actions 実行では、計測結果のアーティファクトと通知ジョブの起動条件を確認する。
- I3、A2: ジョブの権限と依存を検査する。予算超過で計測ジョブが失敗しても有効な計測結果を保存できることと、Issue API のエラー時にも計測ログが残ることを確認する。

## トレードオフ

通知ジョブを分けるため、通知が必要な実行ではランナーを一つ追加する。フォークからのプルリクエストも同じ300秒の予算を検査でき、Issue の書き込み権限は通知対象の実行だけが使う。

## 参考文献

- [dotfiles ADR 0128](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0128-budget-check-in-ci.md)
- [dotfiles ADR 0132](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0132-budget-check-separate-measure-and-report.md)
- [GitHub Actions の同時実行制御](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)
