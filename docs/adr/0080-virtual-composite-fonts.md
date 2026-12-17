# ADR 0080: 仮想合成フォントの出力と実体・仮想の判定を導入する

Status: accepted-pending

## 文脈

従来の `ktav compose` は、複数のフォントから字形やレイアウトテーブルを取り出して単一の OpenType フォントファイル（`font.ttf` または `font.otf`）を生成する「実体合成フォント」のみを出力している。この方式は単一フォントとしてどの組版環境でも扱いやすい反面、フォントファイルのバイナリ改変と派生フォントとしての再配布を伴う。

そのため、改変禁止（`ND`）条項を持つフォント、macOS 同梱フォントの SLA 下にあるフォント、厳格な Reserved Font Name（RFN）制限を持つフォント、または異なるライセンスのフォントの組み合わせは、実体合成フォントの構成要素として一律に拒否される。しかし、Aleph や組版エンジンが物理フォントを改変せずに設定ファイルに基づいて字種ごとにフォントを切り替え、サイズ比率やベースラインを疑似的に再現する「仮想合成フォント」であれば、各構成フォントの元来の許諾範囲内で合成表現を再現できる。本 ADR は仮想合成フォントの出力機能と、出力・設定・検査において実体と仮想を判定する仕組みを定める。

## 調査した事項

`src/compose.rs` の `Recipe` と `Adjustment` は、合成ファミリー名（`family`）、6 つの標準文字種と `emoji` および `special` に対するフォント ID・文字列・サイズ比率（`size`）・ベースライン（`baseline`）・縦横スケール（`vertical_scale`、`horizontal_scale`）・中心拡大（`scale_from_center`）を定義している。同ファイルの `preflight_sources` および `inspect_source_with_integrity` は物理的な派生フォント生成を前提としており、`LicenseKind::Ofl11` 同士または `LicenseKind::Mit` 同士の組み合わせのみを許可し、それ以外を `font_license_unverified` や `license_combination_unverified` で拒否する。

`src/compose_ttf.rs` の `Export` 構造体は `font: PathBuf`、`composition: PathBuf`、`license: LicenseKind` のみを持ち、常に物理フォントファイルのパスが存在することを前提としている。また、`composition.json` に書き出される `Composition` 構造体は `recipe`、`allocations`、`font_sha256`、`preflight`、`notices` を持つが、生成物が実体か仮想かを示す種別フィールドを持たない。

`src/library.rs` の `Library::compose` と `src/bin/ktav.rs` の `Command::Compose` は `RECIPE` と `--to DIR` のみを受け取り、仮想合成モードを選択する手段がない。さらに、`src/probe.rs` の `inspect_at` と `src/bin/ktav.rs` の `FontCommand::Inspect` は単一のフォントファイル（`.ttf` / `.otf` / `.ttc` / `.dfont`）のみを検査対象としており、合成出力ディレクトリや設定ファイルから実体と仮想を識別する API を持たない。

`src/purpose.rs` の `FontPurpose::Compose` は `Origin::Local` や `Ofl11` / `Mit` 以外を拒否する固定条件を持つ。仮想合成フォントで参照のみを行う場合と、物理改変を行う場合を区別する用途モデルはまだ存在しない。

## 実装すること

### 仮想合成フォントモード（`ktav compose --virtual`）

`ktav compose` およびライブラリ API に、物理フォントファイルを書き出さず設定ファイルとライセンス情報のみを出力する仮想合成フォントモード（`CompositeKind::Virtual`）を追加する。従来の物理フォントファイルを出力するモードは実体合成フォント（`CompositeKind::Materialized`）として位置づけ、既存の既定動作を維持する。

仮想モードでは、出力先ディレクトリに物理フォントファイル（`font.ttf` / `font.otf`）を一切生成せず、`virtual-composite.toml` と `composition.json` および必要な `notices/` のみを出力する。`virtual-composite.toml` には、合成ファミリー名、構成フォントの参照情報（フォント ID、SHA-256、face インデックス、origin、ファミリー名、スタイル）、文字種ごとの割り当てとフォールバック順、サイズ比率・ベースライン・縦横スケール・中心拡大などの調整値、およびライセンス要件（各構成フォントのライセンス種別と帰属・添付文書要件）を記録する。

