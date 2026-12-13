# ADR 0055: 手動と Emet の変更列で字形とカーニングを一括編集する

Status: superseded-pending [{"part":"Aleph の受けいれ確認に使う CLI","by":["docs/adr/0061-expose-font-batches-to-cli-clients.md"],"kind":"supplement"}]

## 文脈

Golem v3 で多数の字形の送りを直すとき、手動の変更と同じ検査を通したい。

## 調査した事項

[仕様書](../specifications.md) は `ktav font edit` を記載する。
[ADR 0047](0047-edit-glyphs-of-existing-fonts.md) の状態は superseded-pending である。
[ADR 0050](0050-kern-pairs-in-svg-built-fonts.md) は SVG から作るフォントのペアを扱う。

## 実装すること

### 閲覧データ

読み取り専用 API は原本の SHA-256、フェイス番号、UPM、名前、文字対応、字形 ID、メトリクス、輪郭とペアの出所を返す。
直線、二次と三次の制御点、暗黙の中点、複合参照を保つ。
可変軸、クラスや文脈で変わるペアは条件とともに返し、固定の対と区別する。

### アルゴリズム（v3 の変更列）

Aleph が固定した Emet の純粋な関数に閲覧データと選択 ID の昇順列を渡す。
返り値は版 1 の `addGlyph, replaceOutline, setAdvance, mapCharacter, setName, setPair` の操作列とする。
ファイル入出力、時刻、乱数を許さない。

ktav はスクリプトを実行せず、手動操作と同じ列を受け取る。
元の SHA-256 とフェイスを照合し、新規 ID は既存 ID の後に宣言順で配る。
後の操作から新規字形を一意の名前で参照できる。
同一欄への複数の指定、文字の衝突、参照循環、範囲外の数値を操作番号とともに拒む。

初版の setPair は横組み GPOS kern の個別ペアの第一字の xAdvance をフォント単位の整数で置き換える。
同じ対にクラスや文脈の調整が重なる場合は未対応とし、二重に効かせない。
輪郭の変換とメトリクスは [ADR 0054](0054-cursive-svg-fonts.md) と既存の編集規則に従う。
ライセンスと著作権の表示を保持し、変更の許可を確認できない場合は発行しない。
全操作を検証してから別の出力先に一括で発行する。

## 実装しないこと

変更列から外部プログラムを実行しない。
可変フォントの補間モデルとクラスカーニングを書き換えない。

## 型とデータ構造

変更列では新規の字形も後続の操作から参照できるようにする。

```text
Glyph = Existing(Nat) | Added(Text)
Outline = List<List<Move(Point) | Line(Point) | Quad(Point, Point) | Cubic(Point, Point, Point) | Close>>
Edit = addGlyph(Text, Outline) | replaceOutline(Glyph, Outline) | setAdvance(Glyph, Int)
     | mapCharacter(UnicodeScalar, Glyph) | setName(Nat, Text) | setPair(Glyph, Glyph, Int)
Batch = {version: 1, sha256: Hex64, face: Nat, edits: List<Edit>}
```

## 不変条件

- I1: 同じ原本と変更列なら操作を作った方法によらず出力はバイト一致する。
- I2: 一件でも不正なら原本も出力先も変わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 操作なし | 原本を保持 | I2 |
| 新字形を次の対で参照 | 同じ ID に解決 | I1 |
| 最後の操作で衝突 | 全件拒否 | I2 |

## 受けいれ条件

- A1: Aleph の試し組みと書き出し後の字形列と送りが等しい。

## テスト設計

`adr0055_i1_batch` は手動と純粋関数が作る列を比較する。
`adr0055_i2_atomic` は末尾の失敗と原本の差し替えを試す。
`adr0055_a1_pair` は新規字形を含むペアを再読込して調整値を検査する。

## トレードオフ

変更列を保存して再現できるが、複雑な GPOS の書き換えには別の表現が要る。

## 参考文献

なし
