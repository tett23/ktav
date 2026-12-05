# ADR 0023: macOS 同梱フォントの PDF サブセット用データを用意する

Status: proposed

## 文脈

[ADR 0020](0020-check-macos-system-fonts-for-pdf-subsetting.md) により、`license check` は macOS 同梱フォントの PDF サブセット埋め込みを判定できる。
Aleph が書き出し直前に呼ぶ `Library::prepare_output_font` でも、同じ版と用途について同じ判定を使う。

## 調査した事項

コミット `2a20832` のライブラリを通常の状態ディレクトリで動かした。
`license check` で有効だった Helvetica 6 フェイスは、`prepare_output_font` ではすべて `embedded_license_missing` になった。

## 実装すること

`check_licenses_for` と `prepare_output_font` は、macOS 同梱フォントの PDF 埋め込みに共通の判定を適用する。
`prepare_output_font` はこれまでどおり、フォント ID、SHA-256、フェイス番号を照合し、バイト列を読み直してから判定する。
macOS の使用許諾契約と `fsType` によってサブセットが許可される場合、照合したバイト列、対象フェイス、および `selection_basis()` の `MacosSla` を返す。
契約に基づく判定では、添付文書は空とする。
フォント全体を埋め込む指定は `macos_pdf_subset_required` で拒否する。

## 実装しないこと

サブセットの生成は既存の出力側が行う。
HTML、EPUB、合成フォントの出力準備には、macOS の使用許諾契約を使う判定を追加しない。

## 不変条件

- I1: 照合できた同じ macOS 同梱フォントの版と埋め込みモードについて、`check_licenses_for` と `prepare_output_font` は同じ許可または無効理由を返す。
- I2: macOS の使用許諾契約を根拠に取得できるのは、版が一致した同梱システムフォントの許可された PDF サブセット用途に限る。
- I3: 返されたバイト列の SHA-256 と対象フェイスは指定した版に一致する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| macOS 同梱 Helvetica、サブセット | `MacosSla`、選択したフェイス、照合済みバイト列、添付文書なし | I1、I2、I3 |
| 同じフェイス、全体埋め込み | `macos_pdf_subset_required` | I1、I2 |
| 同じ ID、異なる SHA-256 またはフェイス番号 | `font_changed` | I2、I3 |
| 同じフォントを import した項目 | macOS 同梱フォントの根拠は適用しない | I2 |

## 受けいれ条件

- A1: 実機の Helvetica 6 フェイスを通常の状態ディレクトリから PDF サブセット用として取得できる。

## テスト設計

- I1、I2、I3、A1: Helvetica の 6 フェイスを検索して許諾判定と出力準備に渡し、根拠、バイト列の SHA-256、フェイス番号、添付文書を照合する。
- I1、I2、I3: 全体埋め込み、異なる SHA-256、異なるフェイス番号、import したフォントの結果を調べる。

## トレードオフ

Aleph は許諾確認と同じ規則を使いながら、出力直前の版の照合も維持できる。

## 参考文献

- [macOS 使用許諾契約 第 2 条 E](https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf#page=3)
