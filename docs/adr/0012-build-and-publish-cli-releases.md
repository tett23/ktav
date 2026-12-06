# ADR 0012: GitHub Actions で CLI をビルドして配布する

Status: superseded [{"part":"公開するネイティブの配布先","by":["docs/adr/0024-retire-intel-mac-release-artifacts.md"]},{"part":"WASI 向けの配布","by":["docs/adr/0025-package-the-wasi-cli.md"],"kind":"supplement"},{"part":"配布 CI の300秒予算の適用範囲","by":["docs/adr/0029-limit-release-ci-and-cache-rust-builds.md"]}]

## 文脈

ktav の利用者が、Rust を事前に用意せずに CLI をインストールできるようにする。通常の CI では、実行ファイルのビルドとテストの結果を個別に確認できるようにする。

## 調査した事項

[ADR 0009](0009-ci-and-time-budget.md) に基づく CI では、`cargo test` がテスト用ターゲットのコンパイルも行う。GitHub の標準ランナーには Linux x86-64、macOS arm64、macOS x86-64 がある。`gh release create --verify-tag` は、GitHub にタグがない場合に失敗する。
[GitHub の標準ランナー](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)、[GitHub CLI のリリース作成](https://cli.github.com/manual/gh_release_create)

## 実装すること

通常の CI では、既存の Rust 検査に `cargo build --workspace --locked --all-targets` を追加し、ビルドとテストを個別のステップにする。文書だけの変更では Rust の検査を省く。300 秒の予算は通常の CI に適用する。

GitHub Releases の CLI 配布は別のワークフローで行う。メンテナーは `Cargo.toml` のバージョンに `v` を付けた注釈付きタグを `main` の履歴に打ち、注釈に英語のリリースノートを書く。プレリリースのバージョンには `-rc` などの接尾辞を使う。ワークフローは Linux x86-64 と macOS arm64・x86-64 の各ランナーでロック済みの依存関係を使ってリリースビルドとテストを行う。

各配布ファイルには `ktav`、`LICENSE`、`README.md` を収録し、アーカイブと SHA-256 を GitHub Releases に添付する。配布用ワークフローを手動で起動した場合は、同じビルド、テスト、パッケージ化を行い、成果物を Actions に保存する。

## 実装しないこと

crates.io への配布とカタログの公開はこのワークフローの対象外とする。

## 不変条件

- I1: `main` の履歴にある、Cargo のバージョンに一致する注釈付きタグの実行で、すべての配布先のビルドとテストが成功した場合だけ公開する。
- I2: 配布アーカイブすべてに、対応する SHA-256 を添付する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `v0.1.0-rc` と一致する Cargo バージョン | プレリリースとして公開する | I1 |
| 手動実行、バージョン不一致、またはテスト失敗 | GitHub Releases へ公開しない | I1 |
| 三つのプラットフォームでパッケージ化に成功 | 三つのアーカイブと対応する SHA-256 がそろう | I2 |

## 受けいれ条件

- A1: 通常の CI に、ビルドとテストのステップが表示される。
- A2: メンテナーが手動で配布アーカイブを検証でき、タグの実行では同じ成果物をリリースとして公開できる。

## テスト設計

- A1: ロック済みの依存関係でビルドとテストを実行し、ワークフローの Rust 検査に両方が含まれることを確認する。
- I1、I2、A2: バージョンの一致と不一致、注釈の有無、配布先ごとのアーカイブと SHA-256 を確かめる。Actions の手動実行でバイナリを取得して起動する。タグで公開した場合は、種別と添付ファイルを GitHub Releases で確認する。

## トレードオフ

ネイティブランナーでビルドとテストを実行すると、配布するバイナリと同じ環境で動作を確認できる。プラットフォームごとのビルドを通常の CI から分けることで、配布時の処理時間を 300 秒の予算に含めずに済む。

## 参考文献

- [GitHub Actions のワークフロー構文](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)
- [GitHub CLI のリリース作成](https://cli.github.com/manual/gh_release_create)
