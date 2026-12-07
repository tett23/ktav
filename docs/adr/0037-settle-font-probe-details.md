# ADR 0037: フォントファイルを調べるコマンドの細部を決める

Status: accepted-pending

## 文脈

[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) は、`ktav font inspect|validate|shape|render` と、公開 API の `ktav_fonts::probe` を決め、その実装はプルリクエスト #39 で main に入った。
実装の途中で、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の記述と sofel の振る舞いが合わない点が一つと、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) が決めていない点が三つ見つかった。
この ADR は、その四点を決める。

合わない点は、境界の入力の表の `--features '!!!'` である。
[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) はこの入力が `invalid_shape_option` で止まると書くが、sofel の `Feature::parse` は `!!!` を機能のタグとして読む。
実装は、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の「shape」の節の、`Feature::parse` が読めない項目で止まる規則に従っており、この入力では止まらない。
実装は、仕様書にも「機能の項目は sofel の `Feature::parse` が受けつける形をすべて受けつける」と書いた (`docs/specifications.md:178`)。
そのため、いまの仕様書は、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の境界の入力の表と食い違っている。

決めていない点は、次の三つである。

- アウトラインを持たないグリフ (スペースなど) の `extents` の値。
- 実装が公開 API に足した `ShapeRequest::check`、`RenderRequest::check`、`Image::pixels`。仕様書は、このうち二つの `check` を既に書いている (`docs/specifications.md:191`)。
- `inspect` の人が読める出力の、`axes` の要素の形と、空の配列と空白で終わるタグの書き方。

## 調査した事項

### 機能の文字列

`Feature::parse` は、HarfBuzz の `hb_feature_from_string` と同じく、空白、`=`、`[`、引用符のどれかまでの 1 から 4 バイトをタグとして読む。
タグの中身の文字は確かめない (`sofel-shape/src/feature.rs:62`、`305`〜`330`、sofel 2f5230c)。
そのため、`!!!` は `!!! ` のタグとして読め、5 バイト以上の `toolong`、値が読めない `liga=x`、空の文字列は読めない。
`kern xyz` のように、値の位置にある数でも `on` でも `off` でもない語は読み飛ばされ、`kern` になる (`feature.rs:55`〜`59` の文書)。

sofel の CLI の `sofel shape --features` は、一覧の両端の引用符を外し、`,` と空白で区切り、空の項目を捨て、`Feature::parse` が読めない項目も捨てる (`sofel-cli/src/shape.rs:618`〜`641` の `parse_feature_list`)。

ktav の実装は、一覧を `,` だけで区切り、読めない項目があれば `invalid_shape_option` で止まる (`src/probe.rs:207`〜`214`)。
clap の引数 `--features` は `-` で始まる値を受けつけない (`src/bin/ktav.rs:195`)。

### 実装の振る舞い

sofel v1.0.0-rc3 を使う ktav (2ecb6d4) で、次のことを確かめた。

- `ktav font shape --file zen.ttf --text a --features '!!!'` は、終了コード 0 で、グリフ ID 92 の一行を返した。
- Zen Kaku Gothic New で `--text " "` を `--json` でシェーピングすると、`extents` は `{"x_bearing":0,"y_bearing":0,"width":0,"height":0}` だった。`extents` は `Outlines::glyph_extents` で引いている (`src/probe.rs:758`)。
- SF Pro (`/System/Library/Fonts/SFNS.ttf`) の `inspect` の人が読める出力は、`  axes: wdth 30/100/150, opsz 17/28/96, GRAD 400/400/1000, wght 1/400/1000` だった。
- Zen Kaku Gothic New の `inspect` の人が読める出力は、`color` と `axes` の行を `  color: ` と `  axes: ` と書き、行の終わりに空白が残った。

- `--features -liga` は「unexpected argument '-l' found」で終了コード 2 だった。`--features=-liga` は終了コード 0 だった。
- `--features 'kern,,liga'` は `Unknown feature ""` で終了コード 1 だった。`--features 'kern liga'` は終了コード 0 だった。
- `/System/Library/Fonts/LastResort.otf` の `inspect` は、`  outlines: CFF ` と、行の終わりに空白を残した。`outlines` と `color` の要素は 4 バイトのタグのまま出る (`src/probe.rs:553`、`554`)。

言語システムの行は、必須の機能を `required <tag>; ` と書き、機能のタグを `, ` でつないで続ける (`src/bin/ktav.rs:820`〜`831`)。
そのため、機能の配列が空の言語システムでは、行が空白で終わる。

### 公開 API

公開 API の実装は次のとおりである。

