# ADR 0029: 配布 CI に300秒の予算を適用し、Rust のビルドをキャッシュする

Status: superseded [{"part":"通常 CI と配布 CI が共用する予算行","by":["docs/adr/0030-report-ci-budget-violations-in-github-issues.md"]},{"part":"I1（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"},{"part":"A1（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"},{"part":"境界の表（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"},{"part":"テスト設計（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"},{"part":"トレードオフ（配布 CI の上限）","by":["docs/adr/0056-raise-the-release-ci-budget.md"],"kind":"replace"}]

## 文脈

通常 CI は、実行したジョブの計測時間の合計を300秒に制限する。配布 CI にも同じ上限を適用し、四つのターゲットを検証してから公開できるようにする。
[ADR 0013](0013-separate-adr-and-rust-ci.md)、[ADR 0024](0024-retire-intel-mac-release-artifacts.md)、[ADR 0025](0025-package-the-wasi-cli.md)

## 調査した事項

RC6 の通常 CI は、両ジョブの最初の計測ステップから予算検査まで約63秒だった。RC6 の配布 CI は、各ジョブの開始から完了までの合計が370秒だった。この値にはランナー割り当て前の待ち時間が入らない。Apple Silicon のビルドだけで109秒を使った。
[通常 CI 実行](https://github.com/tett23/ktav/actions/runs/47591262685)、[配布 CI 実行](https://github.com/tett23/ktav/actions/runs/47591272448)

GitHub Actions では、タグのワークフローも既定のブランチのキャッシュを復元できる。プルリクエストが作ったキャッシュはプルリクエストのマージ ref に限って使える。
[GitHub Actions のキャッシュ範囲](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)

## 実装すること

この決定は、[ADR 0012](0012-build-and-publish-cli-releases.md) の配布 CI を300秒の予算の対象外とする決定を置き換える。

通常 CI と配布 CI は、[予算の一覧](../budgets.md) の同じ上限を検査する。通常 CI は従来の測り方を使う。配布 CI は、版の確認ジョブで版を検証するまでの時間、各ターゲットでパッケージとチェックサムを作るまでの時間、公開を受け持つジョブでダウンロードした全アーカイブの SHA-256 を検証するまでの時間を足す。各区間の始点は、そのジョブの最初の計測ステップとする。ランナーの割り当て前の待ち時間、ジョブ後処理、配布物と計測値の Actions へのアップロード、GitHub Releases への公開自体は計測区間の外とする。

版の確認は経過秒数をジョブ出力で渡す。各ターゲットは経過秒数をターゲット固有のファイルで残す。配布 CI の最終ジョブは、各ターゲットの計測値を一つずつ読み、版の確認と最終ジョブの時間を加えて既存の予算チェッカーに渡す。値の欠落、不正な値、上限超過のいずれかがあれば失敗する。手動実行でも同じ予算を検査する。タグの実行では、ビルド、テスト、アーカイブの検証、予算検査のすべてが成功してから公開する。

通常 CI と配布 CI は、Cargo の依存取得物とビルド出力をキャッシュする。キャッシュのキーに、用途、ランナーイメージ、ターゲット、Rust コンパイラの版、ロックファイルのハッシュを使う。復元の有無にかかわらず Cargo のロック済みビルドとテストを実行する。配布 CI は既定のブランチで手動実行してキャッシュを準備できる。配布用のタグからはキャッシュを復元する。

## 不変条件

- I1: 配布 CI は、版の確認と四つのターゲットの計測値を使い、最終ジョブの時間を加えた合計が300秒以下の場合に限り予算検査に成功する。
- I2: GitHub Releases に書き込むのは、タグの実行で配布物と予算の両方の検査に合格した場合だけである。
- I3: キャッシュの有無によらず、通常 CI と配布 CI は従来の検査を実行する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 有効な計測値の合計が300秒 | 予算検査が成功する | I1 |
| 合計が301秒、計測値の欠落、または負の値 | 予算検査が失敗し、公開しない | I1、I2 |
| 手動実行で検査が成功 | Actions に配布物が残る | I2 |
| ビルドキャッシュがない | ロック済みのビルドとテストを実行する | I3 |

## 受けいれ条件

- A1: GitHub Actions のコード変更を含む通常 CI と、キャッシュを復元した配布 CI の手動実行で、300秒以下の実測値がログに表示される。
- A2: 配布 CI の手動実行は、四つのアーカイブと公開時と同じ SHA-256 検証を完了する。

## テスト設計

- I1、I2: 固定時刻とターゲット別の計測ファイルを使い、合計300秒、301秒、計測値の欠落、不正な値の終了コードを確かめる。ジョブの条件から、予算検査に失敗したタグと、成功した手動実行で公開が起きないことを確かめる。
- I3、A1、A2: GitHub Actions の通常 CI と配布 CI を動かす。配布 CI は手動で二度実行し、キャッシュの保存と復元、四つのビルドとテスト、各チェックサム、合計秒数をログで確かめる。

## トレードオフ

キャッシュがない初回や Rust の更新直後は、ビルドが長くなり予算検査が失敗することがある。手動実行で正常にビルドとテストを終えた各ターゲットはキャッシュを保存できる。タグを打つ前に再実行し、300秒以内に収まることを確認できる。

## 参考文献

- [GitHub Actions のキャッシュ範囲](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)
- [actions/cache v6.1.0](https://github.com/actions/cache/releases/tag/v6.1.0)
