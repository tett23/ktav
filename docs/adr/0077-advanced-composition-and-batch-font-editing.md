# ADR 0077: 合成と一括編集でクラスカーニング・縦組み・可変フォントに対応する

Status: accepted-pending

## 文脈

[ADR 0055](0055-batch-font-edits.md) と [ADR 0061](0061-expose-font-batches-to-cli-clients.md) は、版 1 の `Batch` によってフォントの字形と横組み `kern` を一括編集する仕組みを定めた。また、[ADR 0011](0011-compose-font-files.md) と [ADR 0034](0034-carry-base-and-gpos-in-composite-fonts.md) は複数フォントの合成とレイアウトテーブルの引き継ぎを扱う。しかし現在の実装はクラスカーニングとの重複、縦組みメトリクス・縦組みカーニング、および可変フォントのインスタンス化を拒否または未対応としている。そのため、実務で広く使われる市販フォントや可変フォントを編集・合成の対象にできない。本 ADR はこれら三つの高度なフォント機能への対応を定める。

## 調査した事項

`src/glyphs/batch.rs` の `Batch` は `version: 1` のみを想定しており、`Operation` 列挙体は `AddGlyph`、`ReplaceOutline`、`SetAdvance`、`MapCharacter`、`SetName`、`SetPair` の 6 種に限られる。縦組みの送り幅や縦組みカーニングを指示する操作は存在しない。

`src/compose_layout/batch.rs` の `fixed_edit` は、`class_covers` または `contextual_pair` が真となるペアに対して `"A class or contextual rule overlaps the requested pair."` の `unsupported` エラーを返す。したがって、`PairPosFormat2`（クラスカーニング）を含むフォントでは、既存のクラスと重なる個別ペアの `SetPair` がすべて拒否される。また同ファイルの `pairs` は `read_layout_mode(font, Table::Gpos, true)` で横組みのみを読み、`PairView` も `x_advance` だけを保持する。

`src/compose.rs` の `Adjustment` には `font`、`characters`、`size`、`baseline`、`vertical_scale`、`horizontal_scale`、`scale_from_center` のみがあり、可変フォントのデザイン軸座標を指定する項目がない。`fvar`、`avar`、`gvar`、`HVAR` を評価して静的アウトライン・メトリクスへ確定させる処理も未実装である。

## 実装すること

### クラスカーニング例外分離（`PairPosFormat2` との共存）

既存の `PairPosFormat2` サブテーブルを書き換えずに保持し、`SetPair` で指定された個別ペアの調整を前段の `PairPosFormat1` ルックアップへ分離挿入する。現在の実装ではクラスと重なるペアを一律に拒否しているが、多くのフォントは標準の字間をクラスカーニングで定義している。そのため、既存のクラス定義や文脈ルールを破壊せずに個別ペアを上書きできる構造が要る。

オーバーラップ時の二重適用を防ぐため、OpenType `GPOS` のルックアップが同一フィーチャー内で先頭から順に累積加算される仕様を踏まえ、既存の `PairPosFormat2` が適用する値を読み取った上で「目標値 − 既存のクラス調整値」を前段の `PairPosFormat1` の `xAdvance`（縦組みは `yAdvance`）として記録する。ただし既存の `PairPosFormat1` にのみ存在するペアは、従来どおり該当サブテーブルを書き換えるか前段の例外ルックアップへ集約する。後続に文脈ポジショニング（`ContextPos` / `ChainContextPos`）や `FeatureVariation` が重なり静的値として相殺できないペアは、二重適用や意図しない結果を避けるため引き続き操作番号付きで拒否する。

### 縦組みメトリクス・カーニング（`Batch` 版 2 拡張）

`Batch` に `version: 2` を導入し、縦組みメトリクスと縦組みカーニングの編集を追加する。`version: 1` の入力と振る舞いはそのまま維持し、既存クライアントとの後方互換を保つ。`version: 1` のバッチに版 2 専用の操作が含まれている場合は、検証段階で操作番号付きのエラーとして拒否する。

版 2 では操作として `SetVerticalAdvance`（JSON タグ `setVerticalAdvance`）と `SetVerticalPair`（JSON タグ `setVerticalPair`）を追加する。`SetVerticalAdvance` は対象字形の `vmtx` における垂直送り（`advanceHeight`）をフォント単位の整数値で設定し、必要に応じて `vhea` の最大送り幅等の集約フィールドを更新する。原本に `vhea` / `vmtx` が存在しない場合は明確な診断エラーを返すか、版 2 の仕様に従って必須テーブル欠落として拒否する。