- `ShapeRequest::check` は、文字列とシェーピングのオプションを確かめ、フォントは読まない (`src/probe.rs:196`)。空の文字列は止めない (`src/probe.rs:200`〜`206`)。
- `RenderRequest::check` は、`render` の文字列とシェーピングのオプションを、同じくフォントを読まずに確かめる。空の文字列は `invalid_text` で止める (`src/probe.rs:314`〜`321`)。
- CLI は、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の確かめの順の 2 段目 (文字列とオプション) を 3 段目 (対象の読み出し) より前に行うため、この二つを呼ぶ。
- `Image::pixels` は、グレースケールでは被覆率 (0 が地)、RGBA では乗算していない RGBA の画素を返す (`src/probe.rs:378`)。テストは、これで画素を比べる。

### 推測

アウトラインを持たないグリフで `Outlines::glyph_extents` が 0 を返すことは、`glyf` のフォント一つで確かめただけである。
`CFF ` と `CFF2` の空のグリフでも 0 を返すかは確かめていない。

## 実装すること

### 機能の一覧

`--features` の一覧は、sofel の CLI と同じく、両端の引用符を外し、`,` と空白で区切り、空の項目を捨てる。
残った各項目を `Feature::parse` で読み、読めない項目が一つでもあれば `invalid_shape_option` で止まる。
sofel の CLI は読めない項目を捨てて続けるが、ktav は [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) のとおり、読めない値を捨てずに止まる。
ktav は、タグの中身の文字を独自に確かめない。

