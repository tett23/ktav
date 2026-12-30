# ADR 0084: 埋め込み OFL 短縮告知文の判定とプロジェクト同梱ライセンス文書の安全な照合を導入する

Status: superseded [{"part":"1. 案 A: 埋め込み OFL 1.1 標準短縮告知文の厳格な判定","by":["docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md"],"kind":"supplement","note":"FAQ の URL で終わる OFL 1.1 の告知文と Apache-2.0 の告知文を許可リストに加える"},{"part":"2.2 フォントと同梱ライセンス文書の対応付け","by":["docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md"],"kind":"replace","note":"汎用名文書を適用するフォントを限る"},{"part":"2.3 ライセンス種別の特定と矛盾検出","by":["docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md"],"kind":"supplement","note":"既知の同じライセンスを指す URL の表記の違いと、文書の未知の SPDX 識別子を、矛盾として扱わない"},{"part":"2.4 `OS/2.fsType` 優先、添付文書、および `manual_confirmation_eligible`","by":["docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md"],"kind":"replace","note":"規約を示したうえでの個別許可を認める"}]

## 文脈

[ADR 0079](0079-rational-attribute-based-license-assessment.md) は、`LicensePolicy` に基づくデータ駆動のライセンス判定を導入し、埋め込み `name` テーブルや Linux の DEP-5 `copyright` ファイルからライセンス種別を特定できるようにした。
しかし、実際のフォントファイルには、`nameID 13` に SIL Open Font License Version 1.1（以下 OFL 1.1）の全文ではなく標準的な短縮告知文のみを記録したものや、独自文面を記録したまま同じディレクトリに正式な `LICENSE-*.txt` 文書を同梱しているものが存在する。
現状の [src/embedded_license.rs](../../src/embedded_license.rs) と [src/library.rs](../../src/library.rs) のプロジェクト検査経路では、これらのフォントがカタログに収録されていない場合に一律で `embedded_license_incomplete` または `embedded_license_unverified` となり、出力時に自動判定も個別許可もできずに停止する。

この問題に対処するため、本 ADR では 2 つの補完機構を組み合わせて導入する。
第 1 に（以下「案 A」）、[src/embedded_license.rs](../../src/embedded_license.rs) において `nameID 14` が既知の OFL 1.1 URL であり、`nameID 13` が既知の標準 OFL 1.1 短縮告知文と完全一致し、かつ `nameID 0` の著作権表示が確認できる場合に限り `OFL-1.1` として判定する。
第 2 に（以下「案 B」）、`ktav license check --project <DIR> --font-path <REL>` をはじめとするプロジェクト検査において、埋め込み `name` テーブルが `Missing`、`Incomplete`、または `Unverified` である場合でも、同一フォルダに安全に同梱されたライセンス文書を照合して `LicensePolicy` を特定できるときは、文書のプロジェクト内相対パスと SHA-256 を根拠として判定する。

## 調査した事項

[src/embedded_license.rs](../../src/embedded_license.rs)、[src/license.rs](../../src/license.rs)、[src/purpose.rs](../../src/purpose.rs)、[src/library.rs](../../src/library.rs)、および [src/permissions.rs](../../src/permissions.rs) を調査し、現行実装の挙動として以下の事実を確認した。

