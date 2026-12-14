# ADR 0068: CI で確かめる受けいれ条件を待たずに採択し、満たさないときは Issue を立てる

Status: accepted-pending

## 文脈

受けいれ条件の中には、CI の実行を待たないと確かめられないものがある。[ADR 0059](0059-verify-release-budget-on-the-next-release.md) の A1 と A2 は、次の新規リリースの配布 CI を読むまで確かめられない。そのため、実装を終えた [ADR 0059](0059-verify-release-budget-on-the-next-release.md) が `accepted-pending` のまま残っている。メンテナーは、CI とベンチマークの結果を待たずにこうした ADR を採択し、条件を満たさなかったときに Issue が自動で立つようにすると決めた。

しかし、今の CI は、条件を満たさない結果の一部しか Issue にしない。予算の超過は [ADR 0030](0030-report-ci-budget-violations-in-github-issues.md) の仕組みが `budget-violation` の Issue に記録する。一方で、配布 CI のジョブの失敗、Rust のビルドキャッシュの未復元、GitHub Release の未公開と、定期の fuzz の失敗は、Actions の結果に残るだけである。この ADR は、これらを Issue に記録する仕組みを足し、記録先のある受けいれ条件を採択の条件から外す。

## 調査した事項

配布 CI (`.github/workflows/release.yml`) で、失敗が Actions の結果にしか残らないのは、`version`、`build`、`publish` の三つのジョブである。`build` はビルドターゲット四つの行列で、`Restore Rust build cache` の段 (`id: rust_cache`) に `continue-on-error: true` を付けている。このため、キャッシュを復元できなくてもジョブは失敗しない。この段は `key` だけを指定し、`restore-keys` を持たない。キャッシュを保存するのは、`main` での `workflow_dispatch` の実行だけである。`publish` は成果物のハッシュを照合し、`bin/check-release-ci-budget` で予算を確かめ、タグの push のときだけ `gh release create` で公開する。

