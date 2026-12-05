# ADR 0013: ADR の検査と Rust の CI ジョブを分ける

Status: proposed

## 文脈

CI の結果から、文書の検査と Rust のビルド・テストの結果を個別に確認できるようにする。文書だけを変更した場合は、文書の検査を実行するランナーだけを割り当て、待ち時間を短縮する。[ADR 0009](0009-ci-and-time-budget.md) で決めた通常 CI の上限は 300 秒とする。

## 調査した事項

GitHub Actions は `needs` で前のジョブの出力を渡せる。ジョブの `if` が偽の場合、GitHub はそのジョブをスキップする。Aleph と sofel は変更パスの判定結果を使い、文書だけの差分ではアプリケーションやライブラリのジョブをスキップする。
[ジョブ間の出力](https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/pass-job-outputs)、[ジョブの実行条件](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-jobs-with-conditions)

## 実装すること

`main` への push と pull request では `adr` を実行し、ADR の状態、記録の変更不可、文書から ADR へのリンクを検査する。同じジョブで変更パスを判定し、差分が文書だけの場合や `Cargo.toml` がない場合は `rust` をスキップする。`README`、`CONTRIBUTING`、`LICENSE` とそれぞれの拡張子付きファイル、`docs/` の標準の文書パスを文書扱いする。ビルドやテストの入力はコードと同様に扱う。ルートの `LICENSE` は Rust のテストの入力である。

差分には追加、削除、改名前後のパスを含める。差分を確定できず `Cargo.toml` がある場合は Rust の検査を実行する。`rust` は `adr` が成功し、Rust の検査が必要な場合に、整形、ロック済みのビルドとテストを行う。

各ジョブに 5 分の打ち切りを設定する。300 秒の予算は、実行した各ジョブの最初のステップから予算検査までの経過秒数の合計に適用する。ジョブをランナーに割り当てる前の待ち時間は計測に含めない。`adr` は自身の時間を記録し、`rust` は自身の時間との合計を検査する。計測には dotfiles の `bin/budget-check --measure-to` を使い、上限超過または計測値の欠落でジョブを失敗させる。

## 実装しないこと

リリース用の処理は [ADR 0012](0012-build-and-publish-cli-releases.md) で扱う。

## 不変条件

- I1: push と pull request では、変更の種類によらず `adr` が文書と記録を検査する。
- I2: `Cargo.toml` があり、文書以外の変更を含むか差分を確定できない場合、`adr` が成功した後に `rust` を実行する。
- I3: 文書だけの差分では、ランナーを使用する検査ジョブは `adr` だけである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `README.md` と `docs/specifications.md` だけの変更 | `adr` を実行する | I1, I3 |
| `src/` の変更、設定の変更、または Rust ファイルの削除 | `adr` と `rust` を実行する | I1, I2 |
| `Cargo.toml` があり、Git の比較元が利用できない | `adr` と `rust` を実行する | I1, I2 |

## 受けいれ条件

- A1: 文書だけの PR で `adr` が成功し、`rust` がスキップされる。コードまたはワークフローを変更した PR では両方のジョブの結果が表示される。
- A2: 通常 CI の実行時間の合計は 300 秒以内でなければならない。実行したジョブの計測値を足し、上限と結果を CI ログに出す。

## テスト設計

- I1、I2、I3、A1: 文書だけ、文書とコード、削除、改名、比較元なしの差分で判定を確かめる。GitHub の PR で文書だけの差分とワークフロー変更の差分を動かす。
- A2: 300 秒と 301 秒の合計、前のジョブの計測値が欠けた場合で終了コードを確かめる。GitHub の実行で、文書だけの差分には `adr` の計測値が、Rust の検査を含む差分には合計が表示されることを確かめる。

## トレードオフ

差分の判定を `adr` に置くと、文書の変更でランナーを追加せずに済む。Rust を含む変更では、`adr` の成功後に別のランナーでビルドとテストを始める。

## 参考文献

- [GitHub Actions のワークフロー構文](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)
- [dotfiles ADR 0128](https://github.com/tett23/dotfiles/blob/369d62ff112cc6bbc49513e22cd4bafa60c0a907/docs/adr/0128-budget-check-in-ci.md)
