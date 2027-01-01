# ADR 0093: 出力に使ったフォントの一覧を CycloneDX で書く

Status: accepted-pending

## 文脈

指示者は 2027-01-01 に、ktav のフォントライセンスの通過状況を SBOM のようなものとしてビルド成果物に含めるよう求めた。
SBOM は、ソフトウェアに入っている部品を並べた、プログラムで読める文書である。
この ADR では、一つの成果物に入るフォントと、それぞれについて ktav が確かめた結果を並べた文書を「一覧」と呼ぶ。

今の ktav は、判定の結果をその場の利用者に返すだけで、成果物と組にして残す形を持たない。
`ktav license check` は一つの用途についての判定を返すが、どの成果物の判定かを書かず、判定の根拠の種類も一部しか返さない。

この ADR は、一覧の形式、載せる項目、載せない項目と、一覧を書くコマンドを決める。
一覧をいつ書いてどこに置くかは、[golem の root ADR 0895](https://github.com/tett23/golem/blob/main/docs/adr/0895-put-the-font-bill-of-materials-beside-the-output.md) と [aleph ADR 0375](https://github.com/tett23/aleph/blob/main/docs/adr/0375-write-the-font-bill-of-materials-in-aleph-builds.md)（どちらも同時に出す草案）が決める。

## 調査した事項

ktav の事実は [`66b00f5`](https://github.com/tett23/ktav/tree/66b00f52d9d7ccc28f331bf4f105219a427b2816) で確かめた。

### 形式

日付を書かない一覧は、SPDX では作れず、CycloneDX では作れる。
SPDX は [2.3](https://github.com/spdx/spdx-spec/blob/v2.3/chapters/document-creation-information.md) も [3.0.1](https://github.com/spdx/spdx-3-model/blob/3.0.1/model/Core/Classes/CreationInfo.md) も、作成日時 `created` を必須とする。
[CycloneDX 1.6 のスキーマ](https://raw.githubusercontent.com/CycloneDX/specification/master/schema/bom-1.6.schema.json) が必須とするのは `bomFormat` と `specVersion` だけで、`timestamp` と `serialNumber` は省ける。

CycloneDX は、フォントのファイルと ktav に固有の値を載せられる。
部品の種類にフォントは無いが、`file` があり、`mime-type` の説明はフォントを例に挙げる。
独自の値は `properties` に足せ、その名前は [コロンで区切った名前空間](https://github.com/CycloneDX/cyclonedx-property-taxonomy) を使い、正式な登録は任意である。
[仕様の概要](https://cyclonedx.org/specification/overview/) は、`*.cdx.json` を一覧と認識される名前として挙げる。

ライセンスの欄には、宣言と確認済みの結論を分ける `acknowledgement` がある。
スキーマは `concluded` を "Concluded licenses are verified and confirmed." と説明する。
スキーマが参照する SPDX の識別子に `UFL-1.0` は無く、`Ubuntu-font-1.0` がある。

この ADR の項目をすべて使った出力例は、公式のスキーマ（`bom-1.6`、`spdx`、`jsf`）で検査して誤りが無かった。
同じ検査器は、壊した例を五つとも検出した。
この検査器は調査のために書いた小さなもので、cyclonedx-cli やほかのツールで読み込めるかは未確認である。

### ktav が持つ情報

`license check` の JSON からは、判定の根拠を言い切れない。
[`FontReport`](https://github.com/tett23/ktav/blob/66b00f52d9d7ccc28f331bf4f105219a427b2816/src/license.rs#L55-L87) の `selection_basis` は、[macOS の規約、個別許可、プロジェクトの文書の三つ](https://github.com/tett23/ktav/blob/66b00f52d9d7ccc28f331bf4f105219a427b2816/src/purpose.rs#L52) だけを表す。
カタログが根拠のときと、フォントに埋め込まれたライセンスが根拠のときは、どちらも欄が出ない。
スタイル、fsType、カタログの版も JSON に無い。

同じフォントでも、カタログの有無で版の文字列と根拠が変わる。
`SourceSerif4-Regular.otf` を空の状態フォルダーで判定すると、版は `Version 4.005;hotconv 1.1.0;makeotfexe 2.6.0`、根拠は `project_document` だった。
手元のカタログ（593,193 バイト）で判定すると、版は `4.005R`、配布元は `Adobe` になり、`selection_basis` は出なかった。
後者の判定は 0.018 秒で終わった。

個別許可の記録には、外に出せない文が入りうる。
[`Permission`](https://github.com/tett23/ktav/blob/66b00f52d9d7ccc28f331bf4f105219a427b2816/src/permissions.rs#L84-L96) の `basis` は利用者が自由に書く文で、契約番号と人名を書いて登録すると、そのまま記録に入った。
許可の ID は `basis` を含む値から作る SHA-256 である。
記録に日付の欄は無い。

フォントの name テーブルにも、契約の相手を書いた規約が入りうる。
規約の文を name ID 13 に入れたフォントを判定すると、`terms` に全文が出た。

## 実装すること

### コマンド

`ktav license bom` を足す。
標準入力から一つのターゲットのフォントの並びを JSON で読み、CycloneDX 1.6 の JSON を標準出力に書く。
一度の呼び出しは、一つの成果物の一覧を一つ書く。

判定には `license check --project` と同じ関数を使う。
その判定は [ADR 0079](https://github.com/tett23/ktav/blob/main/docs/adr/0079-rational-attribute-based-license-assessment.md)、[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md)、[ADR 0090](https://github.com/tett23/ktav/blob/main/docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md) が決めたもので、この ADR は変えない。
ファイルが無い、SHA-256 が違う、フォントとして読めないときも、今の判定と同じく許可されないフォントとして扱う。
判定の関数が誤りを返したときは、標準出力に何も書かず、その誤りと終了状態 1 を返す。
たとえば、個別許可の根拠文書が変わったときや、カタログの複数の版と一致したときである。

入力は、判定の前に検査する。
JSON として読めない、`version` が 1 でない、`fonts` の要素の `target` が先頭の `target` と違う、`use` が `target` に合わないときは、コード `invalid_bom_input` の誤りと終了状態 1 を返す。
`fonts` の要素は、ktav のフォントの ID を `id` に持てる。
`id` があれば、`license check` に同じ ID を渡したときと同じ判定をする。
Aleph は利用者が選んだ版の ID を渡し、Golem は渡さない。
`id` は出力に書かない。

`documents` は受け取るが使わない。
Golem の計画と同じ形のまま渡せるようにするためである。

`--require-approved` を付けると、許可されないフォントが一つでもあれば、標準出力に何も書かず、コード `font_not_approved` の誤りと終了状態 1 を返す。
付けなければ、許可されないフォントも一覧に載せて、終了状態 0 を返す。
誤りの書き方は今の決まりに従い、`--json` を付けると標準エラー出力に JSON で書く。

### 形式の選択

形式は CycloneDX 1.6 の JSON とする。
SPDX は日時が必須で、同じ入力から同じバイト列を作れない。
独自の形式は、既存の SBOM のツールで読めない。
1.7 を使わないのは、必要な項目が 1.6 にそろっているためである。

### 確かめた結果の四つの値

各フォントは、`ktav:check` に次のどれか一つを持つ。

| 値 | 意味 | `ktav:basis` |
| --- | --- | --- |
| `checked` | ktav がライセンスか規約を読み、この用途を選べると判定した | `catalog`、`embedded-license`、`project-document`、`macos-license` |
| `user-declared` | 利用者が個別許可を登録した | `user-permission` |
| `refused` | ktav がこの用途を選べないと判定した | なし。代わりに `ktav:reason` に判定の理由のコードを書く |
| `not-examined` | ktav が見ていない | なし |

個別許可で使うフォントは、ライセンスの種類が分かるときも必ず `user-declared` とする。
個別許可は利用者の申告であり、ktav が確かめた事実ではないからである。
図版の PDF の中のフォントは、ktav がフォントのファイルを受け取らないので `not-examined` とする。

`macos-license` は、入力の `id` が macOS に付属するフォントを指すときだけ出る。
ktav が macOS の規約を根拠にするのは、システムのフォントを ID で選んだときだけだからである。

一覧は、使用が適法であるとも、審査に合格したとも言わない。
「合格」「適法」に当たる語を使わず、`metadata.properties` に次の二つの文を必ず入れる。

- `ktav:notice`: `This lists what ktav checked. It is not legal advice and does not guarantee that the use is permitted.`
- `ktav:scope`: `Fonts that Golem embedded or bundled, and fonts inside placed PDF figures. Text drawn as outlines and fonts inside SVG figures are not listed.`

### 載せる項目

一覧の先頭には、書いた道具と成果物を載せる。
`metadata.tools.components` に入力の `generator` と ktav の名前と版を、`metadata.component` に成果物の名前、種類、SHA-256 を書く。
入力の `artifact` が null なら `metadata.component` を省く。
`metadata.properties` にターゲットとカタログの版を書き、カタログが無ければカタログの版を省く。

フォントは、種類が `file` の部品として載せる。
SHA-256、フェイス、用途がすべて同じものは一件にまとめる。
`hashes` は元のフォントファイルの SHA-256 であり、PDF に埋め込んだサブセットの値ではない。

まとめるフォントのパスが二つ以上あるときは、最も弱い結果を採る。
個別許可とプロジェクトの文書はパスごとに照合し、`id` も要素ごとに違いうるので、同じファイルの写しでも結果が分かれうるからである。
弱い順は `refused`、`user-declared`、`checked` とする。
採った結果のパスが複数あり、根拠、理由、ライセンス、出典が分かれるときは、重なりを除いてすべて並べる。
ファイル名は、どの結果のパスのものも `ktav:file` に並べる。

名前、スタイル、版、PostScript 名は、フォント自身の name テーブルから取る。
カタログの文字列を使うと、同じフォントの表記がカタログの有無で変わる。
読めないフォントでは、名前にファイル名を使い、ほかを省く。
fsType は、解釈を加えず数値で書く。

フォントの項目は、次の欄に書く。
値が無い欄は省き、`properties` はこの表の順に並べる。

| 欄 | 値 | 書く部品 |
| --- | --- | --- |
| `bom-ref` | `font:<SHA-256>:<フェイス>:<用途>`、図版は `figure-font:<図版の SHA-256>:<名前>` | すべて |
| `name` | ファミリー名とスタイル、図版は受け取った名前 | すべて |
| `version` | 版 | 図版のほか |
| `hashes` | フォントファイルの SHA-256 | 図版のほか |
| `copyright` | name テーブルの著作権表示 | `checked` |
| `licenses` | ライセンスの種類 | `checked`、`user-declared` |
| `supplier`、`externalReferences` | 配布元、文書、入手元 | `checked` |
| `ktav:check` | 四つの値の一つ | すべて |
| `ktav:basis` | 根拠 | `checked`、`user-declared` |
| `ktav:reason` | 理由のコード | `refused` |
| `ktav:use` | 用途 | 図版のほか |
| `ktav:file` | ファイル名 | 図版のほか |
| `ktav:face` | フェイスの番号 | 図版のほか |
| `ktav:postscript-name` | PostScript 名 | 図版のほか |
| `ktav:fs-type` | fsType | 図版のほか |
| `ktav:rule` | 判定の規則の URL | `checked` |
| `ktav:figure` | 図版のファイル名 | 図版 |
| `ktav:figure-sha256` | 図版の SHA-256 | 図版 |

パスは、フォントも図版もファイル名だけを書く。
同じ図版が二つ以上の名前で置かれたときは、`ktav:figure` にすべて並べる。

ライセンスは、種類を特定できたときだけ `acknowledgement` を `declared` にして書く。
ktav は法的な結論を出さないので、`concluded` は使わない。
`UFL-1.0` は `Ubuntu-font-1.0` に直し、macOS の規約は識別子が無いので `name` で書く。
ktav の `Other` は特定できないものとして扱い、`licenses` を省く。

出典は、`checked` のフォントにだけ書く。
ktav が読んだプロジェクトの文書は、`externalReferences` の `license` にファイル名と SHA-256 で書き、成果物に添えた文書ではないと注記する。
ファイル名は、スキーマが IRI の参照を求める `url` に、空白や `%` をパーセント符号化して書く。
入手元の URL は、カタログと一致し、カタログが URL を持つときだけ `distribution` に書く。
URL が無ければ、カタログの配布元の名前を `supplier` に書く。
`supplier` は一つしか持てないので、配布元が二つ以上に分かれるときは省く。
取り込んだフォントと OS のフォントは、カタログと一致しないので、どちらの欄も書かない。
ktav が取り込んだフォントの配布元として持つ値は、元のファイルの絶対パスである。

### 出力の順

同じ入力、フォント、許可、カタログ、ktav の版からは、同じバイト列を書く。
部品は `bom-ref` の順に、`properties` は上の表の順に、同じ名前の中では値の順に並べる。
`fonts` と `figureFonts` の並びの順は、出力に影響しない。
日時と乱数の識別子は書かない。

### ほかの文書

仕様書に `license bom` の入力、出力、四つの値を書く。

## 実装しないこと

次の情報は一覧に載せない。
成果物は印刷所や読者に渡るので、利用者の契約と手元の環境を漏らさないためである。

- 個別許可の `basis`、許可の ID、根拠文書の名前
- ライセンスキー
- name ID 3、13、14 の文
- `user-declared` と `refused` の著作権表示
- 絶対パスとフォルダー名
- 取り込みのときに利用者が記録した URL（[ADR 0042](https://github.com/tett23/ktav/blob/main/docs/adr/0042-record-import-source-urls-and-pasted-license-texts.md)）

日付と時刻は、一覧にも個別許可の記録にも足さない。
許可した日は、`.ktav/font-permissions.json` の Git の履歴で追える。

`license check` の JSON は変えない。
Golem と Aleph が今の形を読んでいるためである。

合成フォント（[ADR 0080](https://github.com/tett23/ktav/blob/main/docs/adr/0080-virtual-composite-fonts.md)）の親フォントはたどらない。
同梱の Slop（[ADR 0088](https://github.com/tett23/ktav/blob/main/docs/adr/0088-bundle-slop-fonts.md)）も特別に扱わず、ほかのフォントと同じ判定の結果を書く。

一覧への電子署名と、一覧を読んで検証するコマンドは作らない。

## 型とデータ構造

入力は次の形とする。
`fonts` の要素は、Golem の `font-plan` の `fonts` の要素に、省略できる `id` を足した形である。

```rust
struct BomInput {
    version: u32,                    // 1
    target: String,                  // "pdf", "pdf:<name>", "pdf-screen", "html", "epub"
    generator: Generator,            // { name, version }
    artifact: Option<Artifact>,      // { name, sha256 }
    fonts: Vec<BomFont>,             // { target, role, path, face, sha256, use, documents, id? }
    figure_fonts: Vec<FigureFont>,   // JSON では figureFonts: { figure, sha256, names }
}

enum Check {
    Checked(BTreeSet<Basis>),
    UserDeclared,
    Refused(BTreeSet<String>),
    NotExamined,
}

enum Basis { Catalog, EmbeddedLicense, ProjectDocument, MacosLicense }
```

出力は次の形になる。
これは形を示す抜粋であり、ハッシュを `…` で縮め、`metadata.tools`、`ktav:notice`、`ktav:scope` と、部品の一部の欄を省いた。

```json
{
  "bomFormat": "CycloneDX",
  "specVersion": "1.6",
  "version": 1,
  "metadata": {
    "component": {
      "type": "file", "bom-ref": "artifact", "name": "book.pdf",
      "mime-type": "application/pdf", "hashes": [{ "alg": "SHA-256", "content": "…" }]
    },
    "properties": [
      { "name": "ktav:target", "value": "pdf" },
      { "name": "ktav:catalog-version", "value": "1" }
    ]
  },
  "components": [
    {
      "type": "file", "bom-ref": "font:2c9a12db…:0:pdf-subset",
      "name": "Noto Serif JP Regular",
      "version": "Version 2.003;hotconv 1.1.1;makeotfexe 2.6.0",
      "mime-type": "font/otf",
      "hashes": [{ "alg": "SHA-256", "content": "2c9a12db…" }],
      "licenses": [{ "license": { "id": "OFL-1.1", "acknowledgement": "declared" } }],
      "properties": [
        { "name": "ktav:check", "value": "checked" },
        { "name": "ktav:basis", "value": "project-document" },
        { "name": "ktav:use", "value": "pdf-subset" },
        { "name": "ktav:file", "value": "NotoSerifJP-Regular.otf" },
        { "name": "ktav:fs-type", "value": "0" }
      ]
    },
    {
      "type": "file", "bom-ref": "font:d52e499e…:0:pdf-subset",
      "name": "Example Mincho Regular",
      "properties": [
        { "name": "ktav:check", "value": "user-declared" },
        { "name": "ktav:basis", "value": "user-permission" }
      ]
    },
    {
      "type": "file", "bom-ref": "figure-font:…:ABCDEF+Helvetica",
      "name": "ABCDEF+Helvetica",
      "properties": [
        { "name": "ktav:check", "value": "not-examined" },
        { "name": "ktav:figure", "value": "chart.pdf" }
      ]
    }
  ]
}
```

## CLI の呼び出しとヘルプ

```sh
ktav license bom --project . --require-approved < input.json > fonts.cdx.json
```

`ktav license bom --help` は次の文面を表示する。

```text
Write a bill of materials for the fonts in one output

Reads the output's fonts as JSON from standard input and writes CycloneDX 1.6 JSON to standard output.

Usage: ktav license bom [OPTIONS] --project <PROJECT>

Options:
      --project <PROJECT>          Folder of the Golem workspace, the one that contains manifest.toml
      --require-approved           Write nothing and fail if any font is not approved for its use
      --state-dir <STATE_DIR>      Folder for imported fonts and settings
      --catalog-dir <CATALOG_DIR>  Folder for the font catalog
  -h, --help                       Print help
```

`--state-dir` と `--catalog-dir` は今ある共通のオプションで、文面は今のものに合わせる。

## 不変条件

- `I1`: 読める入力に対する標準出力は、空か、CycloneDX 1.6 のスキーマに合う JSON 一つである。
- `I2`: 同じフォント、許可、カタログ、ktav の版で呼んだ標準出力は、入力の `fonts` と `figureFonts` の並びの順を変えても、バイト単位で等しい。
- `I3`: 部品の集合は、`fonts` の（SHA-256、フェイス、用途）の集合と、`figureFonts` の（図版の SHA-256、フォント名）の集合の和と一対一に対応する。
- `I4`: 部品が `checked` か `user-declared` であるのは、そこにまとめた全要素で、同じ用途と同じ `id` の `license check` の `selection` が `enabled` のとき、かつそのときに限る。
- `I5`: まとめたパスのどれかが個別許可で選べるようになった部品は、`checked` にならない。
- `I6`: `--require-approved` の標準出力が空でなければ、`refused` の部品は無い。
- `I7`: ktav は、個別許可の `basis`、許可の ID、その根拠文書の名前、プロジェクトの絶対パス、入力のパスのフォルダーの部分、入力の `id`、取り込み元のパス、取り込みに付けた文書の名前を、標準出力に書かない。
- `I8`: `acknowledgement` の値は、すべて `declared` である。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `fonts` と `figureFonts` が空 | `components` が空の一覧を書く | I1, I3 |
| 許可されたフォントが一つ | 部品が一つ | I3, I4 |
| 同じファイル、フェイス、用途が二つの役にある | 部品が一つ | I3 |
| 同じファイルとフェイスが二つの用途にある | 部品が二つ | I3 |
| 同じファイルの写しが二つあり、片方だけ個別許可を使う | `user-declared` の部品が一つ | I4, I5 |
| 同じファイルの写しが二つあり、片方だけ隣に文書がある | `embedded-license` と `project-document` を持つ `checked` の部品が一つ | I2, I3 |
| macOS に付属するフォントを `id` で指す | `macos-license` を持つ `checked` の部品が一つ | I4 |
| 同じフォントを `id` なしで渡す | `license check` に ID を渡さないときと同じ結果 | I4 |
| 取り込んだフォントを `id` で指す | 元のファイルのパスが出力に無い | I7 |
| 同じファイルの写しに、違うカタログの版の `id` を付ける | 部品が一つで、`supplier` は無い | I1, I3 |
| 個別許可の根拠文書が変わっている | 何も書かず、終了状態 1 | I1 |
| `fonts` の要素の `target` が先頭と違う | 何も書かず、終了状態 1 | I1 |
| 文書のファイル名が空白、`%`、`#` を含む | `url` が IRI の参照になる | I1 |
| 図版のパスがフォルダーを含む | ファイル名だけを書く | I7 |
| 全部が許可され、`--require-approved` を付ける | 一覧を書き、終了状態 0 | I6 |
| 一つだけ許可されず、`--require-approved` を付ける | 何も書かず、終了状態 1 | I1, I6 |
| 一つだけ許可されず、`--require-approved` を付けない | `refused` を含む一覧を書き、終了状態 0 | I4 |
| 図版のフォントだけがある | `not-examined` だけの一覧を書く | I3 |
| `basis` に契約番号と人名がある | どちらも出力に無い | I7 |

## 受けいれ条件

- `A1`: cyclonedx-cli の `validate` が、四つの値をすべて含む一覧を CycloneDX 1.6 として受けいれる。
- `A2`: カタログの有無だけを変えて同じフォントを書くと、部品の名前、版、PostScript 名が等しい。
- `A3`: 今ある `license check` の JSON のテストが、期待値を変えずに通る。

## テスト設計

テストの名前は `adr0093_i1_…` の形にする。

- I1 は、公式のスキーマをテストの資料に置き、境界の表の入力すべての出力を、`format` の検査も含めて調べる。
- I2 は、`fonts` と `figureFonts` の順を入れ替えた入力で、バイト列を比べる。
- I3 から I6 は、許可の状態が違う小さなフォントを三つまで組み合わせた入力を列挙して、`license check` の結果と比べる。
- I7 は、`basis`、文書名、フォルダー名、取り込み元のパスに目印の文字列を入れ、出力に現れないことを確かめる。
- I8 は、ライセンスの種類ごとに出力の値を調べる。
- A1 は、版を固定した cyclonedx-cli を CI で動かす。
- A2 と A3 は、自動のテストで確かめる。

## トレードオフ

公開の形式に合わせるので、確かめた結果は一般のツールには分からない。
SBOM のツールはフォントとライセンスの識別子を読めるが、`ktav:check` の意味は仕様書を読まなければ分からない。

一覧だけでは、個別許可の中身を確かめられない。
成果物を受け取った人は、`user-declared` のフォントについて利用者に尋ねる必要がある。
契約の情報を漏らさないことを、一覧だけで確かめられることより優先する。

同じファイルの写しで結果が分かれると、一覧は弱い方だけを示す。
どのパスで許可が要るかは、`license check` で調べる必要がある。

判定はビルドの中でもう一度走る。
手元の小さなカタログでは一件 0.018 秒だったが、大きいカタログでの時間は測っていない。

## 参考文献

- [CycloneDX 1.6 JSON スキーマ](https://raw.githubusercontent.com/CycloneDX/specification/master/schema/bom-1.6.schema.json)
- [CycloneDX Specification Overview](https://cyclonedx.org/specification/overview/)
- [CycloneDX Property Taxonomy](https://github.com/CycloneDX/cyclonedx-property-taxonomy)
- [SPDX 3.0.1 CreationInfo](https://github.com/spdx/spdx-3-model/blob/3.0.1/model/Core/Classes/CreationInfo.md)
- [SPDX 2.3 Document Creation Information](https://github.com/spdx/spdx-spec/blob/v2.3/chapters/document-creation-information.md)
