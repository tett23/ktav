# ADR 0090: 汎用名のライセンス文書を別のフォントに当てず、規約を読んだうえでの個別許可を認める

Status: accepted-pending

## 文脈

ktav は、プロジェクトに置いたフォントを PDF、HTML、EPUB に使ってよいかを判定する。
判定の根拠は、フォントの `name` テーブルにあるライセンス情報と、フォントの隣に置いたライセンス文書である。
この判定には、通してはいけないものを通す誤りと、通してよいものを通せない行き止まりがある。

まず、別のフォントのライセンス文書が、無関係なフォントの使用を許してしまう。
[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) は、`OFL.txt` や `LICENSE.txt` のような**汎用名文書**を、同じフォルダのすべてのフォントに適用すると決めた。
そのため、`name` テーブルに「商用利用、埋め込み禁止」と書かれたフォントも、隣に別のフォントの `OFL.txt` があれば OFL 1.1 として許可される。

一方で、規約が使用を許しているフォントを、利用者が許可として登録できない。
[ADR 0022](https://github.com/tett23/ktav/blob/main/docs/adr/0022-distinguish-license-confirmation-from-output-restrictions.md) の**個別許可**は、利用者が確認した根拠をフォントと用途ごとに記録する仕組みである。
しかし、`name` テーブルか隣の `LICENSE.txt` に ktav の知らない規約文があると、個別許可は登録できない。
Apache-2.0 と MIT のフォントも、PDF への埋め込みは「要確認」のまま、確認した結果を登録できない。

この ADR は、汎用名文書を適用する範囲を狭め、規約を表示したうえで個別許可を登録できるようにする。

## 調査した事項

確かめたのは main（`48c7518`）のビルドと、Aleph に同梱する版である v1.0.0-rc7 のビルドである。
どちらも空の状態ディレクトリで動かし、カタログとの照合が起きない条件で比べた。

### 汎用名文書が当たる範囲

試験用のフォントを `fonts/` に置き、PDF のサブセット埋め込みを main で判定した結果は次のとおりである。

| フォントの `name` テーブル | 隣の文書 | main の判定 |
| --- | --- | --- |
| 商用利用、再配布、埋め込みを禁じる文 | 別のフォントの `OFL.txt` | `enabled`（`project_document`） |
| 同上 | `LICENSE-NotoSerifJP.txt` | `disabled`（`embedded_license_incomplete`） |
| ライセンス情報なし | 別のフォントの `OFL.txt` | `enabled`（`project_document`） |
| ライセンス情報なし（Ubuntu） | 別の書体の Inter とその `OFL.txt` | `enabled`（`project_document`） |

原因は二つある。
[`project_license::assess`](https://github.com/tett23/ktav/blob/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2/src/project_license.rs#L66-L79) が文書による補完を断るのは、埋め込みの情報を読めないとき、記録どうしが矛盾するとき、SPDX の識別子が不明なときだけで、読み解けない規約文は断る理由にならない。
また、汎用名文書の候補を選ぶときに、フォルダに別の書体があるかを見ない。

### 配布されている OFL フォントの表記

汎用名文書の適用を狭めるだけでは、Google Fonts のフォントの多くが止まる。
npm の `@expo-google-fonts` から 19 書体を取り、先頭の TTF を調べた。

| `nameID 13`（ライセンスの説明） | 書体数 | `OFL.txt` なし | 対応する全文を汎用名で置く |
| --- | --- | --- | --- |
| OFL 1.1 の告知と FAQ の URL だけ（末尾の「AS IS」の段がない） | 16 | `embedded_license_incomplete` | `enabled` |
| 著作権表示と OFL の告知が混ざる（Lato） | 1 | 同上 | `enabled` |
| `Licensed under the Apache License, Version 2.0`（Kosugi Maru） | 1 | 同上 | `license_review_required` |
| なし（Ubuntu） | 1 | `embedded_license_missing` | `enabled` |

[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) が許可リストに入れた短縮告知文は、「AS IS」の段まで持つ形だけである。
16 書体は、その段を持たない次の形だった。
FAQ の URL は `http://scripts.sil.org/OFL`、`https://scripts.sil.org/OFL`、`https://openfontlicense.org` の三つに分かれる。
Noto Sans JP と Open Sans のように、説明の中の URL と `nameID 14` の URL で `http` と `https` が違うものもある。

```text
This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: <URL>
```

したがって、この形を既知の告知文に加えないまま汎用名文書の適用を狭めると、正しい `OFL.txt` を添えた 16 書体が止まる。

### 個別許可を登録できない場合

main で個別許可を登録できないことを確かめた組は、次のとおりである。

- `name` テーブルに規約文がある。商用利用と埋め込みを許す文でも同じである。
- 日本語と英語の規約文が別の記録にある。二つの文が一致しないので矛盾とみなされる。
- 隣の `LICENSE.txt` が独自の規約である。
- Apache-2.0 のフォントを PDF に埋め込む。`license_review_required` になる。

登録できない理由は、[`manual_confirmation_eligible`](https://github.com/tett23/ktav/blob/48c7518e8136ea5b88132d2cfeb5ee701d45dfc2/src/purpose.rs#L166-L207) が、説明が URL だけか空のときに限って真を返すためである。
[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) は、MIT と Apache-2.0 の PDF 埋め込みを確認事項とし、「利用者による確認が残る」と書いたが、確認した結果の記録先は決めていない。

逆に、規約があるのに ktav が知らせない場合もある。
Shift_JIS の `LICENSE.txt` は読まずに飛ばすので、文書が無いものとして個別許可を登録できる。
`利用規約.txt` のような、候補の名前に当たらない文書も同じである。

### 同梱版（v1.0.0-rc7）との違い

v1.0.0-rc7 には [ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) が無く、隣のライセンス文書を判定に使わない。
[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) の実装は v1.0.0-rc9（2026-12-18）より後の `1e9f646`（2026-12-20）で入ったので、配布した版のどれにも無い。

| 項目 | main | v1.0.0-rc7 |
| --- | --- | --- |
| 別のフォントの `OFL.txt` で通る | 起きる | 起きない |
| `OFL.txt` を添えた上の OFL フォント 17 書体 | 通る | 止まる。個別許可も登録できない |
| 「AS IS」の段まで持つ短縮告知文 | 通る | 止まる。個別許可も登録できない |
| 規約文のあるフォントの個別許可 | 登録できない | 登録できない |
| ライセンス情報が無いフォントの個別許可 | 登録できる | 登録できる |

### 許可ファイルの前方互換

個別許可の記録に知らないキーを足した `.ktav/font-permissions.json` は、main でも v1.0.0-rc7 でも読めた。
その版が同じファイルに別の許可を書くと、知らないキーは消える。

## 実装すること

### 1. 短縮告知文の許可リストを広げる

`nameID 13` の既知の告知文に、次の二つの形を加える。
比べ方は [ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) と同じく、引用符と空白を正規化した後の完全一致とする。

- OFL 1.1：「調査した事項」に示した、告知と FAQ の URL だけの形。URL は同じ箇所の三つとし、末尾の句点はあってもなくてもよい。
- Apache-2.0：`Licensed under the Apache License, Version 2.0`。末尾の句点はあってもなくてもよい。

どちらも、`nameID 14` のすべての有効な記録が同じライセンスの既知の URL であり、`nameID 0` に空でない著作権表示があるときに限って認める。
説明の中の URL と `nameID 14` の URL は、文字列として一致しなくてよい。
既知の OFL 1.1 の URL には `https://openfontlicense.org` と `http://openfontlicense.org` を加える。

### 2. 汎用名文書を適用するフォントを限る

汎用名文書は、次のどちらかを満たすフォントだけに適用する。

1. `name` テーブルから、既知のライセンスを一つに特定できる。文書と種類が違えば、これまでどおり `license_conflict` で止める。
2. `name` テーブルにライセンスの説明も URL も無く、同じフォルダのフォントがすべて同じファミリーである。

ファミリーは、ktav が検索結果に出すファミリー名で比べる。
同じフォルダに読めないフォントがあれば、別のファミリーがあるものとして扱う。

どちらも満たさないフォントに、フォント名の付いた文書（**個別対応名文書**。`LICENSE-<KEY>.txt` など）も無ければ、新しい理由コード `license_document_not_specific` で止める。
個別対応名文書の対応付けと、それによる補完は変えない。
`name` テーブルに独自の案内文を持つ STIX Two Math は、`LICENSE-STIX.txt` があるので引き続き通る。

### 3. 規約を示したうえで個別許可を認める

ktav が読み解けない規約があっても、利用者がその全文を確かめたと示せば、個別許可を登録できるようにする。
登録できる範囲に、次の理由で止まったフォントを加える。

- `name` テーブルに規約文がある（`embedded_license_incomplete`、`embedded_license_unverified`）。言語ごとに文が違う場合と、SPDX の識別子が不明な場合を含む。説明が URL だけのフォントは今も登録できるので、扱いを変えない。
- 隣の文書を既知のライセンスと特定できない（`license_document_unverified`）。
- 汎用名文書を適用できない（`license_document_not_specific`）。

これらのフォントの判定結果には、利用者が読むべき規約の一覧 `terms` を付ける。
一覧には、`name` テーブルの説明、URL、著作権表示のすべての記録と、候補になった隣の文書の全文を入れる。
適用しなかった汎用名文書も、適用しなかったことを示して入れる。
UTF-8 として読めない文書は、本文の代わりにパスと SHA-256 を入れ、利用者が自分で開いて読むよう示す。
1 MiB を超える文書は、本文を入れずに同じ形で示す。

登録には、一覧から計算した SHA-256（`terms.digest`）を渡す。
値が無いか、いまの一覧の値と違えば、許可を保存せずに `terms_not_reviewed` の誤りとし、一覧を表示する。
ktav は規約の内容が使用を許しているかを判定しない。
読んで判断した責任は、根拠を書いて登録した利用者にある。

登録した許可は、一覧が変わらない間だけ使える。
隣の文書を書き換えるか、足すか、消したときは、理由コード `permission_terms_changed` で止める。

次の場合は、これまでどおり個別許可を登録できない。

- `fsType` が用途を禁じるか、読めない。
- フォントのファイルか `name` テーブルを読めない。
- 既知のライセンスどうしが食い違う（`license_conflict`、および `name` テーブルの中の食い違い）。

### 4. Apache-2.0 と MIT の PDF 埋め込みに個別許可を認める

Apache-2.0 と MIT は、PDF への埋め込みを自動では許可せず、個別許可を登録すれば通す。
[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) の「埋め込みへの条文の適用は確認事項にする」という決定は変えない。
この ADR が足すのは、確認した結果を記録する方法だけである。

判定の経路によって扱いを分けない。
`name` テーブル、隣の文書、カタログのどれで Apache-2.0 か MIT と分かったフォントも、`license_review_required` で止まったときは個別許可を登録できる。
`terms` には、ライセンスの全文と、確認する点（[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) が示す条文の適用）を入れる。
隣に文書があればその本文を、無ければ ktav に同梱した全文を使う。

HTML と EPUB への同梱には必要な文書の規則がすでにあるので、個別許可の対象にしない。

### 5. 判定に使わない文書を知らせる

同じフォルダに、候補の名前に当たらない文書があれば、判定結果の `nearby_documents` にパスを並べる。
対象は、拡張子が `txt`、`md`、`html`、`htm`、`pdf`、`rtf` のファイルで、ほかのフォントの個別対応名文書を除く。
`利用規約.txt` や `README.txt` がこれに当たる。
この一覧は知らせるだけで、判定も `terms.digest` も変えない。

### 6. 止まるようになるフォントと、その知らせ方

main の ktav で通っていたフォントのうち、次のものが止まるようになる。

| 今は通っている組 | 新しい理由コード | 直し方 |
| --- | --- | --- |
| 規約文か不明な URL を持つフォントと、汎用名文書 | `license_document_not_specific` | 文書がそのフォントのものなら `LICENSE-<フォント名>.txt` に改名する。違うなら規約を読んで個別許可を登録する |
| ライセンス情報の無いフォントと、別のファミリーと、汎用名文書 | 同上 | 同上 |
| ライセンス情報の無いフォントに個別許可があり、隣に UTF-8 で読めない `LICENSE.txt` などがある | `permission_terms_changed` | 文書を読んで登録し直す |

調べた 19 書体のうち、`OFL.txt` を添えても止まるようになるのは Lato である。
Ubuntu は、別のファミリーと同じフォルダに置いたときだけ止まる。

カタログと一致するフォント、`name` テーブルから既知のライセンスを特定できるフォント、個別対応名文書のあるフォントは、これまでどおり通る。

配布した版から更新する利用者では、止まる場面が違う。
配布した版は隣の文書を使わないので、表の上の二行のフォントは、もともと文書を根拠には通っていない。
止まるようになるのは、ライセンス情報の無いフォントか、説明が URL だけのフォントに個別許可を登録していて、隣に表の一行目から三行目に当たる文書がある場合である。
この場合は `permission_terms_changed` を返し、規約の一覧を読んで登録し直せば通る。

知らせ方は次のとおりとする。

- 判定結果の `reason` に、適用しなかった文書のパス、適用しなかった理由、上の表の直し方を一文ずつ書く。理由コードだけを返さない。
- CHANGELOG とリリースノートに、上の表と直し方を書く。
- 警告だけを出して通す期間は設けない。根拠の無い許可を続けることになるためである。締め切りの前でも、個別許可を登録すればその場で通る。

## 実装しないこと

- 規約文の意味を読み取り、商用利用や埋め込みの可否を自動で決めること。
- `SPDX-License-Identifier: OFL-1.1` の行の後や、OFL 全文の前に書き足した制限を見つけること。main はこれも許可する。通してはいけないものを通す誤りだが、直す場所が全文と SPDX の照合なので、別の ADR で決める。
- 文字コードの変換。依存が増えるためである。
- GNU GPL など、[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) が規則を持たない既知のライセンスへの個別許可。
- Aleph と Golem の変更。それぞれのリポジトリで行う。
  - Aleph では、個別許可の画面に `terms` の全文と `nearby_documents` を出し、確認した `terms.digest` を渡す。対応するまでは、新しく対象になったフォントの登録は `terms_not_reviewed` で失敗する。いま登録できるフォントの登録は変わらない。
  - Golem の単体ビルドは、理由コードだけを表示し、`reason` を表示しない。直し方を利用者に届けるには、`reason` も表示する変更が要る。
- Aleph に同梱する ktav の更新。同梱版が v1.0.0-rc7 のままなら、この ADR のどの項目も同梱版の利用者には効かない。別のフォントの `OFL.txt` で通る誤りは同梱版に無いので、効かないのは項目 1、3、4、5 の改善である。

## 型とデータ構造

判定結果のフォントごとの項目に、次の二つを加える。
空のときは JSON に出さない。

```rust
pub struct FontReport {
    // 既存の項目は変えない
    pub terms: Option<Terms>,
    pub nearby_documents: Vec<PathBuf>,
}

pub struct Terms {
    /// items を JSON にしたバイト列の SHA-256
    pub digest: String,
    pub items: Vec<TermsItem>,
}

pub enum TermsItem {
    /// name テーブルの記録（name_id は 0、13、14）
    Embedded { name_id: u16, language_id: u16, text: String },
    /// 隣の文書。本文を示せないとき text は None
    Document { path: PathBuf, sha256: String, applied: bool, text: Option<String> },
    /// 隣に文書が無いときに使う、ktav に同梱した全文
    Standard { kind: LicenseKind, sha256: String, text: String },
}
```

`items` の順は、`name` テーブルの記録の順、文書のパスの順、同梱した全文の順とする。

個別許可の記録には、省略できる `reviewed_terms` を加える。

```rust
pub struct Permission {
    // 既存の項目は変えない
    pub reviewed_terms: Option<String>,
}
```

ファイルの `version` は 1 のままとし、許可の ID の計算に `reviewed_terms` を含めない。
どちらかを変えると、古い ktav が同じファイルのほかの許可も読めなくなるためである。
古い ktav がファイルを書き直して `reviewed_terms` を消したときは、新しい ktav では許可が使えなくなり、登録し直すまで止まる。

`terms` を付けるのは、項目 3 と 4 の対象になったフォントと、読めない候補の文書が隣にあるフォントに限る。
`terms` の無いフォントの登録と、`reviewed_terms` の無い既存の記録の扱いは変えない。

## CLI の呼び出しとヘルプ

`ktav license permission add` に `--reviewed-terms <SHA256>` を加える。

```console
$ ktav license permission add --project . --font-path fonts/Free.otf --face 0 \
    --sha256 <SHA256> --purpose pdf-subset \
    --basis "https://example.com/terms を 2026-12-30 に確認。商用利用と PDF への埋め込みは可"
error: Read the font's terms, then pass --reviewed-terms <DIGEST>.
<規約の一覧と digest>
```

`--help` には次の行が増える。

```text
      --reviewed-terms <SHA256>  Digest of the terms you have read, as shown by license check
```

`ktav license check` の通常表示には、`terms` の全文、digest、`nearby_documents` を加える。

## 不変条件

- I1: 汎用名文書だけを根拠に `enabled` を返すのは、フォントの `name` テーブルから文書と同じ種類のライセンスを特定できる場合か、説明も URL も無く、同じフォルダのフォントがすべて同じファミリーの場合に限る。
- I2: 追加した短縮告知文でライセンスを特定するのは、正規化後の説明が完全一致し、`nameID 14` のすべての有効な記録が同じライセンスの既知の URL で、`nameID 0` に著作権表示がある場合に限る。
- I3: `terms` を持つフォントの個別許可は、登録時に渡した値がいまの `terms.digest` と一致した場合だけ保存され、判定時の `terms.digest` が記録と一致する場合だけ使われる。
- I4: `fsType` が用途を禁じるか読めない場合、フォントか `name` テーブルを読めない場合、既知のライセンスどうしが食い違う場合は、個別許可を保存も使用もしない。
- I5: Apache-2.0 と MIT の PDF 埋め込みは、個別許可が無ければ `disabled` を返し、ライセンスを特定した経路によらず個別許可を登録できる。
- I6: `terms` を持たないフォントの、`reviewed_terms` の無い個別許可は、この変更の前と同じ結果を返す。
- I7: `nearby_documents` の有無と中身は、選択可否、`manual_confirmation_eligible`、`terms.digest` を変えない。
- I8: `license_document_not_specific` と `permission_terms_changed` を返す結果の `reason` は、原因になった文書のパスと直し方を含む。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 禁止の規約文を持つフォントと、別のフォントの `OFL.txt` | `license_document_not_specific` | I1, I8 |
| 同じフォントと `LICENSE-<そのフォント名>.txt`（OFL 全文） | `enabled` | I1 |
| ライセンス情報が無いフォント一つと `OFL.txt` | `enabled` | I1 |
| 同じファミリーの太さ違い二つと `OFL.txt` | どちらも `enabled` | I1 |
| ライセンス情報が無いフォント、別のファミリー、`OFL.txt` | `license_document_not_specific` | I1 |
| FAQ の URL で終わる OFL の告知文、OFL の URL、著作権表示 | `enabled` | I2 |
| 同じ告知文の後に独自の一文 | 特定しない | I2 |
| 同じ告知文で `nameID 14` が無い | 特定しない | I2 |
| 規約文があり、`--reviewed-terms` なしか古い値で登録 | `terms_not_reviewed`、保存しない | I3 |
| 登録した後に隣の `LICENSE.txt` を 1 バイト変える | `permission_terms_changed` | I3, I8 |
| 規約文があり、`fsType` が 0x0002 | 登録できない | I4 |
| Apache-2.0 をカタログ、`name` テーブル、隣の文書で特定 | どれも登録前は `disabled`、登録後は `enabled` | I5 |
| ライセンス情報が無く、文書も無いフォントの既存の許可 | `enabled` のまま | I6 |
| 同じ許可があり、別のファミリーと `OFL.txt` が隣にある | `permission_terms_changed` | I3, I8 |
| `利用規約.txt` を足す | 判定は同じで、パスが一覧に出る | I7 |

## 受けいれ条件

- A1: 「調査した事項」の OFL の 16 書体は、`OFL.txt` の有無によらず PDF のサブセット埋め込みで `enabled` になる。
- A2: 禁止の規約文を持つフォントは、別のフォントの `OFL.txt` と同じフォルダに置くと止まり、表示された直し方で個別許可を登録すると通る。
- A3: Kosugi Maru は、`name` テーブルだけから Apache-2.0 と特定され、個別許可を登録すると PDF に埋め込める。
- A4: `golem` の `samples/` のうち、フォントとライセンス文書がリポジトリにそろう本で、判定結果が変更の前と変わらない。

## テスト設計

- I1: フォルダのフォントの数、ファミリー、`name` テーブルの状態、文書の名前を組み合わせ、境界の表の行を `adr0090_i1_…` のテストにする。読めないフォントが混ざる場合も加える。
- I2: 三つの URL と、`http` と `https` の食い違いを試す。一文を足した形、URL の欠けた形、著作権表示の欠けた形が特定されないことを確かめる。
- I3、I4: 登録と判定の間に、文書の変更、追加、削除を一つずつ行う。Shift_JIS の文書と、1 MiB を超える文書も使う。
- I5: 三つの経路それぞれで、登録の前後を Rust API と CLI の JSON で比べる。
- I6: 変更の前の版で作った許可ファイルを試験の入力に入れ、結果が同じことを確かめる。
- I7、I8: JSON の項目と `reason` の文を確かめる。
- A1、A3: 配布されているフォントはリポジトリに入れず、同じ `name` テーブルを持つ試験用のフォントを作って自動で確かめる。実物では、実装の PR で一度確かめて結果を書く。
- A2: CLI の結合テストで、判定、登録、再判定を続けて行う。
- A4: 実装の PR で、変更の前後の JSON を比べて結果を書く。

[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) のテストのうち、汎用名文書を規約文のあるフォントに適用するものは、この ADR の期待に合わせて直す。

## トレードオフ

汎用名文書を狭めると、正しい文書を置いた人にも改名の手間が生じる。
それでも狭めるのは、手間は改名の一回で済むのに対し、誤った許可は利用者が気づかないまま印刷や販売まで進むためである。

ファイルを改名すれば、無関係な OFL 全文をフォントに対応させられる。
この抜け道は塞がない。
汎用名と違い、改名は利用者が「このフォントの文書だ」と示す明示の操作だからである。

`terms.digest` は、利用者が規約を読んだことを保証しない。
読まずに値を写すことはできる。
この仕組みが保証するのは、登録の前に全文が示されたことと、登録した後に規約の文書が変われば気づけることである。

Apache-2.0 と MIT の PDF 埋め込みを自動で許可する案は採らない。
OFL と違い、文書への埋め込みを明示して除く条文が無い。[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) の決定を覆す根拠は、この ADR では新しく調べていない。
この二つのフォントをよく使う利用者には、フォントと用途ごとに登録の手間が残る。
根拠となる権利者の見解などが見つかれば、別の ADR で自動の許可に変えられる。

採択したときは、[ADR 0084](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md) の 1、2.2、2.4 と、[ADR 0022](https://github.com/tett23/ktav/blob/main/docs/adr/0022-distinguish-license-confirmation-from-output-restrictions.md) の個別確認の範囲、[ADR 0010](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md) の MIT と Apache-2.0 の PDF 埋め込みの行に、この ADR による修正をステータスの行で記録する。

## 参考文献

- [ADR 0010: OFL 以外のフォントの配布条件をライセンスごとに判定する](https://github.com/tett23/ktav/blob/main/docs/adr/0010-assess-additional-font-licenses.md)
- [ADR 0022: フォント単位の出力許可を保存して用途別に照合する](https://github.com/tett23/ktav/blob/main/docs/adr/0022-distinguish-license-confirmation-from-output-restrictions.md)
- [ADR 0084: 埋め込み OFL 短縮告知文の判定とプロジェクト同梱ライセンス文書の安全な照合を導入する](https://github.com/tett23/ktav/blob/main/docs/adr/0084-embedded-ofl-short-notice-and-project-license-documents.md)
- [Aleph ADR 0179: フォントの版と用途を指定して出力の許可を記録する](https://github.com/tett23/aleph/blob/main/docs/adr/0179-confirm-output-permission-for-one-font-edition.md)
- [OFL 以外のフォントライセンスの調査](https://github.com/tett23/ktav/blob/main/docs/research/2026-12-05-non-ofl-font-licenses.md)
- [Expo Google Fonts](https://www.npmjs.com/org/expo-google-fonts)（調べた 19 書体の取得元）