予算の超過は、すでに Issue に記録されている。配布 CI の `report-budget` ジョブは `issues: write` の権限を持ち、`budget-report.yml` を呼ぶ。`budget-report.yml` は、`contents: read` と `issues: write` の権限で、dotfiles の固定コミットの `bin/budget-check --report-from` を動かす。このスクリプトのテスト (`tests/budget-issues.sh`) は、偽の `gh` を `PATH` に置き、`label create`、`issue list`、`issue create`、`issue comment` の引数を確かめている。2026-12-14 の時点で、配布 CI の予算の Issue [#77](https://github.com/tett23/ktav/issues/77) が開いている。

定期の fuzz (`.github/workflows/fuzz-scheduled.yml`) は、失敗を記録するジョブを持たない。このワークフローは、月曜と木曜の 03:23 (UTC) の定期の実行と `workflow_dispatch` で動く。fuzz の対象 11 個の行列で、それぞれ `sh fuzz/run.sh <fuzz の対象> 600` を動かし、ジョブを 30 分で打ち切る。権限は `contents: read` だけである。

通常 CI (`.github/workflows/adr.yml`) の `rust` ジョブは、`Test budget checks and issue reporting` の段で `sh tests/release-ci-budget.sh` と `sh tests/budget-issues.sh` を動かす。仕様書は、[ADR 0059](0059-verify-release-budget-on-the-next-release.md) の手順を、「リリース」の節と「CI」の節の二か所に書いている。

## 実装すること

### 受けいれ条件の扱い

満たさない結果を Issue に記録する仕組みがある受けいれ条件は、ADR の採択と実装の完了を待たせない。その仕組みは、この ADR が定める `ci-failure` の Issue (配布 CI と定期の fuzz) と、[ADR 0030](0030-report-ci-budget-violations-in-github-issues.md) の予算の Issue の二つである。これらで確かめる条件のほかを満たした ADR は、その条件の結果を待たずに `accepted` (後の ADR が変えた ADR では `superseded`) にする。満たさない結果が Issue に記録されたら、メンテナーが直す。記録の仕組みが無い条件 (ベンチマークの記録だけで確かめる条件など) は、この扱いの外にある。

この ADR の実装を終えるプルリクエストで、[ADR 0059](0059-verify-release-budget-on-the-next-release.md) のステータスを `superseded [{"part":"受けいれ条件の確かめ方","by":["docs/adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md"],"kind":"supplement"}]` にする。[ADR 0059](0059-verify-release-budget-on-the-next-release.md) の A1 と A2 はそのまま残り、次の新規リリースの配布 CI で、`ci-failure` の Issue と予算の Issue が見張る。

### Issue を立てるスクリプト

`bin/report-ci-failure` を POSIX sh で足す。このスクリプトは、種類 (`release` か `fuzz`)、名前、失敗の項目のファイルの三つの引数を取る。名前は、`release` ではタグの名前、`fuzz` では fuzz の対象の名前である。失敗の項目のファイルは、空白でない文字を含む一行を一つの項目として読み、空行と空白だけの行を読み飛ばす。

Issue の題と本文は、引数と環境変数から決まる。題は、`release` では `配布 CI の確認の失敗: <名前>`、`fuzz` では `定期の fuzz の失敗: <名前>` とする。本文は、失敗の項目の箇条書き、コミットの SHA (`GITHUB_SHA`)、Actions の実行の URL (`$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID`) を含む。

スクリプトは、`gh` を次の順で呼ぶ。

1. `gh label create ci-failure --color B60205 --description <説明> --force` で、ラベルを作るか、既にあれば上書きする。
2. `gh issue list --state open --label ci-failure --search "<題> in:title" --json number,title` で、開いた Issue を探す。
3. 返った Issue のうち、題が完全に一致するものがあれば、番号の最も小さいものに `gh issue comment <番号> --body <本文>` でコメントする。無ければ、`gh issue create --title <題> --label ci-failure --body <本文>` で作る。

スクリプトは、次の入力では `gh` を呼ばない。失敗の項目が無いときは、終了コード 0 で終わる。`--help` を一つだけ渡したときは、ヘルプを標準出力に書き、終了コード 0 で終わる。種類が `release` と `fuzz` のどちらでもないとき、引数が三つでないとき (`--help` だけのときを除く)、失敗の項目のファイルを読めないとき、四つの環境変数のどれかが空のときは、0 でない終了コードで終わる。`gh` が失敗したときは、その時点で 0 でない終了コードで終わる。

### 配布 CI

配布 CI の `build` の各ビルドターゲットは、キャッシュの復元の結果を `release-check-<ビルドターゲット>` のアーティファクトに残す。中身は一行で、`steps.rust_cache.outcome` が `success` で、かつ `steps.rust_cache.outputs.cache-hit` が `true` のときに `hit`、それ以外のときに `miss` とする。この段とアップロードの段は `if: ${{ !cancelled() }}` で動かす。配布物のアーティファクト (`ktav-<ビルドターゲット>`) には入れない。

配布 CI に `report-release-check` のジョブを足す。このジョブは `needs: [version, build, publish]` を持ち、`if: ${{ !cancelled() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/') }}` で動く。名前には `github.ref_name` を使う。ジョブは次の項目を調べ、満たさないものを一行ずつ失敗の項目のファイルに書いてから、`bin/report-ci-failure release <名前> <ファイル>` を動かす。

- `version`、`build`、`publish` の `needs.<ジョブ>.result` が `success` である。
- 四つのビルドターゲットのそれぞれで、`release-check-<ビルドターゲット>` のアーティファクトがあり、中身が `hit` である。
- `gh release view <名前>` が成功する。

このジョブの権限は `contents: read` と `issues: write` とし、`timeout-minutes` は 5 とする。ジョブは、実行のコミットの ktav をチェックアウトし、`bin/report-ci-failure` だけを動かす。ktav のビルド、テスト、計測、`cargo` は動かさない。予算の超過は、これまでどおり `report-budget` が予算の Issue に記録する。

### 定期の fuzz

定期の fuzz の `fuzz` ジョブの各 fuzz の対象は、`job.status` を `fuzz-result-<fuzz の対象>` のアーティファクトに一行で残す。この段とアップロードの段は `if: ${{ !cancelled() }}` で動かす。インストール、ビルド、実行のどの段の失敗でも、`job.status` は `failure` になる。

定期の fuzz に `report-fuzz-failure` のジョブを足す。このジョブは `needs: fuzz` を持ち、`if: ${{ !cancelled() && (github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main')) }}` で動く。ジョブは、11 の fuzz の対象のそれぞれで、アーティファクトが無いか、中身が `success` でないとき、その対象の失敗の項目を書いて `bin/report-ci-failure fuzz <fuzz の対象> <ファイル>` を動かす。30 分の打ち切りで結果を残せなかった対象は、アーティファクトが無いので失敗に数える。権限、`timeout-minutes`、動かすものの制限は、配布 CI の `report-release-check` と同じにする。

### 通常 CI

通常 CI の `rust` ジョブの `Test budget checks and issue reporting` の段で、`sh tests/report-ci-failure.sh` も動かす。

### 文書

仕様書の「リリース」の節にある [ADR 0059](0059-verify-release-budget-on-the-next-release.md) の段落を、配布 CI が失敗を `ci-failure` の Issue に記録する手順に書き換える。「CI」の節には、`ci-failure` の Issue、定期の fuzz の失敗の記録、受けいれ条件の扱いを足し、[ADR 0059](0059-verify-release-budget-on-the-next-release.md) の段落をそれに合わせる。どの段落にも、この ADR へのリンクを付ける。

## 実装しないこと

- GitHub Issues のほかの宛先への通知。
- Issue を自動で閉じること。閉じるのはメンテナーが行う。
- 予算の Issue の仕組み ([ADR 0030](0030-report-ci-budget-violations-in-github-issues.md)) を変えること。
- 通常 CI (`adr.yml`) の失敗を Issue にすること。通常 CI の結果はプルリクエストで見える。
- ベンチマークの記録を見張る仕組み。今の ktav には、記録だけで確かめる受けいれ条件が無い。
- キャッシュの保存の条件と、既存のタグと公開済みの成果物を変えること。

## CLI の呼び出しとヘルプ

```
bin/report-ci-failure <release|fuzz> <名前> <失敗の項目のファイル>
```

```
$ bin/report-ci-failure --help
Usage: bin/report-ci-failure <release|fuzz> <name> <failures-file>

Open or update a ci-failure issue for a failed release check or scheduled fuzz run.
Each line of <failures-file> with a non-blank character is one failed check.
A file without such lines does nothing.
An open ci-failure issue with the same title gets a comment instead of a new issue.
Requires GITHUB_SHA, GITHUB_SERVER_URL, GITHUB_REPOSITORY and GITHUB_RUN_ID.
```

## 不変条件

- I1: 失敗の項目が無いとき、`bin/report-ci-failure` は `gh` を一度も呼ばず、終了コード 0 で終わる。
- I2: 失敗の項目が一つ以上あり、`gh issue list` が題の完全に一致する Issue を返さないとき、`gh label create` を一度、`gh issue create` を一度だけ呼び、その本文はすべての項目、コミットの SHA、実行の URL を含む。
- I3: 失敗の項目が一つ以上あり、`gh issue list` が題の完全に一致する Issue を一つ以上返すとき、`gh issue create` を呼ばず、番号の最も小さい Issue に、I2 と同じ本文で `gh issue comment` を一度だけ呼ぶ。
- I4: 種類が `release` と `fuzz` のどちらでもないとき、引数が三つでないとき (`--help` だけのときを除く)、失敗の項目のファイルを読めないとき、四つの環境変数のどれかが空のとき、`gh` を呼ばずに 0 でない終了コードで終わる。
- I5: `gh` のどれかの呼び出しが失敗したとき、後の `gh` を呼ばずに 0 でない終了コードで終わる。
- I6: `issues: write` を持つジョブの集合は、`release.yml` では `{report-budget, report-release-check}`、`fuzz-scheduled.yml` では `{report-fuzz-failure}` に等しい。`report-release-check` と `report-fuzz-failure` の `run` には `cargo` が無く、`report-budget` は `budget-report.yml` を呼ぶ。
- I7: `report-release-check` と `report-fuzz-failure` の `needs` と `if` は「実装すること」の式に等しく、`release-check-<ビルドターゲット>` と `fuzz-result-<fuzz の対象>` のアップロードは `if: ${{ !cancelled() }}` を持ち、`ktav-<ビルドターゲット>` のアーティファクトの `path` は結果のファイルを含まない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空のファイル | `gh` を呼ばない、終了コード 0 | I1 |
| 空行と空白だけの行のファイル | `gh` を呼ばない、終了コード 0 | I1 |
| 項目が一つ、一致する Issue なし | Issue を一つ作る | I2 |
| 項目が三つ、一致する Issue なし | 三つの項目を本文に持つ Issue を一つ作る | I2 |
| 項目が一つ、題が前方一致だけの Issue が一つ | Issue を一つ作る | I2 |
| 項目が一つ、一致する Issue が一つ | その Issue にコメントを一つ足す | I3 |
| 項目が一つ、一致する Issue が二つ (3 番と 7 番) | 3 番にコメントを一つ足す | I3 |
| `--help` だけ | ヘルプを書く、`gh` を呼ばない、終了コード 0 | I4 |
| 種類が `nightly` | `gh` を呼ばない、0 でない終了コード | I4 |
| 引数が二つ | `gh` を呼ばない、0 でない終了コード | I4 |
| ファイルが無い | `gh` を呼ばない、0 でない終了コード | I4 |
| `GITHUB_RUN_ID` が空 | `gh` を呼ばない、0 でない終了コード | I4 |
| `gh issue list` が失敗 | `issue create` と `issue comment` を呼ばない、0 でない終了コード | I5 |
| `release.yml` と `fuzz-scheduled.yml` | `issues: write` のジョブの集合が決まりのとおり | I6 |
| `release.yml` と `fuzz-scheduled.yml` | 報告のジョブの条件とアーティファクトが決まりのとおり | I7 |

## 受けいれ条件

- A1: I1 から I7 のテストが、通常 CI の `rust` ジョブで通る。
- A2: 仕様書の「リリース」の節と「CI」の節に、`ci-failure` の Issue と受けいれ条件の扱いが、この ADR へのリンクとともに書かれ、[ADR 0059](0059-verify-release-budget-on-the-next-release.md) の手動の手順が残っていない。

この ADR は、自分の決まりに従い、配布 CI と定期の fuzz の実際の実行を受けいれ条件にしない。

## テスト設計

- I1 から I5: `tests/report-ci-failure.sh` で、`PATH` の先頭に偽の `gh` を置いて `bin/report-ci-failure` を動かす。偽の `gh` は、`tests/budget-issues.sh` と同じく、呼ばれた引数を記録し、`issue list` には境界の表の行ごとに用意した JSON を返す。テストは、記録した呼び出しの回数と引数、終了コード、本文の中身を確かめる。テストの名前は `ADR 0068 I1: ...` の形にする。
- I6 と I7: 同じテストのファイルで、`yq` (mikefarah 版) で二つの workflow の YAML を読み、ジョブの権限、`needs`、`if`、`run`、`uses`、アップロードの段の `if` と `path` を確かめる。GitHub の Ubuntu ランナーに `yq` があるかは未確認であり、無ければ実装で通常 CI に入れる段を足す。
- A1: 上のテストを、通常 CI の `rust` ジョブの `Test budget checks and issue reporting` の段から動かす。
- A2: 仕様書の二つの節とリンクを目で確かめる。

## トレードオフ

採択の時点では、配布 CI と定期の fuzz の条件を満たすかは分からない。満たさなかったときは、採択の後に Issue で知ることになる。代わりに、外の出来事 (次のリリースや定期の実行) を待つ ADR が `accepted-pending` に残り続けることを避けられる。

キャッシュの未復元は、ビルドが成功していても失敗の項目になる。`main` での手動実行でキャッシュを用意しないままタグを打つと、Issue が立つ。これは [ADR 0059](0059-verify-release-budget-on-the-next-release.md) の A1 が求める確認であり、手順の漏れを知らせる。

`ci-failure` の Issue は、タグか fuzz の対象ごとに一つ開く。同じ対象の失敗が続けば一つの Issue にコメントが積もり、別の対象の失敗は別の Issue になる。

## 参考文献

- [ADR 0030](0030-report-ci-budget-violations-in-github-issues.md)
- [ADR 0052](0052-fuzz-ktav-input-parsers.md)
- [ADR 0056](0056-raise-the-release-ci-budget.md)
- [ADR 0059](0059-verify-release-budget-on-the-next-release.md)
- [GitHub CLI manual: gh issue create](https://cli.github.com/manual/gh_issue_create)
- [GitHub CLI manual: gh label create](https://cli.github.com/manual/gh_label_create)
- [actions/cache の cache-hit の出力](https://github.com/actions/cache#outputs)
