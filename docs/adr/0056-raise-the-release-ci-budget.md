# ADR 0056: 配布 CI の予算を480秒に上げる

Status: superseded-pending [{"part":"rc8 のタグを打ち直す手順、A2 とそのテスト設計","by":["docs/adr/0059-verify-release-budget-on-the-next-release.md"],"kind":"replace"}]

## 文脈

配布 CI は、版の確認、四つのターゲットのビルドとテスト、配布アーカイブの検証にかかった時間の合計を、予算の上限と比べる。
上限を超えると、タグの実行は GitHub Release を公開しない。
この上限は、[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) と [ADR 0030](0030-report-ci-budget-violations-in-github-issues.md) で300秒に決めた。

v1.0.0-rc8 のタグの実行は、キャッシュを復元しても384秒かかり、公開されなかった。
rc7 から rc8 までに、`ktav font build`、`ktav font edit`、`ktav catalog sync` などが入り、ビルドとテストが長くなった。
ビルドとテストを速くする手立ては、まだ調べていない。
そのため、この ADR では、配布 CI の上限を今の計測値に余裕を足した値に上げ、リリースを止めないようにする。

## 調査した事項

配布 CI の予算の計測値は、予算検査のログの `GitHub Actions Release CI: <合計> <= <上限>` の行で読める。
次の値は、`gh run view <ID> --log` で各実行のログから読んだ。