`SetVerticalPair` は縦組み `GPOS` の `vkrn` フィーチャーを対象とし、第一字の `yAdvance`（`ValueFormat` の `Y_ADVANCE` ビット `0x0008`）をフォント単位の整数値で設定する。`vkrn` 内に `PairPosFormat2` が存在する場合は、横組み `kern` と同じく前段の `PairPosFormat1` ルックアップへ例外を分離し、既存のクラス調整との二重適用を防ぐ。また閲覧 API（`FontView` 等）でも縦組みメトリクスと `vkrn` ペアの出所を取得できるようにする。

### 可変フォント（`fvar` / `avar` / `gvar` / `HVAR`）の静的インスタンス化

合成レシピの `Adjustment` および `Batch` 版 2 の入力にデザイン軸座標（例: `wght`、`wdth` 等の 4 文字軸タグと数値の組）を指定できるようにする。指定されたフォントが可変フォント（`fvar` テーブルを持つ）である場合、合成または一括編集の本体処理に入る前に静的インスタンス化を実行する。

静的インスタンス化では、指定座標を `fvar` の各軸の範囲（`minValue`〜`maxValue`）と照合し、`avar` テーブルが存在する場合は正規化座標を非線形写像する。続いて `gvar` テーブルのデルタを適用して各字形の静的アウトラインを確定し、`HVAR` テーブル（縦組みメトリクスがある場合は `VVAR` テーブル）から送り幅とサイドベアリングのデルタを適用して `hmtx` / `vmtx` を確定させる。出力フォントには確定した静的アウトラインと静的メトリクスのみを書き込み、`fvar`、`avar`、`gvar`、`HVAR`、`VVAR` 等の可変テーブルは含めない。

可変フォントに対して座標が未指定の場合は、`fvar` に記録された各軸の `defaultValue` を用いて既定インスタンスとして確定し、既定座標を使ったことをメタデータまたは診断に記録する。未知の軸タグや `minValue`〜`maxValue` の範囲外となる座標が指定された場合は、原本も出力先も変更せずに軸タグと許容範囲を含む診断エラーで拒否する。静的フォントに対して軸座標が指定された場合も同様に不正な指定として拒否する。

## 実装しないこと

- 既存の `PairPosFormat2` サブテーブルのクラス分割・再構築、および `ContextPos` / `ChainContextPos` ルールの自動書き換え。
- 可変フォントを可変フォントのまま出力・編集すること（`VariationIndex` テーブルの生成や CFF2 可変アウトラインの保持）。
- 変更列からの外部プログラム実行や、Emet スクリプトの ktav 内での評価。

## 型とデータ構造

`src/glyphs/batch.rs` の `Batch` と `Operation`、および `src/compose.rs` の `Adjustment` を次のとおり拡張する。`Batch` の `axes` は省略可能とし、版 1 の JSON 入力をそのまま受理する。

```rust
// src/glyphs/batch.rs（拡張案）
pub struct Batch {
    pub version: u32, // 1 または 2
    pub sha256: String,
    pub face: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<BTreeMap<String, f64>>, // 版 2: 可変軸座標
    pub edits: Vec<Operation>,
}

pub enum Operation {
    AddGlyph { name: String, outline: Outline },
    ReplaceOutline { glyph: Glyph, outline: Outline },
    SetAdvance { glyph: Glyph, value: i64 },
    MapCharacter { codepoint: u32, glyph: Glyph },
    SetName { id: u16, text: String },
    SetPair { left: Glyph, right: Glyph, value: i64 },
    // 版 2 で追加
    SetVerticalAdvance { glyph: Glyph, value: i64 },
    SetVerticalPair { left: Glyph, right: Glyph, value: i64 },
}
```

```rust
// src/compose.rs（拡張案）
pub struct Adjustment {
    pub font: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characters: Option<String>,
    #[serde(default = "hundred")]
    pub size: f64,
    #[serde(default)]
    pub baseline: f64,
    #[serde(default = "hundred")]
    pub vertical_scale: f64,
    #[serde(default = "hundred")]
    pub horizontal_scale: f64,
    #[serde(default)]
    pub scale_from_center: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub axes: BTreeMap<String, f64>, // 可変軸座標
}
```

## 不変条件

