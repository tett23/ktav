# ADR 0019: macOS 同梱フォントを検索時に用途別に判定する

Status: superseded [{"part":"実装すること（PDF サブセット埋め込みの判定）","by":["docs/adr/0020-check-macos-system-fonts-for-pdf-subsetting.md"],"kind":"supplement"}]

## 文脈

[ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md) では、ファイル内の記録を読み、フォントを選べる用途を返す。macOS の同梱フォントには、ファイル内にライセンス説明と URL がない場合がある。Mac 上で表示や印刷をする用途では、macOS の使用許諾契約も判定の根拠にする。

## 調査した事項

調査した macOS 27.0 では、Core Text から見つかった 563 フェイスのうち、`name` の ID 13 と ID 14 がどちらも欠けていたフェイスは 456 件だった。Helvetica とヒラギノ角ゴで確認したフェイスも該当した。それらの `fsType` の値は、それぞれ 0 と 8 だった。

macOS 27 の使用許諾契約第 2 条 E は、macOS 同梱フォントによる macOS 上での表示と印刷を許諾する。コンテンツへの埋め込みについては、フォントごとの制限に従うよう定める。第 2 条 J と N は Apple ソフトウェアの再頒布や改変についての制限を定める。[macOS 使用許諾契約の日本語版](https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf#page=64)

## 実装すること

`ktav search --for PURPOSE` と対応する公開 API は、指定した用途の選択可否をフォントごとに返す。用途を省略すると `project` を使う。検索対象は既存の `--source` と検索語で絞る。選べないフォントも一覧に残り、構造化した結果には用途、選択可否、無効時の理由を含める。

macOS の使用許諾契約を根拠にするのは、Core Text が列挙し、正規化した実パスが `/System/Library/Fonts` 以下にある通常ファイルのうち、そのディレクトリと同じファイルシステム上にあるシステムフォントに限る。取得した埋め込みライセンスの状態はそのまま返し、契約を使った判定には `macos_sla` を根拠として表示する。利用者が登録または import したファイルや、上の条件を満たさない OS フォントの表示や印刷に、この契約は適用しない。

| 用途 | 意味 | macOS 同梱フォントの判定 |
| --- | --- | --- |
| `project` | 同じ Mac 上のプロジェクトから既存のファイルを参照する | 選択可 |
| `print` | 同じ Mac 上で表示・印刷する | 選択可 |
| `pdf-embed` | 印刷用 PDF にアウトラインのサブセットを埋め込む | 表の後に定める `fsType` の条件を満たす場合に選択可 |
| `html-bundle` | HTML の成果物または Web 配信にフォントファイルを同梱する | 選択不可 |
| `epub-bundle` | EPUB の成果物にフォントファイルを同梱する | 選択不可 |

macOS の使用許諾契約を使う `pdf-embed` の判定では、`fsType` が 0、4、8 のいずれかであることを求める。
フォント全体を埋め込む `--whole-font` は、この契約に基づく選択を無効にする。0 はインストール可能な埋め込み、4 はプレビュー・印刷用の埋め込み、8 は編集可能な埋め込みを表す。値が欠落している場合、読み取れない場合、アウトラインの埋め込みやサブセット化を制限するフラグがある場合は、理由を添えて無効にする。[OpenType の OS/2 テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)

カタログの PDF、HTML、EPUB 用途は、既存の成果物のライセンス判定に従う。OS フォントと import について、同梱契約を使わない場合の選択可否は、確認済みの埋め込みライセンスと、用途に適用される `fsType` の制限から求める。
`compose` の判定には [ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md) の規則を使う。

## 実装しないこと

この ADR は検索結果の選択可否を定める。印刷や PDF の書き出し、合成フォントの生成、フォントファイルの再配布は別の操作として扱う。

## 不変条件

- I1: 同じフォントと用途を指定した CLI と公開 API は、同じ選択可否を返す。
- I2: macOS 同梱と確認できないフォントには、macOS の使用許諾契約を選択可の根拠として使わない。
- I3: 選んだ用途に必要な許諾を確認できないフォントは、理由付きの無効な項目として検索結果に残る。
- I4: macOS 同梱フォントに契約を適用しても、フォントファイル内のライセンスの状態は変わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| macOS 同梱、ファイル内の記録なし、`--for print` | 選択可。埋め込みライセンスは `missing` | I1、I4 |
| macOS 同梱、`fsType=4`、`--for pdf-embed` | 選択可 | I1 |
| macOS 同梱、`fsType=8`、`--for pdf-embed --whole-font` | 全体の埋め込みは無効 | I1、I3 |
| macOS 同梱、`fsType=0x0108`、`--for pdf-embed` | サブセット化制限により無効 | I1、I3 |
| macOS 同梱、`--for html-bundle` または `--for epub-bundle` | ファイル同梱は無効 | I1、I3 |
| 利用者フォルダのフォント、ファイル内の記録なし、`--for print` | 選択不可。行は一覧に残る | I2、I3 |

## 受けいれ条件

- A1: 同じ macOS 同梱フォントを印刷用と HTML・EPUB 同梱用で検索すると、用途に応じた異なる選択可否を得る。
- A2: PDF の選択可否をフェイス単位の `fsType` から取得できる。

## テスト設計

- I1、I3、I4、A1: 同じ実機の macOS 同梱フォントへ CLI から異なる用途を指定し、一覧に残った同じ ID と理由を比較する。選択可否を公開 API からも確認する。
- I2: 利用者が登録したフォントと、同梱ディレクトリの外を指すパスを用いて、macOS の根拠が付かないことを確認する。
- I3、A2: `fsType` の 0、2、4、8、サブセット化禁止、ビットマップのみ、値の欠落を入力として、PDF の選択可否を比較する。`--whole-font` があるときは、選択不可になることを確認する。

## トレードオフ

同じ検索語で用途を変えると、表示や印刷と、フォントファイルの同梱の選択可否を比べられる。Apple が配布する追加フォントのうち、同梱ディレクトリの外にあるものは個別の根拠で判定する。

## 参考文献

- [macOS 使用許諾契約](https://www.apple.com/legal/sla/docs/macOSGoldenGate.pdf)
- [macOS 27 同梱フォントの一覧](https://support.apple.com/en-euro/127491)
- [OpenType の OS/2 テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)
