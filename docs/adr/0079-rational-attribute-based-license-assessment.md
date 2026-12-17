# ADR 0079: ライセンス性質モデルに基づく合理的で網羅的なライセンス判定を導入する

Status: accepted-pending

## 文脈

[ADR 0010](0010-assess-additional-font-licenses.md) と [ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md) は、`OFL-1.1`、`IPA-1.0`、`MIT`、`Apache-2.0` を中心にフォントの用途別判定を定めた。しかし現在の判定はハードコードされた固定のライセンス列挙体と手続き的な `match` / `if` 分岐に依存している。そのため、Creative Commons 系や BSD 系、MPL-2.0、UFL-1.0 などの標準 SPDX ライセンスや、Linux システムフォントの配布パッケージ情報（DEP-5）を合理的に判定できず、不当に利用不可または一律 `review` となるフォントが多い。本 ADR はライセンス性質モデルに基づくデータ駆動の判定機構を導入する。

## 調査した事項

`src/model.rs` の `LicenseKind` 列挙体は `Ofl11`、`Mit`、`Apache20`、`Ipa10`、`Other` の 5 バリアントのみを定義している。`Other` は具体的なライセンス種別や条件の情報を保持しない。

`src/license.rs` の `assess` 関数は `font.license_kind` に対する `match` 分岐で `Ofl11`、`Ipa10`、`Mit`、`Apache20` を個別に処理し、それ以外の `Some(_)` には一律 `"Review the terms of this unsupported license."` を返す。`src/purpose.rs` の `select` 関数も `FontPurpose` ごとに `matches!(kind, LicenseKind::Mit | LicenseKind::Ofl11)` や `matches!(kind, LicenseKind::Ofl11 | LicenseKind::Ipa10)` のような固定リストによる分岐を行っている。

`src/embedded_license.rs` の `assess` 関数は、`name` テーブルの ID 13 を `catalog/ofl-1.1.txt` の正規化本文と完全一致で比較しており、それ以外の文字列は 350 文字未満または URL の場合に `Incomplete`、その他を `Unverified` として `kind: None` を返す。`SPDX-License-Identifier` などの標準識別子や Linux の `/usr/share/doc/*/copyright` は参照していない。

## 実装すること

### ライセンス性質モデル（`LicensePolicy` と属性テーブル）

ライセンスごとの許可・制限・要確認の判断を個別の `if` / `match` の羅列から切り離し、データ駆動の属性テーブル（`LicensePolicy`）で表現する。各ライセンスには少なくとも次の性質を持たせる。

| 属性 | 型 | 意味 |
| --- | --- | --- |
| `allows_modification` | `bool` | 派生フォントの作成（`Compose` および `font edit`）を許すか |
| `requires_attribution` | `bool` | 著作権表示または帰属表示を成果物や同梱文書に求めるか |
| `copyleft` | `CopyleftScope` | 改変・派生物に対する同一条件継承の広さ（`None` / `Weak` / `Strong`） |
| `allows_embedding` | `bool` | 文書内への埋め込み（`PdfEmbed`）をライセンス条文上許すか |
| `rfn_restriction` | `bool` | Reserved Font Name の宣言確認・改名制約があるか |
| `requires_license_text` | `bool` | フォントファイルの同梱（`HtmlBundle` / `EpubBundle`）時にライセンス本文を添える必要があるか |
| `requires_notice` | `bool` | `NOTICE` 等の付随文書を添える必要があるか |

評価関数は、`LicensePolicy` と `FontPurpose`（`Project`、`Print`、`PdfEmbed`、`HtmlBundle`、`EpubBundle`、`Compose`）および `OS/2.fsType` を入力として受け取り、一貫した判定（`Enabled` / `Disabled(reason)` および `Status::None` / `Required` / `Review`）を導出する。`OS/2.fsType` が埋め込みやサブセット化を禁止している場合は、ライセンス条文上の `allows_embedding` よりも `fsType` の制限を優先する。

### 標準 SPDX・追加ライセンス対応と用途別の合理化

性質テーブルに `CC-BY-4.0`、`CC0-1.0`、`BSD-2-Clause`、`BSD-3-Clause`、`MPL-2.0`、`UFL-1.0`（および既存の `OFL-1.1`、`IPA-1.0`、`MIT`、`Apache-2.0`、改変禁止を示す `CC-BY-ND-4.0` 等の標準 SPDX 識別子）を登録する。`LicenseKind` は既存の serde 表現と互換を保ちつつ、追加ライセンスおよび SPDX 識別子を表現できるよう拡張する。

