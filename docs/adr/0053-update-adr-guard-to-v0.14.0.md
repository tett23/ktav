# ADR 0053: adr-guard を v0.14.0 に更新する

Status: accepted

## 文脈

CI で ADR と変更不可の記録を検査するために使う adr-guard を v0.14.0 に更新する。

## 調査した事項

既定ブランチのコミット `4c8894998b02` では、GitHub Actions の adr-guard は `v0.13.1` を使う。
v0.14.0 では `unimplemented --scope`、`trace --reverse`、`context` が追加された。

## 実装すること

- `.github/workflows/adr.yml` の 27 行目を、`tett23/adr-guard@v0.13.1` から `tett23/adr-guard@v0.14.0` に更新する。
- `README.md`、`docs/specifications.md` に現在使うバージョンを反映し、ほかの導入手順にあるインストール例も v0.14.0 に更新する。

## 実装しないこと

既存 ADR のステータス形式の一括移行と、adr-guard に渡す検査オプションの変更は対象外とする。

## 不変条件

なし。CI の設定で使う依存ツールのバージョンを指定する。

## 受けいれ条件

- A1: 対象の CI ジョブが v0.14.0 を使い、現在のリポジトリに対して ADR の検査が通る。

## テスト設計

- A1: v0.14.0 の `check-range`、`links`、`check-status`、`check-numbers` を実行し、PR 上で対象の CI ジョブの結果を確かめる。

## トレードオフ

バージョン指定を更新するために、既存のワークフローと導入手順を同じ PR で更新する。

## 参考文献

- [adr-guard v0.14.0 のリリースノート](https://github.com/tett23/adr-guard/releases/tag/v0.14.0)
