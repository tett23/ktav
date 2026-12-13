# ADR 0057: macOS の Apple Color Emoji を Core Text で試し描きする

Status: accepted-pending

## 文脈

Aleph で絵文字の書体を選ぶとき、macOS に付属する Apple Color Emoji を使って絵文字の見本を確認したい。[ADR 0043](0043-report-emoji-coverage-in-font-inspect.md) は `font inspect` と `compose` にフェイス単体の検査を共用させ、Aleph の合成候補に Apple Color Emoji が出ることも要求する。現在の `compose` の検査を共用すると、このフェイスは `bgcl` で拒まれる。

## 調査した事項

macOS 27.0 (26A428) の `/System/Library/Fonts/Apple Color Emoji.ttc` のフェイス 0 は、`sbix`、`bgcl`、`feat`、`morx`、`trak` を持つ。`GSUB` は無い。`sbix` の9ストライクすべてに `png ` と `flip` があり、`morx` のサブテーブルには型 0、1、2、4、5 があった。`compose` は [ADR 0031](0031-add-emoji-class-to-composite-recipes.md) の絵文字の並びを OpenType の `GSUB` から取り込む。受け付けるテーブルの一覧に `morx` を追加するだけでは、Apple Color Emoji の並びの組み方を合成物に移せない。

同じ Mac の Core Text で PostScript 名 `AppleColorEmoji` を指定すると、上の TTC が開いた。`😀`、`👩🏽‍💻`、`🇯🇵`、`1️⃣` はそれぞれ Apple Color Emoji の一字形になった。対照の `A` は Helvetica にフォールバックした。Core Text に渡したフォント名と、各ランで実際に使われたフォントを照合する必要がある。

フェイス 0 の `OS/2.fsType` は `0x0004` である。OpenType では Preview & Print embedding を表し、改変して独立したフォントを配る許可を示すフィールドではない。現行の `compose` の事前検査は埋め込み制限と、合成を許すライセンスの両方を調べる。見本を描く機能は既存の合成許可を広げずに提供できる。

## 実装すること

### ローカルのプレビュー可否

`font inspect` の `emoji` がオブジェクトであるとき、`local_preview_backend` を追加する。値は `"core-text"` または `null` とする。macOS で、システムに付属する `AppleColorEmoji` を Core Text で引いた実体が、検査対象と同じ正規化済みパスの同じフェイス 0 である場合に限り `"core-text"` を返す。ファミリー名の一致だけでこの値を返さない。その他の書体は、従来のレンダラーで描画できる場合も `null` とする。

### Core Text で描画する CLI

`font render` に `--backend core-text` を足す。既定は現在のレンダラーとする。Core Text の指定では空でない `--text`、`--ppem`、`--output` を使い、対象には `font inspect` と同じファイル指定かフォント ID を使える。`font inspect` と同じ条件でインストール済みのフェイスを解決する。その他のフェイス、対象外の OS、`--char`、`--glyph`、シェーピングのオプションとの組み合わせはエラーにする。

入力文字列を分割せず、指定されたサイズのフォントを属性に持つ `CTLine` を作る。描く前に、`CTLineGetGlyphRuns` と `CTRunGetAttributes` で各ランのフォントを調べ、指定したフェイスと異なるラン、または `.notdef` を含むランがあれば、エラーを返す。すべてのランを確認したら `CTLineDraw` でカラーの PNG を描く。描画時は 1 ポイントを 1 ピクセルとし、`--ppem` をフォントのポイントサイズに使う。拒んだときは出力先を作らず、既存の出力も上書きしない。

### Aleph の候補と合成

Aleph の絵文字の書体選択では、合成フォントに入れられる候補と、この Mac で見本を描ける候補を表示上で区別する。合成候補の技術的な条件は [ADR 0043](0043-report-emoji-coverage-in-font-inspect.md) の `emoji.mapped > 0` と `emoji.composable.accepted` を使い、書き出すときは `compose` の事前検査を通す。Apple Color Emoji は `local_preview_backend = "core-text"` で見本の候補に入れる。見本用の選択は合成レシピの `emoji` に書かない。