| 実行 | イベント | キャッシュ | 合計（秒） |
| --- | --- | --- | --- |
| [47810250766](https://github.com/tett23/ktav/actions/runs/47810250766) | v1.0.0-rc7 のタグ | 復元した | 230 |
| [48457927756](https://github.com/tett23/ktav/actions/runs/48457927756) | `main` の手動実行 | 無かった | 496 |
| [48456366832](https://github.com/tett23/ktav/actions/runs/48456366832) の3回目 | v1.0.0-rc8 のタグ | 復元した | 384 |

v1.0.0-rc8 のタグの1回目と2回目の実行は、キャッシュが無く、合計がそれぞれ605秒と616秒だった。
キャッシュのキーは `Cargo.lock` のハッシュを含み (`.github/workflows/release.yml:93`)、sofel を v1.0.0-rc5 に上げたことでキーが変わった。
キャッシュを保存するのは `main` の手動実行だけなので、`main` を手動で実行してキャッシュを作り、タグの実行をやり直したのが3回目である。

3回目の各ジョブの計測値は、次のとおりである。
各ジョブの計測値は、ログの `Record` で始まる計測のステップの時刻から、同じジョブの `KTAV_CI_STARTED_AT` を引いて求めた。

| ジョブ | 計測値（秒） |
| --- | --- |
| 版の確認 | 2 |
| x86_64-unknown-linux-gnu | 123 |
| aarch64-unknown-linux-gnu | 82 |
| aarch64-apple-darwin | 152 |
| wasm32-wasip1 | 21 |

残りの4秒は、公開を受け持つジョブでアーカイブを検証した時間である。
aarch64-apple-darwin では、キャッシュを復元した後も、リリースビルドに2分1秒かかった (ログの `Finished `release` profile [optimized] target(s) in 2m 01s`)。

予算検査は、上限を `docs/budgets.md` の `GitHub Actions Release CI` の行から読む (`bin/check-release-ci-budget` が `bin/check-ci-budget 'GitHub Actions Release CI'` を呼び、`bin/check-ci-budget:8` が `docs/budgets.md` を渡す)。
上限の値は、スクリプトとワークフローに書かれていない。
`tests/release-ci-budget.sh` は、本物の `docs/budgets.md` を読んで、合計300秒で成功し、301秒で失敗することを確かめる (31-59 行目)。
`tests/budget-issues.sh` は、自分で書いた予算の一覧の行を使い (61-62 行目)、`docs/budgets.md` を読まない。

## 実装すること

`docs/budgets.md` の `GitHub Actions Release CI` の行の値を、300から480に変える。
同じ行の ADR の列の `ADR 0029 A1` を、この ADR の I1 へのリンクに置き換え、`ADR 0030 I4` は残す。
通常 CI の `GitHub Actions CI` の行は、300のままにする。

480秒は、rc8 のキャッシュを復元した実行の384秒に、その4分の1の96秒を足した値である。
キャッシュが無い実行は、この上限でも超えることがある。
その場合は、[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) のトレードオフのとおり、`main` の手動実行でキャッシュを作ってから、タグの実行をやり直す。

この ADR は、次の部分を置き換える。

- [ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) の、配布 CI の上限の値を決めた部分と、それを確かめる部分。
  I1 と A1、境界の表の300秒と301秒の行、テスト設計の I1 と I2 の300秒と301秒、トレードオフの「300秒以内」である。
  配布 CI では、300秒を480秒、301秒を481秒と読む。
  A1 の通常 CI の分は、300秒のままである。
- [ADR 0030](0030-report-ci-budget-violations-in-github-issues.md) の「実装すること」の「上限はどちらも300秒とする」のうち、配布 CI の上限の値。
  配布 CI の上限は480秒とし、通常 CI の上限は300秒のままである。

[ADR 0030](0030-report-ci-budget-violations-in-github-issues.md) の I1 と I2 が述べる性質 (上限を超えたら Issue を作り、上限以内なら作らない) は変えない。
I1, I2、境界の表、テスト設計、トレードオフの「300秒」は、その予算の上限と読む。
`tests/budget-issues.sh` は、自分で書いた予算の一覧の上限300でこの性質を確かめるので、値も名前も変えない。

`tests/release-ci-budget.sh` の二つのテストを、新しい上限で確かめるように変え、名前をこの ADR の番号に付け直す。

- `adr0029_i1_accepts_300_seconds` を `adr0056_i1_accepts_479_and_480_seconds` にし、合計479秒と480秒で成功することを確かめる。
- `adr0029_i1_i2_rejects_301_seconds` を `adr0056_i1_adr0029_i2_rejects_481_seconds` にし、合計481秒で失敗することを確かめる。

[ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) の I1 のうち、計測値の欠落と不正な値で失敗する部分は変えない。
そのため、`adr0029_i1_i2_rejects_missing_or_invalid_measurements` の名前は変えない。

仕様書の「リリース」の節の、Release ワークフローの合計の上限の300秒を480秒に直し、同じ節の ADR のリンクの並びにこの ADR を足す。
README の「Releases」の節の300秒も480秒に直し、この ADR へのリンクを足す。
仕様書の「CI」の節の、通常 CI の300秒は変えない。

実装を `main` に入れた後、リモートと手元の `v1.0.0-rc8` のタグを消す。
実装を含む `main` のコミットに、英語のリリースノートを注釈に書いた `v1.0.0-rc8` のタグを打ち直して push する。
リリースノートは、タグの注釈から作られる (`.github/workflows/release.yml:270` の `--notes-from-tag`)。
`Cargo.toml` の版は `1.0.0-rc8` のままにする。
今の `v1.0.0-rc8` のタグのコミットの `docs/budgets.md` は300のままで、その実行をやり直しても新しい上限は読まれないためである。
`v1.0.0-rc8` の GitHub Release はまだ無いので、打ち直しで消える公開物は無い。

## 実装しないこと

- 配布 CI のビルドとテストを速くすること。
  リリースビルドの設定、テストの分け方、ターゲットごとの並べ方は、別の ADR で調べて決める。
- 計測の区間と測り方を変えること。
  [ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md) の測り方のままにする。
- キャッシュが無い実行も上限に収めること。
  キャッシュが無い実行の合計は、rc8 で605秒と616秒、`main` の手動実行で496秒だった。
  これを収める上限は、キャッシュを復元した実行の遅れを見逃すほど大きくなる。
- 通常 CI の上限を変えること。

## 型とデータ構造

合計と各ジョブの計測秒数は同じ単位で扱う。

```text
ReleaseTimes = {versionSeconds: Nat, targetSeconds: [Nat; 4], finalSeconds: Nat}
Verdict = WithinLimit | OverLimit | MissingMeasurement
```

## 不変条件

- I1: 配布 CI の予算検査は、版の確認、四つのターゲット、最終ジョブの計測値の合計が480秒以下のときに成功し、481秒以上のときに失敗する。
- I2: 通常 CI の予算検査は、合計が300秒以下のときに成功し、301秒以上のときに失敗する。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 配布 CI の合計が479秒 | 予算検査が成功する | I1 |
| 配布 CI の合計が480秒 | 予算検査が成功する | I1 |
| 配布 CI の合計が481秒 | 予算検査が失敗し、超過の記録を残す | I1 |
| 通常 CI の合計が300秒 | 予算検査が成功する | I2 |
| 通常 CI の合計が301秒 | 予算検査が失敗する | I2 |

## 受けいれ条件

- A1: I1 と I2 のテストが、通常 CI の `rust` ジョブで通る。
- A2: 打ち直した `v1.0.0-rc8` のタグの実行で、キャッシュを復元して予算検査が成功し、GitHub Release が公開される。

## テスト設計

A1 は通常 CI の rust ジョブのログから二つの境界テストの結果を確認する。

- I1: `tests/release-ci-budget.sh` で、ターゲットの計測値を変えて合計を479秒、480秒、481秒にし、`bin/check-release-ci-budget` の成否を確かめる。
  テストは本物の `docs/budgets.md` を読む。
  実装の前に失敗するのは、479秒と480秒のテストだけである。
  481秒のテストと I2 のテストは、実装の前も後も通り、上限を取り違えたときに失敗する。
- I2: 同じファイルに `adr0056_i2_normal_ci_accepts_300_and_rejects_301_seconds` を足す。
  テストの固定の経過10秒 (`tests/release-ci-budget.sh:10`、15 行目) に合わせ、`KTAV_CI_PREVIOUS_SECONDS` を290と291に明示して与える。
  `bin/check-ci-budget 'GitHub Actions CI'` を本物の `docs/budgets.md` で、合計300秒と301秒で動かし、成否を確かめる。
  通常 CI の `rust` ジョブは `KTAV_CI_PREVIOUS_SECONDS` を環境に持つ (`.github/workflows/adr.yml:102`) ので、テストは値を上書きする。
- A2: 実装を `main` に入れた後、`main` の手動実行でキャッシュがあることを確かめ、`v1.0.0-rc8` のタグを打ち直す。
  タグの実行の予算検査のログの行と、`gh release view v1.0.0-rc8` で公開されたことを確かめる。
  キャッシュが無くて超えたときは、`main` を手動で実行してから、タグの実行をやり直す。

## トレードオフ

- 利点:
  - 今の機能のままで、キャッシュを復元した配布 CI が上限に収まり、リリースを公開できる。
  - 計測、通知、公開の条件は変わらないので、ワークフローとスクリプトを変えずに済む。
- 欠点:
  - 配布 CI が長くなっても、480秒までは予算違反として記録されない。
  - rc7 から rc8 で合計が154秒増えたので、同じ速さで機能が増えると、また上限を超える。
    そのときは、上限を上げる前に、ビルドとテストを速くする手立てを調べる。
  - キャッシュが無い実行は、上限を超えたままである。
    依存を上げた後のリリースでは、`main` の手動実行が一度要る。

## 参考文献

- [配布 CI の実行 48456366832 (v1.0.0-rc8)](https://github.com/tett23/ktav/actions/runs/48456366832)
- [配布 CI の実行 48457927756 (`main` の手動実行)](https://github.com/tett23/ktav/actions/runs/48457927756)
- [配布 CI の実行 47810250766 (v1.0.0-rc7)](https://github.com/tett23/ktav/actions/runs/47810250766)
- [予算違反の Issue #77](https://github.com/tett23/ktav/issues/77)
