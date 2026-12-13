# ADR 0054: SVG から作るフォントに TrueType の輪郭と筆記体の文脈置換を加える

Status: superseded-pending [{"part":"アルゴリズム（glyf の作り方）のトポロジー検査","by":["docs/adr/0060-require-verified-topology-for-rounded-outlines.md"],"kind":"replace"}]

## 文脈

人工文字の書き手は同じ字でも前後の接続先に合わせて字形を変えたい。
単独形と連続形を別々の SVG で描けるようにする。

## 調査した事項

[仕様書](../specifications.md#svg-からフォントを作る) の `ktav font build` はすでに複数の SVG から CFF と GSUB の合字を作る。
[ADR 0049](0049-apply-ligatures-only-at-word-boundaries.md) は語境界、[ADR 0051](0051-count-lookahead-in-max-context.md) は先読みの長さを扱う。

## 実装すること

### 入力と正規化

`[font]` に `outline = "cff"` または `"glyf"` を加える。
省略時は従来の CFF とし、新しい指定のない入力では build.json も変えない。
SVG は [ADR 0045](0045-build-fonts-from-svg.md) の要素、属性、塗りと変換の規則で読む。
外部参照、スクリプト、未対応の効果はファイルと要素を示して拒む。
グリフ ID は既存の割り当てを両形式で共用し、ディレクトリの列挙順を使わない。

変換を適用した点から viewBox の左上を引き、縦を反転する。
倍率は `(ascender−descender)/viewBox.height` とし、下端を descender に合わせる。
高さか幅が正でない viewBox は拒む。
送りは明示した advance を優先し、省略時は viewBox の幅に倍率を掛けて最近接整数に丸め、同距離ならゼロから遠い側を採る。

### アルゴリズム（glyf の作り方）

初版の glyf は単色に限る。
直線と二次曲線を保ち、三次曲線の制御点 P0 から P3 には二次の中間制御点 `(3P1+3P2−P0−P3)/4` を試す。
次数を三次へ戻した各制御点と元の点の差が各軸で 1/4 フォント単位を超えれば、パラメーターの中点で二分し、左から処理する。
分割は有理数で行い、深さ 16 でなお超えれば `curve_too_complex` とする。

最後に各点を送りと同じ規則で整数化する。
面積の符号を CFF 用にそろえた各図形の全輪郭を反転し、穴と外側の相対的な向きを保つ。
丸めで非空の輪郭が一点か直線に潰れた場合、交差の順序が変わる場合、穴の包含関係や反転を考慮した巻き数が変わる場合は `outline_topology_changed` とする。

`font.ttf` は sfnt 版 0x00010000 とし、CFF と VORG を除き、単純グリフ、長い loca、maxp 1.0 を書く。
ヒント命令は空にする。
head の indexToLocFormat は 1 とし、各グリフ末尾を 4 バイト境界まで 0 で埋める。

整数化した全制御点の最小と最大から箱を求め、左サイドベアリングを xMin、右を送りから xMax を引いた値とする。
空白の左サイドベアリングは 0 とする。
hmtx と vmtx、hhea と vhea の極値、head の全体の箱、OS/2 の値を最終字形から再計算する。
座標、差分、点数、オフセットの桁あふれを拒む。
時刻欄を固定し、build.json には出力名と出力バイトの SHA-256 を記録する。

### 筆記体の GSUB

既存の `[[ligature]]` は長い列を先に照合する。
新しい `[[contextual]]` は `before`、`input`、`after`、`replacement` を取り、前後は読み順の字形名の配列、入力と置換先は各一字形とする。
たとえば前を `["a"]`、入力を `b`、後を `["c"]`、置換先を `b.med` とすれば、abc の中央だけが接続形になる。
前後がともに空、未定義の名前、層グリフ、同一条件の重複を拒む。

既存の合字 lookup の後に calt 用の型 6 形式 3 を一つの lookup として加える。
規則ごとのサブテーブルは前後の合計が長い順、同長では宣言順とする。
前の列は直前から逆順、後の列は直後から順に Coverage を置く。
入力位置 0 から専用の型 1 を呼び、その型 1 は機能に直接登録しない。
DFLT と latn の既定言語に登録し、先読みを含む最大文脈長を更新する。
先に置換した字形は後続規則の前の列から見える。
calt の条件に liga の結果を使う場合は、liga が作った合字の名前で条件を書く。
liga を無効にしたときは元の字形列に対して calt を照合する。

### 製作者向けの公開例

README から「SVG からフォントを作る」手引きへ直接リンクする。
既存の CFF と liga だけで動く最小の例を先に置き、筆記体と私用領域に割り当てる人工文字の例を分ける。
各例に再配布できる SVG 一式、TOML、`ktav font build MANIFEST --to DIR` の実行例、期待する字形列と送り、失敗例を添える。
glyf と calt は対応版の実装後にその版を明記して公開する。
CI は掲載ファイルそのものから両形式を生成し、記載した字形列と照合する。

## 実装しないこと

連結位置を絵から推測しない。
GPOS の cursive attachment、自動ヒンティング、任意の SVG や CSS の実行は対象外とする。

## 型とデータ構造

文脈による置換は合字の規則とは別の列にする。

```text
FontOptions = {outline: cff | glyf}
Contextual = {before: List<Text>, input: Text, after: List<Text>, replacement: Text}
Segment = Line(Point) | Quadratic(Point, Point) | Cubic(Point, Point, Point)
```

## 不変条件

- I1: 同一の入力バイト列と宣言順なら macOS と Linux でフォントと記録のバイト列は一致する。
- I2: calt の置換は前後と入力がそろった場合だけ入力の一字形を変える。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 追加指定なし | 従来の CFF と一致 | I1 |
| 丸めで塞がる穴 | outline_topology_changed | I1 |
| 直線と穴を持つ字 | 逆向きの内周を保持 | I1 |
| ab と abc | 後者だけ b.med | I2 |
| 同じ長さで二規則が一致 | 先に宣言した方 | I2 |

## 受けいれ条件

- A1: 同じマニフェストの二形式で liga と calt の有効無効に応じて期待する字形列と送りを得る。

## テスト設計

`adr0054_i1_rebuild` で三次の分割境界、負座標、穴、空白、桁あふれを試し、両 OS の出力を比較する。
`adr0054_i2_chain` は合字の直後、先読みの欠落、連続する接続形を検査する。
`adr0054_a1_shape` は sofel で再読込し、テスト用の独立したシェーパーでも四通りの機能指定で字形列と送りを照合する。

## トレードオフ

二次近似と整数化で輪郭に差が出る。
接続形を明示することで、作者は前後の条件ごとに形を選べる。

## 参考文献

[OpenType GSUB](https://learn.microsoft.com/en-us/typography/opentype/spec/gsub) と [glyf](https://learn.microsoft.com/en-us/typography/opentype/spec/glyf)
