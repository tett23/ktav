# ADR 0015: 配布元の一覧からローカルカタログを生成する

Status: accepted-pending

## 文脈

Aleph は、ktav が集めたフォントの情報を使って、利用者がフォントを探して取得できるようにする。
今の `catalog build` では、メンテナーがフォントのファイル名を一つずつ取り込み定義に記録する。
この ADR は、配布元の一覧からフォントを自動で見つけ、対応する文書を含むカタログを手元に生成する操作を決める。

## 調査した事項

SIL Global が管理する [フォントコレクション](https://github.com/silnrsi/fonts) の `families.json` には、SIL Global と第三者のフォントが記録されている。
コミット `5a8982dae37a300eef2670b0023e810b0810d317` の `families.json` は 431 件で、SHA-256 のキーは無い。
Andika のエントリーは、`version: 7.000`、`license: OFL`、`packageurl: https://software.sil.org/downloads/r/andika/Andika-7.000.zip`、`ziproot: Andika-7.000` と、フォントの収録パス（`zippath`）を持つ。
これは、`https://raw.githubusercontent.com/silnrsi/fonts/5a8982dae37a300eef2670b0023e810b0810d317/families.json` を 2026-12-08 に取得して確かめた。
ライセンスの識別子だけでは本文と著作権表示を得られないため、該当版の配布 ZIP も読む。

main の `c95fe3e` の `Catalog` には、`upstream.json` を返す公開の関数は無い（`src/catalog.rs:119-183`）。

## 実装すること

### コマンド

`ktav catalog sync --publisher sil --revision COMMIT --version CATALOG_VERSION --to FILE` は、SIL のフォントコレクションの指定コミットから `families.json` を取得し、全エントリーを調べる。
`COMMIT` は、完全な Git コミット ID を指定する。
SIL の一覧は最初の配布元とし、配布元の固有データの読み取りを、共通のカタログ作成処理から分ける。
Rust ライブラリにも同じ同期の操作を設ける。

`ktav catalog sync --all --version CATALOG_VERSION --to FILE` は、ktav に登録されている全配布元を読み、ひとつのローカル ZIP を生成する。
この ADR の範囲では、登録は SIL だけである。
`--all` は、実行のときに、SIL のリポジトリの既定のブランチの先頭を完全なコミット ID に解決し、そのコミットの `families.json` を読む。
解決したコミット ID は、`upstream.json` に記録する。
`--all` と `--publisher` の併用は引数エラーにし、`--publisher` と `--revision` はいっしょに指定する。
`catalog sync` は、WASI の CLI には置かない（[ADR 0025](0025-package-the-wasi-cli.md)）。

### 収録する配布物

SIL の一覧のうち、OFL での再配布可と記録され、`software.sil.org/downloads/r/` の版付き ZIP を指すエントリーを対象にする。
ZIP のルート、または一覧が示す `ziproot` の直下で、OFL 1.1 の全文と著作権表示を含む `OFL.txt` を確かめる。
これらの条件を満たす配布物について、一覧に収録パスがある TTF、OTF、TTC、OTC の全ファイルを読む。
フォントまでのディレクトリに別のライセンス文書がある場合は、適用する文書を一意に特定できるまで収録しない。
同じ名前のファミリーの別の配布版は、別の項目として扱う。

SIL の一覧には配布 ZIP の SHA-256 が無いので、同期は、コミット、配布版、版付き URL で対象を固定し、取得したバイト列の SHA-256 を計算して記録する。
同じ一覧のコミットから再同期しても、配布 ZIP のバイト列が変われば、同じスナップショットにはならない。

### 失敗と見送り

配布元が配布物に HTTP 404 か 410 を返した場合と、ZIP の中に指定のファイルが無かった場合は、見送りの理由を記録して残りを処理する。
次の場合は、同期を失敗させる。

- 一覧の取得か解析に失敗した。
- 配布物の取得で、HTTP 404、408、410 のほかの 4xx か、HTTP 500、502、503、504 のほかの 5xx を受けた。
- 配布物の取得で、通信の障害か、HTTP 408、500、502、503、504 が、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の再試行を使い切っても続いた。
  [ADR 0017](0017-discover-complete-upstream-font-inventories.md) を実装する前は、再試行をせず、最初の取得で受けたときに失敗させる。
- 収録フォントが 0 件だった。
同期が失敗したときは、出力先のファイルを作らず、利用中のカタログも変えない。

### 出力

同期で生成する ZIP は、[ADR 0005](0005-build-and-update-catalog.md) のフォントと文書を含むスナップショットで、さらに `upstream.json` を収録する。
同期は、[ADR 0021](0021-read-catalogs-with-upstream-metadata.md) が読む形で書く。
すなわち、索引の `upstream_sha256` に `upstream.json` の SHA-256 を記録し、アセットの識別に、配布元、版、元のメンバー名、内容の SHA-256 と配布元の URL を使う。
読む側の検査は [ADR 0021](0021-read-catalogs-with-upstream-metadata.md) のとおりとし、この ADR では変えない。

`upstream.json` は、次のキーを持つ JSON のオブジェクトである。

| キー | 型 | 中身 |
| --- | --- | --- |
| `format` | 数 | この形の版で、`1` とする |
| `publishers` | 配列 | 同期した配布元ごとに一つ。`publisher`（文字列）、`revision`（一覧の版。SIL ではコミット ID。版の無い一覧では `null`）、`responses`（一覧を得るために受けた応答ごとに、`url`、`sha256`（応答の本文の SHA-256）、`body`（応答の本文のバイト列を Base64（RFC 4648 の標準の字母、パディングあり）で書いた文字列）） |
| `entries` | 配列 | 配布物ごとに一つ。`publisher`、`id`（配布元の中で一意な識別子）、`metadata`（一覧の元の項目の JSON）、`files`（取得したファイルごとに、`path`（配布物の中のパスか、配布物そのものなら `null`）、`url`（取得を要求した URL。リダイレクトの前の URL）、`sha256`）、`exclusion`（見送りの理由の文字列、収録したときは `null`） |
| `report` | オブジェクト | `included_fonts`（収録したフォントの数）、`excluded_entries`（見送った配布物の数） |

SIL では、`families.json` の一つのエントリーが一つの配布物で、`id` はエントリーのキーである。
配布物を取得しなかったエントリーの `files` は空の配列である。
後の ADR は、`publisher` の値と、`id` の形と、`metadata` の中身を配布元ごとに決め、このトップのキーは変えない。

カタログ版 `2` の `upstream.json` は、以前の実装が書いたもので、`format` のキーが無く、この形と違う（`manifest`、`inventories`、`report` を持つ）。
`upstream.json` を読む側は、`format` の値で形を見分ける。

`--to` で指定した先に ZIP を書き、その SHA-256 を標準出力に返す。
[ADR 0014](0014-list-published-catalog-fonts.md) の `catalog list --from` と `catalog update --from` に、生成した ZIP と、標準出力に返した SHA-256 を `--sha256` に渡すと、その ZIP を読める。
同期は、カタログの選択を変えない。

Rust のライブラリは、`Catalog` に、選択済みのカタログの `upstream.json` のバイト列を返す関数（`upstream_json`）を足す。
`upstream.json` の無いカタログでは `None` を返す。
Aleph は、この関数で `upstream.json` を読む。

## 実装しないこと

- ブラウザでの表示と操作。Aleph が扱う。
- SIL のほかの配布元。[ADR 0016](0016-sync-multiple-font-publishers.md) と [ADR 0017](0017-discover-complete-upstream-font-inventories.md) で決める。
- 定期実行と、配布元が一覧に載せていない過去版の収集。
- WASI の CLI での同期。

## 不変条件

- `I1`: `upstream.json` の SIL の `entries` の `metadata` は、読んだコミットの `families.json` の同じエントリーと、JSON の値として等しく、`publishers` の `responses` の `body` を Base64 で復号したバイト列は、取得した `families.json` のバイト列と等しい。
- `I2`: スナップショットに収録するフォントには、同じ配布版の ZIP から取得したライセンス全文と著作権表示を結び付ける。
- `I3`: 同期が失敗したときは、出力先のファイルを作らず、利用中のカタログを保つ。
- `I4`: SIL の `entries` は `families.json` の全エントリーを一度ずつ含み、収録したエントリーの `exclusion` は `null`、見送ったエントリーの `exclusion` は理由の文字列である。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 同じ配布版の複数のフェイスと OFL 全文を持つ一覧と配布物 | 対応する全フォントを、メタデータと文書とともに収録する | I1, I2, I4 |
| ライセンス全文を確認できないエントリー | 元のメタデータと見送りの理由を記録する | I1, I4 |
| 配布元が ZIP に HTTP 404 を返す | 元のメタデータと見送りの理由を記録する | I1, I4 |
| 配布元が ZIP に HTTP 403 を返す | 失敗し、出力先を作らない | I3 |
| 収録フォントが 0 件 | 失敗し、出力先を作らない | I3 |
| 配布物の取得中に接続が切れ、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の再試行を使い切るまで切れ続ける（[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の前は一度切れる） | 失敗し、出力先を作らない | I3 |

## 受けいれ条件

- `A1`: CLI で配布元を選んで同期すると、フォントごとの入力を記述しなくても、複数ファミリーを収録したカタログがローカルにできる。
- `A2`: 同期したカタログを選択した後は、CLI と Aleph が同じライブラリの検索とフォント取得を使え、Aleph は `upstream_json` で `upstream.json` を読める。
- `A3`: `--all` で登録済みの配布元をまとめて同期できる。

## テスト設計

- I1、I2、I4、A1：テスト用の一覧と、複数のフェイスを入れた ZIP を、テスト用の配布元から取得する。
  `upstream.json` の各キー、収録フォント数、収録したフォントと文書のバイト列、見送りの理由を確かめる。
- I3、A2：同期して選択したカタログからフォントを取得し、`upstream_json` の返す値が ZIP の中の `upstream.json` と等しいことを確かめる。
  次の同期で、配布物の取得中に、再試行を使い切るまで接続を切り続け、出力先が無いことと、選択済みのカタログが変わらないことを確かめる。
- A3：一括同期を実行し、`publishers` の配布元と `revision` が、テスト用の配布元の既定のブランチの先頭のコミット ID であることを確かめる。
  `--all` と `--publisher` の併用、`--revision` を省いた `--publisher` が、終了コード `2` になることを確かめる。
- テストの名前は `adr0015_i<番号>_…` の形とする。

## トレードオフ

- 同期をする端末が、配布元の一覧と対象の ZIP を取得する。
  取得した結果を手元のカタログに固定するので、同期の後の検索とフォントの取得は、配布元に再接続せずに行える。
- SIL の一覧は配布物の SHA-256 を持たないので、同じコミットからの同期でも、配布元が ZIP を差し替えれば結果が変わる。
  `upstream.json` に取得した SHA-256 を残すので、変わったことは後から分かる。

## 参考文献

- [ADR 0005](0005-build-and-update-catalog.md)
- [ADR 0014](0014-list-published-catalog-fonts.md)
- [ADR 0016](0016-sync-multiple-font-publishers.md)
- [ADR 0017](0017-discover-complete-upstream-font-inventories.md)
- [ADR 0021](0021-read-catalogs-with-upstream-metadata.md)
- [ADR 0025](0025-package-the-wasi-cli.md)
- [SIL Language Technology のフォント一覧](https://software.sil.org/fonts/)
