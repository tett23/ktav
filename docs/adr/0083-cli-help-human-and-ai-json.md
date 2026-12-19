# ADR 0083: `ktav help` コマンドによる人間向けと AI 向けの構造化 JSON ヘルプ出力および引数なし起動時の案内

Status: accepted-pending

## 文脈

現状の `ktav` CLI（[src/bin/ktav.rs](../../src/bin/ktav.rs)）は `clap` の自動生成 `help` サブコマンドのみに依存しており、出力は人間向けのプレーンテキストに限られる。
そのため、AI エージェントや自動化スクリプトが最大 3 階層のネストしたサブコマンド（例: `ktav local register` や `ktav font batch inspect`）の引数やオプションを取得するには、非構造化テキストをパースする脆弱な処理が必要になる。

さらに、引数なしで `ktav` を起動すると必須サブコマンド不足のエラーとなり、終了コード `2` で失敗する。
そこで本 ADR では、`ktav help [<SUBCOMMAND>...] [--human | --ai]` を独立した明示コマンドとして実装し、あわせて引数なし起動時に人間向けヘルプと末尾の `AI Help:` 案内を終了コード `0` で出力する仕様を定める。

## 調査した事項

`.worktrees/proposal-adrs` のコードベースを調査し、以下の事実を確認した。