埋め込み `name` ID 13 / ID 14 および添付文書からは、`SPDX-License-Identifier:` 行、標準ライセンス本文の正規化一致、および既知の正規ライセンス URL を用いてライセンスを特定し、性質テーブルを引く。特定できたライセンスについては、次のように性質から合理的な用途別判定を導出する。

- 改変禁止（`allows_modification == false`、例: `ND` 条項を持つライセンス）は `Compose` およびフォント編集のみを拒否し、`allows_embedding == true` かつ `fsType` が許す範囲では未改変の `PdfEmbed` や `Project` / `Print` を許可する。
- パブリックドメイン相当（`CC0-1.0` のように `requires_attribution == false` かつ `requires_license_text == false`）は、`HtmlBundle` / `EpubBundle` でも追加の添付文書を不要（`Status::None`）とし、`Compose` も許可する。
- コピーレフト（`copyleft` が `Weak` または `Strong`、例: `MPL-2.0` や `UFL-1.0`）は、未改変の同梱では対応するライセンス本文の添付を要求し、`Compose` 時は派生フォントにも同一条件または該当ファイル単位の継承条件が及ぶことを根拠とともに報告する。

### Linux システムフォントの `/usr/share/doc/*/copyright`（DEP-5）連携

Linux 環境で Fontconfig 等から検出したシステムフォントについて、フォントファイル内の埋め込みライセンス（`name` ID 13 / ID 14）が `Missing` または `Incomplete` である場合、対応するパッケージの `/usr/share/doc/<pkg>/copyright`（Debian machine-readable copyright format / DEP-5）が読み取り可能であれば参照して判定を補完する。

補完処理では、DEP-5 形式の `Files:` スタンザが対象フォントのファイルパス（またはファイル名パターン）に一致するかを照合し、該当スタンザの `License:` フィールド（および付随する `Copyright:` フィールド）から SPDX 識別子または標準ライセンス名を抽出する。一致が確認できた場合は、参照した `copyright` ファイルのパスと SHA-256 を根拠として記録した上で `LicensePolicy` テーブルにより判定する。`copyright` ファイルが存在しない場合、DEP-5 形式でない場合、または `Files:` が対象フォントと一致しない場合は推測による補完を行わず、従来の `Missing` / `review` へフォールバックする。

## 実装しないこと

- 任意の自然言語で書かれた個別契約書（EULA）の自動解釈や機械学習による分類。
- ネットワーク経由での外部 URL からのライセンス本文の自動取得。
- ライセンス条文の解釈による `OS/2.fsType` の制限ビットの上書き許可。

## 型とデータ構造