この規則では、HarfBuzz の `hb-shape` と `sofel shape` が全項目を読める一覧を、ktav も同じ機能の並びとして受けつける。
二つが項目を捨てる一覧では、ktav は止まる。
タグの中身を確かめないことは、実在しないスクリプトのタグを止めない [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の決定とも揃う。

CLI の `--features` は、`-` で始まる値 (`-liga` など) も値として受けつける。

[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の境界の入力の表の行「`--script toolongscript`、`--direction rabbit`、`--features '!!!'` で `shape`」は、`--features '!!!'` の代わりに `--features 'liga=x'` と `--features 'kern,toolong'` を使う行として読む。
期待 (`invalid_shape_option` で止まる) と不変条件の番号は変えない。

### グリフの範囲

`shape` の結果の `extents` は、`Outlines::glyph_extents` が返した値である。
`extents` が `null` になるのは、`Outlines::glyph_extents` が値を返さないときだけである。
`Outlines::glyph_extents` が 0 の範囲を返すグリフ (`glyf` のスペースなど) では、`extents` は 0 のオブジェクトになる。

### 公開 API

[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の公開 API に、次の三つを足す。

```rust
impl ShapeRequest {
    pub fn check(&self) -> Result<()>;
}

impl RenderRequest {
    pub fn check(&self) -> Result<()>;
}

impl Image {
    pub fn pixels(&self) -> &[u8];
}
```

- `ShapeRequest::check` は、`shape` がフォントを読む前に行う確かめを、フォントを読まずに行う。誤りは、同じ要求を受けた `shape` が返すものと同じ `invalid_text` か `invalid_shape_option` である。
- `RenderRequest::check` は、`render` がフォントを読む前に行う確かめを、フォントを読まずに行う。誤りは、同じ要求を受けた `render` が返すものと同じである。
- 二つの `check` は `Target` を引数に取らないので、フォントを読まないことは型で決まる。
- `shape` と `render` は、`check` を呼ばなくても同じ確かめを行う。
- `Image::pixels` は、`is_color` が `false` なら行の順の被覆率 (0 が地、255 がインク) を、`true` なら行の順の乗算していない RGBA を返す。長さは、グレースケールで `width × height`、RGBA で `width × height × 4` である。

### inspect の人が読める出力

`axes` の要素は、`<tag> <min>/<default>/<max>` と書き、要素を `, ` で区切る。
数は、Rust の `f64` の `Display` の形 (`100`、`0.5` など) で書く。

人が読める出力では、テーブル、スクリプト、言語、機能のタグの終わりの空白を書かない (`CFF `、`SVG ` は `CFF`、`SVG` と書く)。
`--json` の出力では、タグを 4 バイトのまま書く。

空の配列は、`null` と同じく `none` と書く。
たとえば、カラーのテーブルを持たないフェイスでは `  color: none` と書く。

言語システムの行の `<機能>` は、次のように書く。

| 必須の機能 | 機能の配列 | `<機能>` |
| --- | --- | --- |
| ある | 空でない | `required <tag>; <tag>, <tag>` |
| ある | 空 | `required <tag>` |
| 無い | 空でない | `<tag>, <tag>` |
| 無い | 空 | `none` |

この規則で、人が読める出力のどの行も空白で終わらない。
`--json` の出力では、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) のとおり、空の配列と `null` を区別する。

### 文書と前の ADR の記録

`docs/specifications.md` の「フォントファイルを調べる」の節で、機能の一覧と `check` の既にある記述をこの ADR に合わせて直し、この ADR へのリンクを足す。
`extents`、`Image::pixels`、`inspect` の人が読める出力の規則を、同じ節に書き足す。

この ADR を採択するときに、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) のステータスに次の変更を記録する。

- 「不変条件」の節の境界の入力の表の `--features '!!!'` と、「shape」の節の `--features` の読み方を、この ADR が置き換える。
- 「shape」の節の `extents` の値、「公開 API」の節、「inspect」の節の人が読める出力を、この ADR が補う。

## 実装しないこと

- 機能のタグの中身の文字の検査。
- `inspect`、`validate`、`shape` の `--json` の出力の形の変更。
- `ShapeRequest` と `RenderRequest` の欄の変更。

## 不変条件

- I1: `--features` の一覧は、`,` と空白で区切って空の項目を捨てた各項目を `Feature::parse` が読めるときに限り受けつけられ、読めない項目が一つでもあれば `shape` と `render` は `invalid_shape_option` で止まる。
- I2: `shape` の各グリフの `extents` は、`Outlines::glyph_extents` が値を返せばその値であり、返さないときに限り `null` である。
- I3: `ShapeRequest::check` は同じ要求を受けた `shape` と、`RenderRequest::check` は同じ要求を受けた `render` と、フォントを読む前に返す誤りが同じであり、誤りが無ければ `Ok(())` を返す。
- I4: `render` が返した `Image` の `pixels` の長さは、`is_color` が `false` なら `width × height`、`true` なら `width × height × 4` である。
- I5: `inspect` の人が読める出力では、値が `null` か空の配列のキーの行は `  <キー>: none` であり、どの行も空白で終わらない。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `--features '!!!'` で `shape` | 止まらない | I1 |
| `--features kern` (4 バイト)、`--features -liga`、`--features 'kern,,liga'`、`--features 'kern liga'` | 止まらない | I1 |
| `--features 'kern,toolong'`、`--features 'liga=x'` | `invalid_shape_option` で止まる | I1 |
| スペース一文字を `glyf` のフォントで `shape` | `extents` は 0 のオブジェクト | I2 |
| 有効な要求と、改行を含む文字列の要求で、`ShapeRequest::check` と `shape` | どちらも `Ok` と、どちらも `invalid_text` | I3 |
| 空の文字列の要求で、`ShapeRequest::check` と `RenderRequest::check` | `Ok(())` と `invalid_text` | I3 |
| 1 グリフを `--color` なしと `--color` ありで `render` | 長さは `width × height` と、RGBA なら `width × height × 4` | I4 |
| カラーのテーブルと可変軸を持たないフェイスを `inspect` | `  color: none` と `  axes: none` | I5 |
| `CFF ` のアウトラインを持つフェイスを `inspect` | `  outlines: CFF` | I5 |
| 機能が空の言語システムを持つフェイスを `inspect` | その行は `none` か `required <tag>` で終わる | I5 |

## 受けいれ条件

- A1: 不変条件 I1 から I5 のテストが通る。
- A2: [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) のテストを含め、`cargo test --workspace --locked --all-targets` が通る。

## テスト設計

テストは `tests/font_probe.rs` に足し、名前を `adr0037_i<番号>_…` とする。
フォントは、[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) のテストと同じく、テストの中で組み立てる。

- I1: 境界の表の 8 つの `--features` の値で CLI の `shape` を動かし、終了コードとエラーのコードを確かめる。`-liga` は、`--features` と別の引数として渡す。
- I2: スペースのグリフを持つ `glyf` のフォントでスペース一文字をシェーピングし、`extents` が 0 のオブジェクトであることを確かめる。
- I3: 境界の表の要求で、`check` の結果と、同じ要求を受けた `shape` か `render` の結果を比べる。
- I4: グレースケールと RGBA の画像で、`pixels` の長さを確かめる。
- I5: カラーのテーブルと可変軸を持たないフォント、`CFF ` のフォント、機能が空の言語システムを持つフォントを `inspect` し、該当する行と、どの行も空白で終わらないことを確かめる。

[ADR 0033](0033-inspect-validate-shape-and-render-font-files.md) の `adr0033_i11_i13_…` は `--features` に `kern,toolong` と `liga=x` を使い、この ADR でも止まる値なので変えない。

## トレードオフ

機能のタグの中身を確かめないので、打ち間違えたタグ (`!!!` など) は止まらず、どのルックアップにも当たらないまま結果を返す。
その代わり、`hb-shape` と `sofel shape` が全項目を読める一覧は、ktav にそのまま渡せる。

空の配列を `none` と書くと、人が読める出力では `null` と空の配列を区別できない。
区別が要る使い手は `--json` を使う。

## 参考文献

- [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md)
- HarfBuzz `hb_feature_from_string`: https://harfbuzz.github.io/harfbuzz-hb-common.html#hb-feature-from-string