- [src/bin/ktav.rs](../../src/bin/ktav.rs#L27-L38) の `Cli` 構造体は `#[derive(Parser)]` で定義され、グローバルオプション `state_dir` と `json`、および必須フィールド `#[command(subcommand)] command: Command` を持つ。`command` が `Option<Command>` ではないため、引数なし起動時は `clap` がエラー終了する。
- [src/bin/ktav.rs](../../src/bin/ktav.rs#L40-L125) の `Command` 列挙型には `Search`、`Show`、`Copy`、`Import`、`Fetch`、`Cache(CacheCommand)`、`Local(LocalCommand)`、`Catalog(CatalogCommand)`、`License(LicenseCommand)`、`Compose`、`Font(FontCommand)` の 11 バリアントがあり、`Help` バリアントは存在しない。`FontCommand` 配下にはさらに `FontBatchCommand`（[src/bin/ktav.rs](../../src/bin/ktav.rs#L210-L225)、`Inspect` と `Apply` を持つ）があり、最大 3 階層のサブコマンド木を構成している。
- [src/bin/ktav.rs](../../src/bin/ktav.rs#L598-L599) の `main` 関数は `Cli::parse()` で引数を解釈しており、状態ディレクトリ `state_dir` の解決や各種コマンド処理の前に `help` を独立実行する分岐を持たない。
- [Cargo.toml](../../Cargo.toml#L9-L11) の `[dependencies]` には `clap = { version = "4.6", features = ["derive"] }`、`serde = { version = "1", features = ["derive"] }`、および `serde_json = "1"` が既に含まれている。
- [tests/cli.rs](../../tests/cli.rs#L82-L113) の `adr0003_i5_a4_help_reports_the_same_content_from_both_forms` は、`help` と `--help`、`help copy` と `copy --help`、`help local register` と `local register --help` の出力が一致すること、および `help unknown` と `help local unknown` が終了コード `2` で標準出力空になることを検証している。また、`tests/` 配下に引数なし起動（`&[]`）の失敗を前提とする既存テストは存在しない。

## 実装すること

### 1. 独立した明示的 `help` サブコマンドの追加

`Cli` に `#[command(disable_help_subcommand = true)]` を付与して `clap` 自動生成の `help` を無効化し、`Command` 列挙型に `Help(HelpArgs)` バリアントを追加する。
`HelpArgs` は任意の深さのサブコマンドパスを受け取る `subcommands: Vec<String>` と、互いに排他な `--human` と `--ai` のフラグ（`conflicts_with` 指定）を持つ。

`--human` と `--ai` のどちらも指定しない場合は、`--human` が指定されたものとして扱う。
また、`ktav help` の実行では `state_dir` の参照やフォントインデックスの読み込みを行わない。

### 2. 引数なし起動時の人間向けヘルプと `AI Help:` 案内

`Cli.command` を `Option<Command>` に変更し、引数なし（`None`）で起動した場合はルートコマンドの人間向けヘルプを標準出力へ出して終了コード `0` で終了する。
ルート `help`（引数なし、`ktav help`、`ktav help --human`）およびサブコマンドを持つ親コマンド（`cache`、`local`、`catalog`、`license`、`font`、`font batch`）の人間向けヘルプ出力には、各サブコマンド名と概要からなるサブコマンド一覧を含める。
ルートのサブコマンド一覧には `help` 自身も含める（`Command::Help` に `hide` を付けないことで `clap` の `Commands:` 節へ自動掲載される）。

ルートの人間向けヘルプ（`after_help` 等）の末尾には `AI Help:` 節を設け、`ktav help [<SUBCOMMAND>...] --ai` による機械可読ヘルプを案内する。
これにより、`ktav`（引数なし）、`ktav help`、`ktav --help`、`ktav -h` のすべてで統一された案内が出力され、既存の `adr0003_i5_a4_help_reports_the_same_content_from_both_forms` が検証する `help` と `--help` の一致も維持される。

### 3. サブコマンドパスの解決と `--ai` JSON 出力

`Cli::command()` から `clap::Command` のメタデータ木を取得し、`subcommands` の各要素を先頭から順に `find_subcommand` で辿る。
パスの途中に存在しないサブコマンド名が含まれる場合は、標準出力を空のまま標準エラー出力へエラーメッセージを出力し、終了コード `2` で終了する。

`--ai` 時は、解決した対象 `clap::Command` のメタデータとサブコマンドパス別の使用例から `HelpAiDocument` を構築し、`serde_json` で単一の JSON オブジェクトとして標準出力へ出力して終了コード `0` で終了する。
JSON には `schema_version`（`"1"`）、`command`、`path`、`about`、`usage`、`args`、`options`、`subcommands`、`examples` の各フィールドを含める。
対象コマンドがサブコマンドを持つ親コマンドである場合、`subcommands` 配列には配下の全サブコマンド（`name` と `about`）を含め、特にルート（`ktav help --ai`）では `help` 自身を含む全 12 トップレベルコマンドを含める。

## 実装しないこと

- `help` 以外の通常サブコマンドへの `--ai` 出力オプションの追加（既存のグローバル `--json` フラグは変更しない）。
- `ktav <SUBCOMMAND> --help` の出力形式の JSON 化（既存の `--help` と `-h` は引き続き人間向けヘルプを返す）。
- 外部配布用の独立した JSON Schema ファイルの生成。

## 型とデータ構造

[src/bin/ktav.rs](../../src/bin/ktav.rs)（または新設するヘルプ出力モジュール）に追加および変更する引数型と JSON 出力型を以下に示す。

```rust
#[derive(Parser)]
#[command(
    name = "ktav",
    version,
    about = "Find and manage project fonts",
    disable_help_subcommand = true,
    after_help = "AI Help:\n  ktav help [<SUBCOMMAND>...] --ai    Output structured JSON help for AI agents"
)]
struct Cli {
    #[arg(long, global = true, value_name = "DIR")]
    state_dir: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Args)]
struct HelpArgs {
    /// Target subcommand path (e.g. `local register` or `font batch inspect`)
    #[arg(value_name = "SUBCOMMAND")]
    subcommands: Vec<String>,

    /// Output human-readable help text (default)
    #[arg(long, conflicts_with = "ai")]
    human: bool,

    /// Output machine-readable JSON for AI agents
    #[arg(long, conflicts_with = "human")]
    ai: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct HelpAiDocument {
    schema_version: &'static str,
    command: String,
    path: Vec<String>,
    about: Option<String>,
    usage: String,
    args: Vec<HelpAiArg>,
    options: Vec<HelpAiOption>,
    subcommands: Vec<HelpAiSubcommand>,
    examples: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct HelpAiArg {
    name: String,
    value_name: Option<String>,
    required: bool,
    multiple: bool,
    help: Option<String>,
    possible_values: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct HelpAiOption {
    long: Option<String>,
    short: Option<String>,
    value_name: Option<String>,
    required: bool,
    takes_value: bool,
    help: Option<String>,
    possible_values: Vec<String>,
    env: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct HelpAiSubcommand {
    name: String,
    about: Option<String>,
}
```

## CLI の呼び出しとヘルプ

呼び出し構文は `ktav help [<SUBCOMMAND>...] [--human | --ai]` とする。
主な実行例は以下のとおりである。

- `ktav`（引数なし: ルートの人間向けヘルプと `AI Help:` 案内）
- `ktav help` / `ktav help --human`（ルートの人間向けヘルプ）
- `ktav help --ai`（ルートの構造化 JSON ヘルプ）
- `ktav help local register --ai`（2 階層サブコマンドの構造化 JSON ヘルプ）
- `ktav help font batch inspect --ai`（3 階層サブコマンドの構造化 JSON ヘルプ）

引数なし起動時、`ktav help`、および `ktav help --human` で出力されるサブコマンド一覧を含む人間向けルートヘルプの出力イメージを以下に示す。

```text
Find and manage project fonts

Usage: ktav [OPTIONS] [COMMAND]

Commands:
  search   Search catalog, registered, imported and system fonts.
  show     Show details and license documents for a font.
  copy     Copy a font and its license documents into a project or shared library.
  import   Store a local font and its documents in the private ktav library.
  fetch    Extract a verified catalog font and its documents into the cache.
  cache    Manage files extracted from the catalog.
  local    Manage fonts at their existing local paths.
  catalog  Build and select font catalog snapshots.
  license  Report font license requirements for a deliverable.
  compose  Generate a composite font and its required license documents
  font     Inspect, validate, shape, or render a font file.
  help     Show human-readable or AI-structured help for ktav commands

Options:
      --state-dir <DIR>  Use this directory for the catalog and font index.
      --json             Write operation results or errors as JSON.
  -h, --help             Print help
  -V, --version          Print version

AI Help:
  ktav help [<SUBCOMMAND>...] --ai    Output structured JSON help for AI agents
```

`ktav help --help` の出力イメージを以下に示す。

```text
Show human-readable or AI-structured help for ktav commands

Usage: ktav help [OPTIONS] [SUBCOMMAND]...

Arguments:
  [SUBCOMMAND]...  Target subcommand path (e.g. `local register` or `font batch inspect`)

Options:
      --human      Output human-readable help text (default)
      --ai         Output machine-readable JSON for AI agents
  -h, --help       Print help
```

`ktav help local register --ai` の標準出力 JSON イメージを以下に示す。

```json
{
  "schema_version": "1",
  "command": "register",
  "path": ["ktav", "local", "register"],
  "about": "Register and scan a font file or directory.",
  "usage": "ktav local register [OPTIONS] <PATH>",
  "args": [
    {
      "name": "path",
      "value_name": "PATH",
      "required": true,
      "multiple": false,
      "help": null,
      "possible_values": []
    }
  ],
  "options": [],
  "subcommands": [],
  "examples": [
    "ktav local register path/to/font.ttf"
  ]
}
```

## 不変条件

- `I1`: `ktav help` は `--human` と `--ai` の同時指定を排他エラー（標準出力は空、標準エラー出力へエラー、終了コード `2`）として拒否し、どちらも指定しない場合は `--human` 指定時と同一の人間向けヘルプを標準出力へ出力して終了コード `0` で終了する。
- `I2`: `ktav help [<SUBCOMMAND>...] --ai` は、存在する任意の深さのサブコマンドパスに対して、`schema_version`、`command`、`path`、`about`、`usage`、`args`、`options`、`subcommands`、`examples` を含む単一の有効な JSON オブジェクトのみを標準出力へ出力して終了コード `0` で終了する。
  対象コマンドがサブコマンドを持つ親コマンドである場合、`subcommands` 配列には配下の全サブコマンド（各サブコマンドの `name` と `about`、ルートでは `help` 自身を含む全 12 コマンド）を含める。
- `I3`: `ktav help <SUBCOMMAND>...` に存在しないサブコマンド名が含まれる場合、`--human` と `--ai` のいずれを指定しても標準出力を空とし、標準エラー出力へエラーを出して終了コード `2` で終了する。
- `I4`: ルート `help`（引数なしの `ktav`、`ktav help`、`ktav help --human`）およびサブコマンドを持つ親コマンドの人間向けヘルプ出力は、各サブコマンド名と概要からなるサブコマンド一覧（ルートでは `help` 自身を含む）とルートの末尾 `AI Help:` 案内を標準出力へ出力し、終了コード `0` で終了する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `ktav`（引数なし） | サブコマンド一覧と末尾の `AI Help:` 節を含むルートの人間向けヘルプを標準出力へ出し、終了コード `0` | `I4` |
| `ktav help`（フラグなし） | `ktav help --human` と同一の人間向けヘルプを標準出力へ出し、終了コード `0` | `I1` |
| `ktav help --human --ai` | 排他エラーとなり、標準出力は空、標準エラー出力へエラー、終了コード `2` | `I1` |
| `ktav help --ai` | `path: ["ktav"]` かつ `subcommands` に `help` 自身を含む全 12 トップレベルコマンドを含む有効な JSON を出力し、終了コード `0` | `I2` |
| `ktav help local --ai` | `path: ["ktav", "local"]` かつ `subcommands` に `local` 配下の全サブコマンドを含む有効な JSON を出力し、終了コード `0` | `I2` |
| `ktav help font batch inspect --ai` | `path: ["ktav", "font", "batch", "inspect"]` の有効な JSON を出力し、終了コード `0` | `I2` |
| `ktav help unknown --ai` | 標準出力は空、標準エラー出力へエラーを出力し、終了コード `2` | `I3` |
| `ktav help local unknown --ai` | 2 段目が不明なため標準出力は空、標準エラー出力へエラーを出力し、終了コード `2` | `I3` |

## 受けいれ条件

- `A1`: `cargo test --test cli` で、`ktav` 引数なし起動の `AI Help:` 案内、`ktav help` の `--human` 既定動作、`--human --ai` 排他、`--ai` 構造化 JSON 出力、ネストしたサブコマンド解決、不明サブコマンド時の終了コード `2` を検証する結合テストがすべてパスする。
- `A2`: `ktav help` が `state_dir` 不在時にもディレクトリを作成せず成功すること、および既存の `adr0003_i5_a4_help_reports_the_same_content_from_both_forms` を含む全 CLI テストがパスすることが検証される。

## テスト設計

- `adr0083_i1_help_defaults_to_human_and_rejects_conflicting_flags`: `ktav help` が `ktav help --human` と同じ出力を返すこと、および `ktav help --human --ai` が標準出力空、標準エラー出力非空、終了コード `2` の排他エラーになることを検証する。
- `adr0083_i2_help_ai_outputs_valid_json_for_root_and_nested_subcommands`: `ktav help --ai`、`ktav help local register --ai`、`ktav help font batch inspect --ai` の出力を JSON パースし、`schema_version == "1"`、`path`、`args`、`options`、`subcommands`、`examples` が含まれることを検証する。
- `adr0083_i3_help_unknown_subcommand_fails_with_nonzero_exit`: `ktav help unknown --ai` および `ktav help local unknown --ai` が標準出力空、標準エラー出力非空、終了コード `2` になることを検証する。
- `adr0083_i4_no_args_prints_human_help_with_ai_guidance`: 引数なしの `ktav` 起動が終了コード `0` で人間向けヘルプを返し、`AI Help:` 節と `ktav help [<SUBCOMMAND>...] --ai` の案内を含み、`state_dir` を作成しないことを検証する。

## トレードオフ

`clap` の組み込み `help` を使い続ける方式は実装が不要な反面、`--ai` フラグを受け取ってサブコマンドごとの構造化 JSON を返すことができない。
`disable_help_subcommand = true` で明示的な `Command::Help(HelpArgs)` へ置き換える方式は、通常のサブコマンドと同様に引数検証と排他制御を `clap` に委ねられる。

また、`examples` を `clap` の属性から完全自動生成する案は表現力が不足するため、サブコマンドパスに対応する静的テーブルから使用例を引く方式を採る。
新しいサブコマンドを追加した際に使用例テーブルの追従が必要になるが、テストで不整合を検出できる。

## 参考文献

- [voxid ADR 0055](https://github.com/tett23/voxid/blob/main/docs/adr/0055-cli-help-human-and-ai-json.md): `voxid help` コマンドによる人間向けと AI 向けの構造化 JSON ヘルプ出力