`src/license.rs`（または専用の `policy` モジュール）と `src/model.rs` に次の型定義を導入する。既存の `LicenseKind` の JSON 名（`"OFL-1.1"`, `"MIT"`, `"Apache-2.0"`, `"IPA"`）は変更しない。

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyleftScope {
    None,
    Weak,
    Strong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LicensePolicy {
    pub id: &'static str, // SPDX 識別子等
    pub allows_modification: bool,
    pub requires_attribution: bool,
    pub copyleft: CopyleftScope,
    pub allows_embedding: bool,
    pub rfn_restriction: bool,
    pub requires_license_text: bool,
    pub requires_notice: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LicenseKind {
    #[serde(rename = "OFL-1.1", alias = "OFL-1.1-RFN", alias = "OFL-1.1-no-RFN")]
    Ofl11,
    #[serde(rename = "MIT")]
    Mit,
    #[serde(rename = "Apache-2.0")]
    Apache20,
    #[serde(rename = "IPA", alias = "IPA-1.0")]
    Ipa10,
    #[serde(rename = "CC-BY-4.0")]
    CcBy40,
    #[serde(rename = "CC-BY-ND-4.0")]
    CcByNd40,
    #[serde(rename = "CC0-1.0")]
    Cc010,
    #[serde(rename = "BSD-2-Clause")]
    Bsd2Clause,
    #[serde(rename = "BSD-3-Clause")]
    Bsd3Clause,
    #[serde(rename = "MPL-2.0")]
    Mpl20,
    #[serde(rename = "UFL-1.0")]
    Ufl10,
    #[serde(rename = "Other")]
    Other,
}
```

## 不変条件

- I1: 性質テーブルに登録されたすべてのライセンスについて、用途別判定結果は `LicensePolicy` の各属性、`FontPurpose`、および `OS/2.fsType` のみから決定論的に導出され、同一入力に対して常に同じ状態と理由コードを返す。
- I2: `allows_modification == false` のライセンスは `Compose` およびフォント編集で必ず拒否され、`allows_embedding == true` かつ `fsType` が許可する範囲では `PdfEmbed` を拒否しない。
- I3: `SPDX-License-Identifier`、正規化本文、または DEP-5 `License:` が性質テーブルに一致しない場合は推測で許可せず、`Unverified` または `review` を返す。
- I4: Linux の `/usr/share/doc/*/copyright` 連携は、DEP-5 の `Files:` が対象フォントに一致し `License:` フィールドを確認できた場合のみ根拠パスと SHA-256 付きで補完し、それ以外のときは `Missing` / `review` の状態を変えない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `CC0-1.0` フォントを `HtmlBundle` と `Compose` で判定 | どちらも許可（添付文書 0 件） | I1 |
| `CC-BY-ND-4.0`（`allows_modification = false`）を `Compose` と `PdfEmbed` で判定 | `Compose` は拒否、`PdfEmbed`（`fsType = 0`）は許可 | I1, I2 |
| `fsType` が埋め込み禁止の `CC-BY-4.0` フォントを `PdfEmbed` で判定 | `fsType` 制限を優先して拒否 | I1 |
| 未登録の SPDX `Custom-1.0` を含む `name` ID 13 | 推測せず `Unverified` / `review` | I3 |
| 埋め込み欠落の Linux フォントに一致する DEP-5 `copyright` あり | 根拠パス・SHA-256 付きでライセンス補完 | I4 |
| DEP-5 形式でない `copyright` ファイルまたは `Files:` 不一致 | 補完せず `Missing` / `review` を維持 | I4 |

## 受けいれ条件

- A1: `CC-BY-4.0`、`CC0-1.0`、`BSD-2-Clause`、`BSD-3-Clause`、`MPL-2.0`、`UFL-1.0` の各ライセンスを `SPDX-License-Identifier` または埋め込み `name` から識別し、`FontPurpose` ごとに性質モデルどおりの許可・添付文書・制限を返す。
- A2: Linux 環境で埋め込みライセンスを持たないシステムフォントに対し、対応する `/usr/share/doc/*/copyright`（DEP-5）が存在するとき根拠付きで判定を補完し、存在しないとき安全にフォールバックする。

## テスト設計

- `adr0079_i1_policy_table_determinism`: 性質テーブル上の全ライセンスと全 `FontPurpose` および `fsType` の組み合わせを網羅的に評価し、属性値と判定結果の整合性を検証する。
- `adr0079_i2_no_derivative_compose_rejected_pdf_allowed`: `CC-BY-ND-4.0` 等の改変禁止ライセンスが `Compose` で拒否され、未改変の `PdfEmbed` で許可されることを検証する。
- `adr0079_i3_unknown_spdx_falls_back_to_review`: 未知の SPDX 識別子や矛盾する複数の記述がある場合に `Unverified` / `review` へ倒れることを検証する。
- `adr0079_i4_linux_dep5_copyright_lookup_and_fallback`: DEP-5 形式のモック `copyright` ファイル（一致、不一致、非 DEP-5、複数スタンザ、不在）を用い、根拠の記録とフォールバックを検証する。
- `adr0079_a1_spdx_additional_licenses_across_purposes`: `CC-BY-4.0`、`CC0-1.0`、`BSD-2-Clause`、`BSD-3-Clause`、`MPL-2.0`、`UFL-1.0` のテスト素材を用いて CLI と API で用途別レポートを検証する。
- `adr0079_a2_dep5_system_font_license_assessment`: Linux のシステムフォント検索・判定経路で DEP-5 補完が動作することを検証する。

## トレードオフ

性質テーブルに基づく判定は新しい SPDX ライセンスの追加を容易にする一方、個別ライセンス特有の例外条項（例: IPA フォントライセンス第 2 条第 5 項の文書内表示特例など）を性質フラグだけで表現しきれない場合は、用途別の上書きルールまたは明示的な注釈属性が必要になる。

DEP-5 の `copyright` ファイル参照は Linux ディストリビューションのパッケージ管理に依存するため、コンテナや最小環境で `/usr/share/doc/` が削除されている場合は効果を発揮しない。その場合でも安全な `Missing` / `review` へフォールバックする設計により誤判定を防ぐ。

## 参考文献

- [SPDX License List](https://spdx.org/licenses/)
- [Debian Machine-readable copyright file format (DEP-5)](https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/)
- [Creative Commons Attribution 4.0 International](https://creativecommons.org/licenses/by/4.0/legalcode)
- [Open Font License 1.1](https://openfontlicense.org/open-font-license-official-text/)
