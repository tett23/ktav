# ADR 0061: CLI からフォントの閲覧と変更列の適用を行う

Status: accepted-pending

## 文脈

[ADR 0055](0055-batch-font-edits.md) は、Aleph と Emet が作った変更列を ktav に渡し、試し組みと書き出し後の字形列と送りを照合する。ktav に閲覧 API と変更列を適用する API がある。Aleph は ktav を別プロセスとして起動するため、現在の接続のままでは、この二つの Rust API を呼べない。

## 調査した事項

ktav `758ce65` の `Library::inspect_font_for_batch` は、管理下のフォント ID から `FontView` を返す。`Library::edit_font_batch` は、フォント ID、版 1 の `Batch`、出力ディレクトリを受け取る。既存の `font edit` の CLI は TOML の編集マニフェストを読む。

Aleph の `library_ktav_paths` は設定から ktav 実行ファイルを解決する。`ktav_library::run` はその実行ファイルに引数を渡し、結果を JSON として読む。閲覧データと変更列にこの接続を使うには、ktav 側に対応するコマンドが要る。

## 実装すること

macOS と Linux の CLI に `font batch inspect` と `font batch apply` を加える。`inspect` は管理下のフォント ID を受け、`Library::inspect_font_for_batch` の `FontView` を JSON で返す。`apply` は管理下のフォント ID、版 1 の変更列 JSON のファイル、出力先を受ける。列を読んだら `Library::edit_font_batch` に渡し、成功時のフォントと記録のパスを JSON で返す。

CLI は既存の共通オプションから管理データの置き場所を決める。JSON が読めないか、元のハッシュ、フェイス番号、操作、ライセンスが既存 API の検査を通らないときは、既存の JSON 診断の形式で返す。操作番号を含む診断はそのまま渡す。すべての操作を検証してから出力を公開する。

Aleph の実機確認では、`inspect` のデータを基に試し組みし、同じ変更列を `apply` に渡す。試し組みと出力フォントの字形列と送りを比べる。この確認の結果を [ADR 0055](0055-batch-font-edits.md) の A1 に使う。

## 実装しないこと

- ktav が Emet のスクリプトを評価すること。
- バッチ JSON の版 1 の操作、座標系、エラーの意味を変更すること。

## CLI の呼び出しとヘルプ

```sh
ktav font batch inspect FONT_ID --json
ktav font batch apply FONT_ID edits.json --to DIR --json
```

```text
Usage: ktav font batch <COMMAND>

Commands:
  inspect  Read glyphs and positioning data from a managed font edition
  apply    Apply a versioned batch to a managed font edition
```

## 不変条件

- I1: 同じ管理データとフォント ID で CLI と Rust API が返す閲覧データは等しい。
- I2: 同じ原本と変更列で、CLI と Rust API が発行するフォントと記録は等しい。
- I3: 変更列の解析または検査に失敗したとき、原本と出力先は変わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 管理下の既存フォント ID を閲覧 | 両入口で同じ閲覧データ | I1 |
| 正しい原本と変更列 | 両入口で同じ発行結果 | I2 |
| 壊れた JSON、原本の差し替え、末尾の操作の衝突 | 診断を出し、出力先を変えない | I3 |

## 受けいれ条件

- A1: Aleph の試し組みと、同じ変更列を CLI に渡して出力したフォントで、字形列と送りが一致する。

## テスト設計

- `adr0061_i1_` と `adr0061_i2_` で、管理下の同じテスト用フォントと変更列を Rust API と CLI の両方に渡す。
- `adr0061_i3_` で、JSON の解析失敗、原本ハッシュの不一致、末尾の操作の失敗に対し、原本と出力が変わらないことを確かめる。
- A1 は Aleph で送り幅と一組のカーニングを変更し、試し組みと出力フォントを照合する。

## トレードオフ

ファイルを介した変更列は、利用者が確認し再現できる。呼び出し側は変更列を一時ファイルに保存し、作業後にそのファイルを管理する。

## 参考文献

- [一括編集 API の実装 PR](https://github.com/tett23/ktav/pull/88)
- [個別ペアの固定送りを追加する PR](https://github.com/tett23/ktav/pull/90)
