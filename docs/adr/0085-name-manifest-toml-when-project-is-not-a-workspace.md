# ADR 0085: プロジェクトが Golem のワークスペースでないときに manifest.toml と次の手を示す

Status: accepted

## 文脈

`ktav license permission add`、`list`、`revoke` と `ktav license check --project` は、`--project` に Golem のワークスペースのフォルダを受け取る。
ワークスペースは、`manifest.toml` を持つフォルダである。
個別許可の保存先は、そのフォルダ直下の `.ktav/font-permissions.json` と決まっている（[ADR 0022](https://github.com/tett23/ktav/blob/main/docs/adr/0022-distinguish-license-confirmation-from-output-restrictions.md)）。

Golem suite のバイナリを `~/.local/bin` で確かめたとき、`manifest.toml` のないフォルダで `ktav license permission list --project .` を実行すると、`error: No such file or directory (os error 2)` だけが出た。
この文面は、どのファイルが無いのかも、利用者が次に何をすればよいかも示さない。
`--project` の行もヘルプに説明がなく、`manifest.toml` が要ることはヘルプからも分からない。

この ADR は、`--project` がワークスペースでないときの誤りに、無いものの名前とパス、次の手を入れることを決める。

## 調査した事項

確かめた環境は、`~/.local/bin/ktav`（`ktav 1.0.0-rc9`、`d88738c` のビルド）、コードは `origin/main`（`d88738c`）である。
各コマンドは、作業用の空のフォルダ `ktav-empty` で実行した。

### 誤りの文面

`manifest.toml` のないフォルダでは、`list`、`revoke`、`add`、`license check --project` のどれも同じ文面で終了状態 1 になる。

```console
$ ktav license permission list --project .; echo "exit=$?"
error: No such file or directory (os error 2)
exit=1
$ ktav --json license permission list --project .; echo "exit=$?"
{"code":"not_found","message":"No such file or directory (os error 2)"}
exit=1
$ ktav license permission revoke --project . --id x; echo "exit=$?"
error: No such file or directory (os error 2)
exit=1
$ ktav license permission add --project . --font-path f.otf --face 0 --sha256 000…0 --purpose pdf-subset --basis b; echo "exit=$?"
error: No such file or directory (os error 2)
exit=1
$ ktav license check --format pdf --font-use embedded --project . --font-path f.otf --face 0 --sha256 000…0; echo "exit=$?"
error: No such file or directory (os error 2)
exit=1
```

（`--sha256` の `000…0` は、`0` を 64 個並べた値である。）

`--project` の先が無いときとファイルのときも、誤りは OS の文面だけになる。
`--project` の先が無いとき（`--project ./nope`）は、同じ `No such file or directory (os error 2)` になる。
`--project` にファイルを渡すと、`error: Not a directory (os error 20)` になる。
`--json` では、前者は `{"code":"not_found","message":"No such file or directory (os error 2)"}`、後者は `{"code":"io_error","message":"Not a directory (os error 20)"}` である。

一方、空の `manifest.toml` を置いたフォルダでは、`list` は `No project font permissions.` を出して終了状態 0 になる。
`manifest.toml` という名前のフォルダを置いたフォルダでは、`error: Expected a regular file inside the workspace.` になる。

### ヘルプ

`ktav license permission list --help` は、`--project` に説明を出さない。

```text
Usage: ktav license permission list [OPTIONS] --project <PROJECT>

Options:
      --project <PROJECT>  
      --state-dir <DIR>    Use this directory for the state, cache, and local font index
```

`add` のヘルプも同じく、`--project <PROJECT>` の行が空である。
コードでは、`PermissionCommand` の `project: PathBuf`（`src/bin/ktav.rs:514`、`531`、`536`）と `LicenseCommand::Check` の `project: Option<PathBuf>`（`src/bin/ktav.rs:496`）に doc コメントがない。

### 原因のコード

四つのコマンドは、どれも `permissions::project_root`（`src/permissions.rs:227-231`）でワークスペースを確かめる。
`list` と `revoke` は `src/permissions.rs:156` と `162` から、`add` は `Library::add_project_permission`（`src/library.rs:815`）から、`license check --project` は `Library::check_project_license`（`src/library.rs:792`）から呼ぶ。

```rust
pub(crate) fn project_root(project: &Path) -> Result<PathBuf> {
    let root = project.canonicalize()?;
    project_file(&root, Path::new("manifest.toml"))?;
    Ok(root)
}
```

`project.canonicalize()` は、`--project` の先が無いと `NotFound` を返す。
`project_file` は、`cfg(unix)` の版（`src/permissions.rs:381-383`）も `cfg(not(unix))` の版（`src/permissions.rs:582-584`）も `root.join(relative).canonicalize()?` を呼ぶので、`manifest.toml` が無いと同じく `NotFound` を返す。
どちらの `io::Error` も `?` で `From<io::Error> for Error`（`src/model.rs:37-46`）を通り、コード `not_found` と `error.to_string()` の文面だけを持つ `Error` になる。
パスは `Error` の `path` に入らない。
`main`（`src/bin/ktav.rs:691-703`）は、この `Error` を `error: {message}` か JSON で標準エラー出力に出し、終了状態 1 で終える。

### 関係する ADR と利用者

ktav の誤りの出し方は [ADR 0003](https://github.com/tett23/ktav/blob/main/docs/adr/0003-cli-commands.md) が決めている。
操作の誤りは標準エラー出力に出し、`--json` では `code` と `message` を持つ JSON にし、操作を完了できないときの終了状態は 1 とする。
誤りの文面の書き方そのものを決めた ADR は見つからなかった（`git grep -i -E 'エラーの文面|誤りの文面|error message|メッセージ' origin/main -- docs/adr`）。
ただし、[ADR 0071](https://github.com/tett23/ktav/blob/main/docs/adr/0071-avoid-catalog-load-for-file-paths-in-font-cli.md) は、誤った呼び出しに対して固有のコード `file_target_requires_flag` と、`--file` を使う次の手を示す文面を返すと決めている。

ktav の `license permission` を呼ぶ Aleph（`src-tauri/src/font_output.rs`、`814ba6e`）で `rg -n '"code"|not_found'` を引くと、ktav の誤りの `code` で分岐する箇所は見つからなかった。
見つかった `font_output.rs:710` の `code` は、Golem の診断のものである。

## 実装すること

### project_root の誤りを分ける

`project_root` は、`--project` の確かめを次の順に行い、それぞれ固有のコードとパスを持つ誤りを返す。
誤りの `path` には、下の表のパスを入れる。
終了状態は、[ADR 0003](0003-cli-commands.md) のとおり 1 のままとする。

| 状況 | `code` | `path` | `message` |
| --- | --- | --- | --- |
| `--project` の先が無い | `project_not_found` | `--project` に渡したパス | `No project folder at <path>. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.` |
| `--project` の先がフォルダでない | `project_not_found` | `--project` に渡したパス | `<path> is not a folder. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.` |
| フォルダに `manifest.toml` が無い | `project_manifest_not_found` | 正規化したフォルダに `manifest.toml` を足したパス | `No manifest.toml in <root>. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.` |

`<path>` は `--project` に渡したままのパスを、`<root>` は正規化した絶対パスを、`Path::display` で書く。
`--project .` のように相対で渡されても、`manifest.toml` を探したフォルダが分かるようにするためである。

`NotFound` と、フォルダでないことを示す誤り以外の `io::Error`（権限が無いなど）は、今と同じく `From<io::Error>` で返す。
`manifest.toml` がフォルダやワークスペースの外へのリンクのときの `invalid_project_path` も変えない。

### --project のヘルプを書く

`PermissionCommand` の `Add`、`List`、`Revoke` の `project` と、`LicenseCommand::Check` の `project` に、doc コメント `Folder of the Golem workspace, the one that contains manifest.toml.` を付ける。
この文面は、`--help` と `ktav help ... --ai` の JSON（[ADR 0083](https://github.com/tett23/ktav/blob/main/docs/adr/0083-cli-help-human-and-ai-json.md)）の両方に出る。

### 仕様を直す

`docs/specifications.md` の「プロジェクトの個別許可」の節に、`--project` は `manifest.toml` のあるフォルダであること、そうでないときの `project_not_found` と `project_manifest_not_found` の誤りを、この ADR へのリンクつきで書く。

## 実装しないこと

- `--project` の既定値を現在のフォルダにすることや、親のフォルダへ遡って `manifest.toml` を探すこと。どのワークスペースに許可を書くかは利用者が決めることで、[ADR 0022](0022-distinguish-license-confirmation-from-output-restrictions.md) のとおり明示させる。
- `manifest.toml` の中身を読んで確かめること。今と同じく、通常のファイルとして在ることだけを確かめる。
- `--font-path` や `--document` のファイルが無いときなど、`project_root` の後の `io::Error` の文面。この ADR は `--project` の確かめだけを扱う。
- `From<io::Error> for Error` に一般にパスを付けること。`io::Error` はパスを持たないので、呼び出し側ごとに直す必要がある。

## CLI の呼び出しとヘルプ

呼び出しの構文、オプション、終了状態は変えない。
`ktav license permission list --help` は次のようになる（`add`、`revoke`、`license check` の `--project` の行も同じ文面になる）。

```text
Show the permissions recorded in this workspace

Usage: ktav license permission list [OPTIONS] --project <PROJECT>

Options:
      --project <PROJECT>  Folder of the Golem workspace, the one that contains manifest.toml
      --state-dir <DIR>    Use this directory for the state, cache, and local font index
      --catalog-dir <DIR>  Use this directory for the active catalog and its indexes
      --json               Write operation results or errors as JSON
  -h, --help               Print help
```

`manifest.toml` のないフォルダでの実行例は次のとおりである（`/work/book` は正規化したフォルダの例）。

```console
$ cd /work/book
$ ktav license permission list --project .
error: No manifest.toml in /work/book. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.
$ ktav --json license permission list --project .
{"code":"project_manifest_not_found","message":"No manifest.toml in /work/book. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.","path":"/work/book/manifest.toml"}
$ ktav license permission list --project ./nope
error: No project folder at ./nope. Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.
```

## 不変条件

- I1: `--project` に渡したフォルダに `manifest.toml` が無いとき、`add`、`list`、`revoke`、`license check --project` は、コード `project_manifest_not_found`、文面に `manifest.toml` と正規化したフォルダのパスを含む誤りで、終了状態 1 になる。
- I2: `--project` の先が無いかフォルダでないとき、四つのコマンドは、コード `project_not_found`、文面に渡したパスと `manifest.toml` を含む誤りで、終了状態 1 になる。
- I3: I1 と I2 の誤りの文面は、次の手を示す一文 `Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.` で終わる。
- I4: `--json` のとき、I1 と I2 の誤りの JSON は `path` を持ち、I1 では `<root>/manifest.toml`、I2 では渡したパスである。
- I5: `--project` のフォルダに `manifest.toml` という名前の項目が在るとき、四つのコマンドは `project_not_found` も `project_manifest_not_found` も返さない。その項目が通常のファイルでないときの誤りは、今のとおりコード `invalid_project_path`、文面 `Expected a regular file inside the workspace.` である。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空のフォルダで `list --project .` | `project_manifest_not_found`、文面にフォルダの絶対パスと `manifest.toml`、終了状態 1 | I1, I3 |
| 空のフォルダで `revoke`、`add`、`license check --project .` | `list` と同じコードと文面、終了状態 1 | I1, I3 |
| 空のフォルダで `--json list --project .` | `{"code":"project_manifest_not_found",…,"path":"<root>/manifest.toml"}` | I1, I4 |
| `list --project ./nope`（無いパス） | `project_not_found`、文面に `./nope` と `manifest.toml`、終了状態 1 | I2, I3 |
| `list --project afile`（ファイル） | `project_not_found`、文面に `afile is not a folder`、終了状態 1 | I2, I3 |
| `--json list --project ./nope` | `"path":"./nope"` を持つ JSON | I2, I4 |
| 空の `manifest.toml` だけのフォルダで `list --project .` | `No project font permissions.`、終了状態 0 | I5 |
| `manifest.toml` という名前のフォルダがあるフォルダで `list --project .` | `invalid_project_path`、`Expected a regular file inside the workspace.`、終了状態 1（今と同じ） | I5 |

## 受けいれ条件

- A1: `cargo test` の既存のテストが変更なしで通る。
- A2: 実装したバイナリで、「調査した事項」の `list`、`revoke`、`add`、`license check --project` を空のフォルダで実行し、すべて `manifest.toml` とフォルダの絶対パスを含む文面になる。
- A3: `ktav license permission list --help` と `ktav help license permission list --ai` の `--project` に、`manifest.toml` を含む説明が出る。

## テスト設計

テストは `tests/cli.rs` に足し、既存の `run` と `json` の補助関数で、テストごとに作る一時フォルダを `--project` に渡す。

- `adr0085_i1_i3_missing_manifest_names_manifest_and_next_step`: 空のフォルダで `list`、`revoke`、`add`、`license check --project` を実行し、どれも終了状態 1 で、標準エラー出力が `No manifest.toml in <正規化したフォルダ>` を含み、I3 の一文で終わることを確かめる。
- `adr0085_i1_i4_missing_manifest_json_has_code_and_path`: `--json list` の JSON の `code` が `project_manifest_not_found`、`path` が `<正規化したフォルダ>/manifest.toml` であることを確かめる。
- `adr0085_i2_i3_i4_missing_or_file_project_is_project_not_found`: 無いパスとファイルを `--project` に渡し、`code` が `project_not_found`、`path` が渡したパス、文面が渡したパスを含み I3 の一文で終わることを確かめる。
- `adr0085_i5_existing_workspace_is_unchanged`: 空の `manifest.toml` のフォルダで `list` が `No project font permissions.` と終了状態 0 になり、`manifest.toml` がフォルダのときは `--json` の `code` が `invalid_project_path` のままであることを確かめる。
- `adr0085_a3_project_help_names_manifest`: `list --help` と `help license permission list --ai` の出力に、`--project` の説明として `manifest.toml` が含まれることを確かめる。
- A2 は、実装したバイナリを `~/.local/bin` に置き、「調査した事項」のコマンドを手で実行して確かめる。

## トレードオフ

`--json` の誤りのコードは、`manifest.toml` が無いときに `not_found` から `project_manifest_not_found` に、`--project` がフォルダでないときに `io_error` から `project_not_found` に変わる。
`not_found` や `io_error` で分岐している呼び出し側は、この変更で分岐を外れる。
Aleph の `font_output.rs` には ktav のコードで分岐する箇所が見つからなかったので、この変更を受けいれる。
固有のコードにすれば、呼び出し側は OS の誤りの文面を解析せずに、ワークスペースの指定の誤りを見分けられる。

文面に次の手を入れると、誤りの行は長くなる。
しかし、この誤りを見る利用者は、`--project` に何を渡すべきかを知らないことが多い。
ヘルプの説明だけでは誤りを見た利用者に届かないので、文面とヘルプの両方に書く。

## 参考文献

- [ADR 0003](https://github.com/tett23/ktav/blob/main/docs/adr/0003-cli-commands.md)、[ADR 0022](https://github.com/tett23/ktav/blob/main/docs/adr/0022-distinguish-license-confirmation-from-output-restrictions.md)、[ADR 0071](https://github.com/tett23/ktav/blob/main/docs/adr/0071-avoid-catalog-load-for-file-paths-in-font-cli.md)、[ADR 0083](https://github.com/tett23/ktav/blob/main/docs/adr/0083-cli-help-human-and-ai-json.md)
- `src/permissions.rs`、`src/model.rs`、`src/library.rs`、`src/bin/ktav.rs`、`tests/cli.rs`