### 仮想合成におけるライセンス判定

仮想合成フォントは構成フォントのバイナリを改変・結合せず、利用側の組版エンジンが元フォントを直接参照して描画するため、物理改変や派生フォント再配布を禁じる制限によって一律に拒否しない。具体的には、改変禁止（`ND`）ライセンス、macOS 同梱フォント、異なるライセンス間の混在、および派生フォント名に対する RFN 衝突を仮想モードのプリフライトで許容する。

ただし、仮想合成であっても使用する各構成フォント自体が出力用途に許諾されている必要がある。したがって、構成フォントが利用不可（`available == false`）である場合、ライセンス未確認（`license_unconfirmed == true`）である場合、または指定された出力用途（例: 埋め込み禁止の `OS/2.fsType` に対する `PdfEmbed`）に許諾されていない場合は、出力ディレクトリを作成せずにエラーとして拒否する。各構成フォントのライセンス要件は集約して `VirtualLicenseSummary` として記録する。

### 実体と仮想の判定（メタデータ・API・CLI）

出力メタデータ（`composition.json`）、ライブラリ戻り値（`ComposeResult`）、検査 API（`inspect_composite`）、および CLI（`ktav font inspect`）のすべてで、対象が実体（`materialized`）か仮想（`virtual`）かを明確に判定・識別できるようにする。

`composition.json` には `kind` フィールド（`"materialized"` または `"virtual"`）を追加し、`font_sha256` は仮想モードでは省略可能とする。判定関数 `inspect_composite` は、ディレクトリ、`composition.json`、`virtual-composite.toml`、または単一フォントファイルを受け取り、宣言された `kind` と実際のファイル構成（物理フォントファイルの有無と `virtual-composite.toml` の有無）を照合する。`kind` が欠落した旧形式の `composition.json` は、物理フォントファイルと `font_sha256` が揃っている場合に限り後方互換として `Materialized` と判定し、宣言と実ファイル構成が矛盾する場合は `inconsistent_composite_artifact` エラーを返す。

## 実装しないこと

- 仮想合成フォントから自動的に実体フォントを生成するフォールバック処理や、`ktav` 内での仮想合成フォント専用ラスタライズエンジンの実装。
- 物理改変を伴う実体合成モード（`--virtual` なし）における改変禁止ライセンスや混在ライセンスの許可。
- 構成フォントのファイル本体を仮想合成出力ディレクトリへ無断でコピー・同梱すること（必要な公開ライセンス文書のみ `notices/` に出力する）。

## 型とデータ構造

`src/compose.rs`、`src/compose_ttf.rs`（または共通の `compose` モジュール）、および `src/probe.rs` に次の型を追加・変更する。既存の `Export` は `ComposeResult` として再定義し、後方互換のため `pub type Export = ComposeResult;` のエイリアスを残す。

```rust
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositeKind {
    Materialized,
    Virtual,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComposeMode {
    #[default]
    Materialized,
    Virtual,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComposeResult {
    pub kind: CompositeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_config: Option<PathBuf>,
    pub composition: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<LicenseKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_license: Option<VirtualLicenseSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct VirtualLicenseSummary {
    pub source_licenses: Vec<SourceLicenseRequirement>,
    pub requires_attribution: bool,
    pub requires_notice: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SourceLicenseRequirement {
    pub font_id: String,
    pub license_kind: Option<LicenseKind>,
    pub notice_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VirtualCompositeConfig {
    pub version: u32,
    pub kind: CompositeKind, // 常に CompositeKind::Virtual
    pub family: String,
    pub sources: Vec<VirtualSourceRef>,
    pub fallback: Vec<String>, // フォント ID のフォールバック順
    pub recipe: Recipe,
    pub license_requirements: VirtualLicenseSummary,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VirtualSourceRef {
    pub id: String,
    pub sha256: String,
    pub face: u32,
    pub origin: Origin,
    pub family: String,
    pub style: String,
    pub license_kind: Option<LicenseKind>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CompositeInspection {
    pub kind: CompositeKind,
    pub source: PathBuf,
    pub font: Option<PathBuf>,
    pub virtual_config: Option<PathBuf>,
    pub composition: Option<PathBuf>,
}
```

