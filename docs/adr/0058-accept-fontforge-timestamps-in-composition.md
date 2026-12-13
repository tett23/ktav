# ADR 0058: 合成の入力で FontForge のタイムスタンプを受け付ける

Status: accepted-pending

## 文脈

Twemoji Mozilla v0.7.0 は COLRv0 の字形と絵文字の並びを持つが、`compose` の技術検査は FontForge 独自の `FFTM` があるため拒む。このテーブルはフォントの編集元と FontForge のタイムスタンプを持つ。字形・名前・メトリクスを作り直す合成では、タイムスタンプを引き継ぐ必要がない。

## 調査した事項

FontForge の仕様は `FFTM` を、ビッグエンディアンの32ビットの版番号 1 と、三つの64ビットの時刻からなるテーブルと定める。配布物の `Twemoji.Mozilla.ttf` の `FFTM` は、版番号 1、28バイトだった。[ADR 0043](0043-report-emoji-coverage-in-font-inspect.md) の実装でこのフェイスの `composable.accepted` は `false` だった。ローカルの複製から fontTools で `FFTM` だけを除くと、`composable.accepted` は `true` になり、`mapped` 1392 と `color` 1379 は同じだった。

`compose` の一つのフェイスを使う高速経路は、入力のテーブルを複製して一部を置き換える。そのため、受け付けるテーブルに `FFTM` を加える場合は、高速経路で明示的に除く必要がある。複数のフェイスを使う経路は出力のテーブルを組み立てる。

Twemoji Mozilla v0.7.0 の `OS/2.fsType` は `0x0000` である。Mozilla の配布元は、収録した Twemoji 画像を CC BY 4.0 と記載する。現行の合成のライセンス規則は、OFL-1.1 同士、または MIT 同士の組み合わせを対象とする。Twemoji Mozilla v0.7.0 は技術検査を通っても、そのままではライセンスの事前検査を通らない。

## 実装すること

静的な合成の入力フェイスで、ファイル内に収まる28バイトの `FFTM` が一つあり、先頭の版番号が 1 なら受け付ける。時刻三つの値は使わない。重複、範囲外、長さの不一致、未知の版は、現在の `unsupported_composite_font` の系統の誤りとして扱う。未知の別のテーブルには従来の規則を適用する。

`font inspect` の絵文字フェイスの技術判定は [ADR 0043](0043-report-emoji-coverage-in-font-inspect.md) の共通の検査を呼ぶ。正常な `FFTM` を持つことで判定やカバレッジが変わることはない。`composition.json` には現在と同じく、`FFTM` を含む入力ファイル全体の SHA-256 を記録する。

合成の出力に `FFTM` を書かない。一つのフェイスから既存テーブルを複製する経路と、テーブルを組み立て直す経路の両方にこの規則を適用する。仕様書と README に入力と出力の扱いを書く。

## 実装しないこと

- `FFTM` の時刻の公開、引き継ぎ、再生成。
- 他の FontForge 独自テーブルの受け入れ。
- 合成のライセンスで認める種類の追加、CC BY 4.0 の出力条件の定義。

## 型とデータ構造

```text
FftmV1 = { version: BigEndianU32(1), timestamps: [BigEndianI64; 3] }
```

## 不変条件

- I1: 正常な `FFTM` を一つ足したフェイスは、`FFTM` を持たない同じフェイスと、割り当て、カラー字形、送り、技術検査の結果が等しい。
- I2: 合成の出力フォントは `FFTM` を持たず、出力記録の入力 SHA-256 は `FFTM` を含む原本に一致する。
- I3: 重複した `FFTM`、入力の外を指す `FFTM`、28バイト以外の `FFTM`、版 1 以外の `FFTM` は拒む。
- I4: `FFTM` の有無は、フェイスのライセンスと組み合わせに対する事前検査の結果を変えない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `FFTM` なし、正常な `FFTM` 一つ | 技術検査と合成結果の字形・送りが等しい | I1 |
| 28バイト、版 1、時刻 0 と整数の端の値 | 時刻の値にかかわらず受け付け、出力から除く | I1、I2 |
| 27バイト、29バイト、版 2、壊れたオフセット、テーブル二つ | 拒む | I3 |
| 現行の許可対象外のライセンスと正常な `FFTM` | ライセンスの事前検査で拒む | I4 |

## 受けいれ条件

- A1: 配布物の `Twemoji.Mozilla.ttf` v0.7.0 を調べると、`font inspect --json` の `emoji.composable.accepted` が真になり、`mapped` 1392 と `color` 1379 を返す。
- A2: 合成を許すテスト用フォントで、`FFTM` があっても出力のカラーと絵文字の並びが保たれ、出力フォントに `FFTM` がない。

## テスト設計

- I1、I2、A2 は同一のテスト用フォントに `FFTM` を足す前後で確かめる。`inspect` の値と合成後の `cmap`、カラー、字形列と送りを比べる。一つのフェイスの高速経路と組み立て直す経路で出力のテーブルディレクトリを読み、`composition.json` の入力 SHA-256 を原本と照合する。
- I3 は長さ、版、重複、オフセットの検査をそれぞれ通し、他の未知のテーブルを入れたケースでも従来の拒否理由を確かめる。
- I4 は同じ原本の `FFTM` 有無で、合成を許さないライセンスの事前検査の誤りを比べる。
- A1 は [配布リリース](https://github.com/mozilla/twemoji-colr/releases/tag/v0.7.0) の未加工のファイルを使って手で確かめる。ファイルの SHA-256 は `6d90152ee0d29e82fe2a87793af5aa4b7ad13e6538360889e141e81ed299ee8e` である。現行のライセンスの事前検査が拒むことも確かめる。

## トレードオフ

FontForge で編集に戻す用途の時刻は合成後のフォントには残らない。合成に用いたファイルの出所は、従来どおり入力の記録からたどれる。

## 参考文献

- FontForge、[Non standard extensions used by FontForge の FFTM](https://fontforge.org/docs/techref/non-standard.html#fftm-the-fontforge-time-stamp-table)。
- Mozilla、[Twemoji COLR v0.7.0](https://github.com/mozilla/twemoji-colr/releases/tag/v0.7.0) と [LICENSE.md](https://github.com/mozilla/twemoji-colr/blob/v0.7.0/LICENSE.md)。
