# ADR 0047: 既存のフォントの字形を編集する

Status: superseded-pending [{"part":"受けるフォント","by":[],"kind":"note","note":"色を持つ SVG を monochrome = true 無しで受けない決まりは、足すときと同じく、[[replace]] で置き換えるときにも当てはめる。実装しないことの、色の表を持つフォントへの色の字形の追加を避けるためである (メンテナーの決定、2026-12-10)"}]

## 文脈

外字を組むとき、利用者は、本文のフォントに足りない字形を足したり、合わない字形を直したりしたい。
本文のフォントとは別の外字のフォントを作ると、太さや字面の合わせと、組版での切り替えの手間が増える。
[ADR 0045](0045-build-fonts-from-svg.md) は SVG から新しいフォントを作るが、既存のフォントは変えない。

この ADR は、ktav の管理データにある既存のフォントを元に、字形を編集したフォントを作る `ktav font edit` を決める。
編集は、字形の輪郭の置き換え、字形の追加、メトリクスの変更、文字の対応の削除と、[ADR 0046](0046-add-glyph-variants.md) の異体字の追加である。
既存のフォントを変えた派生のフォントは配布の条件を受けるので、合成フォントと同じライセンスの確かめを通す。

## 調査した事項

ktav のコードは、コミット [0bb9684](https://github.com/tett23/ktav/tree/0bb968492db5d19130f06debc5c4c7433a6145e9) で読んだ。
sofel のコードは、ktav が依存するタグ `v1.0.0-rc4` で読んだ。

### フォント ID とフェイス

- 合成フォントのレシピの `Adjustment` は、構成フォントを ktav のフォント ID (`font`) で指す (`src/compose.rs` 54 行目)。
- フォントの記録 `FontInfo` は、フェイスの番号 `face` を持つ (`src/model.rs` 101 行目)。
  フォント ID で指すと、記録したフェイスの番号を使う ([仕様書](../specifications.md) 624 行目)。
- カタログのフォントの ID は、`catalog:` に続けて、アーカイブの名前と文書とフェイスの番号の SHA-256 の 16 進数を書いたものである (`src/catalog.rs` 1078-1081 行目、1084-1088 行目、`src/lib.rs` 59-61 行目)。

### 合成フォントの確かめと書き出し

- `compose::preflight` (`src/compose.rs` 268 行目) は、確認済みの OFL 1.1 同士か MIT 同士だけを許す (305-314 行目)。
- レシピのフォント ID が管理データに無ければ、`missing_font_source` の問題にする (296-301 行目)。
- 構成フォントごとの確かめは、`inspect_source` (327 行目) が行う。
  ファミリー名の重なり、フォントが手元に無いこと、ライセンスが確かめられていないことを問題にする。
  バイト列が記録と違うときの `font_changed`、`fsType` の確かめ、ライセンスの文書の確かめも、この関数が行う (364-379 行目)。
  `fsType` を読めなければ、`embedding_unverified` の問題にする (414-420 行目)。
- OFL の予約名は、`inspect_reserved_names` (`src/compose.rs` 475 行目) が、出力のファミリー名の語と照らす。
  - 予約名の宣言を確かめられなければ `rfn_unverified` の問題にする。
  - 語が重なれば `reserved_font_name` の問題にする。
- `validate_output` (`src/compose_ttf.rs` 1114 行目) は、出力の名前の表の名前 ID 1、3、4、6、16、18、20、21、25 を、予約名と照らす (1149-1170 行目)。
- 合成フォントの PostScript 名は、ファミリー名に必ず `-Regular` を付ける (`src/compose_ttf.rs` 2197 行目)。
- `publish` (`src/compose_ttf.rs` 2309 行目) は、`composition.json` と、ライセンスの文書を置く `notices/` を書く (2327-2343 行目、2357 行目)。

### 輪郭の読み書き

- TrueType の字形は、`expanded_outline` (`src/compose_ttf.rs` 1556 行目) が複合の字形を展開して読み、`encode_outline` (1665 行目) が書く。
  三次の点を持つ字形は拒む (1587-1588 行目)。
- CFF の字形は、`compose_cff::outline` (`src/compose_cff.rs` 28 行目) が 16.16 の固定小数点の精度で読み、`cff_glyph` (476 行目) が書く。
  ヒントは書かない。
- CFF の表は、`cff_table` (`src/compose_cff.rs` 579 行目) が書く。
  `cff_table` は、CID を字形番号と同じにし、FD を一つだけ持つ CID-keyed の CFF を書く (577 行目の注釈)。
  ROS は `Adobe` と `Identity` である (600 行目)。
  Top DICT には、ROS、`CharstringType`、`FontBBox`、`FontMatrix`、`CIDCount` とオフセットだけを書き、`Notice` と `Copyright` を書かない (605-623 行目)。
  charset は、字形番号をそのまま CID にする形である (625-631 行目)。
  Private DICT には、`defaultWidthX` と `nominalWidthX` だけを書く (634 行目)。
  charstring の送り幅は `i16` に直す (669-670 行目)。
- ktav にも、ktav が依存する sofel `v1.0.0-rc4` にも、三次の曲線を TrueType の二次の点の列に直す処理は無い。
  sofel-gpu の cu2qu の移植 (`crates/sofel-gpu/src/cubic.rs` 1 行目) は、GPU のテクセルを出す (`crates/sofel-gpu/src/lib.rs` 90 行目)。
- sofel-subset の `subset` (`crates/sofel-subset/src/lib.rs` 57 行目) は字形を減らすもので、一つの字形の輪郭を差し替える関数は無い。

### レイアウトの表の読み書き

- `read_layout` (`src/compose_layout.rs` 615 行目) は、GSUB の版 1.0 と 1.1 だけを読み、`FeatureVariations` を持つ表と、無い lookup や機能を指す表を誤りにする (620-630 行目、654-687 行目)。
- `read_layout` が読む GSUB の lookup の型は 1 から 6 と 8 で、拡張の lookup (型 7) は中の型で読む (567-580 行目、736-750 行目)。
  サブテーブルの形式は、型 1 の形式 1 と 2、型 2 と 3 と 4 の形式 1、型 5 と 6 の形式 1 から 3、型 8 の形式 1 だけを読み、ほかは誤りにする (1149-1191 行目、1220-1223 行目)。
- `write_layout` (2625 行目) は、すべての lookup を拡張の lookup にして書き、機能の記録を、タグと lookup の組ごとに一つ、タグの順に書く (2634-2644 行目、2689-2690 行目)。
- `read_layout` は、機能の表から lookup の番号の列だけを読み、`FeatureParams` を読まない (639-644 行目)。
  `write_layout` は、機能の表の `FeatureParams` を常に 0 で書く (2674 行目)。

### 三次の曲線の近似の上限

fontTools の `cu2qu` は、コミット af032c141 の `Lib/fontTools/cu2qu/cu2qu.py` で読んだ。
`cubic_approx_spline` (404 行目) は、三次の曲線を n 個に等分し、各区間の二次の制御点を `cubic_approx_control` (260 行目) の式で置き、区間の端を隣りの制御点の中点に置く (447 行目)。
誤差は、二次の曲線を三次に直したものと元の区間の差で測る (458 行目)。
n の上限 `MAX_N` は 100 である (32 行目)。
この手順を作業用の Python に写し、各区間の差を 65 点で標本にした最大の距離を誤差として計算した。
fontTools の関数そのものは動かしていない。
計算のスクリプトはコミットしない。

- 制御点が `(-A, -A)`、`(A, A)`、`(-A, -A)`、`(A, A)` の三次の曲線では、誤差を 0.016 (`units_per_em` が 16 のときの許容の誤差) の内に入れる最小の n は、A が 4000 で 94、A が 4800 で 100、A が 5000 で 102、A が 32767 で 190 であった。
- `glyf` の座標の範囲の内でも、`units_per_em` が小さければ、n が 100 では足りない入力がある。

### sofel の検証

- `ktav font validate` は `sofel_validate::validate` を呼ぶ (`src/probe.rs` 647 行目)。
- 指摘は、フェイスの番号、テーブル、位置、重大度 (`error` か `warning`)、種類、文を持つ ([仕様書](../specifications.md) 651 行目)。

## 実装すること

### 入力の形

`ktav font edit MANIFEST --to DIR` は、編集のマニフェスト `MANIFEST` を読み、編集したフォントを `DIR` に書く。
Rust のライブラリでは、`Library::edit_preflight(&edit)` が確かめだけを行い、`Library::edit_font(&edit, &dir)` が書く。
マニフェストの例は次のとおりである。
例の `font` の値は仮の値で、実際には `catalog:` に続く SHA-256 の 16 進数などのフォント ID を書く。

```toml
[source]
font = "catalog:<SHA-256 の 16 進数>"

[font]
family = "Kotoba Mincho Gaiji"

[[replace]]
target = "U+8FBB"
svg = "glyphs/tsuji.svg"

[[glyph]]
name = "kuzu.var1"
svg = "glyphs/kuzu-var1.svg"

[[glyph]]
name = "gaiji_001"
svg = "glyphs/gaiji_001.svg"
codepoint = "U+E000"

[[metrics]]
target = "U+3001"
advance = 1000
left_side_bearing = 80

[[unmap]]
codepoint = "U+E8FF"

[[variation_sequence]]
base = "U+845B"
selector = "U+E0100"
glyph = "kuzu.var1"
```

元のフェイスは、`[source]` の `font` のフォント ID に記録したフェイスである。
マニフェストでフェイスの番号を指さないのは、フォント ID がすでにフェイスを決めているからである。

### キー

各表のキーは次のとおりである。
どの表でも、知らないキーは `invalid_manifest` の誤りにする。
値が範囲の外にあるときと、必須のキーが無いときも、`invalid_manifest` の誤りにする。

`[source]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `font` | 必須 | | 元のフォントのフォント ID |

`[font]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `family` | 必須 | | 出力のファミリー名 |
| `version` | 任意 | 元の値を残す | [ADR 0045](0045-build-fonts-from-svg.md) の `version` と同じ範囲。書けば、名前 ID 5 と `head` の `fontRevision` を書き直す |
| `ascender` | 任意 | 元の `OS/2` の `sTypoAscender` | 1 以上 32767 以下の整数。後の「座標の換算」の使い方だけに使う |
| `descender` | 任意 | 元の `OS/2` の `sTypoDescender` | -32768 以上 0 以下の整数。後の「座標の換算」の使い方だけに使う |

著作権の表示とライセンスは、編集できない。
元のフォントの名前 ID 0、13、14 は、そのまま残す。

`[[replace]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `target` | 必須 | | 置き換える元の字形。`U+` か `gid:` の形だけを受ける |
| `svg` | 必須 | | SVG のファイルのパス |
| `advance` | 任意 | 元の送り幅 | 送り幅。`CFF ` のフォントでは 0 以上 32767 以下、`glyf` のフォントでは 0 以上 65535 以下 |
| `monochrome` | 任意 | `false` | [ADR 0045](0045-build-fonts-from-svg.md) の `monochrome` と同じ |

`[[glyph]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `name` | 必須 | | [ADR 0045](0045-build-fonts-from-svg.md) の字形の名前の規則に従う。ただし、`.notdef` は使えない |
| `svg` | 必須 | | SVG のファイルのパス |
| `codepoint` | 任意 | 無し | [ADR 0045](0045-build-fonts-from-svg.md) の `codepoint` と同じ範囲 |
| `advance` | 任意 | `viewBox` の幅に `s` を掛けて丸めた値 | `[[replace]]` の `advance` と同じ範囲 |
| `monochrome` | 任意 | `false` | [ADR 0045](0045-build-fonts-from-svg.md) の `monochrome` と同じ |

`[[metrics]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `target` | 必須 | | 後の「字形の参照」の形で、変える字形を指す |
| `advance` | 任意 | 元の送り幅 | `[[replace]]` の `advance` と同じ範囲 |
| `left_side_bearing` | 任意 | 元の値 | -32768 以上 32767 以下の整数 |

`[[metrics]]` が `advance` も `left_side_bearing` も持たなければ、`invalid_manifest` の誤りにする。
次の字形に `left_side_bearing` を指しても、`invalid_manifest` の誤りにする。

- 輪郭の空の字形。
  動かす輪郭が無いからである。
- `glyf` のフォントの複合の字形。
  複合の字形の位置は部品の字形と部品の位置で決まり、複合の字形だけを動かせないからである。

`[[unmap]]` のキーは次のとおりである。

| キー | 必須 | 既定 | 範囲と意味 |
| --- | --- | --- | --- |
| `codepoint` | 必須 | | [ADR 0045](0045-build-fonts-from-svg.md) の `codepoint` と同じ範囲 |

`[[unmap]]` の文字が元の cmap に無ければ、`not_mapped` の誤りにする。
消すつもりの文字の書き間違いを、黙って見逃さないためである。

`[[variation_sequence]]` と `[[alternate]]` のキーは、[ADR 0046](0046-add-glyph-variants.md) のとおりである。

### 字形の参照

`[[metrics]]` の `target` と、[ADR 0046](0046-add-glyph-variants.md) の `glyph` と `alternate` は、次のどれかの形で字形を指す。

- `U+` に続く 4 から 6 桁の 16 進数: 元のフォントの cmap でその文字に対応する字形。
- `gid:` に続く 10 進数: 元のフォントの字形番号。
- それ以外: このマニフェストの `[[glyph]]` の `name`。

`[[replace]]` の `target` は、元のフォントの字形だけを指し、`U+` か `gid:` の形だけを受ける。
名前の形の `target` は、`invalid_manifest` の誤りにする。
足す字形の輪郭は、`[[glyph]]` の `svg` で決まるからである。

元の cmap に無い文字、元の字形の数以上の番号、無い名前を指せば、`unknown_glyph` の誤りにする。

### 編集の種類

マニフェストの編集は次の五つである。

| 表 | 意味 |
| --- | --- |
| `[[replace]]` | `target` の字形の輪郭を、SVG の輪郭に置き換える。字形番号は変えない |
| `[[glyph]]` | 字形を足す。`codepoint` があれば cmap に載せる |
| `[[metrics]]` | 送り幅と左のサイドベアリングを変える |
| `[[unmap]]` | cmap からその文字の対応と、その文字を基底とする異体字シーケンスを消す。字形は消さない |
| `[[variation_sequence]]` と `[[alternate]]` | 異体字を足す |

`[[glyph]]` の `codepoint` が、元の cmap にすでにある文字なら、`[[unmap]]` で消していない限り、`duplicate_codepoint` の誤りにする。
既存の字形を直したいのに足してしまう間違いを防ぐためである。
同じ字形を二つの `[[replace]]` が指すか、同じ字形を二つの `[[metrics]]` が指せば、`duplicate_edit` の誤りにする。
同じ字形を `[[replace]]` と `[[metrics]]` の両方が指せば、置き換えを先に行い、その後にメトリクスを変える。

`[[unmap]]` で字形を消さないのは、GSUB、GPOS、GDEF などの表が字形番号でその字形を指しているからである。
字形番号を保つと、それらの表を書き直さずに済む。

### 複合の字形

`glyf` のフォントでは、複合の字形が、ほかの字形を部品として指すことがある。
部品に使われている字形も、置き換えとメトリクスの変更の対象にできる。
その字形を直接か間接に部品として指す複合の字形は、部品の変更に合わせて形が変わる。

- そのような複合の字形のデータは、字形の頭の外接の箱だけを書き直し、ほかのバイト列を写す。
- `hmtx` の左のサイドベアリングは、外接の箱の左端との差が元と同じになるように書き直し、字形の原点を保つ。
- 元に `vmtx` があれば、上のサイドベアリングと外接の箱の上端の和が元と同じになるように、上のサイドベアリングを書き直す。
- 部品の位置を点の番号の組で決める複合の字形 (`ARGS_ARE_XY_VALUES` を持たない部品の記録がある字形) が、編集する字形を直接か間接に部品として指せば、`unsupported_source` の誤りにする。
  部品の輪郭が変わると、点の番号が合わなくなるからである。
- `USE_MY_METRICS` を持つ部品の字形の送り幅が変われば、その複合の字形の送り幅も同じ値にする。
  左のサイドベアリングは、ほかの複合の字形と同じく、外接の箱の左端との差が元と同じになるように書き直す。

### 座標の換算

SVG の座標の換算は、[ADR 0045](0045-build-fonts-from-svg.md) の式を使う。
式の `ascender` と `descender` には、元のフォントの `OS/2` の `sTypoAscender` と `sTypoDescender` を使う。
`[font]` の `ascender` と `descender` で上書きできる。
和文のフォントでは、この二つが仮想ボディの上端と下端に当たるので、SVG の `viewBox` を全角の枠として描ける。

`ascender` と `descender` は、座標の換算と、置き換えた字形と足した字形の縦のメトリクスにだけ使う。
元のフォントの `OS/2` の `sTypoAscender` と `sTypoDescender`、`hhea` の `ascender` と `descender` は変えない。

置き換えた字形と足した字形に縦のメトリクス (`vmtx`) があれば、縦の送りは `ascender - descender` にし、上のサイドベアリングは `ascender` から字形の上端を引いた値にする。
元のフォントが `VORG` を持てば、その字形の縦の原点を `ascender` にする。

`[[metrics]]` の `left_side_bearing` は、輪郭を横に動かして、輪郭の左端と送り幅の始まりの差をその値にする。
`glyf` のフォントで単純な字形を動かすと、その字形の命令を落とす。
命令は元の点の位置に合わせて書かれているからである。
`advance` は、送り幅だけを変え、輪郭を動かさない。

### 受けるフォント

元のフォントは、`glyf` か `CFF ` の輪郭を持つ sfnt である。
次のフォントは、`unsupported_source` の誤りにする。

- `CFF2` の輪郭を持つ。
- `fvar` を持つ (可変フォント)。
- cmap に Unicode の部分表 (後の「cmap」の五つのどれか) が無い。
- `OS/2` が無い。
  `OS/2` が無いと、ライセンスの確かめで `fsType` を確かめられないからである (`src/compose.rs` 414-420 行目)。
- `sTypoAscender` が 0 以下か、`sTypoDescender` が正である。
  ただし、`[font]` が `ascender` と `descender` の両方を持てば受ける。
- `sbix` を持つフォントに字形を足す。
  `sbix` の表の中のオフセットの並びの長さが字形の数で決まるからである。
- 元の GSUB を `read_layout` が読めない。
- 置き換えかメトリクスの変更の対象の字形か、それを直接か間接に部品として指す複合の字形が、`COLR`、`SVG `、`sbix`、`CBDT` のどれかに載る。
  輪郭を変えても、色の字形が古いまま残るからである。
- 置き換えかメトリクスの変更の対象の字形か、それを直接か間接に部品として指す複合の字形が、`EBDT` と `EBLC` の埋め込みのビットマップを持つ。
  輪郭を変えても、ビットマップが古いまま残るからである。
- 前の「複合の字形」の、点の番号の組で部品の位置を決める複合の字形が、編集する字形を指す。
- 色を持つ SVG を `monochrome = true` 無しで足すときに、元のフォントが `COLR`、`SVG `、`sbix`、`CBDT` のどれかをすでに持つ。
- 元のフェイスの検証に、重大度が `error` の指摘がある (後の「出力の検証」)。
- `CFF ` のフォントで、編集しない元の字形を `compose_cff::outline` で読めないか、その送り幅が `i16` に収まらない。
  `cff_table` で全字形を書き直せないからである。

### 輪郭の形

出力の輪郭の形は、元のフォントと同じにする。

- `CFF ` のフォントは、`font.otf` に書く。
  全字形の輪郭を `compose_cff::outline` で読み直し、合成フォントと同じ `cff_table` で書く。
- `glyf` のフォントは、`font.ttf` に書く。
  置き換えも足しもしない字形のデータ (命令を含む) は、前の「複合の字形」と「座標の換算」の場合を除き、バイト列をそのまま写す。
  SVG の三次の曲線は、二次の曲線で近似する。
  近似の許容の誤差は `units_per_em` の 1000 分の 1 である。
  近似した後の点は、最も近い整数に丸め、0.5 は 0 から遠い方へ丸める。
  丸めた点の座標が `int16` に収まらなければ、`coordinate_out_of_range` の誤りにする。

`cff_table` で書き直すと、元の CFF の次のものが失われる。

- ヒント。
- サブルーチン。
- ROS。
  出力の ROS は `Adobe-Identity` になる。
- CID。
  出力の CID は字形番号と同じになる。
- 字形の名前。
- Top DICT の `Notice` と `Copyright`。
- 複数の FD。
  出力の FD は一つになる。
- Private DICT の値 (`BlueValues`、`StdHW` などのヒントの値)。
  出力の Private DICT は `defaultWidthX` と `nominalWidthX` だけを持つ。

三次の曲線の近似は、fontTools の `cu2qu` (MIT) の手順を ktav に移植して行う。
近似の手順は、三次の曲線を n 個に等分し、各区間を一つの二次の曲線で表し、区間の端の点を隣りの二次の曲線の制御点の中点に置く。
n を 1 から 100 まで増やし、誤差が許容の内に入った最初の n を使う。
100 で入らなければ、`coordinate_out_of_range` ではなく `approximation_failed` の誤りにする。
前の「三次の曲線の近似の上限」の計算のとおり、`units_per_em` が小さく座標の大きい曲線では、入力で `approximation_failed` が起きる。

### 書き直す表と写す表

次の表は、編集に合わせて書き直す。

| 表 | 書き直すこと |
| --- | --- |
| `glyf` と `loca`、または `CFF ` | 置き換えた字形と足した字形の輪郭。前の「複合の字形」の外接の箱。動かした単純な字形の輪郭と命令 |
| `hmtx` | 置き換えた字形、足した字形、`[[metrics]]` の字形、前の「複合の字形」の送り幅とサイドベアリング。すべての字形に送り幅と左のサイドベアリングの組を書く |
| `hhea` | `advanceWidthMax`、`minLeftSideBearing`、`minRightSideBearing`、`xMaxExtent`、`numberOfHMetrics` |
| `vmtx` と `VORG` | 元にあれば、上の「座標の換算」のとおり。`vmtx` は、すべての字形に縦の送りと上のサイドベアリングの組を書く |
| `vhea` | 元にあれば、`advanceHeightMax`、`minTopSideBearing`、`minBottomSideBearing`、`yMaxExtent`、`numOfLongVerMetrics` |
| `cmap` | 後の「cmap」のとおり |
| `maxp` | 字形の数。`glyf` のフォントでは版 1.0 で、`maxPoints`、`maxContours`、`maxCompositePoints`、`maxCompositeContours`、`maxComponentElements`、`maxComponentDepth` を求め直し、`maxZones`、`maxTwilightPoints`、`maxStorage`、`maxFunctionDefs`、`maxInstructionDefs`、`maxStackElements`、`maxSizeOfInstructions` を写す |
| `head` | 全字形の外接の箱、`checkSumAdjustment`、`indexToLocFormat`。`indexToLocFormat` は、短い形で `loca` のオフセットが収まらなければ長い形 (1) にする。`[font]` の `version` があれば `fontRevision` |
| `OS/2` | 後の「OS/2」のとおり |
| `name` | 後の「名前の表」のとおり |
| `post` | 版 2 なら、足した字形の名前を足す。版 1 で字形を足すなら、版 2 にし、標準の 258 個の名前に続けて足した字形の名前を書く。ほかの版は写す |
| `GSUB` | [ADR 0046](0046-add-glyph-variants.md) の `[[alternate]]` があるときだけ、後の「既存の GSUB への異体字の登録」のとおりに書き直す |
| `COLR` と `CPAL` | 色の表を持たないフォントにカラーグリフを足すときだけ、[ADR 0045](0045-build-fonts-from-svg.md) のとおりに新しく書く |

外接の箱とサイドベアリングは、[ADR 0045](0045-build-fonts-from-svg.md) の「外接の箱とサイドベアリング」のとおりに求める。
求めた値が `int16` に収まらなければ、`coordinate_out_of_range` の誤りにする。

`post` の版 2 (版 1 から書き直す場合を含む) で、足した字形の名前か層の字形の名前が元の字形の名前と重なれば、`duplicate_glyph_name` の誤りにする。

`hdmx`、`LTSH`、`VDMX`、`DSIG` は、出力に含めない。
前の三つは、輪郭から計算した画素の値を持ち、編集した字形で古くなるからである。
`DSIG` の署名は、どの編集でも合わなくなるからである。
`EBDT`、`EBLC`、`EBSC` は、前の「受けるフォント」で対象の字形がビットマップを持たないと確かめたうえで、そのまま写す。
上に挙げないほかの表は、そのまま写す。

足した字形は、元の字形の後に、マニフェストの順に並べる。
カラーグリフの層の字形は、それらの後に並べる。
足した字形の数を含めて字形の数が 65535 を超えれば、`too_many_glyphs` の誤りにする。

### cmap

元のフォントの文字の対応は、cmap の次の部分表のうち、最初にあるものから読む。

1. プラットフォーム 3、エンコーディング 10。
2. プラットフォーム 0、エンコーディング 4。
3. プラットフォーム 0、エンコーディング 6。
4. プラットフォーム 3、エンコーディング 1。
5. プラットフォーム 0、エンコーディング 3。

元の異体字シーケンスは、プラットフォーム 0、エンコーディング 5 の format 14 から読む。

出力の cmap は、[ADR 0045](0045-build-fonts-from-svg.md) の「cmap」と同じく、format 4、format 12、format 14 を書く。
format 14 は、元のフォントか、マニフェストが異体字シーケンスを持つときだけ書く。
元のほかの部分表は書かない。

### OS/2

`OS/2` は、次の欄を書き直し、ほかの欄を写す。

| 欄 | 値 |
| --- | --- |
| `xAvgCharWidth` | 送り幅が 0 でない字形の送り幅の平均を、0.5 を 0 から遠い方へ丸めた値 |
| `usFirstCharIndex` と `usLastCharIndex` | [ADR 0045](0045-build-fonts-from-svg.md) の「OS/2 の値」と同じ規則で、出力の cmap から求める |
| `ulUnicodeRange1` から `ulUnicodeRange4` | 出力の cmap の符号位置が属する範囲のビット |
| `usWinAscent` | 元の値と、`head` の `yMax` の大きい方 |
| `usWinDescent` | 元の値と、`head` の `yMin` の符号を変えた値の大きい方 |
| `usMaxContext` | 版 2 以上で、元の値と、足した lookup の文脈の長さ (切り替えでは 1) の大きい方 |

### 名前の表

サブファミリーは、元のフォントの名前 ID 17 の、プラットフォーム 3、エンコーディング 1、言語 0x409 の記録の値である。
その記録が無ければ、名前 ID 2 の同じ記録の値で、それも無ければ `Regular` である。
サブファミリーが `Regular`、`Italic`、`Bold`、`Bold Italic` のどれかなら、それを RIBBI のサブファミリーという。
RIBBI でないサブファミリーは、末尾の型と残りの部分に分ける。
末尾の型は、サブファミリーが空白と `Bold Italic`、`Italic`、`Bold` のどれかで終われば、この順に調べて最初に合ったものである。
残りの部分は、サブファミリーから末尾の空白と型を除いたものである。
末尾の型が無ければ、残りの部分はサブファミリー全体である。

名前の表は、名前 ID ごとに次のとおりにする。

| 名前 ID | RIBBI のサブファミリー | ほかのサブファミリー |
| --- | --- | --- |
| 1 | `family` | `family` と空白と残りの部分 |
| 2 | サブファミリー | 末尾の型。末尾の型が無ければ `Regular` |
| 3 | `<version>;<名前 ID 6 の値>` | 同じ |
| 4 | サブファミリーが `Regular` なら `family`。そうでなければ、`family` と空白とサブファミリー | `family` と空白とサブファミリー |
| 5 | `[font]` の `version` があれば、`Version ` に続けてその文字列。無ければ元の記録を残す | 同じ |
| 6 | 後の PostScript 名 | 同じ |
| 16 | 消す | `family` |
| 17 | 消す | サブファミリー |
| 18、20、21、25 | 消す | 同じ |
| ほかの名前 ID | 元の記録を残す | 同じ |

名前 ID 3 の `<version>` は、`[font]` の `version` があればその文字列である。
無ければ、元の `head` の `fontRevision` を小数点以下 3 桁で書いた文字列である。

PostScript 名は、空白を除いた `family` と、`-` と、空白を除いたサブファミリーをつないだものである。
ただし、その名前が ASCII の英字と数字と `-` のほかの文字を含むか、63 文字を超えれば、`Ktav-` に、`<family>-<サブファミリー>` の SHA-256 の 16 進数の先頭 24 桁をつないだ名前にする。
合成フォントの `postscript_name` は必ず `-Regular` を付けるので (`src/compose_ttf.rs` 2197 行目)、編集はこの規則を別に持つ。
`CFF ` のフォントでは、`cff_table` に渡す PostScript 名も、この名前である。

書き直す名前 ID と消す名前 ID の記録は、すべてのプラットフォームと言語のものを消す。
そのうえで、書き直す名前 ID の記録を、プラットフォーム 3、エンコーディング 1、言語 0x409 で書く。
元のフォントがプラットフォーム 1 の記録を持てば、プラットフォーム 1、エンコーディング 0、言語 0 の記録も書く。
ただし、値を Mac Roman で表せない名前 ID では、プラットフォーム 1 の記録を書かない。

### 既存の GSUB への異体字の登録

元のフォントが GSUB を持てば、`read_layout` で読み、[ADR 0046](0046-add-glyph-variants.md) の lookup を、元の lookup の後に足し、[ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」のとおりに `write_layout` で書く。
元の lookup の番号は変わらない。
ただし、`read_layout` と `write_layout` は機能の `FeatureParams` を運ばないので、`ssXX` の UI 名や `cvXX` の引数は失われる。
`edit.json` に、`FeatureParams` を落とした機能のタグを記録する。
`read_layout` が読めない GSUB は、前の「受けるフォント」のとおり `unsupported_source` の誤りにする。

足した機能は、元の `ScriptList` のすべての用字系のすべての `LangSys` (既定の `LangSys` を含む) に登録する。
`LangSys` がすでに同じタグの機能を持てば、その機能の lookup の並びの後に、足した lookup を加える。
同じタグの機能の記録が複数あれば、そのどれにも加える。
同じタグの機能を持たない `LangSys` には、足した lookup だけを持つ機能を登録する。
元のフォントが GSUB を持たなければ、[ADR 0046](0046-add-glyph-variants.md) のとおり `DFLT` と `latn` に登録する。

元の GSUB で、`[[alternate]]` の `feature` と同じタグの機能が `glyph` をすでに覆っていれば、`alternate_conflict` の誤りにする。
元の `aalt` の機能が `glyph` をすでに覆っていても、`alternate_conflict` の誤りにする。
同じ字形に二つの置換があると、どちらが効くかが元の lookup の並びで決まり、マニフェストの意図と違うことがあるからである。
機能が字形を覆うとは、その機能が指すいずれかの lookup のいずれかのサブテーブルの、最初の入力の Coverage がその字形番号を含むことをいう。
型 5、6、8 のサブテーブルと、拡張の lookup の中のサブテーブルも含める。
比べるのは、マニフェストの参照を解いた後の字形番号である。

元の cmap の format 14 にある異体字シーケンスは残す。
マニフェストの `[[variation_sequence]]` が同じ `base` と `selector` の組を持てば、マニフェストの字形で置き換える。
出力に format 14 と `aalt` を書くのは、元のフォントかマニフェストがそれを持つときだけである。

### ライセンスの確かめ

書き出しの前に、合成フォントの構成フォントごとの確かめ (`src/compose.rs` 327 行目の `inspect_source`) と同じ確かめを、元のフォントと `family` に行う。
これは、`font_changed`、`fsType`、ライセンスの文書の確かめ (364-379 行目) を含む。

- 元のフォントのライセンスは、確かめ済みの OFL 1.1 か MIT でなければならない (`src/compose.rs` 305-314 行目と同じ規則)。
- OFL のフォントでは、`family` が予約名と語で重ならないことを、`inspect_reserved_names` と同じ規則で確かめる。
  書き出した後も、`validate_output` と同じく名前の表を照らす。
- 問題のコードは合成フォントと同じもの (`rfn_unverified`、`reserved_font_name` など) を使う。

これらの関数は今は合成フォントの中で非公開なので、元のフォント一つと出力の名前を受ける関数に切り出して、合成フォントと編集の両方から呼ぶ。
問題が一つでもあれば、`Library::edit_font` は書き出さずに `edit_preflight_failed` の誤りを返し、問題の一覧を添える。
`[source]` の `font` のフォント ID が管理データに無ければ、合成フォントと同じコード `missing_font_source` の誤りを返す。

### 書き出しと記録

出力先 `DIR` には、`font.ttf` か `font.otf`、`edit.json`、`notices/` を置く。
`edit.json` は、マニフェストの中身、元のフォントの ID と SHA-256 とフェイスの番号、各 SVG のファイルの SHA-256、出力のフォントの SHA-256、確かめの結果、`FeatureParams` を落とした GSUB の機能のタグを持つ。
`notices/` には、合成フォントと同じく、元のフォントのライセンスの文書を置く。
書き出しは、合成フォントの `publish` と同じく、一時ディレクトリに作ってから `NOREPLACE` で公開する。

### 出力の検証

書き出しの前に、元のフォントのファイルを `sofel_validate::validate` で検証する。
元のフェイスの指摘は、元のフェイスの番号を持つ指摘と、フェイスの番号を持たない指摘である。
元のフェイスの指摘に重大度が `error` のものがあれば、書き出さずに `unsupported_source` の誤りにする。
`error` の指摘を持つフォントは、編集した後も組版で正しく扱われないおそれがあるからである。

公開の前に、出力を sofel で読み直し、編集がマニフェストのとおりかを確かめる。
さらに、出力を `sofel_validate::validate` で検証する。
出力の指摘が次のどちらかに当たれば、公開せずに `invalid_output` の誤りにし、指摘を誤りの文言に含める。

- 重大度が `error` の指摘がある。
- 重大度が `warning` の指摘のうち、テーブルと種類の組が、元のフェイスの指摘に無いものがある。

元のフェイスの `warning` の指摘は、ktav の編集が生んだものではないので、出力に残ることを許す。

### 誤り

[ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0046](0046-add-glyph-variants.md) の誤りのコードを、同じ意味で使う。
どの誤りも、出力先に何も書かない。

この ADR で新しく足すコードは次のとおりである。

| コード | 起きるとき |
| --- | --- |
| `missing_font_source` | `[source]` の `font` のフォント ID が管理データに無い。合成フォントの問題と同じコードである |
| `duplicate_edit` | 同じ字形を二つの `[[replace]]` か二つの `[[metrics]]` が指す。同じ文字を二つの `[[unmap]]` が指す |
| `not_mapped` | `[[unmap]]` の文字が元の cmap に無い |
| `unsupported_source` | 上の「受けるフォント」の誤りに当たる |
| `approximation_failed` | 三次の曲線を、n が 100 までで許容の誤差の内に近似できない |
| `alternate_conflict` | 元の GSUB の同じタグの機能か `aalt` の機能が、`[[alternate]]` の `glyph` をすでに覆う |
| `edit_preflight_failed` | ライセンスの確かめに問題がある |

[ADR 0045](0045-build-fonts-from-svg.md) と [ADR 0046](0046-add-glyph-variants.md) のコードのうち、この ADR で起きるときを広げるものは次のとおりである。

| コード | 広げた起きるとき |
| --- | --- |
| `invalid_manifest` | 上の「キー」と「字形の参照」の決まりに合わない。`[[replace]]` の `target` が名前の形である。輪郭の空の字形か複合の字形に `left_side_bearing` を指す |
| `duplicate_glyph_name` | `post` の版 2 で、足した字形の名前か層の字形の名前が元の字形の名前と重なる |
| `duplicate_codepoint` | `[[glyph]]` の `codepoint` が、`[[unmap]]` で消していない元の cmap の文字である |
| `unknown_glyph` | 字形の参照が、元の cmap に無い文字か、範囲の外の字形番号を指す |
| `base_not_mapped` | `base` が、元の対応と編集を合わせた出力の cmap に載らない |
| `coordinate_out_of_range` | `glyf` のフォントで、丸めた点の座標か、外接の箱から求めた値が `int16` に収まらない |
| `too_many_glyphs` | 元の字形と足した字形と層の字形の数が 65535 を超える |
| `layout_overflow` | 元の GSUB に lookup を足した後、[ADR 0045](0045-build-fonts-from-svg.md) の「GSUB の書き出し」のとおりに収まらない |
| `invalid_output` | 上の「出力の検証」の指摘がある |

`invalid_output` は、ktav の書き方の誤りでだけ起き、入力では起こせない。
`layout_overflow` は、[ADR 0045](0045-build-fonts-from-svg.md) と同じく、テストの入力が大きくなりすぎる。
そのため、この二つのテストは、確かめの関数と `write_layout` を、テストでだけ使う差し替えの口で、誤りを返す関数に差し替えて行う。
`approximation_failed` は、入力で起こせるので、入力のテストで確かめる。

### 仕様書と README

仕様書に「既存のフォントを編集する」の節を足し、マニフェスト、受けるフォント、書き直す表、名前の表、ライセンスの確かめ、検証、誤りのコードを書く。
README に、`ktav font edit` の使い方を短く書く。

## 実装しないこと

- 字形の削除と、字形番号の付け直し。
- 合字の追加と、GPOS のカーニングの変更。
  置き換えた字形の元のカーニングは残る。
- 元の色の字形 (`COLR`、`SVG `、`sbix`、`CBDT`) の編集と、それらを持つフォントへの色の字形の追加。
- 埋め込みのビットマップ (`EBDT` と `EBLC`) の編集。
- 可変フォントと `CFF2` のフォントの編集。
- GSUB の機能の `FeatureParams` を保つこと。
- TrueType のヒントの命令を、置き換えた字形、足した字形、動かした字形に付けること。
- `CFF ` のフォントのヒント、サブルーチン、ROS、CID、字形の名前、`Notice` と `Copyright`、複数の FD、Private DICT の値を保つこと。
- 点の番号の組で部品の位置を決める複合の字形の部品の編集。
- 著作権の表示とライセンスの名前の編集。
- OFL 1.1 と MIT のほかのライセンスのフォント、OS のフォントの編集。
- 編集したフォントの、ktav の管理データへの自動の取り込み。
- WASI と、macOS と Linux のほかの OS での書き出し。

## 不変条件

- I1: 編集しない字形 (`[[replace]]` と `[[metrics]]` の対象でなく、対象の字形を直接にも間接にも部品として指さない元の字形) の輪郭と送り幅は出力でも元と同じで、`glyf` のフォントではその字形のデータのバイト列も同じである。
- I2: `[[replace]]` の字形の字形番号は、出力でも元と同じである。
- I3: 足した字形の字形番号は、元の字形の数から始まり、マニフェストの順に並ぶ。
- I4: `[[unmap]]` の文字は、同じ符号位置の `[[glyph]]` が無い限り出力の cmap に無く、ほかの元の cmap の対応は、マニフェストが変えない限り残る。
- I5: `glyf` のフォントで置き換えた字形の輪郭は、SVG を換算した三次の曲線から、どの点でも `units_per_em / 1000 + √2/2` の内にある。
- I6: `[[metrics]]` の字形の送り幅は `advance` に等しく、左のサイドベアリングは `left_side_bearing` に等しい。
- I7: 出力の GPOS と GDEF のバイト列は元と同じで、元の GSUB の lookup は、出力でも同じ番号で、読んだ規則も同じである。
- I8: 出力の名前の表の名前 ID 1、3、4、6、16、18、20、21、25 のどれにも、元のフォントの予約名と語で重なるものは無い。
- I9: 出力を `sofel_validate::validate` で検証すると、`error` の指摘は無く、`warning` の指摘のテーブルと種類の組は、元のフェイスの指摘にある。
- I10: 誤りのとき、出力先には何も作られない。
- I11: 元のフォントもマニフェストも異体字シーケンスを持たなければ、出力の cmap に format 14 は無く、元のフォントが `aalt` を持たずマニフェストに `[[alternate]]` が無ければ、出力に `aalt` の機能は無い。

境界の入力は次のとおりである。
境界の入力のフォントは、後の「テスト設計」の補助で作る。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 編集が一つも無いマニフェスト | 字形と送り幅と cmap の対応は元と同じで、名前が変わる | I1, I4, I8, I9 |
| format 14 も `aalt` も無いフォントに、異体字の指定の無いマニフェスト | 出力にも format 14 と `aalt` が無い | I11 |
| format 14 を持つフォントに、異体字シーケンスの無いマニフェスト | 元の format 14 が残る | I4, I11 |
| `target = "gid:0"` | `.notdef` を置き換える | I2 |
| `target = "gid:N"` で N が元の字形の数 | `unknown_glyph` | I10 |
| `[[replace]]` の `target` が名前の形 | `invalid_manifest` | I10 |
| 元の字形の数が 65535 で、字形を一つ足す | `too_many_glyphs` | I10 |
| 元の字形の数が 65534 で、字形を一つ足す | 受ける | I3 |
| `post` の版 2 で、足した字形の名前が元の字形の名前と同じ | `duplicate_glyph_name` | I10 |
| `post` の版 2 で、足したカラーグリフの層の字形の名前が元の字形の名前と同じ | `duplicate_glyph_name` | I10 |
| `post` の版 1 のフォントに字形を足す | `post` は版 2 になり、258 個の標準の名前の後に足した字形の名前を持つ | I3, I9 |
| `post` の版 1 のフォントで、足した字形の名前が標準の名前と同じ | `duplicate_glyph_name` | I10 |
| `sbix` を持つフォントに字形を足す | `unsupported_source` | I10 |
| `sbix` に載る字形を部品として指す複合の字形の部品を置き換える | `unsupported_source` | I10 |
| `CFF ` のフォントで、編集しない字形の送り幅が 32768 | `unsupported_source` | I10 |
| `ss01` の `FeatureParams` を持つ GSUB に `[[alternate]]` を足す | `ss01` の `FeatureParams` は落ち、`edit.json` に `ss01` が記録される | I7, I9 |
| `[[unmap]]` の文字に異体字シーケンスがある | 異体字シーケンスも消える | I4 |
| `[[unmap]]` と `[[glyph]]` が同じ文字を持つ | 新しい字形がその文字に載る | I3, I4 |
| `[[unmap]]` の文字が元の cmap に無い | `not_mapped` | I10 |
| `[[glyph]]` の `codepoint` が元の cmap にある | `duplicate_codepoint` | I10 |
| `[[metrics]]` にキーが無い | `invalid_manifest` | I10 |
| 輪郭の空の字形に `left_side_bearing` | `invalid_manifest` | I10 |
| 複合の字形に `left_side_bearing` | `invalid_manifest` | I10 |
| `glyf` の単純な字形に `left_side_bearing` | 輪郭を動かし、その字形の命令を落とす | I6, I9 |
| 同じ字形に `[[replace]]` と `[[metrics]]` | 置き換えた輪郭に、メトリクスの変更が効く | I2, I6 |
| `CFF ` のフォントで `advance` が 32767 | 受ける | I6, I9 |
| `CFF ` のフォントで `advance` が 32768 | `invalid_manifest` | I10 |
| `glyf` のフォントで `advance` が 65535 | 受ける | I6, I9 |
| `left_side_bearing` が -32768 か 32767 | 受ける | I6 |
| `[font]` に知らないキー | `invalid_manifest` | I10 |
| `glyf` のフォントで直線だけの SVG | 点を丸めるが、近似はしない | I5 |
| `glyf` のフォントで、丸めた点の座標が 32768 | `coordinate_out_of_range` | I10 |
| `units_per_em` が 16 の `glyf` のフォントで、換算した制御点が `(-4000, -4000)`、`(4000, 4000)`、`(-4000, -4000)`、`(4000, 4000)` の曲線 | 計算では n が 94 で近似でき、受ける | I5, I9 |
| `units_per_em` が 16 の `glyf` のフォントで、換算した制御点が `(-32767, -32767)`、`(32767, 32767)`、`(-32767, -32767)`、`(32767, 32767)` の曲線 | 計算では n が 190 要るので `approximation_failed` | I10 |
| 複合の字形の部品を置き換える | その複合の字形も形が変わり、部品を指さない字形は元と同じ | I1, I9 |
| 点の番号の組で部品の位置を決める複合の字形の部品を置き換える | `unsupported_source` | I10 |
| `USE_MY_METRICS` を持つ部品の送り幅を変える | 複合の字形の送り幅も同じ値になり、左のサイドベアリングと外接の箱の左端の差は元と同じ | I6, I9 |
| `vmtx` を持つフォントで、複合の字形の部品を置き換える | 複合の字形の上のサイドベアリングと `yMax` の和は元と同じ | I9 |
| `CFF2` のフォント | `unsupported_source` | I10 |
| Unicode の cmap の部分表を持たないフォント | `unsupported_source` | I10 |
| `OS/2` を持たないフォント | `[font]` が `ascender` と `descender` を持っても `unsupported_source` | I10 |
| `sTypoAscender` が 0 のフォントで、`[font]` が `ascender` と `descender` を持つ | 受ける | I9 |
| `sTypoAscender` が 0 のフォント | `unsupported_source` | I10 |
| `FeatureVariations` を持つ GSUB | `read_layout` が読めないので `unsupported_source` | I10 |
| 置き換えの対象が埋め込みのビットマップを持つ | `unsupported_source` | I10 |
| 元のフェイスに `error` の指摘がある | `unsupported_source` | I10 |
| `[source]` のフォント ID が管理データに無い | `missing_font_source` | I10 |
| `family` が OFL の予約名を含む | `edit_preflight_failed` | I8, I10 |
| サブファミリーが `Bold` のフォント | 名前 ID 1 は `family`、2 は `Bold`、16 と 17 は無い | I8, I9 |
| 名前 ID 17 が `Light` のフォント | 名前 ID 1 は `family Light`、2 は `Regular`、16 は `family`、17 は `Light` | I8, I9 |
| 名前 ID 17 が `Light Italic` のフォント | 名前 ID 1 は `family Light`、2 は `Italic`、16 は `family`、17 は `Light Italic` | I8, I9 |
| 元の `ss01` が `glyph` を単一の置換ですでに覆い、同じ `glyph` の `ss01` の `[[alternate]]` | `alternate_conflict` | I10 |
| 元の `ss01` の連鎖文脈の置換 (型 6 の形式 3) の最初の入力の Coverage が `glyph` を含む | `alternate_conflict` | I10 |
| 元の `aalt` が `glyph` をすでに覆う | `alternate_conflict` | I10 |
| 元の GSUB があり、`[[alternate]]` を足す | 元の lookup の番号と規則は変わらない | I7 |
| `write_layout` を、誤りを返す関数に差し替える | `layout_overflow` | I10 |
| 確かめの関数を、指摘を返す関数に差し替える | `invalid_output` | I10 |
| 元のフェイスに `warning` の指摘がある | その指摘は出力に残ってよい | I9 |

## 受けいれ条件

- A1: 不変条件 I1 から I11 のテストが通る。
- A2: OFL の和文フォントの一つの漢字を SVG で置き換え、私用領域に外字を一つ足したフォントを、`ktav font render` で描くと、置き換えた字形と足した字形が SVG のとおりに描かれる。
  手で確かめる。
- A3: A2 のフォントを `ktav font validate` で確かめると、`error` の指摘が無い。

## テスト設計

テストは、GSUB、GPOS、GDEF を持つ OFL の小さな TrueType と CFF のフォントと、テスト用の SVG を、`tests/fixtures/adr0047/` に足して使う。
TrueType のフォントは、複合の字形を持つものにする。

境界の入力のフォントは、テストの補助の関数で作る。
その補助は、小さな OFL の元のフォントの表 (`OS/2`、`cmap`、`post`、`GSUB`、`glyf` の複合の字形の旗、`head` の `unitsPerEm` など) を書き換え、ライセンスの文書とともに一時的な管理データに登録する。

- I1, I2, I3: 置き換えと追加を含む編集をして、元と出力の字形を sofel-outline で読み比べる。
  `glyf` のフォントでは、編集しない字形のバイト列を比べる。
  複合の字形の部品を置き換え、その部品を指さない字形だけが元と同じであることを確かめる。
- I4, I11: `[[unmap]]` と異体字の指定の有無で、cmap の format 4、12、14 と `aalt` の有無を比べる。
- I5: 三次の曲線を含む SVG で置き換える。
  出力の各二次の曲線の 100 個の標本の点から、元の三次の曲線を細かく折れ線に直したものまでの距離 (点と曲線の距離) を測り、最大が許容の内にあることを確かめる。
- I6: `[[metrics]]` の前後で `hmtx` と輪郭の左端を比べる。
- I7: 編集の前後で、GPOS と GDEF のバイト列を比べ、GSUB の元の lookup の番号と、読んだ規則を比べる。
- I8: 予約名を含む `family` と含まない `family` で、確かめの結果と出力の名前の表を比べる。
  RIBBI のサブファミリーとほかのサブファミリーで、名前 ID ごとの表のとおりに書かれたことも確かめる。
- I9: I1 から I8 と I11 のテストで作ったすべてのフォントを `sofel_validate::validate` で検証する。
  テストの関数を一つの補助にまとめ、作るたびに呼ぶ。
- I10: 誤りの表のコードごとに入力を作り、誤りのコードと、出力先が無いことを確かめる。
  `approximation_failed` も、境界の表の入力で確かめる。
  `invalid_output` と `layout_overflow` は、この入力のテストから除く。
- I10 (`invalid_output` と `layout_overflow`): テストでだけ使う差し替えの口で、確かめの関数と `write_layout` を誤りを返す関数に差し替え、誤りのコードと、出力先が無いことを確かめる。
- A2: 手で描き、出力の画像を目で確かめる。
- A3: CLI のテストで `ktav font edit` と `ktav font validate` を続けて動かす。

テストの名前は `adr0047_i1_…` の形にする。

## トレードオフ

- 字形を消さずに対応だけを消すと、出力のファイルに使われない字形が残る。
  しかし、レイアウトの表を書き直さずに済み、元の組版の振る舞いを壊さない。
- `CFF ` のフォントの全字形を `cff_table` で書き直すと、ヒント、サブルーチン、ROS、CID、字形の名前、`Notice` と `Copyright`、複数の FD、Private DICT の値が失われ、ファイルが大きくなる。
  CID で字形を指す組版の仕組みは、出力では元の CID を使えない。
  しかし、合成フォントと同じ書き方を使えるので、CFF の書き手を二つ持たずに済む。
- 置き換えた字形の元のカーニングが残るので、形が大きく変わった字形では、カーニングが合わないことがある。
- 複合の字形の部品を編集すると、その部品を使うほかの字形も変わる。
  利用者が一つの字形だけを直すつもりでも、部品を共有する字形が変わることがある。
- 動かした単純な字形の命令を落とすと、その字形は小さな大きさでヒントの無い描き方になる。
- 出力の検証で元の `warning` を許すと、出力が `ktav font validate` で指摘を一つも出さないとは限らない。
  しかし、元のフォントの指摘のために編集そのものができなくなることを避けられる。
- 三次の曲線を二次で近似して点を整数に丸めると、`glyf` のフォントの置き換えた字形は SVG と厳密には一致しない。
  近似の許容の誤差 1000 分の 1 em は、10.5 ポイントの文字で約 0.004 mm である。
- n の上限を 100 にすると、`units_per_em` が小さく座標の大きい曲線は近似できない。
  そのような入力は、SVG の曲線を分けてから渡す。
- GSUB を `write_layout` で書き直すと、機能の `FeatureParams` (`ssXX` の UI 名、`cvXX` の引数) が失われる。
  組版の側で、スタイルセットの名前が出なくなる。
  `edit.json` に落とした機能のタグを残すので、利用者は失われたことを確かめられる。

## 参考文献

- fontTools `cu2qu` (MIT): https://github.com/fonttools/fonttools/tree/main/Lib/fontTools/cu2qu
- OpenType 1.9.1, `glyf` table: https://learn.microsoft.com/en-us/typography/opentype/spec/glyf
- OpenType 1.9.1, `CFF ` table: https://learn.microsoft.com/en-us/typography/opentype/spec/cff
- OpenType 1.9.1, `cmap` table: https://learn.microsoft.com/en-us/typography/opentype/spec/cmap
- OpenType 1.9.1, `OS/2` table: https://learn.microsoft.com/en-us/typography/opentype/spec/os2
- OpenType 1.9.1, `name` table: https://learn.microsoft.com/en-us/typography/opentype/spec/name
- OpenType 1.9.1, `maxp` table: https://learn.microsoft.com/en-us/typography/opentype/spec/maxp
- SIL Open Font License 1.1: https://openfontlicense.org
- [ADR 0011](0011-compose-font-files.md)
- [ADR 0033](0033-inspect-validate-shape-and-render-font-files.md)
- [ADR 0045](0045-build-fonts-from-svg.md)
- [ADR 0046](0046-add-glyph-variants.md)
