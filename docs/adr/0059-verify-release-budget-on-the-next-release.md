# ADR 0059: 配布 CI の受けいれ確認を次のリリースで行う

Status: superseded [{"part":"受けいれ条件の確かめ方","by":["docs/adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md"],"kind":"supplement"}]

## 文脈

[ADR 0056](0056-raise-the-release-ci-budget.md) は、配布 CI の上限を 480 秒に上げ、`v1.0.0-rc8` のタグを打ち直して公開を確認する。当時の確認方法は、既存の rc8 を公開し直す作業を前提としていた。指示者は rc8 の打ち直しを作業対象から外した。予算を引き上げた変更を検証するには、新たに公開するリリースを使う必要がある。

## 調査した事項

配布 CI の予算変更は [PR #80](https://github.com/tett23/ktav/pull/80) で `main` に入った。通常 CI は 300 秒、配布 CI は 480 秒を境界テストで確認する。[ADR 0052](0052-fuzz-ktav-input-parsers.md) の A4 は通常 CI と配布 CI の両方に 300 秒を使う。配布 CI の上限は、その後の [ADR 0056](0056-raise-the-release-ci-budget.md) で変更された。

[ADR 0052](0052-fuzz-ktav-input-parsers.md) の実装 PR の通常 CI は 70 秒だった。索引のテスト修正を取り込んだ後の `main` の手動配布 CI は、4 ターゲットのビルドとテストを終え、合計 468 秒で 480 秒の検査を通過した。この実測値は [ADR 0052](0052-fuzz-ktav-input-parsers.md) の A4 に書かれた旧上限 300 秒を超える。 [通常 CI](https://github.com/tett23/ktav/actions/runs/49080245819) [配布 CI](https://github.com/tett23/ktav/actions/runs/49091196297)

## 実装すること

[ADR 0056](0056-raise-the-release-ci-budget.md) のタグを打ち直す手順と A2 を、今後メンテナーが公開する最初の新規リリースで検証する手順に置き換える。そのリリースには、480 秒の予算検査を含む `main` のコミットを使う。タグの配布 CI で、対象ごとのキャッシュ復元、計測時間の合計、予算検査の成功、GitHub Release の公開を確認する。実行 URL と確認した値を [ADR 0056](0056-raise-the-release-ci-budget.md) の実装 PR に記録する。

[ADR 0052](0052-fuzz-ktav-input-parsers.md) の A4 では、検査する予算の値を `docs/budgets.md` の該当行から取る。通常 CI と配布 CI の測定はそれぞれ行い、この ADR を採択する時点の上限は通常 CI が 300 秒、配布 CI が 480 秒である。定期実行の受けいれ条件は従来どおり適用する。

## 実装しないこと

- 既存のタグと公開済みの成果物を更新すること。
- 配布 CI の予算の値、計測区間、キャッシュのキーを変えること。

## 不変条件

なし。リリースに伴う確認の時期と、確認で参照する予算表を定める。

## 受けいれ条件

- A1: [ADR 0056](0056-raise-the-release-ci-budget.md) を含む次の新規リリースで、キャッシュ復元、480 秒以下の総計、予算検査の成功、GitHub Release の公開を確認できる。
- A2: [ADR 0052](0052-fuzz-ktav-input-parsers.md) の通常 CI と配布 CI の計測を、それぞれの実行で参照した `docs/budgets.md` の上限と照合できる。

## テスト設計

- A1 はリリース後に、Actions の対象ごとのキャッシュ復元ログと最終予算検査ログを読む。該当するタグと Release の公開を `gh release view` で照合する。
- A2 は通常 CI と配布 CI のログの計測値と上限を、各コミットの `docs/budgets.md` の行と照合する。

## トレードオフ

境界テストと次の新規リリースの実測は、別の日になることがある。実測が完了するまでは、公開の確認を要する受けいれ条件を保留する。

## 参考文献

- [ADR 0056 の実装 PR](https://github.com/tett23/ktav/pull/80)
- [ADR 0052 の実装 PR](https://github.com/tett23/ktav/pull/86)
