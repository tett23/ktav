# ADR 0024: Linux AArch64 向けの配布を追加し、Intel Mac 向けの配布を終了する

Status: accepted-pending

## 文脈

[ADR 0012](0012-build-and-publish-cli-releases.md) は Linux x86-64、macOS Apple silicon、macOS Intel の CLI 配布物を公開する。
今後のリリースでは Linux AArch64 向けを加え、Intel Mac 向けの配布を終了する。

## 調査した事項

既存の Release ワークフローは、`x86_64-apple-darwin` をビルド行列と公開時のアーカイブ検証に含めている。
GitHub は公開リポジトリ向けに Linux Arm64 の `ubuntu-22.04-arm` ランナーを提供する。

## 実装すること

Release ワークフローのビルド、テスト、パッケージ化、公開のネイティブの対象を `x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin` にする。
Linux AArch64 のビルドとテストは、Linux x86-64 と同じ Ubuntu 22.04 系の `ubuntu-22.04-arm` ランナーで実行する。
注釈付きタグの push による実行ですべてのビルドとテストが成功したときに、対応するアーカイブと SHA-256 を添えたリリースを公開する。
README と仕様書で配布先を案内する。

## 実装しないこと

既存のタグと公開済みの配布物の削除、ソースからのビルドに関する対応範囲の変更は対象外とする。

## 不変条件

- I1: ネイティブのビルド行列と公開の対象はいずれも Linux x86-64、Linux AArch64、macOS Apple silicon の三つである。
- I2: 公開するアーカイブごとに SHA-256 があり、内容が一致することを公開前に確かめる。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 三つのネイティブターゲットが成功 | 三つのアーカイブと SHA-256 を公開する | I1、I2 |
| いずれかの配布物またはチェックサムが欠ける | 公開処理が失敗する | I2 |

## 受けいれ条件

- A1: Release ワークフローのビルド行列と公開時に検査するアーカイブが同じ三つのネイティブターゲットを指定している。

## テスト設計

- I1、I2、A1: ワークフローを YAML として読み、ビルド行列と公開スクリプトのターゲットの集合が一致することを確認する。
- I2: 公開スクリプトを三つの小さいテストアーカイブとチェックサムで動かし、公開コマンドに渡すファイル名を確認する。いずれかのチェックサムが無い場合は失敗を確認する。

## トレードオフ

Linux AArch64 では配布先と同じアーキテクチャでビルドとテストを行う。

## 参考文献

- [GitHub ホストランナーの一覧](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories)