- [src/embedded_license.rs](../../src/embedded_license.rs#L216-L306) の `assess` 関数は、`nameID 13` の文字列に `SPDX-License-Identifier:` が含まれない場合、[src/catalog/ofl-1.1.txt](../../src/catalog/ofl-1.1.txt) の全文一致、他 4 ライセンスの全文一致、または文字列全体が単一 URL であるかのみを検査している。
  それ以外の `nameID 13` 文字列は、空白とハイフン行の正規化後の文字数が 350 未満または URL 始まりであれば `Incomplete`、350 文字以上であれば `Unverified` を返し、`nameID 14` の OFL URL と組み合わせた短縮告知文の判定を行わない。
- [src/embedded_license.rs](../../src/embedded_license.rs#L134-L146) の `EmbeddedLicense::notice` 関数は、`kind == Some(LicenseKind::Ofl11)` のときに `self.description`（`nameID 13`）と `self.copyright`（`nameID 0`）を連結して添付文書を生成する設計になっている。
- [src/purpose.rs](../../src/purpose.rs#L167-L207) の `manual_confirmation_eligible` 関数は、`embedded.description` に URL 以外の文字列が含まれる場合に `false` を返すため、短縮告知文や独自案内文を持つフォントでは個別許可の登録も行えない。
- [src/library.rs](../../src/library.rs#L832-L920) の `check_project_edition` 関数は、`permissions::project_bytes` でフォントを読み取った後にカタログ一致（`find_project_edition`）のみを参照し、一致しない場合は `EmbeddedLicense` だけで `purpose::select` を呼ぶため、同じフォルダの `LICENSE-*` 文書を参照しない。
- [src/permissions.rs](../../src/permissions.rs#L246-L365) の `validate_relative` と `project_file` は、正規化済み相対パスの検証、`canonicalize` と `strip_prefix` によるワークスペース境界検査、および Unix の `OFlags::NOFOLLOW`（非 Unix では `symlink_metadata`）によるシンボリックリンク拒否を実装している。
- [src/catalog/sync/license.rs](../../src/catalog/sync/license.rs#L95-L129) は、英数字小文字の語列として `OFL-1.1`、`MIT`、`Apache-2.0`、`IPA`、`Ubuntu-font-1.0` などのライセンス全文を判定する `kind` 関数と、日付入り著作権表示の有無を判定する `notice` 関数を持っている。

あわせて、`golem` リポジトリの `samples/math/types` プロジェクトおよび `samples/math/types/fonts/` 配下にある 5 つのフォントと 5 つのライセンスファイルを実際に検査し、次の実測値を得た。

| フォントファイル | SHA-256（先頭 12 桁） | `OS/2` (ver, `fsType`) | `nameID 14` | `nameID 13` の要約 | `nameID 0` | 現行 `ktav license check` 結果 |
| --- | --- | --- | --- | --- | --- | --- |
| `NotoSerifJP-Regular.otf` | `2c9a12dbd4f2` | `(3, 0)` | `http://scripts.sil.org/OFL` | 285 文字の標準 OFL 1.1 短縮告知文（FAQ 行なし、ASCII 二重引用符） | `© 2017-2024 Adobe (http://www.adobe.com/).` | `embedded_license_incomplete`、`manual_confirmation_eligible: false` |
| `SourceCodePro-Regular.otf` | `9f9664e2edf6` | `(3, 0)` | `http://scripts.sil.org/OFL` | 373 文字の標準 OFL 1.1 短縮告知文（FAQ URL あり、`‘AS IS’`） | `© 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’` | `embedded_license_unverified`、`manual_confirmation_eligible: false` |
| `SourceSansPro-Regular.otf` | `cd978d919f1c` | `(3, 0)` | `http://scripts.sil.org/OFL` | 同上（373 文字、完全同一） | `© 2010 - 2014 Adobe Systems Incorporated (http://www.adobe.com/), with Reserved Font Name ‘Source’.` | `embedded_license_unverified`、`manual_confirmation_eligible: false` |
| `SourceSerif4-Regular.otf` | `edf160d0d584` | `(3, 0)` | `http://scripts.sil.org/OFL` | 同上（373 文字、完全同一） | `© 2014 - 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’.` | カタログ一致により `OFL-1.1` で `enabled` |
| `STIX2Math.otf` | `56cc42241ccc` | `(4, 0)` | `http://www.stixfonts.org/user_license.html` | 997 文字の STIX 独自案内文（`The license is based on the SIL Open Font License` を含む） | `Copyright (c) 2001-2016 by the STI Pub Companies, ...` | `embedded_license_unverified`、`manual_confirmation_eligible: false` |

同梱ライセンスファイル 5 件の実際のファイル名、SHA-256、先頭ヘッダ、および本文の構成は次のとおりである。

| ライセンスファイル | SHA-256 | 先頭ヘッダの記述 | 本文の構成 |
| --- | --- | --- | --- |
| `LICENSE-NotoSerifJP.txt` | `6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2` | `This Font Software is licensed under the SIL Open Font License, Version 1.1.`（著作権行と予約名行なし） | OFL 1.1 全文 |
| `LICENSE-SourceCodePro.md` | `0b2c3168605cb4f3ba54cf3cf2003f67ff894c66484c75702007f23eda92c353` | `© 2023 Adobe ..., with Reserved Font Name 'Source'.` | OFL 1.1 全文 |
| `LICENSE-SourceSansPro.txt` | `9b35b8485f69cd298fccbb3c40a827dc06cf1185553bef827903497d2944a8d7` | `The following license applies to many of the fonts in this folder.`（著作権行と予約名行なし） | OFL 1.1 全文 |
| `LICENSE-SourceSerif4.md` | `c21d7293d87b6d7ab1d0229a2f55b77f33a7613a6a4e66f6693d68d7d8d09464` | `Copyright 2014 - 2023 Adobe ..., with Reserved Font Name ‘Source’.` | OFL 1.1 全文 |
| `LICENSE-STIX.txt` | `242a676ce08515fc58af901e110589759cb426ac66ec917d37ce37d5dbf17945` | `Copyright 2001-2021 The STIX Fonts Project Authors ..., with Reserved Font Name "TM Math".` | OFL 1.1 全文 |

これらの実測から、同じ `fonts/` ディレクトリに複数のフォントと複数の `LICENSE-*` 文書が混在すること、`LICENSE-NotoSerifJP.txt` や `LICENSE-SourceSansPro.txt` のように文書側に著作権行がなくフォント側の `nameID 0` に著作権表示があること、および `STIX2Math.otf` の埋め込み `nameID 13` / `14` は非標準文面である一方、`LICENSE-STIX.txt` が完全な OFL 1.1 文書として対応していることを確認した。

## 実装すること

### 1. 案 A: 埋め込み OFL 1.1 標準短縮告知文の厳格な判定

[src/embedded_license.rs](../../src/embedded_license.rs) の `assess` 関数に、既知の OFL 1.1 URL と既知の標準 OFL 1.1 短縮告知文の組による判定を追加する。
判定には次の条件をすべて課し、推測による緩和を行わない。

1. `info.url`（`nameID 14`）が空でなく、すべての有効レコードに対して `kind_from_url` が `Some(LicenseKind::Ofl11)` を返すこと。
2. `info.description`（`nameID 13`）のすべての有効レコードが正規化後に互いに一致し、引用符（`‘`、`’` を `'` へ、`“`、`”` を `"` へ置換）と空白を正規化した結果が次の許可リストのいずれかと完全一致すること（基本形および FAQ 付き形の双方で `"AS IS"` と `'AS IS'` の両表記を許容する）。
   - 基本形: `This Font Software is licensed under the SIL Open Font License, Version 1.1. This Font Software is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.`
   - FAQ 付き形（URL は `http://scripts.sil.org/OFL` または `https://scripts.sil.org/OFL`）: `This Font Software is licensed under the SIL Open Font License, Version 1.1. This license is available with a FAQ at: <URL>. This Font Software is distributed on an 'AS IS' BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.`
3. `info.copyright`（`nameID 0`）に空でないデコード可能な著作権表示が 1 件以上存在すること。

案 A によって `Ofl11` と判定された場合でも、`EmbeddedLicense::notice`（および `embedded_source`）が仮想の添付文書を生成する経路（システムフォントや取り込みフォントなど、同梱ライセンスファイルを持たない場合）では、OFL 1.1 条件 2 が要求するライセンス全文の添付を満たすため、`nameID 13` が短縮告知文であった場合は `nameID 0` の著作権表示と [src/catalog/ofl-1.1.txt](../../src/catalog/ofl-1.1.txt) の全文を連結して `OFL-{digest}.txt` を組み立てる。
一方、`STIX2Math.otf` のように `nameID 14` が既知の OFL 1.1 URL でなく、`nameID 13` も上記の許可リストと一致しないフォントは、案 A では広げず従来の `Incomplete` または `Unverified` を維持する。

### 2. 案 B: プロジェクト同梱ライセンス文書の探索と安全な照合

[src/library.rs](../../src/library.rs) の `check_project_edition`（CLI では `ktav license check --project <DIR> --font-path <REL> --face <N> --sha256 <HEX>`）において、カタログ一致および macOS 同梱フォントの解決に該当しない場合、プロジェクト内で対象フォントと同一ディレクトリに配置された同梱ライセンス文書を安全に照合する。
この照合は埋め込み `name` テーブルの状態が `Missing`、`Incomplete`、または `Unverified` のフォント（`STIX2Math.otf` を含む）だけでなく、案 A で `OFL-1.1` と判定されたフォント（`NotoSerifJP-Regular.otf`、`SourceCodePro-Regular.otf`、`SourceSansPro-Regular.otf`）に対しても整合性確認と実ファイル添付のために適用する。

#### 2.1 ファイル探索とセキュリティ境界

同梱ライセンス文書の探索対象は、`expected.path` と同一のプロジェクト内相対ディレクトリ（例: `fonts/STIX2Math.otf` に対して `fonts/` 直下）に存在する通常ファイルのみとする。
親ディレクトリへの遡り、サブディレクトリへの再帰、およびシンボリックリンクの追跡は行わない。
ディレクトリ列挙とファイル読み込みは [src/permissions.rs](../../src/permissions.rs) と同じ境界検証（`validate_relative`、`canonicalize` と `strip_prefix(root)`、Unix の `OFlags::NOFOLLOW` と非 Unix の `symlink_metadata`）を適用し、プロジェクト外参照を拒否する。
さらに、読み取る文書のサイズ上限を 1 MiB（1,048,576 バイト）とし、上限超過および非 UTF-8 バイト列はライセンス文書として受理しない。

#### 2.2 フォントと同梱ライセンス文書の対応付け

同一ディレクトリに複数フォントと複数ライセンス文書が混在する環境（`golem` の `samples/math/types/fonts/` 等）で他フォントの文書を誤適用しないため、拡張子を除いたファイル名ステム（大文字小文字を区別しない）により候補文書を次の 2 種に分類する。

- **汎用名文書**: ステムが `LICENSE`、`LICENCE`、`OFL`、`COPYING`、`UFL` のいずれかと完全一致するファイル。同一ディレクトリ内のすべてのフォントに対する候補文書とする。本文先頭に `"The following license applies to many of the fonts in this folder."` のようなフォルダ適用宣言が含まれる汎用名文書も同様に扱う。
- **個別対応名文書**: ステムが `LICENSE-<KEY>`、`LICENCE-<KEY>`、`OFL-<KEY>`、`COPYING-<KEY>`、`UFL-<KEY>`（または `<KEY>-LICENSE`、`<KEY>-LICENCE`、`<KEY>-OFL`）の形を持つファイル。ここで `<KEY>` を英数字小文字のみに正規化した識別子が、対象フォントのファイル名ステムまたはフォントの `family` 名を英数字小文字のみに正規化した文字列と完全一致するか、その接頭辞（例: `stix` は `stix2math` と `stixtwomath` に一致し、`notoserifjp` は `notoserifjpregular` に一致する）に一致する場合のみ、そのフォントの候補文書として採用する。一致しない個別対応名文書（例: `STIX2Math.otf` に対する `LICENSE-NotoSerifJP.txt` や `LICENSE-SourceSansPro.txt`）は候補から除外し、他フォントへ流用しない。

`LICENSE-SourceSansPro.txt` のように個別対応名を持ちつつ本文 1 行目に `"The following license applies to many of the fonts in this folder."` を含むファイルは、ファイル名による個別対応を優先し、`sourcesanspro` に一致するフォントの候補文書としてのみ扱う。

#### 2.3 ライセンス種別の特定と矛盾検出

各候補文書から `LicenseKind` と `LicensePolicy` を特定するため、以下の手順を順に適用する。

1. 本文の英数字小文字語列の比較（[src/catalog/sync/license.rs](../../src/catalog/sync/license.rs) の `kind` を拡張し、`Ubuntu-font-1.0` を `LicenseKind::Ufl10` として識別できるようにする）および [src/embedded_license.rs](../../src/embedded_license.rs) の標準ライセンス本文比較により、標準全文と一致する `LicenseKind` を調べる。
2. 全文一致で特定できない場合、`SPDX-License-Identifier:` 行（[src/embedded_license.rs](../../src/embedded_license.rs) の `identify_spdx` と共通化し、[src/license.rs](../../src/license.rs) の `kind_from_spdx` で [ADR 0079](0079-rational-attribute-based-license-assessment.md) の全 11 種別を解決する）の有無を調べる。
   全文と `SPDX-License-Identifier:` の両方が存在して異なる `LicenseKind` を示す場合、または複数の `SPDX-License-Identifier:` 行が矛盾するか未登録の識別子を含む場合は `Unverified`（矛盾）として扱う。
3. 対象フォントに適用された候補文書が 1 件以上あり、すべての候補文書が同じ単一の `LicenseKind`（かつ `license::policy(kind)` が `Some`）に一致することを確かめる。
   1 件でも種別不明または不完全な文書が含まれる場合、または候補文書間で `LicenseKind` が食い違う場合は、推測で片方を選ばず `Disabled`（`status: "review"`）とする。
4. 特定した `LicensePolicy` において `requires_attribution == true` である場合は、候補文書のいずれかに日付入り著作権表示（`Copyright` または `©` と数字を含み、`<` と `[` を含まない行）があるか、または対象フォントの `nameID 0` に空でない著作権表示が存在することを確かめる。
   これにより、`LICENSE-NotoSerifJP.txt` や `LICENSE-SourceSansPro.txt` のように文書側に著作権行がない場合でもフォント側の `nameID 0` で要件を満たせる一方、双方とも著作権表示を欠く場合は補完せず `review` に留める。

同時に、フォント側の埋め込み状態との矛盾検査を行う。
埋め込みが `LicenseStatus::Unreadable` である場合、埋め込み内の複数 `description` レコードまたは複数 `url` レコードが互いに矛盾している場合、埋め込みに未知または矛盾する `SPDX-License-Identifier:` が含まれる場合、または埋め込みから特定された既知の `LicenseKind` と同梱文書の `LicenseKind` が一致しない場合は、同梱文書による補完を行わず `Disabled`（`status: "review"`、理由コードは `embedded_license_unreadable`、`embedded_license_unverified`、または `license_conflict`）とする。
`STIX2Math.otf` のように `name` テーブルが読み取り可能で内部レコード間に不一致がなく、かつ埋め込みから既知の別 `LicenseKind` も未知の SPDX 識別子も検出されない `Unverified`（および `Missing`、`Incomplete`）に限って、対応する同梱文書（`LICENSE-STIX.txt`）による判定補完を許可する。

#### 2.4 `OS/2.fsType` 優先、添付文書、および `manual_confirmation_eligible`

[src/library.rs](../../src/library.rs#L904) の `purpose::technical_restriction`（`OS/2.fsType` およびコレクション同梱制限）は、案 A および案 B の結果にかかわらず常に優先して適用する。
`fsType` に埋め込み禁止、サブセット禁止（`--whole-font` なし）、ビットマップ専用、欠落、または読み取り不能がある場合は、同梱文書が `OFL-1.1` であっても `Disabled`（`status: "review"`）を返す。

案 B で同梱文書を照合して判定に用いた場合、すべての出力形式（`pdf embedded`、`html bundled`、`epub bundled`）で `selection_basis` に `FontSelectionBasis::ProjectDocument`（JSON 名 `"project_document"`）を設定し、`FontReport.evidence_documents` に参照した同梱文書のプロジェクト相対パスと SHA-256 を記録する。
`html bundled` および `epub bundled` で `LicensePolicy` がライセンス本文または帰属表示を要求する場合、仮想の `OFL-{digest}.txt` は生成せず、実在の同梱文書を `documents`（プロジェクト相対パス、SHA-256、`role: "license"`、`required: true`、`text` に UTF-8 本文）として返す。

なお、案 B が動作するのはプロジェクトパスを伴う `check_project_edition` であり、システムフォント検索や `import` の検索結果ではプロジェクト同梱文書を参照しない。

`manual_confirmation_eligible` については、案 A または案 B により `Enabled` となったフォントでは `false` とする。
逆に、対象フォントに対応する候補文書が存在したにもかかわらず矛盾、未確認、または著作権表示欠落により `Disabled` となった場合は、既存の [src/purpose.rs](../../src/purpose.rs#L176)（`!font.licenses.is_empty()`）と同様に `manual_confirmation_eligible: false` とし、未解決の同梱文書を個別許可で回避できないようにする。
対応する候補文書が同一フォルダに 1 件も存在しない場合（他フォント向けの個別対応名文書のみが存在する場合を含む）は、従来どおり埋め込み状態と `fsType` に基づいて `manual_confirmation_eligible` を判定する。

## 実装しないこと

- `STIX2Math.otf` の独自 URL（`http://www.stixfonts.org/user_license.html`）や独自案内文を `src/embedded_license.rs` へハードコードして無条件に `OFL-1.1` とみなすこと。
- プロジェクトの親ディレクトリやフォントフォルダ外からのライセンス文書の自動探索、およびファイル名キーが一致しない他フォントの個別ライセンス文書の流用。
- 自然言語の契約文（EULA）の汎用的な意味解釈や、ネットワーク経由での外部 URL 取得。
- プロジェクト検査以外の `ktav search`（システムフォントまたは取り込みフォント）や `ktav compose` へのプロジェクト同梱ライセンス文書の適用（`compose` はローカルフォントを非対象としているため）。

## 型とデータ構造

[src/purpose.rs](../../src/purpose.rs) の `FontSelectionBasis` と [src/license.rs](../../src/license.rs) の `FontReport` を次のように拡張する。
`FontReport.documents` は従来どおり「出力への添付が必要な文書」を表すため、`pdf embedded` で添付不要な場合でも根拠パスと SHA-256 を取得できるよう `evidence_documents` を追加する。

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSelectionBasis {
    MacosSla,
    ManualPermission,
    ProjectDocument,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FontReport {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    pub sha256: String,
    pub face: u32,
    pub available: bool,
    pub family: String,
    pub source: Option<String>,
    pub version: Option<String>,
    pub license_kind: Option<LicenseKind>,
    pub status: Status,
    pub reason: Option<String>,
    pub references: Vec<Reference>,
    pub documents: Vec<RequiredDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_documents: Vec<LicenseDocument>,
    pub body_credit_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<FontSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_basis: Option<FontSelectionBasis>,
    pub manual_confirmation_eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_permission_id: Option<String>,
}
```

## CLI の呼び出しとヘルプ

コマンドライン引数とサブコマンド構成は既存の `ktav license check` から変更しないため、`ktav license check --help` の出力文面は変わらない。
プロジェクト配下のフォントに対する実行例は次のとおりである。

```sh
ktav license check \
  --format pdf \
  --font-use embedded \
  --project samples/math/types \
  --font-path fonts/STIX2Math.otf \
  --face 0 \
  --sha256 56cc42241cccc86d6d570134aa918fe8ac714f4b340d9916282fcc53c592d546 \
  --json
```

`STIX2Math.otf` に対して `--format pdf --font-use embedded --json` で返る JSON の構造例を以下に示す（`html bundled` では同じ `fonts/LICENSE-STIX.txt` が `documents` にも `required: true` および `text` 付きで含まれる）。

```json
{
  "format": "pdf",
  "usage": "embedded",
  "status": "none",
  "fonts": [
    {
      "id": "project:56cc42241cccc86d6d570134aa918fe8ac714f4b340d9916282fcc53c592d546:0",
      "path": "fonts/STIX2Math.otf",
      "sha256": "56cc42241cccc86d6d570134aa918fe8ac714f4b340d9916282fcc53c592d546",
      "face": 0,
      "available": true,
      "family": "STIX Two Math",
      "source": null,
      "version": "Version 2.02 b142",
      "license_kind": "OFL-1.1",
      "status": "none",
      "reason": null,
      "references": [
        {
          "rule": "OFL FAQ 1.10, 1.12, and 1.13",
          "url": "https://openfontlicense.org/ofl-faq/"
        }
      ],
      "documents": [],
      "evidence_documents": [
        {
          "path": "fonts/LICENSE-STIX.txt",
          "sha256": "242a676ce08515fc58af901e110589759cb426ac66ec917d37ce37d5dbf17945",
          "role": "license"
        }
      ],
      "body_credit_required": false,
      "selection": {
        "status": "enabled"
      },
      "selection_basis": "project_document",
      "manual_confirmation_eligible": false
    }
  ],
  "documents": []
}
```

## 不変条件

- I1: `src/embedded_license.rs` の `assess` は、`info.url` のすべての有効レコードが既知の OFL-1.1 URL に一致し、`info.description` のすべての有効レコードが引用符と空白の正規化後に既知の標準 OFL 1.1 短縮告知文のいずれかと完全一致し、かつ `info.copyright` に空でないデコード可能なレコードが 1 件以上存在する場合に限り `(LicenseStatus::Verified, Some(LicenseKind::Ofl11))` を返す。
- I2: `info.url` が既知の OFL-1.1 URL 以外または空である場合、または `info.description` が標準 OFL 1.1 短縮告知文と完全一致しない場合は、案 A によって `Ofl11` と判定せず `Incomplete` または `Unverified` を維持する。
- I3: `OS/2.fsType` が埋め込み禁止、サブセット禁止（`whole_font == false`）、ビットマップ専用、欠落、または読み取り不能である場合、および複数フェイスコレクションの同梱である場合は、案 A と案 B で確認した `LicensePolicy` にかかわらず `FontSelection::Disabled` および `status: "review"` を返す。
- I4: プロジェクト同梱ライセンス文書の探索と読み取りは対象フォントと同一のプロジェクト内相対ディレクトリにある通常ファイルのみを対象とし、シンボリックリンク、ディレクトリ境界外の参照、1 MiB を超えるファイル、および非 UTF-8 ファイルを拒否する。
- I5: 接尾辞または接頭辞により特定フォント名を含むライセンス文書は正規化キーが対象フォントと一致する場合のみ候補に含め、対象フォント用の文書が存在しない場合に同一フォルダ内の他フォント向け個別文書を流用しない。
- I6: 埋め込み `name` テーブルが `Unreadable` の場合、埋め込みレコード内に矛盾がある場合、埋め込みの未知または矛盾する `SPDX-License-Identifier:` がある場合、埋め込みの既知 `LicenseKind` と同梱文書が食い違う場合、複数候補文書の `LicenseKind` が一致しない場合、または必要な著作権表示が文書と `nameID 0` の双方に存在しない場合は、補完を行わず `Disabled`（`status: "review"`）および `manual_confirmation_eligible: false` とする。
- I7: 案 B によって判定が確定した場合、すべての出力形式で `selection_basis` に `project_document` と `evidence_documents`（プロジェクト相対パスと SHA-256）を返し、ライセンス本文または帰属表示の同梱が必要な用途では `documents` に同一の実ファイルを `required: true` および UTF-8 本文付きで含める。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `nameID 14` が `http://scripts.sil.org/OFL`、`nameID 13` が基本形または FAQ 付き標準短縮告知文、`nameID 0` あり | `Verified` かつ `Ofl11` を返す | I1 |
| `nameID 13` が標準短縮告知文だが `nameID 14` が欠落または非 OFL URL、あるいは独自条件文が追記されている | `Incomplete` または `Unverified` を維持し `Ofl11` にしない | I2 |
| `STIX2Math.otf`（`Unverified`、単一独自文面）と同じフォルダに `LICENSE-STIX.txt`（OFL 1.1 全文、`fsType = 0`） | `project_document` として `OFL-1.1` で `enabled`、`evidence_documents` と `html` 用 `documents` に `fonts/LICENSE-STIX.txt` と SHA-256 を返す | I5, I7 |
| 同一フォルダに `NotoSerifJP-Regular.otf` と `LICENSE-NotoSerifJP.txt`、および他フォント向け `LICENSE-STIX.txt` が混在 | `NotoSerifJP-Regular.otf` は `LICENSE-NotoSerifJP.txt` のみを候補とし、他フォント用文書を参照しない | I5 |
| 同梱文書が `OFL-1.1` だがフォントの `OS/2.fsType` が `0x0002`（埋め込み禁止）または `0x0100`（サブセット禁止、PDF サブセット） | `Disabled`（`embedding_restricted` または `embedding_no_subsetting`）と `status: "review"` を返す | I3 |
| 同一フォルダの `LICENSE.txt` がプロジェクト外へのシンボリックリンク、または 1 MiB 超の非 UTF-8 ファイル | 候補として受理せず補完しない | I4 |
| 埋め込みが `MIT`（または `SPDX-License-Identifier: Custom-1.0`）で同梱 `LICENSE.txt` が `OFL-1.1`、または汎用 `LICENSE.txt`（MIT）と個別 `LICENSE-Foo.txt`（OFL-1.1）が競合 | 矛盾として `Disabled`（`status: "review"`）および `manual_confirmation_eligible: false` を返す | I6 |
| 同梱 `LICENSE-Foo.txt`（OFL 1.1）にもフォントの `nameID 0` にも日付入り著作権表示がない | 要件未達のため補完せず `Disabled` および `manual_confirmation_eligible: false` とする | I6 |

## 受けいれ条件

- A1: `NotoSerifJP-Regular.otf`、`SourceCodePro-Regular.otf`、および `SourceSansPro-Regular.otf` について、同梱文書の有無にかかわらず案 A により埋め込み `OFL-1.1` として判定され、さらに `LICENSE-*` が同フォルダにあるプロジェクト検査では実在の同梱文書を根拠および `html` / `epub` の添付文書として返す。
- A2: `STIX2Math.otf` と `LICENSE-STIX.txt` を含むプロジェクトディレクトリに対し、`ktav license check --project <DIR> --font-path fonts/STIX2Math.otf --face 0 --sha256 <SHA256>` が `pdf embedded` で `enabled`（`selection_basis: "project_document"`、`evidence_documents` に `fonts/LICENSE-STIX.txt` と SHA-256）、`html bundled` と `epub bundled` で `enabled`（`status: "required"`、`documents` に `fonts/LICENSE-STIX.txt` と SHA-256 と本文）を返す。
- A3: シンボリックリンク、プロジェクト外参照、他フォント用個別文書の誤流用、埋め込みと同梱のライセンス矛盾、著作権表示欠落、および `fsType` 制限のすべてを拒否または `review` へ落とす自動テストがパスする。

## テスト設計

- `adr0084_i1_i2_ofl_short_notice_requires_known_url_notice_and_copyright`: `NotoSerifJP` 型（基本形）および `SourceCodePro` 型（FAQ 付き、`‘AS IS’`）の `nameID 13` + `nameID 14` + `nameID 0` が `Ofl11` に一致すること、および `nameID 14` 欠落、別 URL、追記改変、著作権表示欠落、ならびに `STIX2Math` 型の独自文面が `Ofl11` にならないことを検証する。
- `adr0084_i3_fstype_overrides_project_license_document`: `LICENSE.txt`（OFL 1.1）が同フォルダにあっても、`fsType` が `0x0002`、`0x0100`、`0x0200`、欠落、または複数フェイスコレクションの同梱時は `Disabled` になることを検証する。
- `adr0084_i4_project_license_discovery_rejects_symlinks_outside_and_oversized`: 同フォルダのシンボリックリンク、親ディレクトリの汎用 `LICENSE.txt`、1 MiB 超過ファイル、および非 UTF-8 ファイルを拒否することを検証する。
- `adr0084_i5_a1_a2_mixed_folder_matches_exact_font_license_documents`: `NotoSerifJP-Regular.otf` と `LICENSE-NotoSerifJP.txt`、`SourceCodePro-Regular.otf` と `LICENSE-SourceCodePro.md`、`SourceSansPro-Regular.otf` と `LICENSE-SourceSansPro.txt`、および `STIX2Math.otf` と `LICENSE-STIX.txt` を同一 `fonts/` フォルダへ配置したフィクスチャ（実データのヘッダと `name` テーブル構造を再現）および他フォント専用文書のみのケースを用い、`pdf`、`html`、`epub` の各形式で `selection`、`selection_basis`、`evidence_documents`、および `documents` が期待どおりになることを検証する。
- `adr0084_i6_conflicts_unreadable_and_missing_copyright_stay_review`: 埋め込み `Unreadable`、埋め込み `SPDX` 未知／矛盾、埋め込み `MIT` と同梱 `OFL-1.1` の矛盾、複数候補文書間の矛盾、および文書と `nameID 0` 双方の著作権表示欠落がすべて `review` かつ `manual_confirmation_eligible == false` になることを検証する。
- `adr0084_i7_project_document_evidence_and_bundle_attachment`: `pdf` 時の `evidence_documents` 出力と空 `documents`、`html` / `epub` 時の実ファイル `documents`（`required: true`、SHA-256、UTF-8 `text`）、および `SPDX-License-Identifier:` による `CC-BY-4.0` / `MIT` / `MPL-2.0` 同梱文書の判定を検証する。

## トレードオフ

案 A で既知の標準短縮告知文の許可リストを明示的に限定する方式は、今後新しい定型表現が現れた際にホワイトリストへの追加が必要になるが、曖昧な部分一致による独自制限文の誤承認を完全に防げる。
案 B の探索範囲を対象フォントと同一ディレクトリに限定する方式は、プロジェクトルート直下に単一の `LICENSE.txt` を置いて `fonts/` 以下へ一括適用する構成を自動救済できないが、複数のフォント群を含むプロジェクトで異なるライセンスを誤って混同する危険を回避できる（その場合は `ktav license permission add` による明示的な個別許可を利用できる）。

また、案 A 単体（システムフォント等）で `OFL-1.1` 短縮告知文から判定した場合に `EmbeddedLicense::notice` が組み込み OFL 1.1 全文を補うようにすることで、OFL 条件 2 の全文添付要件を満たせる一方、元フォントが意図していた特定の追加告知行がある場合はプロジェクト内の明示的な同梱文書（案 B）を優先する設計が最も正確である。

## 参考文献

- [ktav ADR 0017](0017-discover-complete-upstream-font-inventories.md)
- [ktav ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md)
- [ktav ADR 0022](0022-distinguish-license-confirmation-from-output-restrictions.md)
- [ktav ADR 0079](0079-rational-attribute-based-license-assessment.md)
- [OpenType name table specification](https://learn.microsoft.com/en-us/typography/opentype/spec/name)
- [OpenType OS/2 fsType specification](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)
- [SIL Open Font License 1.1 FAQ](https://openfontlicense.org/ofl-faq/)
