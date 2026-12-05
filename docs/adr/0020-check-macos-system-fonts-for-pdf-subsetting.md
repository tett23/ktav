# ADR 0020: macOS 同梱フォントの PDF サブセットを配布条件の判定に含める

Status: superseded [{"part":"実装しないこと（macOS 同梱フォントの PDF 出力準備）","by":["docs/adr/0023-prepare-macos-fonts-for-pdf-subsetting.md"],"kind":"replace"}]

## 文脈

[ADR 0019](0019-assess-macos-fonts-by-search-purpose.md) は、印刷用 PDF にサブセットを埋め込める macOS 同梱フォントを `search` で判定する。
同じ候補を `ktav license check --format pdf --font-use embedded` に渡して、判定根拠と配布条件を確認できるようにする。

## 調査した事項

`ktav 1.0.0-rc3` では、実機の Helvetica 6 フェイスが `search --for pdf-embed` で `enabled` になった。
空の状態ディレクトリで同じ ID を `license check` に渡すと、全フェイスが `embedded_license_missing` で無効になり、レポート全体が `review` になった。
macOS の使用許諾契約第 2 条 E は、埋め込みの可否をフォントごとの制限に従うよう定めている。[macOS 使用許諾契約](https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf#page=3)

## 実装すること

`Library::check_licenses_for` は PDF の `embedded` モードについて、フォント ID の照合と読み直したファイルの SHA-256 の検証を済ませてから、[ADR 0019](0019-assess-macos-fonts-by-search-purpose.md) の macOS 同梱判定とフェイス単位の `fsType` 規則を使う。
条件を満たすサブセットには `selection.status: enabled` と `selection_basis: macos_sla` を返し、使用許諾契約第 2 条 E を参照先に含める。
この判定で求める添付文書はなく、そのフォントのレポートは `none` とする。
他のフォントに添付文書や確認事項がある場合は、それらをレポート全体に反映する。
PDF の全体埋め込みを指定した同梱フォントには、`macos_pdf_subset_required` を返す。
通常の CLI 表示と JSON の両方で判定根拠が分かるようにする。

## 実装しないこと

HTML、EPUB、実際の出力準備、フォントの合成に、macOS の使用許諾契約を使う判定は追加しない。

## 不変条件

- I1: PDF の判定に macOS の使用許諾契約を使うのは、版を照合できた macOS 同梱システムフォントに限る。
- I2: 契約に基づき選択できる PDF の用途は、フェイスの `fsType` が 0、4、8 のサブセット埋め込みに限る。
- I3: 契約に基づく判定はフォント内のライセンス記録と、別のフェイスの確認事項を変えない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| macOS 同梱、`fsType=0`、サブセット | `enabled`、`macos_sla`、添付文書なし | I1、I2 |
| macOS 同梱、`fsType=0`、`--whole-font` | `disabled`、`macos_pdf_subset_required` | I2 |
| macOS 同梱、`fsType=0x0108`、サブセット | `disabled` | I2 |
| 同じファイルを import したフォント | 埋め込み契約による従来の判定 | I1、I3 |

## 受けいれ条件

- A1: 実機の Helvetica の PDF サブセット埋め込みを CLI で選択でき、契約の根拠を確認できる。

## テスト設計

- I1、I2、A1: 実機の Helvetica の検索結果から ID を取得し、CLI と Rust API のサブセット判定と全体埋め込みの判定を比べる。登録または import したコピーに同じ根拠が付かないことを確認する。
- I2: `fsType` の許可値、禁止値、欠落を既存規則の境界テストで照合する。
- I3: 許可されたフェイスと確認が必要なフェイスを同じレポートに含め、全体の状態と文書を確認する。

## トレードオフ

同じフォントと出力設定を使えば、検索と配布条件の判定で同じ PDF サブセットの許可を得られる。

## 参考文献

- [macOS 使用許諾契約 第 2 条 E](https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf#page=3)
- [OpenType の OS/2 テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)