この ADR は [ADR 0043](0043-report-emoji-coverage-in-font-inspect.md) の A1 の手順のうち、Apple Color Emoji が出る候補の種類を置き換える。`composable.accepted` は引き続き `compose` のフェイス単体の技術判定と一致する。実装後は仕様書と README に `local_preview_backend` の意味と `--backend core-text` の呼び出しを書く。

## 実装しないこと

- Apple Color Emoji の表、アウトライン、ビットマップを合成フォントの出力に取り込むこと。
- `morx` の OpenType `GSUB` への変換、`bgcl`・`feat`・`trak` の移植、`sbix` の `flip` の書き換え。
- Core Text のプレビューを PDF への埋め込みや配布の許可として扱うこと。

## 型とデータ構造

```text
LocalPreviewBackend = "core-text"
EmojiInspection.local_preview_backend = LocalPreviewBackend | null
```

## CLI の呼び出しとヘルプ

```sh
ktav font render --file '/System/Library/Fonts/Apple Color Emoji.ttc' --face 0 \
  --backend core-text --ppem 64 --text '👩🏽‍💻' --output emoji.png
```

`ktav font render --help` に以下のオプションを載せる。

```text
      --backend <BACKEND>  Choose the rendering backend [default: sofel] [possible values: sofel, core-text]
```

## 不変条件

- I1: `local_preview_backend` が `"core-text"` になるのは、検査対象が、その Mac で Core Text に解決されたシステムの Apple Color Emoji のフェイス 0 と一致するときに限る。
- I2: Core Text のプレビューは、指定した文字列の全ランを指定したフェイスから描画できるときにだけ PNG を書く。
- I3: `local_preview_backend` の値は `composable.accepted`、ライセンスの事前検査、合成レシピの内容を変えない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 同じファミリー名を持つ別の場所のフォント | `local_preview_backend` は `null` | I1 |
| macOS でシステム付属のフェイス 0 を検査 | `local_preview_backend` は `"core-text"` | I1 |
| Linux で同じファイルを検査 | `local_preview_backend` は `null` | I1 |
| `👩🏽‍💻` | Apple Color Emoji のランを一続きの文字列として描く | I2 |
| `😀A` が別フォントのランを含む | エラーで終わり、出力先を変更しない | I2 |
| Aleph で Apple Color Emoji の見本を選択 | 合成レシピの `emoji` は変わらない | I3 |

## 受けいれ条件

- A1: macOS の Apple Color Emoji で、単一の絵文字、肌色の修飾子を含む ZWJ の並び、国旗、キーキャップの PNG にそれぞれカラーの字形が出る。
- A2: Aleph で Apple Color Emoji の見本を選んで描画できる。合成用には `emoji.composable.accepted` が真で `mapped` が 0 より大きい書体を選べる。

## テスト設計

- `adr0057_i1_` のテストで、候補のパス・フェイス・OS の組を照合し、別の場所にある同名書体を拒む。
- `adr0057_i2_` のテストで、ランの一つが別のフォントか `.notdef` の場合に、既存の出力も含めて出力先が変わらないことを確かめる。
- `adr0057_i3_` のテストで、書体を見本用に選ぶ前後の合成レシピと事前検査の結果を比べる。
- A1 は macOS で CLI の例を `😀`、`👩🏽‍💻`、`🇯🇵`、`1️⃣` に対して実行し、PNG を目で確認する。A2 は Aleph の実機で、見本の操作と書き出し候補の選択を順に試す。

## トレードオフ

ローカルの描画は OS に付属するフェイスと Core Text に依存する。同じ入力でも macOS の版によって字形と送りが変わり得る。別の端末で同じフォントのバイト列を必要とする出力には、技術検査と合成許可の両方を満たすフェイスを使う。

## 参考文献

- Apple, [Extended Glyph Metamorphosis Table](https://developer.apple.com/fonts/TrueType-Reference-Manual/RM06/Chap6morx.html) と [Extended Bitmaps](https://developer.apple.com/fonts/TrueType-Reference-Manual/RM06/Chap6sbix.html)。
- Apple, [CTFontCreateWithName](https://developer.apple.com/documentation/coretext/ctfontcreatewithname(_:_:_:))、[CTLine](https://developer.apple.com/documentation/coretext/ctline)、[CTRunGetAttributes](https://developer.apple.com/documentation/coretext/ctrungetattributes(_:))。
- Microsoft, [OpenType Specification の OS/2 `fsType`](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)。