`Library` には `compose_with_mode(&self, recipe: &Recipe, to: &Path, mode: ComposeMode) -> Result<ComposeResult>` および `compose_virtual(&self, recipe: &Recipe, to: &Path) -> Result<ComposeResult>` を追加し、既存の `compose(&self, recipe: &Recipe, to: &Path)` は `ComposeMode::Materialized` として `compose_with_mode` に委譲する。

## CLI の呼び出しとヘルプ

`ktav compose` に `--virtual` フラグを追加する。また、`ktav font inspect` は `--file` でディレクトリ、`composition.json`、または `virtual-composite.toml` を受け取った場合に `CompositeInspection`（`kind: "materialized"` または `"virtual"`）を判定・出力できるようにする。

```text
ktav compose <RECIPE> --to <DIR> [--virtual]
ktav font inspect [FONT_ID | --file <PATH>] [--face <FACE>]
```

```text
$ ktav compose --help
Generate a composite font and its required license documents

Usage: ktav compose [OPTIONS] --to <DIR> <RECIPE>

Arguments:
  <RECIPE>  Path to the composite recipe TOML file

Options:
      --to <DIR>   Destination directory for the generated output
      --virtual    Emit virtual composite configuration without generating a physical font file
  -h, --help       Print help
```

実行例を次に示す。

```text
$ ktav compose recipe.toml --to out/my-virtual --virtual
Generated virtual composite out/my-virtual/virtual-composite.toml

$ ktav font inspect --file out/my-virtual
composite_kind: virtual
virtual_config: out/my-virtual/virtual-composite.toml
composition: out/my-virtual/composition.json
```

## 不変条件

- I1: `ComposeMode::Materialized`（`--virtual` なし）は物理フォントファイル（`font.ttf` または `font.otf`）と `kind: "materialized"` を持つ `composition.json` を出力し、`ComposeMode::Virtual`（`--virtual` あり）は物理フォントファイルを一切出力せず `virtual-composite.toml` と `kind: "virtual"` を持つ `composition.json` のみを出力する。
- I2: 仮想モードは物理改変や再配布を禁じる制限（改変禁止 `ND`、macOS 同梱フォント、RFN 制約、異なるライセンス混在）を理由に構成フォントを拒否しないが、構成フォントが利用不可または出力用途に許諾されていない場合は出力先ディレクトリを作成せずに拒否する。
- I3: 仮想モードで出力される `virtual-composite.toml` と `composition.json` は、レシピの全文字種割り当て・調整値（`size`、`baseline`、`vertical_scale`、`horizontal_scale`、`scale_from_center`）、フォールバック順、および全構成フォントの識別子（`id`、`sha256`、`face`）とライセンス要件を欠落なく決定論的に保持する。
- I4: `inspect_composite` および `ktav font inspect` は、正当な実体合成出力を `CompositeKind::Materialized`、正当な仮想合成出力を `CompositeKind::Virtual` と一意に判定し、`kind` 宣言と実ファイルの有無が矛盾する出力に対しては `inconsistent_composite_artifact` エラーを返す。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 実体モードで `OFL-1.1` のみを含むレシピを合成 | 物理フォントファイルと `kind: "materialized"` の `composition.json` を出力 | I1, I4 |
| 仮想モードで改変禁止（`ND`）または macOS 同梱フォントを含むレシピを合成 | 物理フォントを出力せず、`virtual-composite.toml` と `kind: "virtual"` の `composition.json` を出力 | I1, I2, I3 |
| 仮想モードで利用不可または用途不許諾フォントを含むレシピを合成 | エラーで拒否し、出力ディレクトリを作成しない | I2 |
| 仮想モードで `special` 複数件と調整値・フォールバック順を指定して合成 | 全調整値・フォールバック順・構成フォント参照が `virtual-composite.toml` に一致して記録される | I3 |
| `kind: "virtual"` の `composition.json` と `font.ttf` が混在するディレクトリを検査 | `inconsistent_composite_artifact` エラーを返す | I4 |
| `kind` フィールドなしの旧形式 `composition.json` と `font.ttf` を検査 | 後方互換として `CompositeKind::Materialized` と判定する | I4 |