- I1: `version: 1` の `Batch` は版 2 導入後も既存の全操作・全診断と同一の出力を返し、版 2 専用操作または `axes` を含む `version: 1` の `Batch` は検証段階で拒否される。
- I2: `PairPosFormat2` と重複するペアに `SetPair` または `SetVerticalPair` を適用した出力フォントは、元の `PairPosFormat2` サブテーブルを変更せずに保持し、かつシェイピング時の累積調整値が指定値と一致する。
- I3: `SetVerticalAdvance` および `SetVerticalPair` は、`vhea` / `vmtx` および `vkrn` のみを更新し、横組みの `hmtx` と `kern` の値を変化させない。
- I4: 可変フォントに有効な軸座標を指定してインスタンス化した出力フォントは `fvar` / `gvar` / `HVAR` テーブルを持たない静的フォントとなり、未知の軸または範囲外の座標が指定された場合は原本も出力先も変わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 版 1 の既存 `Batch`（操作 0 件または既定 6 操作） | 版 2 導入前とバイト一致する出力 | I1 |
| `version: 1` に `setVerticalAdvance` を含める | 操作番号付きで拒否され、出力先不変 | I1 |
| `PairPosFormat2` に値 `-40` があるペアへ `SetPair` で `-10` を指定 | 前段 `PairPosFormat1` に `+30` が入り、実効値が `-10` になる | I2 |
| `SetVerticalAdvance` と `SetVerticalPair` のみを適用 | `hmtx` と `kern` は原本と一致し、`vmtx` と `vkrn` が更新される | I3 |
| 可変フォントに範囲内の `wght=650` を指定 | `fvar` / `gvar` / `HVAR` を持たない静的フォントを出力 | I4 |
| 可変フォントに範囲外の `wght=1200` または未知軸 `abcd` を指定 | 診断を返して拒否し、原本も出力先も不変 | I4 |

## 受けいれ条件

- A1: `PairPosFormat2` を持つフォントおよび縦組み `vmtx` / `vkrn` を持つフォントに対して `Batch` 版 2 で個別ペアと縦組み送りを編集し、出力フォントを再読込・シェイピングした調整値が指定値と一致する。
- A2: 可変フォントに対し、デザイン軸座標を指定して合成または `Batch` 版 2 で編集した出力が静的フォントとして生成され、座標未指定時は既定インスタンスで再現可能に処理される。

## テスト設計

- `adr0077_i1_v1_compat_and_reject_v2_ops`: 版 1 の操作列が既存どおり動作することと、`version: 1` での版 2 操作・`axes` 指定が拒否されることを検証する。
- `adr0077_i2_pair_pos_format1_exception_no_double_apply`: `PairPosFormat2` を持つテストフォントに `SetPair` / `SetVerticalPair` を適用し、元の `PairPosFormat2` バイト列が不変であることとシェイピング結果が二重適用されず目標値に一致することを検証する。
- `adr0077_i3_vertical_advance_and_vkrn_isolation`: `SetVerticalAdvance` と `SetVerticalPair` の適用前後で `hmtx` / `kern` が不変であり、`vmtx` / `vkrn` のみが更新されることを検証する。
- `adr0077_i4_variable_font_static_instantiation_and_invalid_axis`: 可変テストフォントに対して有効座標・既定座標（未指定）・範囲外座標・未知軸を試し、静的テーブル構成とエラー時の原子性を検証する。
- `adr0077_a1_class_kern_and_vertical_batch_roundtrip`: クラスカーニングと縦組みを持つフォントを `Batch` 版 2 で編集し、再読込およびシェイピング結果を照合する。
- `adr0077_a2_variable_font_compose_and_batch`: 可変フォントを用いた合成レシピと一括編集の結合テストを実行し、インスタンス化後のアウトライン・メトリクスを検証する。

## トレードオフ

前段の `PairPosFormat1` へ差分調整値を書き込む方式は、既存の `PairPosFormat2` や共有クラス構造を一切壊さない利点がある。一方で、後続のクラス値が変更されない前提に立つため、同じ変更列内でクラス定義自体を書き換える将来の拡張を行う際には前段差分の再計算が必要になる。

可変フォントを処理の入口で静的インスタンス化すると、出力フォントに可変機能は残らない。しかし合成や一括編集の内部パイプラインが静的フォントの前提で保たれるため、既存の輪郭変換・メトリクス検査・サブセット化と整合しやすい。

## 参考文献

- [OpenType GPOS — Positioning Glyph Pairs](https://learn.microsoft.com/en-us/typography/opentype/spec/gpos#lookup-type-2-pair-adjustment-positioning-subtable)
- [OpenType fvar / avar / gvar / HVAR / VVAR](https://learn.microsoft.com/en-us/typography/opentype/spec/otvaroverview)
- [OpenType vmtx / vhea](https://learn.microsoft.com/en-us/typography/opentype/spec/vmtx)