## 受けいれ条件

- A1: `ktav compose RECIPE --to DIR --virtual` を実行すると、出力先に物理フォントファイルが存在せず、`virtual-composite.toml` と `composition.json` に全構成フォント参照、文字種割り当て、フォールバック順、調整値、およびライセンス要件が出力される。
- A2: 改変禁止ライセンスや macOS 同梱フォントを含むレシピが、実体モードでは拒否され、仮想モードでは構成フォントの出力用途許諾を検証した上で成功する。
- A3: `ComposeResult`、`composition.json`、`inspect_composite`、および `ktav font inspect`（`--json` 含む）で、実体合成フォント（`materialized`）と仮想合成フォント（`virtual`）を一貫して識別できる。

## テスト設計

- `adr0080_i1_materialized_and_virtual_output_artifacts`: 実体モードと仮想モードの双方で同一または対応するレシピを実行し、実体モードでは物理フォントと `kind: "materialized"`、仮想モードでは物理フォントなし・`virtual-composite.toml` あり・`kind: "virtual"` となることを検証する。
- `adr0080_i2_virtual_allows_non_modifiable_licensed_sources_and_rejects_unavailable`: 改変禁止ライセンス（`ND`）およびシステムフォント相当の許諾条件を持つ構成フォントが実体モードで拒否され仮想モードで許可されること、ならびに利用不可フォントを含む場合にディレクトリが作成されないことを検証する。
- `adr0080_i3_virtual_config_preserves_allocations_adjustments_and_fallbacks`: `special` エントリ、各文字種の `size` / `baseline` / `vertical_scale` / `horizontal_scale` / `scale_from_center`、およびフォールバック順を指定して仮想合成を実行し、`virtual-composite.toml` を再パースした値が入力レシピおよび構成フォントの `id` / `sha256` / `face` と一致することを検証する。
- `adr0080_i4_inspect_distinguishes_materialized_virtual_and_inconsistent`: `inspect_composite` が実体出力を `Materialized`、仮想出力（ディレクトリおよび `virtual-composite.toml` 単体）を `Virtual`、旧形式を `Materialized`、宣言と実ファイルが矛盾するディレクトリを `inconsistent_composite_artifact` エラーとして判定することを検証する。
- `adr0080_a1_a2_a3_cli_virtual_compose_and_inspect_end_to_end`: CLI の `ktav compose --virtual --json` と `ktav font inspect --file ... --json` を結合実行し、出力ファイル構成と JSON 出力の `kind` 判定を検証する。

## トレードオフ

仮想合成フォントは構成フォントのバイナリを同梱しないため、出力ディレクトリ単体での自己完結性（ポータビリティ）は実体合成フォントより低い。しかし、組版環境（Aleph 等）に構成フォントが導入済みまたは管理されている前提では、ライセンス上の改変禁止や RFN 制約を侵害せずに合成フォントの組版表現を再現できる利点が上回る。

`Export` を `ComposeResult` へ拡張する際、`font` フィールドを `Option<PathBuf>` に変更するため、既存テストや呼び出し元の更新が必要になる。ただし、単一の戻り値型で実体と仮想の両方を表現することで、API 利用者が戻り値の種別を型安全に扱える。

## 参考文献

- [ADR 0011](0011-compose-font-files.md)
- [ADR 0077](0077-advanced-composition-and-batch-font-editing.md)
- [ADR 0079](0079-rational-attribute-based-license-assessment.md)
