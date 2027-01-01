# ktav の仕様

## CLI のヘルプ

`ktav` を引数なしで起動した場合、`ktav help`、または `ktav help --human` を実行した場合は、ルートの人間向けヘルプ（サブコマンド一覧と末尾の `AI Help:` 節）を標準出力に出して終了コード `0` で終了する。
`ktav help [<SUBCOMMAND>...] [--human | --ai]` は任意の深さのサブコマンドパスを解決し、フラグ省略時は `--human` として動作し、`--human` と `--ai` の同時指定は終了コード `2` の排他エラーになる。
`--ai` 指定時は、対象コマンドの `schema_version`（`"1"`）、`command`、`path`、`about`、`usage`、`args`、`options`、`subcommands`、`examples` を含む単一の JSON オブジェクトを標準出力に出し、存在しないサブコマンドパスでは標準出力を空のまま標準エラー出力にエラーを出して終了コード `2` で終了する。
`ktav help` および引数なし起動は `state_dir` を参照・作成せずに実行する。
[ADR 0083](adr/0083-cli-help-human-and-ai-json.md)

## カタログ

`ktav catalog update CATALOG_VERSION` は、指定したカタログ版を取得し、フォントとライセンス文書の SHA-256 を確かめてから切り替える。
カタログ版 `1` には Andika Regular、League Spartan Regular、Source Serif 4 Regular を収録する。
メンテナーは `ktav catalog build DEFINITION --to FILE` で、固定した配布物からカタログを作成できる。
同名のフォントでも配布版と文書の組をフォント ID で区別する。
[ADR 0005](adr/0005-build-and-update-catalog.md)

単一の ZIP が HTTP 404 の場合は、`catalog-VERSION.zip.parts.json` を読み、番号順にパートを取得する。各パートのバイト数と SHA-256、および結合した ZIP の SHA-256 を検証してからカタログを切り替える。[ADR 0026](adr/0026-distribute-large-catalogs-in-parts.md)

リリース `catalog-VERSION` には、ZIP の中の `index.json` と同じバイト列を `catalog-VERSION.index.json` として、その SHA-256 を `catalog-VERSION.index.json.sha256` として添付する。
メンテナーは、ZIP（分割版は結合したもの）を `unzip -t` で確かめた後に、`unzip -p` で `index.json` を取り出し、ZIP かパートの添付に加えて添付する。
この節と次の節では、ZIP の中の `index.json` を索引と呼ぶ。
`ktav catalog list CATALOG_VERSION` は、利用中のカタログを切り替えずに、指定した公開版のフォントを一覧にする。
一覧は、`<state>/cache/catalog-index/VERSION.json` に検査済みの索引があればそれを使い、無ければ索引とその SHA-256 を取得して照合する。
索引の取得は 1 GiB を上限とする。
二つの添付のどちらかが HTTP 404 のときだけ、更新と同じ規則で ZIP かパートを一時ファイルに取得し、本文を読む前に合計のバイト数（分からないときは `size unknown`）を標準エラー出力に一行で書く。
404 のほかの取得の失敗では、ZIP を取得せずに終了コード 1 で失敗する。
索引だけを得たときは、JSON の形式、スキーマ、版と、索引の中のフォントと文書の参照を確かめ、ZIP のメンバーと `upstream.json` は確かめない。
ZIP を得たときは、ZIP の SHA-256 を照合し、索引と、ZIP のメンバーの集合と、`upstream.json` の SHA-256 を確かめる。
これは更新の索引の読み込みと同じ検査で、アセットごとの SHA-256 は確かめない。
一時ファイルは操作が終わると消す。
検査済みの索引は版ごとにキャッシュし、キャッシュの索引が検査に通らなければ取得し直す。
`--no-cache` はキャッシュを読み書きしない。
`ktav catalog list CATALOG_VERSION --from FILE --sha256 DIGEST` は手元の ZIP を、`ktav catalog update CATALOG_VERSION --from FILE --sha256 DIGEST` はその ZIP を選ぶ操作を、ネットワークと索引のキャッシュを使わずに行う。
`--from` と `--sha256` は一方だけでは、また `--from` と `--no-cache` は併用すると、引数エラーになる。
一覧の各行と `--json`、`--jsonl` は `ktav search --source catalog --for project` と同じ形で、選択可否は索引の項目だけから求める。
Rust では `catalog::list` と `catalog::list_from` が指定版のフォント情報を返す。
`catalog list` は WASI の CLI に無い。
[ADR 0014](adr/0014-list-published-catalog-fonts.md)

配布元メタデータを含むカタログは、索引の `upstream_sha256` と `upstream.json` の内容を照合してから読み込む。
この形式ではアセットの識別に配布元 URL も含める。[ADR 0021](adr/0021-read-catalogs-with-upstream-metadata.md)

### 配布元の一覧からの同期

`ktav catalog sync --publisher sil --revision COMMIT --version CATALOG_VERSION --to FILE` は、SIL のフォントコレクション（`silnrsi/fonts`）のコミット `COMMIT` の `families.json` を読み、ローカルのカタログ ZIP を `FILE` に書き、その SHA-256 を標準出力に返す。
`COMMIT` は小文字の 40 桁の完全なコミット ID で、それ以外は取得の前に終了コード 1 で失敗する。
`ktav catalog sync --all --version CATALOG_VERSION --to FILE` は、一覧を読む登録された全配布元（下の「全配布元の列挙」の表の七つ）を読み、さらに、ktav に固定した配布物（固定配布物。この節の後半で述べる）を読む。
`--all` は、SIL を、`https://api.github.com/repos/silnrsi/fonts` の `default_branch` と、`git/ref/heads/BRANCH` の `object.sha` で、既定のブランチの先頭を完全なコミット ID に解決してから読む。
`--all` と `--publisher` か `--revision` の併用、`--all` の無い `--inventory`、`--revision` の無い `--publisher`、`--publisher` の無い `--revision`、`--all` も `--publisher` も無い指定は、終了コード 2 の引数エラーになる。
同期は利用中のカタログを変えず、生成した ZIP は `catalog list --from` と `catalog update --from` に、返した SHA-256 とともに渡して読む。
Rust では `catalog::sync(Publisher::Sil, COMMIT, VERSION, FILE)`、`catalog::sync_all(VERSION, FILE)`、`catalog::sync_inventory(INVENTORY, VERSION, FILE)` が同じ同期を行う。
CLI の `--publisher` は `catalog::sync` で、`--all` は `catalog::sync_all` で、`--all --inventory` は `catalog::sync_inventory` で同期し、Aleph も同じ三つの関数を呼べる。
`catalog sync` は WASI の CLI に無い。
[ADR 0015](adr/0015-sync-upstream-font-catalogs.md)

収録するのは、`distributable` が `true` で `license` が `OFL` のエントリーのうち、`packageurl` が `https://software.sil.org/downloads/r/` の下の、ファイル名に `-VERSION`（`VERSION` はエントリーの `version`）を持つ ZIP を指すものである。
ZIP の中の `ziproot/OFL.txt`、無ければルートの `OFL.txt` を読み、OFL 1.1 の見出しの後の本文が OFL 1.1 の全文と語の列で一致し、見出しより前に `Copyright` で始まる行があることを確かめる。
エントリーの `files` のうち `zippath` が `.ttf`、`.otf`、`.ttc`、`.otc` で終わる全ファイルを、その `OFL.txt` をライセンス文書（用途の判定では OFL 1.1）として収録する。
ZIP のルートからフォントのディレクトリまでのどれかに、選んだ `OFL.txt` のほかに、拡張子を除いた名前が `OFL`、`LICENSE`、`LICENCE`、`COPYING`（大文字と小文字を区別しない）のファイルがあれば、そのエントリーを収録しない。
収録したフォントの配布元は `SIL Global`、版はエントリーの `version` である。
同じ ZIP を指すエントリーがあっても、ZIP は一度だけ取得する。

配布物が HTTP 404 か 410 のとき、条件を満たさないとき、ZIP を読めないとき、一覧のフォントが ZIP に無いか読めないときは、理由を記録してそのエントリーを見送る。
一覧の取得か解析に失敗したとき、配布物の取得でほかの HTTP の状態か通信の障害を受けたとき、収録したフォントが 0 件のときは、同期を終了コード 1 で失敗させる。
失敗したときは、`FILE` を作らない。
[ADR 0015](adr/0015-sync-upstream-font-catalogs.md)

取得は、名前解決や接続の一時的な障害、HTTP 408、500、502、503、504、転送の途中の切断のときに、最初の取得に加えて最大 3 回、1 秒、3 秒、8 秒の間隔を空けて再試行する。
回数は取得の要求ごとに数え、二度の列挙のそれぞれの回の取得と、`--inventory` の取得し直しは、別の要求として数える。
転送の途中で切れたときは、受けたデータを捨てて先頭から取得し直す。
HTTP 404、408、410 のほかの 4xx と、500、502、503、504 のほかの 5xx、版やハッシュの不一致、ローカルへの書き込みの失敗は、再試行せずにすぐ失敗させる。
HTTP 404 と 410 は、配布物では見送り、一覧では失敗とする。
再試行を使い切っても続いた失敗は、上の「通信の障害」として同期を失敗させる。
一覧の応答は 256 MiB、ツリーの配布物の一つのファイルは 512 MiB、ZIP と `.deb` の配布物は 4 GiB を上限とし、超えたら失敗させる。
配布物は `FILE` と同じディレクトリの一時ファイルに書いて SHA-256 を計算し、フォントとライセンス文書を一つずつ読んで ZIP に書くので、全配布元のフォントを一度にメモリに載せない。
環境変数 `GITHUB_TOKEN` があれば、`api.github.com` への要求にだけ、その値を `Authorization: Bearer` で送る。
[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md)

生成する ZIP は、`index.json` の `upstream_sha256` に `upstream.json` の SHA-256 を記録し、アセットの識別に配布元 URL を含める。
`upstream.json` は、`format`（`1`）、`publishers`、`entries`、`report` を持つ。
`publishers` の SIL の要素は、`publisher`（`sil`）、`revision`（コミット ID）、`responses`（一覧を得るために受けた応答ごとの `url`、本文の `sha256`、本文を RFC 4648 の標準の字母とパディングの Base64 で書いた `body`）を持つ。
`--all` の `responses` は、リポジトリ、ブランチ、`families.json` の三つの応答である。
`entries` は、先頭に `families.json` の全エントリーをキーの順に一度ずつ持ち、その各要素は `publisher`、`id`（エントリーのキー）、`metadata`（元のエントリーの JSON）、`files`、`exclusion` を持つ。
`files` は、取得した ZIP（`path` が `null`）と、読んだ `OFL.txt` とフォントの、`path`、`url`（ZIP の URL）、`sha256` である。
ZIP を取得しなかったエントリーの `files` は空である。
`exclusion` は、収録したエントリーでは `null`、見送ったエントリーでは理由の文字列である。
`report` は、`included_fonts`（索引のフォントの数で、フェイスごとに数える）と `excluded_entries`（見送ったエントリーの数）を持つ。
`format` の無い `upstream.json`（カタログ版 `2`）は、以前の実装が書いた別の形である。
`Catalog::upstream_json` は、選択済みのカタログの `upstream.json` のバイト列を、索引の `upstream_sha256` と照合してから返し、`upstream.json` の無いカタログでは `None` を返す。
[ADR 0015](adr/0015-sync-upstream-font-catalogs.md)

#### 全配布元の列挙

`--all` は、まず全配布元の一覧を表の順に取得し、次に固定配布物を取得し、最後に配布元ごとに配布物を取得して収録か見送りを決める。
`upstream.json` の `publishers` は表の順の七つの要素の後に固定配布物の要素を持ち、`entries` も同じ順に並ぶ。
一覧を得るために受けた応答は、ページごとに、その配布元の要素の `responses` に一つずつ記録する。
一覧に重複、欠落、ページの取得の失敗、件数の不一致があれば、同期を終了コード 1 で失敗させる。
ただし、Fontsource の二つの一覧（`/v1/fonts` と `/v1/packages`）の片方にだけあるファミリーは、失敗ではなく見送りにする（[ADR 0044](adr/0044-skip-fontsource-families-missing-from-one-list.md)）。

| `publisher` | `revision` | 読む一覧 | 配布物と `id` | 二度の列挙 |
| --- | --- | --- | --- | --- |
| `sil` | 既定のブランチの先頭のコミット ID | `families.json`（上で述べた） | エントリーのキー | しない |
| `adobe`、`theleague` | `null` | GitHub の組織 `adobe-fonts`、`theleagueof` の公開リポジトリと、各リポジトリの下書きでない全リリース（`per_page=100` で、100 件に満たないページまで読む。プレリリースを含む） | リリースの `.zip` の資産ごとに `asset:<資産の ID>`。`.zip` の資産が無いリリースは、タグが指すコミットのツリーのフォントと、それに適用されるライセンス文書の組を `tree:<owner>/<repo>@<タグ>` とする。下書きでないリリースが無いリポジトリは `repo:<owner>/<repo>`、ツリーにフォントも無いリリースは `release:<owner>/<repo>@<タグ>` として見送る | する |
| `fontlibrary` | `null` | `https://fontlibrary.org/api/catalogue?limit=100&order=new&page=N` の全ページと、プロジェクトごとの `/api/catalogue/<プロジェクト名>` | プロジェクトの配布 ZIP を `<プロジェクト名>@<commit.hash>` とする。`commit.hash` が無いときは `<プロジェクト名>@` とする | する |
| `googlefonts` | `google/fonts` の既定のブランチの先頭のコミット ID | `/repos/google/fonts/git/trees/<コミット ID>?recursive=1`（`truncated` が `false` のときだけ使う） | `ofl/`、`apache/`、`ufl/` の直下のディレクトリを `<ライセンスのディレクトリ>/<ファミリー>` とする | しない |
| `debian` | `deb.debian.org` の `dists/stable/Release` の `Date` を `YYYYMMDDTHHMMSSZ` に直した時刻 | `Release`、`dists/stable/main/binary-all/Packages.xz`、`https://snapshot.debian.org/mr/timestamp/` | `Section` が `fonts` のパッケージを `<パッケージ名>_<版>` とする | しない |
| `fontsource` | `null` | `https://api.fontsource.org/v1/fonts` と `/v1/packages`、両方の一覧にあるファミリーごとの `/v1/download/<ID>` の HEAD | ファミリーのデスクトップ用 ZIP を `<ファミリー ID>` とする。強い ETag の無い ZIP は見送る。`/v1/fonts` にだけあるファミリーは `not listed in /v1/packages`、`/v1/packages` にだけあるファミリーは `not listed in /v1/fonts` の理由で見送る。二度の列挙の間に変わったファミリーは `changed between two enumerations`、ZIP を取得したときの ETag が一覧のときと違うか無いファミリーは `The ETag changed after the list was read` の理由で見送る | する |

二度の列挙をする配布元は、一覧を二度取得し、配布版、ライセンス、ファイルの選択に使うもの（[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md) の「二度の列挙で比べるもの」）が二度とも一致したときだけ採用し、一度目の応答を `responses` に記録する。
Fontsource では、片方の一覧にだけある ID ごとに、その ID がある一覧と `/v1/packages` の値も比べる（[ADR 0044](adr/0044-skip-fontsource-families-missing-from-one-list.md)）。
Fontsource は、二度の列挙を全体ではなく ID ごとに比べる（[ADR 0048](adr/0048-skip-fontsource-families-that-change-during-sync.md)）。
ある回に ID があるとは、その回の `/v1/fonts` か `/v1/packages` のどちらかにあることである。
二度ともあり比べる値が違う ID と、一度目にだけある ID は、一度目の見送りの理由に関わらず、`changed between two enumerations` の理由で見送る。
そのエントリーは、配布物を取得せず、`files` が空の配列、`metadata` が一度目の列挙のものである。
二度目にだけある ID のエントリーは作らない。
Fontsource 以外の配布元は、二度の列挙が一致しなければ、同期を終了コード 1 で失敗させる。
Fontsource でも、どちらの回の列挙でも、ID が下に書く形でない、`/v1/fonts` に同じ ID が二度ある、`/v1/fonts` が配列でないか `/v1/packages` がオブジェクトでない、両方の一覧にある ID の `/v1/packages` の値に有効な版が無い、一覧の取得が HTTP 404 か 410 を返すか本文が JSON でない、一覧か HEAD の取得が再試行を使い切る、のどれかがあれば、同期を終了コード 1 で失敗させる（[ADR 0048](adr/0048-skip-fontsource-families-that-change-during-sync.md)）。
Fontsource は、ZIP を取得したときの応答の ETag が一覧のときと違うか無ければ、そのファミリーを `The ETag changed after the list was read` の理由で見送り、取得した ZIP を `files` に記録する（[ADR 0048](adr/0048-skip-fontsource-families-that-change-during-sync.md)）。
そのエントリーの `metadata` は一覧のときのままで、応答の ETag は記録しない。
Fontsource の二つの一覧のファミリー ID の集合が違っても、同期は失敗しない（[ADR 0044](adr/0044-skip-fontsource-families-missing-from-one-list.md)）。
片方の一覧にだけある ID は、ZIP の HEAD も取得もせずに見送り、`files` が空のエントリーを記録する。
そのエントリーの `metadata` は、`/v1/fonts` にだけあるときは `font` に `/v1/fonts` の行、`packages` と `etag` に `null`、`/v1/packages` にだけあるときは `font` と `etag` に `null`、`packages` に `/v1/packages` の値である。
`/v1/packages` にだけある ID も `/v1/fonts` の ID と同じ形（英小文字か数字で始まり、英小文字、数字、`-`、`_` だけから成る）でなければ、同期を終了コード 1 で失敗させる。
Fontsource のエントリーは、二つの一覧の ID の和集合の昇順に並ぶ。
Fontsource の配布物の版は、`/v1/packages` のそのファミリーの `static` の版で、無ければ `variable` の版である。
Debian は、`Packages.xz` の SHA-256 と大きさを `Release` の値と照合し、展開した `Packages` は 1 GiB を上限とする。

`entries` の `files` は、配布物の形で決まる。
ZIP の配布物（`asset:`、Font Library、Fontsource）は ZIP を一つ（`path` が `null`）、ツリーの配布物と Google Fonts は取得したファイルごとに一つ（`path` はリポジトリの中のパス）、Debian は `.deb` を一つ（`path` が `null`）記録する。
配布物を取得しなかった見送りのエントリーの `files` は空である。
`url` は取得を要求した URL で、ツリーのファイルは `https://raw.githubusercontent.com/<owner>/<repo>/<コミット ID>/<パス>` から取得する。

収録するフォントは、配布物の中の `.ttf`、`.otf`、`.ttc`、`.otc`（大文字と小文字を区別しない）である。
最初の `.` より前の名前が、大文字と小文字を区別せずに `OFL`、`LICENSE`、`LICENCE`、`COPYING`、`UFL` のどれかであるファイルをライセンス文書とし、そのディレクトリと下のディレクトリのフォントに適用する。
フォントごとに、適用されるライセンス文書が一つ以上あり、そのすべてが次の表のどれかの全文で、すべて同じ種類であることを確かめる。
全文は、英字と数字の続きを小文字にした語の列で比べる。
OFL、MIT、Ubuntu Font Licence は文書の終わりまでが全文と一致し、Apache、IPA、GPL は文書の中に全文があればよい。
さらに、適用される文書のどれかに、行頭の空白と `#`、`*`、`>`、`/`、`-`、`` ` `` を除いて、大文字と小文字を区別せずに `copyright` か `©` で始まり、数字を含み、`<` と `[` を含まない行があるか、フォントのすべてのフェイスに名前 ID 0 があることを確かめる。

| ライセンス全文 | 索引の `license_kind` |
| --- | --- |
| SIL Open Font License 1.1 | `OFL-1.1` |
| MIT License | `MIT` |
| Apache License 2.0 | `Apache-2.0` |
| IPA Font License 1.0 | `IPA` |
| Ubuntu Font Licence 1.0、GPL 2.0、GPL 3.0 | `Other` |

一つでも確かめを通らないフォントがあれば、配布物ごと見送り、理由を `exclusion` に記録する。
収録したフォントの、索引の `source` とアセットの識別に使う配布元は `publisher` の名前で、版は、GitHub ではタグ、Font Library では `commit.hash`、Google Fonts ではコミット ID、Debian ではパッケージの版である。
[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md)

Debian のパッケージは、`deb.debian.org` から取得し、HTTP 404 か 410 を受けたか再試行を使い切ったときは、Snapshot の `https://snapshot.debian.org/archive/debian/<時刻>/<ファイル名>` を試す。
時刻は、`mr/timestamp/` の一覧のうち、`Release` の `Date` と同じかそれより後の最初の時刻である。
Snapshot も 404 か 410 のときはそのパッケージを見送り、ほかの失敗では同期を失敗させる。
どちらから取得しても `Packages` の SHA-256 と照合し、実際に取得した URL を `files` に、Snapshot の URL を索引の出所に記録する。
`.deb` は `ar` の `data.tar.xz`、`data.tar.gz`、`data.tar` のどれかを読み、`usr/share/doc/<パッケージ名>/copyright` を機械で読める形式（`copyright-format/1.0`）として読む。
`debian/` のほかの `Files` の段落がすべて著作権表示と上の表の一つの種類の全文を持つときだけ、パッケージのフォントをその種類で収録し、そうでなければパッケージを見送る。
[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md)

列挙の配布物が固定配布物と同じ URL を指すときは、SHA-256 が同じなら `files` を記録して `exclusion` に `duplicate of fixed:<固定配布物の id>` を書いて見送り、違えば終了コード 1 の `hash_mismatch` で失敗させる。
URL が違う配布物どうしが同じフォントを含むときは、配布物ごとに別のアセットとして収録する。
[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md)

`ktav catalog sync --all --inventory INVENTORY --version CATALOG_VERSION --to FILE` は、一覧を取得せず、前に作ったカタログの ZIP `INVENTORY` の `upstream.json` から同期する。
`upstream.json` の無い ZIP と、`format` が `1` でない `upstream.json` は、終了コード 1 で失敗させる。
出力の `upstream.json` の `publishers` と `entries` は、`INVENTORY` のものと JSON の値として等しい。
`exclusion` が `null` のエントリーは、`files` の各 `url` から取得し直して記録の SHA-256 と照合し、ライセンスと収録の条件を確かめ直す。
SHA-256 の不一致、取得の失敗（HTTP 404 と 410 を含む）、記録と食い違う結果があれば、同期を失敗させる。
`exclusion` が `null` でないエントリーは取得し直さない。
取得し直すのは `files` に記録した `url` だけで、Debian のミラーから Snapshot への切り替えはしない。
固定配布物は、ktav の中の登録ではなく、`INVENTORY` の `fixed` のエントリーから取得する。
そのフォントの `license_kind` は、`metadata` の `license` の文書の全文から上の表で決め、どれとも一致しなければ同期を失敗させる。
`--inventory` は `--all` といっしょにだけ指定でき、`--publisher` か `--revision` との併用は終了コード 2 の引数エラーになる。
[ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md)

固定配布物は、配布版、ZIP の URL、SHA-256、ライセンス文書のパスを ktav に固定した配布物で、`--all` だけが読む。
今の固定配布物は次の三つで、表の配布元は [ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md) の `publisher` の名前である。

| `id` | 配布元 | 版 | URL | SHA-256 | ライセンス文書 |
| --- | --- | --- | --- | --- | --- |
| `source-serif-4.005R` | `adobe` | `4.005R` | `https://github.com/adobe-fonts/source-serif/releases/download/4.005R/source-serif-4.005_Desktop.zip` | `549fdb8f9a682bd06944298621404969f6de77c2e422ff3b8244a1dcd6a0c425` | `source-serif-4.005_Desktop/LICENSE.md` |
| `league-spartan-2.220` | `theleague` | `2.220` | `https://github.com/theleagueof/league-spartan/releases/download/2.220/LeagueSpartan-2.220.zip` | `7de07d919332c1e7a95744fdff78facf44588f093ce023dc34826bda12bf56d0` | `LeagueSpartan-2.220/OFL.md` |
| `bagnard-9747d80ddaf841eb2779ed45ea1d8ac2` | `fontlibrary` | `9747d80ddaf841eb2779ed45ea1d8ac2`（Font Library の `commit.hash`） | `https://fontlibrary.org/assets/downloads/bagnard/9747d80ddaf841eb2779ed45ea1d8ac2/bagnard.zip` | `dfa594015765ca34eb52d3bab074385d3f6101306ffd821038576b4810cedefb` | `Bagnard-master/OFL.txt` |

同期は、固定配布物の ZIP の SHA-256 が表の値と一致したときにだけ、その ZIP を読む。
一致した ZIP の中で、名前が `.ttf`、`.otf`、`.ttc`、`.otc`（大文字と小文字を区別しない）で終わる全ファイルを収録する。
収録したフォントのライセンス文書は表のライセンス文書で、用途の判定では OFL 1.1 として扱う。
収録したフォントの、索引の `source` と、アセットの識別に使う配布元は、表の配布元の名前（`adobe` など）で、版は表の版である。
SIL のフォントの `source` が `SIL Global` であるのと違い、固定配布物のフォントの `source` は [ADR 0017](adr/0017-discover-complete-upstream-font-inventories.md) の `publisher` の名前を使う。
[ADR 0016](adr/0016-sync-multiple-font-publishers.md)

固定配布物を一つでも収録できないときは、同期を失敗させ、`FILE` を作らない。
SHA-256 が表の値と違うときは、終了コード 1 の `hash_mismatch` で失敗する。
ZIP の取得が失敗したとき（HTTP 404 と 410 を含む）は、終了コード 1 の `network` で失敗する。
SHA-256 が一致した ZIP を読めないとき、表のライセンス文書が無いとき、フォントを読めないとき、フォントが一つも無いときも、終了コード 1 で失敗する。
新しい ZIP は、SIL と固定配布物の全部を取得して確かめた後にだけ書く。
[ADR 0016](adr/0016-sync-multiple-font-publishers.md)

`--all` の `upstream.json` は、固定配布物を、`publishers` の全配布元の要素の後の一つの要素として記録する。
その要素は、`publisher` が `fixed`、`revision` が `null`、`responses` が空の配列である。
`entries` には、全配布元のエントリーの後に、固定配布物ごとに表の順で一つのエントリーを足す。
そのエントリーの `publisher` は `fixed`、`id` は表の `id`、`exclusion` は `null` である。
その `metadata` は、`publisher`（配布元の名前）、`version`、`url`、`sha256`（表の値）、`license`（ライセンス文書のパス）を持つオブジェクトである。
その `files` は、取得した ZIP の一つ（`path` が `null`）だけである。
`fixed` は `upstream.json` の中でだけ使い、索引の `source` には使わない。
[ADR 0016](adr/0016-sync-multiple-font-publishers.md)

同期とカタログの選択は、import したフォントと関連文書を変えない。
そのため、選んだカタログに同じフォントがあっても、import の項目は同じ ID のまま、カタログの項目とは別の項目として検索できる。
[ADR 0016](adr/0016-sync-multiple-font-publishers.md)

## 検索、コピー、キャッシュ

`ktav search` はカタログと手元のフォントを同じ一覧に出す。
`--source catalog` と `--source local` で出所を選べる。
`ktav show FONT_ID` は、その ID の出所、版、ライセンス文書を示す。
`ktav copy FONT_ID --to DIR` は、選んだフォントと文書をプロジェクトまたは Aleph の共有ライブラリのフォントディレクトリに置く。
同名のファイルがあるときは、内容が同じなら再利用し、違えば衝突を返す。
[ADR 0001](adr/0001-cli-library-and-aleph.md)、[ADR 0002](adr/0002-manage-catalog-and-local-fonts.md)、[ADR 0003](adr/0003-cli-commands.md)

利用中のカタログからは、ネットワークに接続せずにコピーできる。
`ktav fetch FONT_ID` はフォントと文書をキャッシュに用意する。
`ktav cache clear` は、キャッシュから取り出し済みの組、`catalog list` の索引のキャッシュ、システムフォントの索引を消す。
索引が無ければそのまま進み、索引を消せなければエラーを返す。
出力の `Removed {count} cached bundles.` の数には、索引を含めない。
[ADR 0014](adr/0014-list-published-catalog-fonts.md)、[ADR 0041](adr/0041-index-system-fonts-per-machine.md)
カタログ、利用者の取り込み、プロジェクトへコピーしたファイルはそれぞれの場所に残る。
[ADR 0004](adr/0004-fetch-and-cache-fonts.md)

OS フォントの検索は [ADR 0018](adr/0018-read-embedded-licenses-for-system-and-imported-fonts.md) に従う。`ktav search` はカタログ、登録、import、OS の四つの出所を検索する。`--source system` は macOS の Core Text と Linux の Fontconfig が返したフォントを読み取る。`--source import` は import のみに絞り、`--source local` は登録と import を含む。OS の列挙に失敗した場合、全出所の検索は取得できた一覧を返し、標準エラーに診断を出す。

CLI はシステムフォントの検索と ID の引きに、端末ごとの索引を使う。
索引の場所は macOS では `~/Library/Caches/ktav/system-fonts.json` とする。
Linux では絶対パスの `XDG_CACHE_HOME` を使い、設定が無いか絶対パスでなければ `~/.cache` を使う。
その下に `ktav/system-fonts.json` を置く。
`HOME` が空か未設定なら索引なしで検索する。
Rust の `Library::open` は既定で索引を使わず、`with_system_font_index` でパスを指定できる。

検索のたびに OS からフォントを列挙する。
索引は、正規化したパス、デバイス、inode、サイズ、ナノ秒単位の更新時刻と ctime が一致するファイルに使う。
索引を読めないか、形式または ktav の版が違うときは、索引を捨てて読み直す。
索引の読み書きに失敗しても検索結果に影響しない。
`--license-text` の説明と著作権表示は、選ばれたファイルから読む。

項目が変わらない検索は索引を書き換えない。
合成用途の検索では macOS の同梱フォントの例外を使わないため、同梱フォントかどうかを調べない。
[ADR 0066](adr/0066-reduce-redundant-system-index-work.md)

既定の検索で索引の鍵が一致していても、ファイルの内容が書き換わっている場合がある。
現在のファイルから検索するには、`ktav search --refresh-system-index` を使う。
この指定では、システムフォントの検索行を、各ファイルを読み直して作る。
絞り込みと範囲の終端は既存の規則に従う。
コールバックを含む検索が正常に終わると、読み直した項目で索引を更新する。
索引を保存できなくても現在のファイルから得た結果を返す。
この指定が索引に作用するのは、システムフォントを検索するときに限る。
Rust では、索引のパスを指定した `Library` に `with_system_font_index_refresh(true)` を使う。
[ADR 0062](adr/0062-allow-an-uncached-system-font-search.md)

システムフォントだけの検索は `--state-dir` の下に `local/` と `local/fonts/` を用意する。
索引は `--state-dir` の外に置き、システムフォントの検索はロックを取らない。
[ADR 0041](adr/0041-index-system-fonts-per-machine.md)

`ktav search --range START..END` は一致した結果を 0 始まりで数え、開始位置を含み終了位置を含まない範囲を返す。
`Library::visit_search_for` は同じ範囲の行をコールバックに一件ずつ渡す。
CLI の通常表示は、ライセンス情報を含めて一件を一行ずつ書き出す。
各列の `\`、タブ、CR、LF は、それぞれ `\\`、`\t`、`\r`、`\n` に置き換える。
`--jsonl` は一行に一件の JSON を出力し、警告とエラーも JSON で標準エラーに出す。
`--json` と `--jsonl` を同時に指定すると、引数エラーで終了コード 2 を返す。
範囲を指定せずに一件も一致しなかったとき、通常表示は `No matching fonts.` を出す。
範囲を指定したときと `--jsonl` のときは、一致しなくても何も出さない。
[ADR 0027](adr/0027-stream-font-search-and-select-a-range.md)

macOS と Linux の `ktav catalog index` は、使用中のカタログの検索用インデックスを `catalog/search-index.v1` に作る。
`ktav catalog update` もカタログを切り替えた後にインデックスの作成を試み、失敗しても切り替えは成功とする。
用途が `project` で `--license-text` を指定しないカタログの検索は、インデックスに記録した識別情報が使用中の ZIP と一致するときだけインデックスを使い、要求された範囲の行を読み出す。
インデックスが無いか一致しないときは、ZIP から検索する。
ライセンス本文やフォント本体を使う場合は ZIP から読み出して検証する。
[ADR 0028](adr/0028-index-active-catalog-search.md)

検索結果にはファイルの可用性と指定用途での選択可否を示す。OS と import では、sofel で各フェイスの埋め込みライセンスを読み取って状態と URL を返す。`--license-text` を指定するとライセンス本文と著作権表示も返す。`show` では OS と import の個別の根拠を確認できる。

## 手元のフォント

`ktav local register PATH` は、元の場所を参照してファイルまたはフォルダを登録する。
`ktav local rescan` は登録元を読み直し、元ファイルがなくなった場合は一覧に利用不可として残す。
`ktav local list`、`ktav local unregister REGISTRATION_ID`、`ktav local set-license FONT_ID PATH` は、一覧、登録解除、ライセンス文書の関連付けを行う。
[ADR 0002](adr/0002-manage-catalog-and-local-fonts.md)、[ADR 0003](adr/0003-cli-commands.md)

`ktav import FONT_FILE` は、フォントと明示した文書のコピーを利用者の管理データに保存する。
`--license FILE` は私用の証拠資料、`--notice FILE` は配布に添える文書として記録する。
取り込んだフォントを `copy --local-use` でコピーすると、フォントだけが指定先に置かれる。
[ADR 0007](adr/0007-import-local-fonts.md)

`ktav import FONT_FILE --source-url URL` は、入手元の HTTP または HTTPS の URL を入力どおりに記録する。
URL の上限は 2,048 バイトで、ホストが空かホスト部分にユーザー情報がある URL はエラーになる。
`ktav local set-source-url FONT_ID URL` で URL を設定し、`ktav local unset-source-url FONT_ID` で消す。
URL は取り込んだフォントと文書の組ごとに一つ記録し、URL の変更でフォント ID は変わらない。
同じ組を `--source-url` を指定せず取り込み直すと、記録済みの URL を引き継ぐ。
`search --json` と `show --json` は URL を `source_url` に出し、URL が無いときは `null` を出す。

`ktav import FONT_FILE --license -` と、取り込んだフォントに対する `ktav local set-license FONT_ID -` は、空でない UTF-8 の本文を標準入力から読み、受け取ったバイト列を私用文書 `license.txt` として保存する。
一度の取り込みで標準入力から読める文書は一つで、配布に添える文書はファイルで指定する。
`local set-license` は文書を足した組の ID を返す。
できた組の URL があればそれを残し、無ければ元の組の URL を引き継ぐ。
ファイル名 `-` を指定するときは `./-` と書く。
[ADR 0042](adr/0042-record-import-source-urls-and-pasted-license-texts.md)

## 配布条件

`ktav license check --format FORMAT --font-use MODE [FONT_ID ...]` は、必要な文書と確認事項を返す。
確認済み OFL 1.1 と IPA フォントライセンス 1.0 のフォントは、PDF の文書内だけに埋め込む場合と、HTML または EPUB に未改変で同梱する場合を区別する。
MIT と Apache-2.0 は、未改変で同梱する場合の文書を返し、PDF への埋め込みは確認事項とする。
確認した結果は、[プロジェクトの個別許可](#プロジェクトの個別許可)として登録できる。
ライセンスの根拠が確認できない組も確認事項とする。
OS フォントの ID も指定できる。
埋め込み記録から添付文書を組み立てた場合は、JSON の `documents` に文書の本文を `text` として返す。
[ADR 0006](adr/0006-report-font-license-requirements.md)、[ADR 0010](adr/0010-assess-additional-font-licenses.md)

PDF の `embedded` モードでは、照合した macOS 同梱フォントのサブセット埋め込みを `fsType` から判定する。
許可する場合は `selection.status` に `enabled`、`selection_basis` に `macos_sla` を返し、参照先に macOS の使用許諾契約第 2 条 E を示す。
この判定では添付文書を求めない。
`--whole-font` を指定した場合の無効理由は `macos_pdf_subset_required` である。
[ADR 0020](adr/0020-check-macos-system-fonts-for-pdf-subsetting.md)

検索結果は、ファイルの可用性と指定用途での選択可否を別々に返す。
`search --for` の値は `project`、`print`、`pdf-embed`、`html-bundle`、`epub-bundle`、`compose` である。
用途の既定値は、その端末で参照する `project` である。
JSON の `purpose` に判定した用途を返す。
`disabled` には理由コードが付く。
OS フォントと import は、次の macOS 同梱フォントの例外を除き、該当フェイスで確認した埋め込みライセンスを自動判定の根拠にする。
登録した参照先は、従来どおりフォントと文書を照合する。[ADR 0018](adr/0018-read-embedded-licenses-for-system-and-imported-fonts.md)

PDF でフォント全体を埋め込むときは、`search --for pdf-embed` または `license check --format pdf --font-use embedded` に `--whole-font` を指定する。
サブセット化禁止のフラグがあるフェイスは、全体埋め込みを指定した場合にだけ PDF の候補になる。
埋め込みライセンスの確認と、用途に適用される `fsType` の確認を両方行う。[OpenType の fsType](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)
HTML・EPUB の未改変ファイル同梱では、複数フェイスのコレクションは `collection_bundling_unverified` を返す。一件を選択しても、元ファイルを同梱すると他のフェイスも配布に含まれるためである。

macOS の検索では、Core Text が列挙した通常ファイルの実パスが `/System/Library/Fonts` 以下にあり、そのディレクトリと同じファイルシステム上にある場合、macOS の使用許諾契約を根拠に判定する。
`project` と `print` はその Mac 上での参照、表示、印刷に使える。
`pdf-embed` は印刷用 PDF のアウトラインのサブセットを対象とし、`fsType` が 0、4、8 のときに選べる。
`--whole-font` を指定した場合と、`html-bundle` または `epub-bundle` の場合は選べない。
契約に基づく判定では JSON の `selection_basis` に `macos_sla` を返し、ファイル内の埋め込みライセンスの状態も保持する。
[ADR 0019](adr/0019-assess-macos-fonts-by-search-purpose.md)

## プロジェクトの個別許可

`ktav license permission add` は、選んだフェイスの許可を書き込む。
`--project`、`--font-path`、`--face`、`--sha256`、`--purpose`、`--basis` を指定する。
用途には `pdf-subset`、`pdf-whole`、`html-bundle`、`epub-bundle` がある。
添える文書が必要なら、そのプロジェクト内相対パスを `--document` で指定する。
読むべき規約があるフォントでは、読んだ規約のダイジェストを `--reviewed-terms` で指定する（[規約を読んだうえでの個別許可](#規約を読んだうえでの個別許可)）。
`list --project DIR` で許可を確認でき、`revoke --project DIR --id ID` で取り消せる。

`--project` には、`manifest.toml` を持つ Golem のワークスペースのフォルダを渡す。
`add`、`list`、`revoke` と `ktav license check --project` は、`--project` の先が無いかフォルダでないとき、コード `project_not_found` と渡したパスを持つ誤りで終了状態 1 になる。
フォルダに `manifest.toml` が無いときは、コード `project_manifest_not_found` と、正規化したフォルダに `manifest.toml` を足したパスを持つ誤りで終了状態 1 になる。
どちらの文面も、無いもののパスを示し、次の手を示す一文 `Pass the folder of a Golem workspace, the one that contains manifest.toml, with --project.` で終わる。
`manifest.toml` が通常のファイルでないときは、これまでどおり `invalid_project_path` の誤りになる。
[ADR 0085](adr/0085-name-manifest-toml-when-project-is-not-a-workspace.md)

許可を記録した `.ktav/font-permissions.json` は Git で追跡できる。
フォントと必要な文書が一致するチェックアウトなら、別マシンの空の状態ディレクトリからも許可を照合できる。
標準の許諾チェックには、`--project`、`--font-path`、`--face`、`--sha256` を追加してプロジェクト内のフォントを渡す。

用途別レポートの `manual_confirmation_eligible` は、既存の判定が選択不可でも、確認済みの許可を記録できるかを示す。
ライセンスの記録がない場合や、一貫した URL しか記録されていない場合に、埋め込みフラグが用途に適合すれば記録できる。
技術上の制限がある場合は選択不可を維持する。
`--project` を指定しない検査では、ライセンス本文に未確認の制限が残っている場合も `false` を返す。
`--project` を指定した検査では、次の節の条件で記録できる。
許可を適用したレポートは `manual_permission_id` と添付が必要な文書の相対パス、SHA-256 を返す。
出力側は文書が出力計画に含まれることを確かめ、公開前に同じ許可を照合する。
[ADR 0022](adr/0022-distinguish-license-confirmation-from-output-restrictions.md)、[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

### 規約を読んだうえでの個別許可

プロジェクト検査で次の理由により止まったフォントは、利用者が規約を読んだことを示せば個別許可を登録できる。

- `embedded_license_incomplete`、`embedded_license_unverified`：`name` テーブルに ktav が特定できない規約文がある。言語ごとに文が違う場合、URL が二つ以上ある場合、SPDX の識別子が不明な場合を含む。
- `license_document_unverified`：隣の文書を既知のライセンスと確認できない。
- `license_document_not_specific`：汎用名の文書を、このフォントに適用できない。
- `license_review_required`：Apache-2.0 か MIT のフォントを PDF に埋め込む。`name` テーブル、隣の文書、カタログのどれで特定した場合も同じとする。HTML と EPUB への同梱は対象にしない。

次の場合は登録できない。

- `fsType` が用途を禁じるか、読めない。
- フォントのファイルか `name` テーブルを読めない。
- 既知のライセンスどうしが食い違う。`name` テーブルの中の食い違い、文書どうしの食い違い、文書とフォントの食い違いを含む。
- `name` テーブルの説明か隣の文書が、GNU GPL のように ktav が規則を持たないライセンスの全文である。

登録できるフォントの判定結果には、利用者が読む規約を `terms` として付ける。
`terms.items` は、`name` テーブルの記録、隣の文書、同梱の全文の順に並ぶ。
項目の種類は `source` が示す。

| `source` | 内容 | 項目 |
| --- | --- | --- |
| `embedded` | `nameID` 0、13、14 のすべての記録。`name` テーブルでの順に並べる | `name_id`、`language_id`、`text` |
| `document` | 隣の候補の文書。パスの順に並べる | `path`、`sha256`、`applied`、`text` |
| `standard` | ktav に同梱した Apache-2.0 か MIT の全文。このフォントに適用した文書に全文が無いときに限る。SPDX の識別子だけの文書は全文に数えない | `kind`、`sha256`、`text` |

`applied` は、このフォントのライセンスとして扱った文書で `true` になる。
UTF-8 として読めない文書と 1 MiB を超える文書は、`text` を `null` とし、`applied` を `false` とする。
Apache-2.0 と MIT で確認する点は、同じフォントの `reason` と `references` が示す。
`terms.digest` は、`items` を JSON にしたバイト列の SHA-256 である。

読めない候補の文書が隣にあるときは、ライセンスの記録が無いフォントと、URL だけのフォントにも `terms` を付ける。
それ以外で、今の記録だけで登録できるフォントには `terms` を付けず、`--reviewed-terms` も求めない。

`ktav license permission add` は、`--reviewed-terms` の値が今の `terms.digest` と一致したときだけ許可を保存する。
値が無いか違えば、規約の一覧とダイジェストを載せた `terms_not_reviewed` の誤りを返す。
保存した値は、許可の記録の `reviewed_terms` に入る。
この値は許可の ID の計算に含めない。

判定のたびに、記録の `reviewed_terms` と今の `terms.digest` を比べる。
違えば `permission_terms_changed` で止め、今のフォルダにある文書と、登録し直す必要があることを `reason` に示す。
隣の候補の文書を変える、足す、消すのいずれでも、`terms.digest` は変わる。
ktav は、規約の内容が使用を許しているかを判定しない。
[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

### 埋め込み OFL 短縮告知文と同梱ライセンス文書

埋め込み `name` テーブルの判定では、`nameID 14` のすべての有効レコードが既知の OFL 1.1 URL に一致し、`nameID 13` のすべての有効レコードが引用符と空白の正規化後に既知の標準 OFL 1.1 短縮告知文（基本形、FAQ 付き形、または FAQ の URL で終わる形）と完全一致し、かつ `nameID 0` に空でない著作権表示がある場合に限り `OFL-1.1` として確認済みとする。
この経路で仮想の添付文書 `OFL-{digest}.txt` を組み立てるときは、短縮告知文の代わりに `nameID 0` と組み込みの OFL 1.1 全文を連結する。
FAQ の URL で終わる形の URL は `http://scripts.sil.org/OFL`、`https://scripts.sil.org/OFL`、`https://openfontlicense.org` のいずれかとし、末尾の句点は省ける。
`nameID 13` が `Licensed under the Apache License, Version 2.0`（末尾の句点は省ける）と一致し、`nameID 14` のすべての有効レコードが既知の Apache-2.0 の URL で、`nameID 0` に著作権表示がある場合は、`Apache-2.0` として確認済みとする。
説明の中の URL と `nameID 14` の URL は、文字列として一致しなくてよい。
既知の URL を欠く場合や、短縮告知文に独自の文面が混ざる場合は、どちらのライセンスとも判定しない。
[ADR 0084](adr/0084-embedded-ofl-short-notice-and-project-license-documents.md)、[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

プロジェクト検査（`ktav license check --project` および `Library::check_project_license`）では、カタログ一致と macOS 同梱フォント解決に該当しない場合、対象フォントと同じディレクトリ直下の同梱ライセンス文書を照合する。
探索対象はプロジェクト境界内の通常ファイルに限り、親ディレクトリへの遡り、サブディレクトリへの再帰、シンボリックリンク、1 MiB を超えるファイル、および非 UTF-8 ファイルを判定の根拠にしない。
汎用名（`LICENSE`、`LICENCE`、`OFL`、`COPYING`、`UFL`）の文書は、次のどちらかを満たすフォントだけに適用する。

1. `name` テーブルから既知のライセンスを一つに特定できる。
2. `name` テーブルにライセンスの説明も URL も無く、同じディレクトリのフォントがすべて同じファミリーである。読めないフォントとシンボリックリンクのフォントは、別のファミリーとして扱う。

どちらも満たさず、個別対応名の文書も無いフォントは `license_document_not_specific` で止める。
`reason` には、適用しなかった文書のパス、理由、直し方を示す。
個別対応名（`LICENSE-<KEY>` や `<KEY>-LICENSE` など）は正規化したキーが対象フォントのファイル名またはファミリー名と一致する場合だけ候補に含める。
本文にフォルダ適用宣言が含まれる場合でも、個別対応名を持つ文書はファイル名一致を優先する。
[ADR 0084](adr/0084-embedded-ofl-short-notice-and-project-license-documents.md)、[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

同じディレクトリにあるほかの文書は、`nearby_documents` にパスを並べる。
対象は拡張子が `txt`、`md`、`html`、`htm`、`pdf`、`rtf` の通常ファイルで、ライセンス文書の候補と、ほかのフォントの個別対応名文書を除く。
この一覧は判定にも `terms.digest` にも影響しない。
[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

適用した文書の種別は全文一致（`Ubuntu-font-1.0` を `UFL-1.0` として識別する規則を含む）と `SPDX-License-Identifier:` で特定し、全文と SPDX の矛盾、複数の適用文書間の矛盾、埋め込み `Unreadable` や内部矛盾、未知または矛盾する埋め込み SPDX、既知の埋め込み種別との不一致、および必要な著作権表示（文書側または `nameID 0`）の欠落があれば `review` とする。
このとき個別許可を登録できるかは、[規約を読んだうえでの個別許可](#規約を読んだうえでの個別許可)の条件で決まる。
`OS/2.fsType` およびコレクション同梱制限は、埋め込み短縮告知文と同梱文書のいずれの結果よりも常に優先する。
同梱文書で判定が確定したときは、すべての出力形式で `selection_basis` に `project_document`、`evidence_documents` にプロジェクト相対パスと SHA-256 を返し、本文や帰属表示の同梱が必要な `html` と `epub` では同じ実ファイルを `documents` に `required: true` および UTF-8 本文付きで含める。
[ADR 0084](adr/0084-embedded-ofl-short-notice-and-project-license-documents.md)、[ADR 0090](adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

## 出力のフォントの一覧

`ktav license bom --project DIR` は、一つの成果物に入るフォントと、それぞれについて ktav が確かめた結果を並べた一覧を書く。
標準入力から成果物のフォントを JSON で読み、CycloneDX 1.6 の JSON を標準出力に書く。
各フォントの判定は、`ktav license check --project` に同じフォント、用途、ID を渡したときと同じである。
一覧は、使用が適法であることを示さない。
[ADR 0093](adr/0093-write-a-font-bill-of-materials.md)

`--require-approved` を付けると、許可されないフォントが一つでもあれば、コード `font_not_approved` の誤りで終了状態 1 になる。
付けなければ、許可されないフォントも一覧に載せて終了状態 0 になる。
誤りのときは、どの場合も標準出力に何も書かない。

### 一覧の入力

入力は次の形の JSON である。

```json
{
  "version": 1,
  "target": "pdf",
  "generator": { "name": "golem", "version": "1.0.0" },
  "artifact": { "name": "book.pdf", "sha256": "…" },
  "fonts": [
    {
      "target": "pdf", "role": "body", "path": "fonts/NotoSerifJP-Regular.otf",
      "face": 0, "sha256": "…", "use": "pdf-subset", "documents": []
    }
  ],
  "figureFonts": [
    { "figure": "figures/chart.pdf", "sha256": "…", "names": ["ABCDEF+Helvetica"] }
  ]
}
```

- `target` は `pdf`、`pdf:<名前>`、`pdf-screen`、`html`、`epub` のどれかである。
- `artifact` は、成果物のファイルが一つに決まらなければ `null` にする。
- `fonts` の要素の `target` は、先頭の `target` と同じ値にする。
- `use` は、PDF では `pdf-subset` か `pdf-whole`、HTML では `html-bundle`、EPUB では `epub-bundle` である。
- `fonts` の要素は、ktav のフォントの ID を `id` に持てる。
- `role` と `documents` は、Golem の計画をそのまま渡せるように受け取るだけで、使わない。
- `figureFonts` は、置いた PDF の図版と、その中のフォントの名前を並べる。

入力がこの形に合わないときは、フォントを判定する前に、コード `invalid_bom_input` の誤りで終了状態 1 になる。
成果物と図版の `sha256` が小文字の 16 進 64 桁でないときと、名前やパスがファイル名で終わらないときも同じである。
判定が誤りになったときは、その誤りを返す。

### 確かめた結果

各フォントは、次の四つの値の一つを `ktav:check` に持つ。

| `ktav:check` | 意味 | 根拠か理由 |
| --- | --- | --- |
| `checked` | ktav がライセンスか規約を読み、この用途に選べると判定した | `ktav:basis` に `catalog`、`embedded-license`、`project-document`、`macos-license` |
| `user-declared` | 利用者が個別許可を登録した。ktav は許可の中身を確かめていない | `ktav:basis` に `user-permission` |
| `refused` | ktav がこの用途に選べないと判定した | `ktav:reason` に `license check` と同じ理由のコード |
| `not-examined` | ktav が見ていない。図版の PDF の中のフォントがこれに当たる | なし |

個別許可で使うフォントは、ライセンスの種類が分かるときも `user-declared` になる。
`macos-license` は、macOS に付属するフォントを `id` で指したときだけ出る。

### 一覧の出力

`components` は、SHA-256、フェイス、用途がすべて同じフォントを一件にまとめ、`bom-ref` の順に並べる。
図版のフォントは、図版の SHA-256 とフォント名が同じものを一件にまとめる。
まとめたパスの結果が分かれたときは、`refused`、`user-declared`、`checked` の順で先にあるものを採る。
採った結果の根拠、理由、ライセンス、出典が分かれるときは、すべて並べる。

`properties` の名前と順は次のとおりである。

| 名前 | 値 | 書く部品 |
| --- | --- | --- |
| `ktav:check` | 確かめた結果 | すべて |
| `ktav:basis` | 根拠 | `checked`、`user-declared` |
| `ktav:reason` | 理由のコード | `refused` |
| `ktav:use` | 用途 | 図版のほか |
| `ktav:file` | フォントのファイル名 | 図版のほか |
| `ktav:face` | フェイスの番号 | 図版のほか |
| `ktav:postscript-name` | PostScript 名 | 図版のほか |
| `ktav:fs-type` | fsType の数値 | 図版のほか |
| `ktav:rule` | 判定の規則の URL | `checked` |
| `ktav:figure` | 図版のファイル名 | 図版 |
| `ktav:figure-sha256` | 図版の SHA-256 | 図版 |

CycloneDX の欄には次の値を書く。

- `name`、`version`：フォントの `name` テーブルのファミリー名とスタイル、版。カタログの有無で変わらない。読めないフォントの `name` はファイル名になり、`version`、PostScript 名、fsType を省く。
- `hashes`：元のフォントファイルの SHA-256。PDF に埋め込んだサブセットの値ではない。
- `licenses`：`checked` と `user-declared` のフォントで、種類を特定できたライセンスの SPDX の識別子。`UFL-1.0` は `Ubuntu-font-1.0` と書く。識別子の無い macOS の規約は `name` で書く。`acknowledgement` はいつも `declared` である。
- `copyright`：`checked` のフォントの著作権表示。
- `externalReferences`：`checked` のフォントについて ktav が読んだプロジェクトの文書（`license`）と、カタログが持つ入手元の URL（`distribution`）。文書のファイル名はパーセント符号化する。
- `supplier`：`checked` のフォントに一致したカタログの版に URL が無いときの配布元の名前。配布元が二つ以上に分かれるときは省く。

`metadata` には、入力の `generator` と ktav の版、成果物の名前と SHA-256、ターゲット、カタログの版と、固定の文 `ktav:notice`、`ktav:scope` を書く。
`ktav:scope` は、輪郭だけで描いた字のフォントと、SVG の図版の中のフォントが一覧に無いことを示す。

同じ入力、フォント、許可、カタログ、ktav の版からは、同じバイト列を書く。
`fonts` と `figureFonts` の並びの順は出力に影響せず、日時と乱数の識別子は書かない。

成果物と一緒に渡せるように、利用者の契約と手元の環境を示す情報は書かない。
個別許可の `basis`、ID、文書の名前、フォルダーの名前、入力の `id`、取り込み元のパスと URL、`name` テーブルの規約の文（`nameID` 3、13、14）がこれに当たる。

## Rust ライブラリと Aleph

`Library` は、CLI と同じ管理データから検索、コピー、フォントと文書の照合、配布条件の判定を行う。
`copy_to` はフォント ID と、保存したか再利用したファイルのパスを返す。
`resolve` はフォントと文書の SHA-256 で候補を特定し、異なる版の候補が複数なら一覧で返す。
CLI は `--state-dir` で同じ管理データの場所を指定できる。
`--state-dir` を省いたときの管理データは、macOS では `$HOME/Library/Application Support/ktav`、Linux では絶対パスの `$XDG_DATA_HOME` の下か `$HOME/.local/share` の下の `ktav` である。
`HOME` が無いか空のとき、ほかの OS のときは、`state_dir_unavailable` の誤りになる。
`Library::check_project_license`、`Library::add_project_permission` と `permissions` モジュールは、CLI と同じプロジェクトの個別許可を扱う。
`bom::write` は、`ktav license bom` と同じ入力のバイト列から、同じ一覧を文字列で返す。
[ADR 0003](adr/0003-cli-commands.md)、[ADR 0008](adr/0008-aleph-font-integration.md)

CLI のグローバルオプション `--catalog-dir DIR` は、使用中のカタログとその索引を置くディレクトリを直接指定する。
`--catalog-dir` を省いたときの配置先は `<state-dir>/catalog` である。
`--catalog-dir DIR` を指定したとき、`ktav` は末尾に `/catalog` を足さず、`DIR` の直下の `current.zip`、`search-index.v2`、`verified-index.v2` だけを読み書きし、`<state-dir>/catalog` を作成も更新もしない。
一方、`local/`、`local/fonts/`、`cache/fonts/`、`cache/fonts.lock`、`cache/catalog-index/` は常に `--state-dir` 配下に残し、`ktav cache clear` は `DIR` 配下のファイルを削除しない。
ディレクトリ指定用の環境変数 `KTAV_CATALOG_DIR` は設けない。
[ADR 0082](adr/0082-separate-catalog-dir-from-state-dir.md)

Rust API は既存の `state_dir` を受け取るシグネチャを維持したまま、`catalog_dir` を指定する関数とメソッドを提供する。
`Library::open(state_dir)` は `catalog_dir` を `state_dir.join("catalog")` に初期化し、`Library::with_catalog_dir` で上書きでき、`Library::catalog_dir` で参照できる。
`catalog` モジュールでは `Catalog::open_dir`、`Catalog::build_search_index_in`、`catalog::update_dir`、`catalog::install_dir` が `catalog_dir` を直接受け取り、既存の `Catalog::open`、`Catalog::build_search_index`、`catalog::update`、`catalog::install` は `&state_dir.join("catalog")` を渡してこれらへ委譲する。
[ADR 0082](adr/0082-separate-catalog-dir-from-state-dir.md)

`catalog_dir` のパス検証とサイドカー索引の読み取りには、次の規則を適用する。
空文字列の `--catalog-dir ""` と空パス、および存在する通常ファイルやリンク切れシンボリックリンクは、`invalid_catalog` エラーで拒否する。
有効なディレクトリへのシンボリックリンクは許可する。
`catalog_dir` が存在しない場合、読み取り操作はディレクトリを作成せずに空カタログまたはキャッシュなしとして扱い、`catalog_dir` が読み取り専用であっても有効な `current.zip` があれば索引書き込み失敗を無視して `search`、`show`、`fetch`、`copy`、`compose`、`license check` を成功させる。
`verified-index.v2` と `search-index.v2` の読み取り時は `fs::symlink_metadata` で通常ファイルであることを確かめ、シンボリックリンクであれば読まずに無視して `current.zip` 本体の検証や再構築へフォールバックする。
[ADR 0082](adr/0082-separate-catalog-dir-from-state-dir.md)

出力側は `Library::check_licenses_for` で出力の用途を確かめ、選んだ項目の ID、SHA-256、フェイス番号を保持する。
`Library::search_details_for` と `Library::check_licenses_for` は、macOS の使用許諾契約を根拠にする結果も返す。
`Library::prepare_output_font` は、出力直前にその版を読み直し、SHA-256 とフェイス番号が選択時の値と一致することを確認する。
版が変わった場合は `font_changed` を返す。
用途の判定を通った場合は、検査したフォントのバイト列と、用途に使える添付文書を返す。
macOS 同梱フォントの PDF 埋め込みでは、`check_licenses_for` と同じ規則で判定する。
サブセットが許可された場合は、`PreparedFont::selection_basis()` に `MacosSla` を返し、対象フェイスのデータを用意する。
出力側は `font().face` を使い、取得したバイト列から対象フェイスのサブセットを生成する。[ADR 0023](adr/0023-prepare-macos-fonts-for-pdf-subsetting.md)
出力側は、返されたバイト列の対象フェイスを使って成果物を作る。[ADR 0018](adr/0018-read-embedded-licenses-for-system-and-imported-fonts.md)

## 合成フォント

`compose::Recipe` は、六つの文字種の設定と、個々の Unicode 文字を指定する特例文字セットを TOML から読み込む。
同じ文字を含む特例文字セットが複数ある場合は、最後のセットを使う。
`CharacterClass::from_indesign_2027` は、InDesign 2027 の実機で確かめた 12,496 文字の分類を返す。
特例文字セットと分類表で選べない文字は、後の「絵文字の文字種」の節の規則で決まらなければ、全文字種で同じ設定を使う場合に処理できる。設定に差がある場合は、該当する Unicode 符号位置を返す。
[InDesign の調査](research/2026-12-05-indesign-composite-fonts.md)

`Library::compose_preflight` と `Library::compose_preflight_with_mode` は、構成フォントとライセンス原文の SHA-256、ライセンスの組み合わせ、出力名、埋め込み制限を確認する。
判定結果には、構成フォントの版、適用したライセンス、添える文書、確認事項が含まれる。
生成できる組み合わせは、確認済みの OFL 1.1 同士と、確認済みの MIT 同士である。OFL の予約名の宣言を確認できない場合や、生成名が予約名に抵触する場合は停止する。
OS フォントと取り込んだフォントでは、埋め込みライセンスを元のフェイスから確かめる。私用契約が付いた取り込みには確認事項を返す。元ファイルが選んだ版と一致するか、書き出し前に照合する。[ADR 0018](adr/0018-read-embedded-licenses-for-system-and-imported-fonts.md)
[ADR 0011](adr/0011-compose-font-files.md)

管理下のフォントの合成は、取得時に検証したフォントと文書のバイト列を合成前検査と書き出しに使う。
公開 API に `Source` を直接渡した場合は、渡されたフォントと文書を照合する。
[ADR 0065](adr/0065-reuse-verified-composition-inputs.md)

macOS と Linux の `ktav compose RECIPE --to DIR [--virtual]` は `Library::compose_with_mode` を呼び、実体モードでは CFF を含む場合は OTF、含まない場合は TTF を生成する。`--virtual` を付けた仮想モード（`Library::compose_virtual`）では物理フォントファイルを生成せず、`virtual-composite.toml`、`composition.json`（`kind: "virtual"`）、および `notices/` を出力する。仮想モードでは改変禁止（`ND`）ライセンス、macOS 同梱フォント、異なるライセンスの混在、および RFN 衝突を許容し、利用不可フォント・ライセンス未確認・用途不許諾のみを出力ディレクトリ作成前に拒否する。[ADR 0080](adr/0080-virtual-composite-fonts.md)
字形、送り幅、サイドベアリングは漢字書体の units per em に換算する。中央基準の指定では換算後の元の送り幅を保つ。
一つの書体を既定値で丸ごと使う構成では、字形番号とレイアウトを保持する。
字形を再構成する場合は、縦メトリクスを出力する。
絵文字の書体のほかの構成フォントの `GSUB` は、後の「GSUB の機能」の節のとおりに持たせる。
入力に再構成で保持できないレイアウト表や置換があれば、該当する機能を示して停止する。
`BASE`、`GDEF`、`GPOS` は、後の「位置の調整とベースライン」の節のとおりに持たせ、`kern`、`JSTF`、`MATH` は持たせずに停止する。

出力ディレクトリには実体モードで `font.ttf` または `font.otf`、仮想モードで `virtual-composite.toml` が入り、両モード共通で `kind` を記録する `composition.json` とライセンス文書を置く `notices/` が入る。`Library::compose` 等の戻り値は `ComposeResult`（旧 `Export` のエイリアスあり）である。
すべての検証が終わった時点で新しいディレクトリを公開する。出力先がすでにある場合はエラーを返す。

合成フォントでは、入力にある FontForge のタイムスタンプテーブル `FFTM` を取り除く。
入力が `FFTM` を含む場合は、一つのレコードがファイル内の28バイトを指し、先頭のビッグエンディアン32ビット整数が版番号 1 であることを検査する。
条件を満たさなければ `unsupported_composite_font` を返す。
絵文字の技術判定にも同じ条件を適用する。
`composition.json` の入力ハッシュは、`FFTM` を含む原本の SHA-256 である。
[ADR 0058](adr/0058-accept-fontforge-timestamps-in-composition.md)

合成は、構成フォントの表と CFF の輪郭を sofel で読む。
面は `sofel_read::sfnt::Sfnt` で開き、受けるファイルの形は、版が `0x00010000`、`OTTO`、`true` の sfnt と、コレクションである。
CFF の輪郭は `sofel_read::cff::charstring::decode` で 16.16 の固定小数点の精度のまま得るので、小数の制御点を保つ。
GSUB の文脈つきの置換と連鎖の文脈つきの置換の format 1 と 2 で、Coverage か ClassDef のオフセットが null のとき、指す先を読めないとき、表の format が 1 か 2 でないときは、誤りにする。
sofel はこれらを空の表として読むが、置き換えの前と同じく誤りにするためである。
フォントを読めないときの誤りの文言は、sofel の誤りの文字列を含む。
[ADR 0040](adr/0040-read-fonts-with-sofel.md)

### 絵文字の文字種

合成設定は、六つの文字種のほかに、省ける文字種 `emoji` を持てる。
`emoji` は六つの文字種と同じくフォント ID と調整値 (サイズ、ベースライン、垂直比率、水平比率) を持ち、`characters` と `scale-from-center` を書くと `invalid_recipe` を返す。
以下では、`emoji` に指定した書体を絵文字の書体と呼ぶ。
一つの書体を既定値で丸ごと使う構成の条件には、`emoji` も含む。
[ADR 0031](adr/0031-add-emoji-class-to-composite-recipes.md)

絵文字の文字種の対象は、Unicode 18.0.0 の `emoji-data.txt` で `Emoji` か `Emoji_Component` を持ち、六つの文字種の分類表に無い 1,521 個の符号位置である。
`CharacterClass::in_emoji_class` は、この固定した表で対象かどうかを返す。
絵文字の書体が六つの文字種と特例文字セットのどれにも使われていないときは、絵文字の書体の `cmap` からは対象の文字だけを集める。
そのため、絵文字の書体だけが持つ私用領域の文字や分類表の文字は、出力に入らない。

`compose_ttf::allocate` は、各文字の設定を次の順に決め、先に当てはまったものを使う。

1. その文字を含む最後の特例文字セット。
2. 六つの文字種の分類表。
3. `emoji` があり、文字が絵文字の文字種の対象で、絵文字の書体にその字形があるときは、`emoji` の設定。
4. `CharacterClass::from_indesign_2027_emoji` が返す、InDesign で絵文字の書体を割り当てて測った 1,315 文字の文字種 (漢字 1,313、全角記号 2)。`emoji` が無くても働く。
5. 六つの文字種の設定がすべて等しいときは漢字の設定。等しくないときは `composition_class_unverified` を返す。

以下では、3 で設定を決めた文字を絵文字の文字と呼び、4 の 1,315 文字の表を絵文字の測定の表と呼ぶ。
決めた書体にその字形が無いときは、`composite_glyph_missing` を返す。
[測った文字種の一覧](research/2026-12-07-indesign-emoji-classes.tsv)

絵文字の書体の元のグリフは、出力では一つのグリフになり、`emoji` の調整値を受ける。
二つの絵文字の文字が同じ元のグリフを引くときも、出力の `cmap` は同じ一つのグリフを指す。
このグリフの縦書き用の字形は、文字の字形と同じ条件で作り、`vert` と `vrt2` に登録する。

出力の `cmap` は、`Emoji` を持ち、絵文字の書体に字形があり、出力にある文字について、U+FE0F との組を format 14 のサブテーブルに載せる。
format 14 の記録には二つの種類がある。
既定の記録は、その組が `cmap` の文字の字形と同じ字形であることを表す。
既定でない記録は、その組の字形のグリフを直接に指す。
絵文字の文字の組は既定の記録にし、ほかの文字の組は絵文字の書体のその字形を指す既定でない記録にする。
U+FE0E との組と、絵文字の書体の format 14 の記録は、出力に載せない。
絵文字の書体の format 14 が既定でない記録か、U+FE0E と U+FE0F のほかの異体字セレクターの記録を持つときは、その記録を示して停止する。
ほかの構成フォントの format 14 は受けつけない。

絵文字の書体の `GSUB` の `ccmp` は、出力の `ccmp` に持たせる。
受けつけるルックアップの型は 1、2、4、5、6、7 で、型 7 は中の型として扱う。
出力に持たせるのは、絵文字の文字の字形と前の段落の記録の字形から、型 1、2、4 の規則をたどって行きつくグリフだけを入力にした規則である。
以下では、このグリフの集合を絵文字のグリフと呼ぶ。
型 5 と型 6 の規則は、各位置からこのグリフの集合に無いグリフを除き、どの位置も空にならないものを、連鎖文脈置換の形式 3 で持たせる。
出力の `GSUB` のスクリプトとルックアップの並びは、後の「GSUB の機能」の節のとおりである。
絵文字の書体の `GSUB` が `ccmp`、`vert`、`vrt2` のほかの機能、0 でないルックアップのフラグ、ほかの型のルックアップ、FeatureVariations のどれかを持てば、該当するものを示して停止する。

U+FE0F を省いた並びのために、`compose_ttf` は連鎖文脈置換と単一置換のルックアップを作り、絵文字の書体の `ccmp` より前に置く。
対象は、前の段落で既定でない記録を載せた文字 c である。
c は、次の文脈で絵文字の書体の字形に置き換わる。

| 文脈 | c の条件 |
| --- | --- |
| 直後が ZWJ (U+200D) で、その次が要素の字形である | 無い |
| 直前が ZWJ で、その前が要素の字形である | 無い |
| 直後が U+20E3 である | `#`、`*`、`0`〜`9` のどれかである |
| 直後が肌の色の修飾子 (U+1F3FB〜U+1F3FF) である | `Emoji_Modifier_Base` を持つ |

要素の字形は、`Emoji` を持つ絵文字の文字の字形と、対象の文字のテキストの字形と、対象の文字の絵文字の字形のどれかである。
文脈は、並びの左から順に、前の位置を置き換えた後の並びで判定する。
文脈の ZWJ、U+20E3、修飾子が絵文字の文字でないときは、その行の規則を作らない。
置き換えた字形は、絵文字の書体の合字の規則の入力になる。
sofel のシェイパーで、U+FE0F を付けた並びと省いた並びが同じグリフになることを確かめている。

出力のグリフの数が 65,535 を超えるときは、その数を示して停止する。
`emoji` を書いた合成設定では、`composition.json` に `emoji` の設定と、表の Unicode の版を `emoji_unicode_version` として記録する。
`emoji` を書かず、構成フォントの `cmap` と特例文字セットに絵文字の測定の表の文字が無い合成設定では、出力と `composition.json` に、この節の規則は何も加えない。

### カラーグリフ

構成フォントは、カラーグリフのテーブルを持てる。
カラーグリフのテーブルは、`COLR` と `CPAL`、`CBDT` と `CBLC`、`sbix`、`SVG ` である。
以下では、これらのテーブルを持つ書体をカラーの書体と呼び、カラーの書体のグリフのうちカラーグリフのテーブルに字形の記録を持つものをカラーの字形と呼ぶ。
カラーの書体は、どの文字種と特例文字セットに指定しても同じに扱い、字形を再構成する経路で合成する。
[ADR 0032](adr/0032-carry-color-glyphs-in-composite-fonts.md)

一つの合成設定に使えるカラーの書体は一つまでである。
二つ以上あるときは、それらのフォント ID を示して停止する。
`CBDT` か `sbix` を持つ書体は、`glyf` も `CFF ` も持たなくてよく、そのグリフは出力では輪郭の無いグリフになる。
次の書体は、該当するテーブルや値を示して停止する。

- `COLR` が ItemVariationStore、DeltaSetIndexMap、変数の形式の描画の指示、ClipBox の形式 2 を持つ。
- `COLR` があり `CPAL` が無い。`CBDT` と `CBLC` の片方だけがある。
- `EBDT`、`EBLC`、`EBSC`、`bdat`、`bloc` を持つ。この停止は、カラーの書体でない構成フォントにも当てはまる。

出力には、文字から届くグリフに加えて、そのカラーの字形が参照するグリフを含める。
文字から届くグリフは、文字ごとに作る字形と、絵文字のグリフと、それらの縦書き用の字形である。
後の「GSUB の機能」の節の区画のグリフの集合の写しも、文字から届くグリフに含める。
参照で加えるグリフは、次の表のとおりに作る。

| 形 | 参照 | 参照で加えるグリフ | 字形の座標 |
| --- | --- | --- | --- |
| `COLR` 版 0 | Layer の記録 | 参照する側の調整値と向きごとに一つ | 参照する側と同じ変換 |
| `COLR` 版 1 | PaintGlyph | 元のグリフ一つにつき一つ | 元の書体の座標のまま |
| `COLR` 版 1 | PaintColrGlyph | 元のグリフ一つにつき一つ | 元の書体の座標のまま |
| `sbix` | `dupe` のデータ | 元のグリフ一つにつき一つ | 漢字書体の em への換算だけ |
| `SVG ` | 同じ文書の `glyph<番号>` の要素 | 文字から届かないグリフを、元のグリフ一つにつき一つ | 漢字書体の em への換算だけ |

参照で加えるグリフは、増えなくなるまで同じ規則で加え、文字から届くグリフの後に番号を振る。
参照で加えるグリフは、出力の `cmap`、format 14、`GSUB` から指さない。
元のグリフが文字から届くグリフと同じでも、参照で加えるグリフは別の出力のグリフになる。
出力のグリフの数が 65,535 を超えるときは、その数を示して停止する。

出力のカラーグリフのテーブルは、グリフの番号を出力の番号に付け直して作り直す。
カラーの字形の記録は出力のグリフごとに作り、元のグリフ一つから二つ以上の出力のグリフを作ったときは、それぞれが記録を持つ。
テーブルごとの扱いは次のとおりである。

| テーブル | 付け直すもの | 保つもの |
| --- | --- | --- |
| `COLR` 版 0 | BaseGlyph の記録と Layer の記録の `glyphID`。記録を並べ直す | レイヤーの順と `paletteIndex` |
| `COLR` 版 1 | BaseGlyphPaintRecord、PaintGlyph、PaintColrGlyph の `glyphID`、ClipList の範囲、使う LayerList の番号 | 描画の指示のグラフと、その中の値 |
| `CPAL` | 無い | テーブルのバイト列 |
| `CBLC`、`CBDT` | 索引。出力のグリフごとに一つの索引の小表を作る | ストライクの `ppemX`、`ppemY`、色の深さ、フラグ、線のメトリクス、画像のバイト列、画素のメトリクス |
| `sbix` | 出力のグリフの数に合わせた `glyphDataOffsets`、`dupe` のグリフの番号 | ストライクの `ppem` と `ppi`、`dupe` のほかのデータのバイト列、ヘッダーのフラグ |
| `SVG ` | 記録の範囲、文書の中の `glyph<番号>` の識別子 | 文書のほかのバイト列 |

出力の `COLR` は、版 1 の記録を持つときは版 1 で、持たないときは版 0 で書く。
出力の `COLR` 版 1 は、出力のグリフが使う描画の指示と LayerList の項目だけを持つ。
出力の `CBLC` は、出力のグリフのビットマップを持つストライクだけを持つ。
`SVG ` の記録は、出力のグリフごとに一つの範囲を持つ。
gzip の SVG 文書は展開し、出力には平文で持たせる。
文字から届くグリフを持たない SVG 文書は、出力に持たせない。

カラーの字形には、アウトラインの字形と同じ em の換算と調整値を当てる。
以下では、漢字書体の em への換算と調整値を合わせたアフィン変換を、字形の変換と呼ぶ。
形ごとの当て方は次のとおりである。

- `COLR` 版 0: レイヤーのグリフのアウトラインに、参照する側の字形の変換を当てる。
- `COLR` 版 1: 文字から届くグリフの根の描画の指示を、字形の変換を持つ PaintTransform (形式 12) で包む。PaintColrGlyph が指すグリフは包まず、その ClipBox も変えない。文字から届くグリフの ClipBox には字形の変換を当て、箱が広がる向きに整数へ丸める。
- `CBDT`、`sbix`: ビットマップと画像は変えない。
- `SVG `: 要素の `transform` の先頭に、字形の変換を y 軸が下向きの座標に直した `matrix(...)` を加える。参照で加えたグリフの要素には、漢字書体の em への換算だけの `matrix(...)` を加える。

次の場合は、該当するグリフや値を示して停止する。

- ビットマップか画像を持つ文字から届くグリフの調整値で、サイズ、垂直比率、水平比率が 100% でない、またはベースラインが 0% でない。
- `sbix` の書体の units per em が漢字書体と違い、出力に含めるグリフの `originOffsetX` か `originOffsetY` が 0 でない。
- 出力に含めるグリフの SVG 文書の `svg` 要素が、`viewBox`、`width`、`height` のどれかを持つ。
- 出力に含めるグリフの SVG 文書が、`#glyph<番号>` の形で glyph の要素を参照する。
- SVG 文書を持つ元のグリフ一つから、二つ以上の出力のグリフを作る。調整値の違う文字が同じグリフを引く場合と、縦書き用の字形を作る場合がこれに当たる。

出力を公開する前に、カラーグリフのテーブルのグリフの参照が、すべて出力にあるグリフを指すことを確かめる。
カラーの書体がある合成設定では、`composition.json` の `color` に、カラーの書体のフォント ID (`font`) と、出力に持たせたカラーグリフのテーブルの名前 (`tables`) を記録する。
カラーの書体が無い合成設定では、出力と `composition.json` に、この節の規則は何も加えない。
ライセンスの判定は変わらず、カラーグリフのテーブルは書体のフォントファイルの一部として同じ判定に従う。

### 位置の調整とベースライン

字形を再構成する合成では、構成フォントの `BASE`、`GDEF`、`GPOS` を受けつけ、出力に持たせる。
`GSUB` の扱いは前の「絵文字の文字種」の節と後の「GSUB の機能」の節で決め、一つの書体を既定値で丸ごと使う構成は変わらない。
構成フォントがどれもこれらの表を持たないときは、出力はこの節の規則で何も変わらない。
[ADR 0034](adr/0034-carry-base-and-gpos-in-composite-fonts.md)

出力の `GPOS` は、区画ごとに作る。
区画は、構成フォントのフェイスと調整値 (サイズ、ベースライン、垂直比率、水平比率、中央基準) の組で、文字から届く出力のグリフと、その縦書き用の字形と、絵文字の書体の `ccmp` で加えるグリフが属する。
「GSUB の機能」の節の区画のグリフの集合の写しも、その区画に属する。
カラーの字形の参照で加えるグリフと、グリフ 0 は、どの区画にも属さない。
元のグリフ一つから区画の中で作った出力のグリフ (横向きと縦向きなど) を、その元のグリフの写しと呼ぶ。

各区画は、その書体の `GPOS` のすべてのルックアップを、元の順のまま、その区画の写しだけに絞って持つ。
規則が元のグリフを指すときは、出力ではその区画のすべての写しを指し、対の調整は写しのすべての組に広げる。
区画に写しの無いグリフを指す規則と、位置のどれかが空になる文脈の規則は除く。
そのため、出力の規則は二つの区画のグリフをまたがず、欧文と和文のあいだや、同じ書体で調整値の違う文字のあいだは調整されない。
区画は属するグリフの最小の番号の順に並べ、出力のルックアップはすべて拡張ルックアップで書く。

スクリプトと言語システムは、各区画が単独の書体と同じルックアップを選ぶように作る。
出力のスクリプトは構成フォントのスクリプトの和に `DFLT` を加えたもので、各書体はタグ、`DFLT`、`dflt`、`latn` の順に探したスクリプトの下の言語システムを使う。
言語システムは、言語のタグ、`dflt`、既定の言語システムの順に選ぶ。
一つの言語システムで同じタグの機能を二つ以上の区画が加えるときは、一つの機能の記録にまとめる。
単独の書体の選び方を再現するのは、テキストの言語のタグが一つのときである。

`GPOS` の値と座標には、規則が当たる出力のグリフの字形の変換を当てる。

- XPlacement と XAdvance には x の倍率を、YPlacement と YAdvance には y の倍率を掛ける。
- アンカーには、ずらしの量を含めた字形の変換を当て、形式 1 にする。
- `palt`、`vpal`、`halt`、`vhal` の単一の調整は、シェーピングで調整を当てた後の送りの枠を字形の変換で写し、出力のグリフの送りの枠になるように値を決める。中央を基準に伸縮しない区画では、倍率を掛けた値と同じになる。
- Device の表は除き、値は直列化するときに整数に丸める。

出力の `GDEF` は、構成フォントのどれかが `GDEF` を持ち、かつ、出力が `GPOS` か `GSUB` を持つときに、版 1.2 で作る。
構成フォントのどれも `GDEF` を持たないときは、出力に `GDEF` を作らない。
[ADR 0036](adr/0036-unify-composite-gsub-construction.md)
GlyphClassDef は元のグリフのクラスを付け、GlyphClassDef を持たない書体の区画では、一般カテゴリーが Mn で既定で無視できる文字でない文字のグリフをマーク (3)、ほかを基底のグリフ (1) にする。
縦向きの写しと置換で加えるグリフのクラスは、「GSUB の機能」の節の規則で付ける。
MarkAttachClassDef は区画と元のクラスの組ごとに新しい番号を付け、MarkGlyphSetsDef は区画ごとに写しの集合をつなぐ。
`GPOS` のルックアップのフラグのマークの種類と MarkFilteringSet も、同じ番号に付け直す。
`GSUB` のルックアップのフラグも、同じ番号に付け直す。
LigCaretList はカレットの x に字形の変換を当てて形式 1 にし、AttachList は持たせない。

出力の `BASE` は、漢字の文字種の書体 (基準書体) の `BASE` だけから作り、基準書体が `BASE` を持たないときは持たない。
`icfb` と `icft` には漢字の文字種の字形の変換を当て、横の軸では横向きの変換の y の部分、縦の軸では縦向きの変換の x の部分を使う。
ほかのタグの値は変えない。
座標はすべて形式 1 にし、MinMax は持たせない。

次の場合は、該当する書体と表を示して停止する。

- `GPOS` の FeatureVariations、`GPOS`、`GDEF`、`BASE` の VariationIndex、`GDEF` と `BASE` の ItemVariationStore がある。
- 決まりにない形式のルックアップやサブテーブルがある。
- 一つの言語システムで、二つ以上の区画が必須の機能を持つ。
- 一つのスクリプトの新旧の二つのタグ (`deva` と `dev2` など) を、別々の構成フォントが使う。
- 代替の送りの機能 (`palt`、`vpal`、`halt`、`vhal`) のルックアップが、単一の調整でないか、ほかの機能や文脈の規則からも使われる。
- 換算した値が 16 ビットの範囲を超えるか、マークの種類のクラスが 255 を超える。
- 一つの出力のグリフに二つのクラスが当たる。
- 出力が `GPOS` を持ち、`GPOS` を持たない書体の区画に、シェーパーがマークにする文字 (一般カテゴリーが Mn で、既定で無視できる文字でないもの) が届く。

### GSUB の機能

字形を再構成する合成では、どの合成設定でも、絵文字の書体のほかの構成フォントの `GSUB` のすべての機能を、区画ごとに出力に持たせる。
`GSUB` を持たない書体の区画は、元のルックアップを持たない区画として扱う。
区画と写しは、前の「位置の調整とベースライン」の節で定義したものである。
[ADR 0035](adr/0035-carry-gsub-features-in-composite-fonts.md)
[ADR 0036](adr/0036-unify-composite-gsub-construction.md)

区画のグリフの集合は、その区画に割り当てた文字の、元の書体の `cmap` のグリフから始めて、次の規則で増えなくなるまで加えたものである。

- 対象のルックアップは、元の書体のどれかのスクリプトと言語システムのどれかの機能から届くものと、文脈置換が呼ぶものである。
- 型 1、2、3、4 の規則は、入力のグリフがすべて集合にあるとき、出力のグリフを加える。型 3 では、すべての代わりのグリフを加える。
- 型 8 の規則は、前後の文脈によらず、入力のグリフが集合にあるとき、代わりのグリフを加える。
- 型 5 と型 6 は、グリフを加えない。

絵文字の書体の区画のグリフの集合は、`emoji` の調整値の区画では前の「絵文字の文字種」の節の絵文字のグリフ、ほかの区画では割り当てた文字の `cmap` のグリフだけである。

区画のグリフの集合の各グリフは、出力に写しを一つ持つ。
ただし、ベースラインが 0% でないか、中央を基準に伸縮する調整値の区画 (縦向きの写しを作る区画) では、横向きと縦向きの二つの写しを持つ。
同じ区画の二つの文字が同じ元のグリフを引くときは、出力の `cmap` は同じ一つの写しを指す。
出力のグリフの数が 65,535 を超えるときは、その数を示して停止する。

出力の `GSUB` は、区画ごとに、その書体の `GSUB` のすべてのルックアップを、元の順のまま、区画のグリフの集合に絞って持つ。

- 型 1、2、3、4 の規則は、入力と出力のグリフの写しがすべてあるものを残す。
- 型 5、6、8 の規則は、各位置から写しの無いグリフを除き、どの位置も空にならないものを残す。型 5 と型 6 は連鎖文脈置換の形式 3 で書き、呼ぶルックアップを同じ区画のものに付け直す。
- 拡張のルックアップは中の型として扱い、出力のルックアップはすべて拡張のルックアップで書く。規則の無いルックアップは、空のサブテーブルを一つ持つ。

縦向きの写しを作る区画では、どのルックアップも、横向きの写しどうしの規則と、縦向きの写しどうしの規則の両方を持つ。
さらに、横向きの写しを同じ元のグリフの縦向きの写しに置き換える単一置換のルックアップ (向きの置換) を一つ作り、出力のすべての言語システムの `vert` と `vrt2` に登録する。
絵文字の書体の区画は、前の「絵文字の文字種」の節の決まりのまま、縦書き用の字形への単一置換を `vert` と `vrt2` に登録する。
書体が `vrt2` を持たないときは、`vrt2` にも `vert` の字形を登録する。

出力の LookupList は、次の順に並べる。

1. 前の「絵文字の文字種」の節で `compose_ttf` が作る連鎖文脈置換と単一置換のルックアップ。前者を出力のすべての言語システムの `ccmp` に登録する。
2. 区画ごとのルックアップのまとまり。区画は、属するグリフの最小の番号の順に並べる。まとまりの中では、向きの置換を最初に置き、その後に元の書体のルックアップを元の順に置く。絵文字の書体の `emoji` の区画では、`ccmp` のルックアップの後に縦書き用の字形への単一置換を置く。

出力の `GSUB` は、この LookupList にルックアップが一つ以上あるときだけ作る。
そのため、絵文字の書体のほかの構成フォントのどれもルックアップを持たず、縦向きの写しを作る区画も、前の「絵文字の文字種」の節のルックアップも無い合成では、出力は `GSUB` を持たない。
[ADR 0036](adr/0036-unify-composite-gsub-construction.md)

スクリプト、言語システム、機能は、前の「位置の調整とベースライン」の節の `GPOS` と同じ規則で作り、`GSUB` と `GPOS` のスクリプトの一覧は別々に作る。
FeatureParams は、出力に持たせない。

GlyphClassDef を持たない書体の区画では、出力の `GDEF` を作るとき、グリフのクラスを次のように付ける。

- 割り当てた文字の `cmap` のグリフは、前の節のとおり、文字から作るクラスにする。
- 型 1、3、8 の規則の出力のグリフは、入力のグリフのクラスにする。
- 型 2 の規則の出力のグリフは、入力のクラスが合字 (2) で出力が二つ以上なら基底のグリフ (1) に、ほかのときは入力のグリフのクラスにする。
- 型 4 の規則の合字のグリフは、二つめからの構成要素がすべてマーク (3) で、最初の構成要素が基底のグリフかマークなら最初の構成要素のクラスに、ほかのときは合字にする。
- 縦向きの写しは、横向きの写しのクラスにする。
- 一つのグリフに二つのクラスが当たるときは、停止する。

絵文字の書体が GlyphClassDef を持たないときは、その `ccmp` の型 1、2、4 の規則にも同じ規則を当てる。

次の場合は、該当する書体とルックアップを示して停止する。

- 構成フォントの `GSUB` を読めない。
- `GSUB` の FeatureVariations がある。
- 型 1〜8 のほかの型のルックアップや、決まりにない形式のサブテーブルがある。
- 一つのスクリプトの新旧の二つのタグを、別々の構成フォントの `GSUB` が使う。
- 一つの言語システムで、二つ以上の区画が `GSUB` の必須の機能を持つ。

## SVG からフォントを作る

macOS と Linux の `ktav font build MANIFEST --to DIR` は、SVG のファイルと、それらを文字に対応させる TOML のマニフェストから、CFF か TrueType の輪郭を持つ OpenType フォントを作る。
Rust のライブラリでは、`glyphs::Manifest::from_path` でマニフェストを読み、`glyphs::build(&manifest, &dir)` で書く。
`build` は、ktav の管理データを読まず、`Library` を使わない。
出力先 `DIR` には、CFF の `font.otf` か TrueType の `font.ttf` を置く。
`build.json` は、マニフェスト、各 SVG とフォントの SHA-256、TrueType または接続形を指定すると、出力名も記録する。
[ADR 0045](adr/0045-build-fonts-from-svg.md)

マニフェストは、`[font]`、`[[glyph]]`、`[[ligature]]`、`[[variation_sequence]]`、`[[alternate]]`、`[[kerning]]`、`[[contextual]]`、`[[axis]]`、`[[master]]`、`[[instance]]`、`[[axis_value]]`、`[[substitution]]`、`[[profile]]` の表と、「レイアウトの表と数式の表」の表を持ち、知らないキーは `invalid_manifest` の誤りにする。
`[font]` の `family` (1 から 255 個の UTF-16 の符号単位) と `version` (`^[0-9]{1,5}\.[0-9]{1,5}$` に合い、整数の部分が 32767 以下) は必須である。
`units_per_em` は 16 から 16384 で既定は 1000、`ascender` は 1 から 32767 で既定は `units_per_em` の 0.88 倍を丸めた値、`descender` は -32768 から 0 で既定は `ascender - units_per_em` である。
`copyright`、`license`、`license_url` は任意で、どれも 1 から 8191 個の UTF-16 の符号単位であり、`license_url` は `http://` か `https://` で始まる。
`[[glyph]]` は、`name`、`svg` (相対パスはマニフェストのディレクトリから解く)、任意の `codepoint` (`U+` に続く 4 から 6 桁の 16 進数)、任意の `advance` (0 から 32767)、任意の `monochrome` (既定は `false`) を持つ。
字形の名前は、ASCII の英字、数字、`.`、`_` だけから成る 1 から 63 文字で、数字と `.` で始まらない。ただし `.notdef` は使え、`codepoint` を持てない。
`[[ligature]]` は、2 個以上の字形の名前の列 `components`、置き換えた後の字形の名前 `glyph`、`liga`、`rlig`、`dlig` のどれかの `feature` (既定は `liga`)、`none` か `word` の `boundary` (既定は `none`) を持つ。
`boundary = "none"` の合字はどこでも当たり、`boundary = "word"` の合字 (語の合字) は語の境界でだけ当たる。
`[font]` の任意の `word_separators` は、語の区切りの文字の列で、既定は `["U+0020"]` である。
各要素は `codepoint` と同じ形で書き、列の中で一意でなければならない。空の列でもよく、対応する字形の無い文字を含んでもよい。
[ADR 0049](adr/0049-apply-ligatures-only-at-word-boundaries.md)

TrueType 輪郭で作るには、`[font]` に `outline = "glyf"` を指定する。
既定の `outline = "cff"` は CFF 輪郭で出力する。
TrueType では、複数の色や透明度を持つ字形を使う場合に `monochrome = true` を指定する。
TrueType の三次曲線は、三次に戻したときに両制御点の各軸の差が 1/4 フォント単位以下になるまで、最大 16 段の分割を行って二次曲線で近似する。
輪郭の座標は最近接整数に丸め、ちょうど中間ならゼロから遠い側の整数を選ぶ。
[ADR 0054](adr/0054-cursive-svg-fonts.md)

TrueType の輪郭は、可変フォントと `overlap = true` のフォントを除き、丸め前後でトポロジーが同じと確認できる場合に書き出す。
曲線の制御点と端点、および直線の端点の列が等しければ、同じ輪郭と判断する。
座標が変わる場合は、各輪郭が自己交差せず、どの輪郭対も交差せず、向きと包含関係が前後で一致すると確認できれば書き出す。
交差がないことは、個々の曲線片の単調性と、制御凸包を外向きに丸めた境界の分離で確認する。
隣り合う曲線片では共有端点でだけ接することを確かめる。
分割は各曲線片を最大6段とし、各字形で前後それぞれ最大512片まで調べる。
変化が確かめられれば `outline_topology_changed`、どちらにも決められなければ `outline_topology_unverified` を返す。
[ADR 0060](adr/0060-require-verified-topology-for-rounded-outlines.md)

接続形は、輪郭の形式を問わず `[[contextual]]` で指定する。
前後に必要な字形名を読み順で `before` と `after` に列べ、置換する一字形を `input`、置換先の一字形を `replacement` に書く。
前後がともに空の場合、字形名がマニフェストに無い場合、または同じ前後と入力の条件が重複した場合は、ビルドを拒む。
置換は `calt` で合字の後に適用する。
前後の長さの合計が長い規則を優先し、長さが同じならマニフェストで先に書かれた規則を優先する。
OS/2 の `usMaxContext` には、前の字形を含めずに、入力と後の字形を数える。
[ADR 0054](adr/0054-cursive-svg-fonts.md)

異体字は、`[[variation_sequence]]` と `[[alternate]]` の二つの表で書く。
[ADR 0046](adr/0046-add-glyph-variants.md)
`[[variation_sequence]]` は、異体字セレクタで字形を選ぶ異体字シーケンスを一つ足し、三つのキーをどれも必須とする。

- `base`: 基底の文字。`codepoint` と同じ形で書き、出力の cmap の format 12 に載る文字でなければならない。
- `selector`: 異体字セレクタ。U+FE00 から U+FE0F か、U+E0100 から U+E01EF である。
- `glyph`: 選ぶ字形の名前。

`[[alternate]]` は、GSUB の機能で字形を切り替える指定を一つ足し、三つのキーをどれも必須とする。

- `glyph`: 切り替える前の字形の名前。
- `alternate`: 切り替えた後の字形の名前。`glyph` と違う字形でなければならない。
- `feature`: `salt`、`ss01` から `ss20`、`cv01` から `cv99` のどれか。

`[[variation_sequence]]` の `glyph` と、`[[alternate]]` の `glyph` と `alternate` は、`[[glyph]]` の `name` を指し、層の字形は指せない。

二字の組の間の詰めと広げ (カーニング) は、`[[kerning]]` の表で書き、三つのキーをどれも必須とする。
[ADR 0050](adr/0050-kern-pairs-in-svg-built-fonts.md)

- `left`: 組の前の字形の名前。
- `right`: 組の後ろの字形の名前。`left` と同じ字形でもよい。
- `value`: `left` の送り幅に足す値。-32768 以上 32767 以下の 0 でない TOML の整数で、負なら詰め、正なら広げる。整数に等しい浮動小数 (`-40.0` など) は受けない。可変フォントでは、マスターごとの値の表も書ける。

`left` と `right` は、`[[glyph]]` の `name` を指し、合字の字形と異体字の字形も指せる。
層の字形 (`<name>.layer<n>`) は `[[glyph]]` の `name` ではないので、指すと `unknown_glyph` の誤りにする。
`.notdef` を指す組は、マニフェストに `.notdef` の `[[glyph]]` があっても無くても、`invalid_manifest` の誤りにする。
同じ `left` と `right` の組が二つあれば、値が同じでも `duplicate_kerning` の誤りにする。
ktav は、字形の名前から組を補わないので、大文字と小文字が同じ SVG を指す別の字形のときも、組を別々に書く。

出力の字形番号 0 は `.notdef` で、ほかの字形はマニフェストの順に 1 から並び、カラーグリフの層の字形はその後に並ぶ。
マニフェストに `.notdef` が無ければ、送り幅が `units_per_em` の半分で、太さ `max(1, round(units_per_em / 20))` の枠の形の `.notdef` を作る。

SVG のファイルは sofel-svg の `file::parse` で読み、[ADR 0045](adr/0045-build-fonts-from-svg.md) の表の要素と属性だけを受ける。
受ける要素は、ルートの `svg` (`viewBox` が必須)、`g`、`defs`、`use`、`path`、`rect`、`circle`、`ellipse`、`polygon`、`polyline`、`linearGradient`、`radialGradient`、`stop` である。
`fill-rule` は `nonzero` だけを、`stroke` は `none` だけを、`opacity` は `1` だけを受ける。
`text`、`clipPath`、`mask`、`style` の要素、入れ子の `svg`、勾配の受け継ぎ (`href`)、`fr` などの範囲の外のものは、ファイルのパスと要素か属性の名前を示して `svg_unsupported` の誤りにする。
`fill="none"` の図形、退化した図形 (幅か高さが 0 の `rect`、半径が 0 の `circle` と `ellipse`、点が一直線に並ぶ `path`、`polygon`、`polyline`)、`stop` を持たない勾配で塗る図形は落とす。
ほかの図形で、輪郭の符号つき面積の和が 0 のものは、向きを決められないので `svg_unsupported` にする。

SVG の点 `(x, y)` は、`viewBox` を `(minX, minY, width, height)`、`s = (ascender - descender) / height` として、フォントの点 `((x - minX) × s, descender + (minY + height - y) × s)` に換算する。
`advance` を省いた字形の送り幅は、`width × s` を 0.5 を 0 から遠い方へ丸めた値である。
CFF では、換算した点は丸めずに 16.16 の固定小数点で書き、二次の曲線は三次の曲線に直す。
点の座標が -32768 から 32767 に、隣り合う点の差が -32768 以上 32768 未満に、送り幅や外接の箱から求めた値が `int16` に収まらなければ、`coordinate_out_of_range` の誤りにする。
単色の字形は、図形ごとに符号つき面積の和が正になるよう輪郭の向きをそろえてから、すべての図形の輪郭を一つにまとめる。

CFF の出力は、`CFF `、`OS/2` (版 4)、`VORG`、`cmap`、`head`、`hhea`、`hmtx`、`maxp` (版 0.5)、`name`、`post` (版 3)、`vhea` (版 1.1)、`vmtx` を持つ。
`cmap` は、(3, 1) の format 4 に基本多言語面の符号位置を小さい順に 65535 バイトに収まる分だけ、(3, 10) の format 12 にすべての対応を持つ。
`[[ligature]]` があれば、機能ごとに型 4 の lookup を `rlig`、`liga`、`dlig` の順に作り、用字系 `DFLT` と `latn` の既定の言語に登録した `GSUB` を、合成フォントと同じ `write_layout` で書く。
一つの lookup の中では、先頭の字形が同じ合字を `components` の長い順に並べ、同じ長さはマニフェストの順に並べる。
この型 4 の lookup は `boundary = "none"` の合字 (ふつうの合字) だけを持ち、そのような合字の無い機能には作らない。

語の合字は、語の字形の集合 `W` を使う文脈つきの置換にする。
`W` は、出力の字形のうち、次のどれでもないものである。

- `.notdef` と、カラーグリフの層の字形。
- cmap の format 12 で `word_separators` の符号位置に対応する字形。
- `word_separators` の符号位置を `base` とする異体字シーケンスの字形。
- `W` に無い字形を `glyph` とする `[[alternate]]` の `alternate` の字形。この決まりは、`W` に無い字形が増えなくなるまで繰り返して当てる。

そのため、合字の字形のように符号位置を持たない字形も、上のどれにも当たらなければ `W` に入る。
語の境界とは、合字の前の字形と後ろの字形が、どちらも `W` に無いことである。一度に組む字形の列の始めと終わりでは、無い字形を `W` に無いとみなす。
語の合字の `components` に `W` に無い字形があれば、二つ以上の語にまたがり、ほかの語の合字を止めるので、`invalid_manifest` の誤りにする。
[ADR 0049](adr/0049-apply-ligatures-only-at-word-boundaries.md)

語の合字を持つ機能ごとに、その機能に登録する型 6 の lookup と、どの機能にも登録しない型 4 の lookup を一つずつ作る。
型 6 の lookup は、語の合字ごとに、次の三つの format 3 の部分表をこの順に続けて持つ。

| 順 | 前 | 入力 | 後ろ | 置き換えの記録 |
| --- | --- | --- | --- | --- |
| 1 | `W` | `components` の各字形 | 無し | 無し |
| 2 | 無し | `components` の各字形 | `W` | 無し |
| 3 | 無し | `components` の各字形 | 無し | 入力の 0 番目に、呼ばれる型 4 の lookup を当てる |

部分表 1 と 2 は、前か後ろに語の字形があるとき、何も置き換えずに一致し、同じ lookup の後の部分表をその位置で止める。
そのため、部分表 3 は語の境界でだけ当たる。
型 6 の lookup の中では、語の合字を先頭の字形の字形番号の小さい順に並べ、同じ先頭では `components` の長い順に、同じ長さはマニフェストの順に並べる。
呼ばれる型 4 の lookup は、その機能の語の合字をすべて持ち、ふつうの合字の lookup と同じ順に並べる。
GSUB の lookup は、語の合字の型 6 の lookup (`rlig`、`liga`、`dlig` の順)、ふつうの合字の型 4 の lookup、異体字の lookup、呼ばれる型 4 の lookup (`rlig`、`liga`、`dlig` の順) の順に並ぶ。
語の合字を先に当てるのは、音節の合字が先に語の綴りの一部を置き換えると、語の合字が一致しなくなるからである。
[ADR 0049](adr/0049-apply-ligatures-only-at-word-boundaries.md)

`[[variation_sequence]]` があれば、`cmap` に (0, 5) の format 14 を足す。
`glyph` が出力の cmap で `base` に対応する字形と同じ組は既定の対応 (Default UVS) に、違う組は既定でない対応 (Non-Default UVS) に書く。
`[[variation_sequence]]` が無ければ、format 14 を書かない。
[ADR 0046](adr/0046-add-glyph-variants.md)

`[[alternate]]` があれば、合字の lookup の後に、`aalt` の型 3 の lookup を一つと、`feature` ごとに型 1 の lookup を一つずつ、`aalt`、`salt`、`ss01` から `ss20`、`cv01` から `cv99` の順に足す。
`aalt` の lookup は、`glyph` ごとに、その字形の `alternate` をマニフェストの順に、重なりを除いて候補に並べる。
これらの機能も、合字と同じく `DFLT` と `latn` の既定の言語に登録し、同じ `write_layout` で書く。
`[[alternate]]` が無ければ、`aalt` の機能を書かない。
[ADR 0046](adr/0046-add-glyph-variants.md)

`OS/2` の `usMaxContext` は、次の表の当たる行の値の最大で、どの行にも当たらなければ 0 である。

| 当たるもの | 値 |
| --- | --- |
| ふつうの合字 | その `components` の長さ |
| 語の合字 | その `components` の長さに 1 を足した値 |
| `[[alternate]]` が一つでもある | 1 |
| `[[kerning]]` が一つでもある | 2 |
| 接続形 | その `after` の長さに 1 を足した値 |
| `[[lookup]]` | `single`、`multiple`、`alternate`、`adjust` は 1、`pair` は 2、`ligature` は部品の数、文脈の規則は入力と後ろの長さの和、`reverse` は後ろの長さに 1 を足した値。ほかの `kind` は数えない |

語の合字は、型 6 の lookup の部分表で `components` の後ろに語の字形を一つ先読みするので、その一字も数える。組の調整は二つの字形を見るので、2 である。
この値は、出力の `GSUB` と `GPOS` の lookup から、OpenType の仕様の数え方 (連鎖の lookup では入力と先読みの字形の数の和) で求めた値と等しい。
[ADR 0046](adr/0046-add-glyph-variants.md)
[ADR 0050](adr/0050-kern-pairs-in-svg-built-fonts.md)
[ADR 0051](adr/0051-count-lookahead-in-max-context.md)
[ADR 0054](adr/0054-cursive-svg-fonts.md)

`[[kerning]]` があれば、出力に `GPOS` を足す。`[[kerning]]` が無ければ、`GPOS` を書かない。
`GPOS` は、`kern` の機能に登録した lookup を一つだけ持ち、その機能を合字と同じく `DFLT` と `latn` の既定の言語に登録して、同じ `write_layout` で書く。
この lookup は、中の型が 2 (PairPos) の拡張の lookup で、flag は 0 である。
部分表は format 1 で、最初の ValueFormat は `XAdvance` (0x0004)、二つ目の ValueFormat は 0 である。
最初の字形の Coverage と組の集合は `left` の字形番号の昇順に、集合の中の組は `right` の字形番号の昇順に並べる。
部分表が 16 ビットのオフセットに収まらなければ、最初の字形の集合を半分ずつの二つの部分表に分け、収まるまで繰り返す。
`GPOS` は `GSUB` の後に当たるので、合字や異体字に置き換えた後の字形の組にもカーニングが当たる。
[ADR 0050](adr/0050-kern-pairs-in-svg-built-fonts.md)
塗りがすべて同じ単色か、すべて `currentColor` で、実効の不透明度がすべて 1 の字形と、`monochrome = true` の字形は単色の字形になる。
ほかの字形は、図形ごとに層の字形 `<name>.layer<n>` を作り、`COLR` の版 1 の `PaintColrLayers` で文書の順に重ねるカラーグリフにして、色を `CPAL` に書く。
勾配は `PaintLinearGradient` と `PaintRadialGradient` にし、写像が相似でない円形の勾配は `PaintTransform` で包む。

### レイアウトの表と数式の表

マニフェストには、書体の情報の `[font]` のキーと、`[groups]`、`[[lookup]]`、`[[feature]]`、`[gdef]`、`[[baseline]]`、`[[justification]]`、`[math]` の表も書ける。
どれも省け、どれも無いマニフェストの出力は、これらを足す前とバイト単位で等しい。
[ADR 0086](adr/0086-write-layout-and-math-tables-from-manifests.md)

`[font]` の次のキーは、書体の情報を決める。

| キー | 既定 | 書く先 |
| --- | --- | --- |
| `style` | `"Regular"` | 名前 ID 2。名前 ID 4 は、`Regular` ならファミリー名、ほかは「ファミリー名 スタイル名」 |
| `typographic_family`、`typographic_style` | 無し | 名前 ID 16 と 17。片方だけなら誤り |
| `weight`、`width` | 400、5 | `usWeightClass` (1 から 1000) と `usWidthClass` (1 から 9) |
| `italic_angle` | 0 | `post` の `italicAngle` と `hhea` のキャレットの傾き。-90 より大きく 90 より小さい数で、右に傾く書体は負である |
| `fixed_pitch` | `false` | `post` の `isFixedPitch` |
| `panose` | 10 個の 0 | `panose`。0 から 255 の整数 10 個 |
| `x_height`、`cap_height` | 0 | `sxHeight`、`sCapHeight` (0 から 32767) |
| `underline_position`、`underline_thickness` | `units_per_em` の -0.075 倍、0.05 倍 | `post` の下線の位置と太さ |

名前 ID 6 は、`Regular` ではないとき、ファミリー名の PostScript 名に、空白を除いたスタイル名をハイフンでつなぐ。
PostScript 名に使えない文字があるか 63 文字を超えるときは、`Ktav-` にファミリー名とスタイル名のハッシュを続ける。
太字のビットは `style` が `Bold` か `Bold Italic` のとき、斜体のビットは `Italic` か `Bold Italic` のときか `italic_angle` が 0 でないときに、`fsSelection` と `macStyle` に立てる。
`fsSelection` の `REGULAR` は、`style` が `Regular` で斜体のビットも立たないときに立てる。

`[groups]` は、集合の名前から字形の名前の列への対応である。
字形の名前の列には `"@名前"` で集合を書け、書いた所に集合の字形を順に並べる。
集合は別の集合を含めるが、循環は `invalid_manifest` の誤りにする。

`[[lookup]]` は、一意な `name` (字形の名前と同じ規則)、`kind` と、`kind` ごとの規則を持つ。

| `kind` | 表と型 | 規則のキー |
| --- | --- | --- |
| `single` | GSUB 1 | `map = { a = "a.sc" }`。同じ数の字形を持つ集合どうしの対応 `"@lower" = "@small"` も書ける |
| `multiple` | GSUB 2 | `map = { ffi = ["f", "f", "i"] }` |
| `alternate` | GSUB 3 | `map = { a = ["a.alt1", "a.alt2"] }` |
| `ligature` | GSUB 4 | `rules = [{ components = ["f", "i"], glyph = "f_i" }]` |
| `context` | GSUB 5 | `rules = [{ input = [[…]], apply = […] }]` |
| `chain` | GSUB 6 | `rules = [{ before = [[…]], input = [[…]], after = [[…]], apply = […] }]` |
| `reverse` | GSUB 8 | `rules = [{ before = [[…]], map = {…}, after = [[…]] }]` |
| `adjust` | GPOS 1 | `values = { a = { x = 0, y = 0, x_advance = 0, y_advance = 0 } }` |
| `pair` | GPOS 2 | `pairs = [{ left = […], right = […], first = {…}, second = {…} }]` |
| `cursive` | GPOS 3 | `anchors = { a = { entry = [x, y], exit = [x, y] } }` |
| `mark_to_base` | GPOS 4 | `marks = { grave = { class = "top", anchor = [x, y] } }`、`bases = { a = { top = [x, y] } }` |
| `mark_to_ligature` | GPOS 5 | `marks` と、部品ごとの位置の列 `ligatures = { f_i = [{ top = [x, y] }, {}] }` |
| `mark_to_mark` | GPOS 6 | `marks` と `bases` |
| `position_context` | GPOS 7 | `context` と同じ |
| `position_chain` | GPOS 8 | `chain` と同じ |

位置の値と座標は、-32768 以上 32767 以下の整数で、省いた値は 0 である。
`before`、`input`、`after` は、位置ごとの字形の集合の列で、どれも読み順に書く。
`apply` は、入力の位置 (0 から) と、同じ表の lookup の名前の組 `{ at = 0, lookup = "名前" }` の列で、空なら何も変えずに一致する。
合字と文脈の規則は書いた順に試し、最初に一致した規則だけを当てる。
文脈の規則は、一つずつ format 3 の部分表にする。

`pair` の組は、`left` と `right` がどちらも一字なら PairPos の format 1、ほかは format 2 で書き、一字ずつの組を優先する。
クラスは、同じ組に現れる字形をまとめて作る。
二つのクラスの組が同じ字形の組を動かすときは、クラスに分けられないので `invalid_manifest` の誤りにする。
`second` が 0 でない組は、ほかの組と別の部分表に書く。二つ目の値を持つ部分表に一致すると、組版の処理が二つ目の字形を飛ばすからである。
16 ビットのオフセットに収まらない部分表は、収まるまで半分に分ける。

`ignore` (`bases`、`ligatures`、`marks` の列)、`right_to_left`、`[gdef]` の名前を指す `mark_class` と `mark_set` は、どの lookup にも書ける。`mark_class` と `mark_set` は同時に使えない。
すべての lookup は拡張の lookup として書き、今までの表が作る lookup、`[[lookup]]`、`[[substitution]]` の順に並べる。
どの機能も指さない lookup も書く。

`[[feature]]` は、1 から 4 文字の ASCII の印字文字の `tag` と、lookup の名前の列 `lookups` を結ぶ。
`scripts` の既定は `["DFLT", "latn"]`、`languages` の既定は `["dflt"]` である。
タグは、`[[baseline]]` と `[[justification]]` のものも含めて、4 文字に足りなければ後ろを空白で埋める (`TRK` など)。
GSUB と GPOS の lookup が混ざるときは、両方の表に機能を書く。
lookup の無い機能は、`size` なら GPOS に、ほかは GSUB に書く。
今までの表が作る機能と同じタグの機能は、一つにまとめる。
既定でない言語のシステムには、その言語の機能と、同じ用字系の `dflt` の機能のうち、その言語に無いタグのものを登録する。
`required = true` の機能は必須の機能にし、一つの言語のシステムの一つの表に二つあれば `invalid_manifest` の誤りにする。

機能のパラメータは、`ss01` から `ss20` では `label`、`cv01` から `cv99` では `label`、`tooltip`、`sample`、`parameters`、`characters` (`codepoint` と同じ形の列)、`size` では `size` に書く。
`size` の `design`、`from`、`to` はポイントで、0.1 刻みである。`design` だけを書くか、`subfamily` (1 以上)、`name`、`from`、`to` もすべて書く。
文字列は、名前 ID 256 から順に `name` に書く。

`GDEF` は、`[[lookup]]`、`[[feature]]`、`[gdef]` のどれかがあるときに書く。
字形のクラスは、`[gdef]` の `bases`、`ligatures`、`marks`、`components` に挙げたもの、`mark_to_*` の `marks` の結合文字、`kind = "ligature"` の置き換え先の合字、`.notdef` を除いた残りの基底の字形の順に決める。
`[gdef]` は、`mark_classes`、`mark_sets`、昇順の座標の列 `carets`、昇順の点の番号の列 `attach_points` も持つ。

`[[baseline]]` は、`axis` (`horizontal` か `vertical`)、`script`、`default`、`values`、任意の `min` と `max` を持ち、`BASE` を作る。
同じ軸のほかの用字系だけが持つ基準の線は、空のオフセットにする。
`[[justification]]` は、`script`、任意の `language`、`extenders`、`priorities` (`shrink_enable`、`shrink_disable`、`extend_enable`、`extend_disable`) を持ち、`JSTF` を作る。
`extenders` は用字系に一つなので、同じ用字系の二つの表が違う列を持てば `invalid_manifest` の誤りにする。

`[math]` は `MATH` を作る。
`constants` には、`axisHeight` のような OpenType の仕様の名前で定数を書き、書かない定数は 0 にする。知らない名前は `invalid_manifest` の誤りにする。
`[[math.glyph]]` は、`name`、`italic_correction`、`accent`、`extended`、四隅の `kern`、`vertical`、`horizontal` を持つ。
`kern` の隅は、昇順の `heights` と、それより一つ多い `values` を持つ。
`vertical` と `horizontal` は、`variants` と `assembly` (`{ glyph, start, end, extender }` の列) を持ち、大きさは丸めた字形の箱の高さか幅である。
`min_connector_overlap` は `[math]` に書く。

可変フォントは、`[[axis]]` で軸を、`[[master]]` で軸の上の点ごとの SVG を足して作る。
可変フォントを書けるのは `outline = "glyf"` だけで、ほかは `invalid_manifest` の誤りにする。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

- `[[axis]]`: `tag` (英字で始まる 4 文字の ASCII の英数字)、`name`、`min`、`default`、`max` が必須である。任意の `map` は、軸の値の対 `[入力, 出力]` の列で、`avar` に書く。`min`、`default`、`max` は自分自身に対応し、`map` に書かなくてもよい。任意の `hidden` は、軸を隠す印を立てる。
- `[[master]]`: `name`、`location` (軸のタグと値の表)、`svg` (ディレクトリ) が必須で、`sparse` と `metrics` は任意である。`name` は字形の名前の文字に `-` を足したもので、`default` は使えない。
- `[[instance]]`: `name` と `location` の名前付きの組み合わせを `fvar` に足す。
- `[[axis_value]]`: `axis`、`value`、`name` と、任意の `elidable`、`linked` を `STAT` に足す。

`location` に書かない軸は、既定の値になる。
マスターは、どの軸でも既定、最小、最大の値のどれかに置き、すべての軸が既定の点と、ほかのマスターと同じ点には置けない。
既定の点の SVG は `[[glyph]]` の `svg` で、マスターの SVG は、マスターの `svg` のディレクトリから同じ相対パスで読む。
マスターに SVG が無ければ `svg_unreadable` の誤りにするが、`sparse = true` なら、その字形へのそのマスターの差を 0 とする。
マスターの送り幅は SVG の `viewBox` から求め、`advance` を持つ字形はどのマスターでも同じ送り幅にする。
`metrics` は、`x_height`、`cap_height`、`underline_position`、`underline_thickness` の値を持ち、書かない値は変化しない。
既定の点の値は、`[font]` の同じ名前のキーの値か、その既定である。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

軸を持つマニフェストの字形は単色に限り、輪郭は、直線と二次の曲線だけで描き、マスターの間で輪郭の数、区間の数と種類をそろえる。
三次の曲線か弧があるか、そろわなければ、字形とマスターの名前を示して `incompatible_masters` の誤りにする。
可変フォントの輪郭は、トポロジーを確かめずに座標を最近接整数に丸める。
静的なフォントでも、`[font]` に `overlap = true` を書けば、TrueType の輪郭のトポロジーを確かめない。
TrueType の字形の最初の点には、どのフォントでも `OVERLAP_SIMPLE` を立てる。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

可変フォントには、`fvar` と `STAT` を必ず、`avar` を `map` があるとき、`gvar` と `HVAR` をマスターがあるとき、`MVAR` をメトリクスに差があるときに書く。
`gvar` は、差がすべて 0 の組を除き、すべての点の差を書く。
二つ以上の軸を動かすマスターの差は、その点に効くほかのマスターの差の和を引いた残りである。
軸、名前付きの組み合わせ、軸の値の名前は、機能の文字列に続けて `name` の 256 以上の番号に書く。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

`[[kerning]]` の `value`、`[[lookup]]` の位置の値と座標、`[gdef]` の `carets` の座標は、`{ default = -60, black = -90 }` のように `default` とマスターの名前ごとの値で書ける。
書かないマスターの差は 0 とし、`carets` はどのマスターでも昇順でなければならない。
差は `GDEF` の `ItemVariationStore` に書き、`GPOS` と `GDEF` から `VariationIndex` で指す。
差があれば、`[[lookup]]`、`[[feature]]`、`[gdef]` のどれも無くても `GDEF` を書く。
`BASE` と `MATH` の値は、マスターごとには書けない。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

`[[substitution]]` は、軸の範囲で字形を切り替える。
`conditions` は軸のタグから最初と最後の値の対への対応、`map` は `kind = "single"` の lookup と同じ対応で、どちらも必須である。
`tag` は `rvrn` か `rclt` で、既定は `rvrn` である。
範囲は両端を含み、すべての条件が当たるものを書いた順に探して、`tag` を問わず最初の一つだけを当てる。
条件は `GSUB` の `FeatureVariations` に、置き換えは末尾の lookup に書く。
機能は、`GSUB` のすべての用字系と言語に登録する。`DFLT` も `latn` も無ければ、この二つを足す。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

`[[profile]]` は、一つのマニフェストから取り出すフォントの形を決め、`--profile NAME` か、ライブラリの `Manifest::profile(name)` で選ぶ。
`--profile` を省くと、`[font]` のとおりに、すべての機能を持つフォントを作る。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

| キー | 省いたとき | 意味 |
| --- | --- | --- |
| `name` | 必須 | マスターの `name` と同じ文字の規則の名前 |
| `family`、`style`、`width`、`outline` | `[font]` の値 | `[font]` の同じ名前のキーの代わりに使う。`family` か `style` を書けば、`[font]` の `typographic_family` と `typographic_style` は使わない |
| `weight` | `location` の `wght`、無ければ `[font]` の値 | `usWeightClass`。1 から 1000 |
| `location` | 無し | 軸を値に固定する |
| `static` | `false` | `true` なら、残りの軸も既定の値に固定する |
| `features`、`drop_features` | 無し | 残す機能か、外す機能のタグ。同時には書けず、マニフェストに無い機能は誤りにする。`rvrn` と `rclt` は、`features` に書かなくても残し、`drop_features` でだけ外す |
| `drop_tables` | 無し | 外す表。`GDEF`、`BASE`、`JSTF`、`MATH`、`STAT` |

固定した軸では、丸めた差に軸の係数を掛けて既定の値に足し、和を最近接整数に丸める。
軸が残れば、残る軸の既定の点と各マスターの点で丸め、その間の差を書く。
固定した値に合わない `[[instance]]` と、固定した軸の `[[axis_value]]` は書かない。
すべての軸を固定すると、可変の表を持たない静的なフォントになる。`outline = "cff"` のプロファイルは、すべての軸を固定しなければならない。
可変の値の差が残るときに `GDEF` を外すと、`invalid_manifest` の誤りにする。
`[[substitution]]` は、固定した軸の条件を先に調べ、当たらないものを捨てる。
残った軸の条件があれば、その条件だけを `FeatureVariations` に書き、無ければ条件の無い機能として書く。
条件は、軸の値を `fvar` と `avar` の計算で正規化した値で比べる。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

機能を外したプロファイルは、残した機能か `JSTF` から届く lookup だけを書く。`apply` で呼ばれる lookup も届くものに数える。
字形は、`cmap` と、残した lookup、`[[substitution]]`、`MATH`、`JSTF` から届くものだけを残し、残した字形では当たらない規則を外す。
機能を外さないプロファイルは、すべての lookup と字形を残す。
外した lookup が決めていた字形のクラスは、`GDEF` に残す。
機能が無くなった用字系は、`DFLT` の機能が当たらないように、空のまま残す。
外した `[[substitution]]` が当たる範囲では、後の `[[substitution]]` も当てない。
`aalt` は `[[alternate]]` から作るが、一つの機能として残すか外すかを選べ、残せば、外した機能の字形も候補に持つ。
残した機能か `JSTF` の lookup の規則がどれも届かない字形を要るときは、その規則と字形を残す。
語の字形の集合 `W` は、機能を外す前の `[[alternate]]` から決めるので、語の合字の当たる場所は変わらない。
`build.json` の `manifest` は絞った後のマニフェストで、`profile` に選んだプロファイルを記録する。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

公開の前に、出力を読み直して字形の数、cmap、異体字シーケンス、送り幅、GSUB の合字と異体字の lookup、語の合字ごとの型 6 の lookup の三つの部分表と呼ばれる型 4 の lookup の合字、`GPOS` の組の集合、「レイアウトの表と数式の表」の表の値がマニフェストと合うかを確かめ、`sofel_validate::validate` で検証する。
合わないか、指摘が一つでもあれば、公開せずに `invalid_output` の誤りにする。
書き出しは、一時ディレクトリに作ってから `renameat` の `NOREPLACE` で公開する。
誤りのコードは次のとおりで、どの誤りでも出力先に何も作らない。

| コード | 起きるとき |
| --- | --- |
| `invalid_manifest` | TOML として読めない、知らないキーがある、値が範囲の外にある、必須のキーが無い、字形の名前か層の字形の名前が規則に合わない、`.notdef` が `codepoint` を持つ、`selector` が異体字セレクタの範囲の外にある、`[[alternate]]` の `feature` が表に無い、`glyph` と `alternate` が同じ字形を指す、`boundary` が表に無い値、`word_separators` の要素が範囲の外か重なる、語の合字の `components` に `W` に無い字形がある、`[[kerning]]` の `left` か `right` が `.notdef`、`value` が 0 か整数でない、「レイアウトの表と数式の表」の決まりに合わない、軸、マスター、プロファイルの値が決まりに合わない |
| `duplicate_glyph_name` | 字形の名前が重なる (層の字形の名前を含む) |
| `duplicate_codepoint` | 二つの字形が同じ符号位置を持つ |
| `unknown_glyph` | 合字、異体字、カーニング、接続形、レイアウトの表と数式の表の指定が無い字形の名前を指す |
| `duplicate_ligature` | `components` が同じ合字が二つある。`feature` や `boundary` が違っても誤りにする |
| `base_not_mapped` | `[[variation_sequence]]` の `base` が出力の cmap に載らない |
| `duplicate_variation_sequence` | 同じ `base` と `selector` の組が二つある |
| `duplicate_alternate` | 同じ `feature` に同じ `glyph` の切り替えが二つある |
| `duplicate_kerning` | 同じ `left` と `right` の組が二つある |
| `unknown_lookup` | `[[feature]]`、`apply`、`[[justification]]` が無い lookup を指す |
| `duplicate_lookup` | 同じ `name` の `[[lookup]]` が二つある |
| `duplicate_feature` | 同じ用字系と言語に、同じ `tag` の `[[feature]]` が二つある |
| `svg_unreadable` | SVG のファイルか XML を読めない。`viewBox` が無いか、幅か高さが正でない |
| `svg_unsupported` | 範囲の外の要素や属性の値がある、勾配の写像が特異である、符号つき面積の和が 0 の図形がある |
| `coordinate_out_of_range` | 換算した値が範囲に収まらない |
| `unknown_profile` | `--profile` の名前がマニフェストに無い |
| `incompatible_masters` | 軸を持つマニフェストの字形に三次の曲線か弧があるか、輪郭がマスターの間で対応しない |
| `curve_too_complex` | TrueType の三次曲線を 16 段で分割しても近似の誤差が上限を超える |
| `outline_topology_changed` | TrueType への変換で輪郭のつぶれ、向き、包含関係、交差順の変化を検出した |
| `outline_topology_unverified` | TrueType の輪郭のトポロジーを丸め前後で確認できない |
| `too_many_glyphs` | 層を含めた字形の数が 65535 を超える |
| `too_many_layers` | 一つのカラーグリフの層が 255 個を超える |
| `layout_overflow` | `GDEF`、`BASE`、`JSTF`、`MATH` が 16 ビットのオフセットに収まらない、`GSUB` か `GPOS` が `write_layout` のオフセットと大きさに収まらないか、lookup の部分表が 16 ビットのオフセットに収まらない |
| `invalid_output` | 読み直した出力がマニフェストと合わないか、`sofel_validate::validate` が指摘を返す |
| `destination_exists` | 出力先がすでにある |

ktav は、生成したフォントのライセンスを確かめず、`license` と `license_url` を書いたとおりに名前の表に書く。
生成したフォントを合成フォントの構成フォントに使うには、`ktav import` で取り込み、ライセンスの文書を添える。

合成フォントの `cmap` の format 14 も、この節の一般の format 14 の書き手で書き、出力のバイト列は前と変わらない。

## 既存のフォントを編集する

macOS と Linux の `ktav font edit MANIFEST --to DIR` は、ktav の管理データにあるフォントを元に、字形を編集したフォントを作る。
Rust のライブラリでは、`glyphs::edit::EditManifest::from_path` でマニフェストを読み、`Library::edit_preflight(&edit)` がライセンスを確かめ、`Library::edit_font(&edit, &dir)` が書く。
編集は、字形の輪郭の置き換え、字形の追加、メトリクスの変更、文字の対応の削除、異体字の追加の五つである。
[ADR 0047](adr/0047-edit-glyphs-of-existing-fonts.md)

### マニフェスト

マニフェストは、`[source]`、`[font]`、`[[replace]]`、`[[glyph]]`、`[[metrics]]`、`[[unmap]]`、`[[variation_sequence]]`、`[[alternate]]` の表を持つ。
どの表でも、知らないキー、範囲の外の値、必須のキーが無いことは `invalid_manifest` の誤りにする。
キーは次のとおりである。

| 表 | キー |
| --- | --- |
| `[source]` | `font` (必須): 元のフォントのフォント ID。フェイスは記録したフェイスを使う |
| `[font]` | `family` (必須、1 から 255 個の UTF-16 の符号単位)、`version` (任意、「SVG からフォントを作る」の `version` と同じ範囲)、`ascender` (任意、1 から 32767、既定は元の `sTypoAscender`)、`descender` (任意、-32768 から 0、既定は元の `sTypoDescender`) |
| `[[replace]]` | `target` (必須、`U+` か `gid:` の形だけ)、`svg` (必須)、`advance` (任意、既定は元の送り幅)、`monochrome` (任意、既定は `false`) |
| `[[glyph]]` | `name` (必須、「SVG からフォントを作る」の字形の名前の規則に従い、`.notdef` は使えない)、`svg` (必須)、`codepoint` (任意)、`advance` (任意、既定は `viewBox` の幅に「SVG からフォントを作る」の換算の倍率 `s` を掛けて丸めた値)、`monochrome` (任意) |
| `[[metrics]]` | `target` (必須)、`advance` (任意)、`left_side_bearing` (任意、-32768 から 32767)。`advance` と `left_side_bearing` の少なくとも一つが要る |
| `[[unmap]]` | `codepoint` (必須) |

送り幅は、`CFF ` のフォントでは 0 から 32767、`glyf` のフォントでは 0 から 65535 である。
著作権の表示とライセンスは編集できず、元の名前 ID 0、13、14 を残す。
`[[variation_sequence]]` と `[[alternate]]` のキーは、「SVG からフォントを作る」と同じである ([ADR 0046](adr/0046-add-glyph-variants.md))。

字形の参照は三つの形を持つ。
`U+` に続く 4 から 6 桁の 16 進数は、元の cmap でその文字に対応する字形を指す。
`gid:` に続く 10 進数は、元のフォントの字形番号を指す。
それ以外は、マニフェストの `[[glyph]]` の `name` を指す。
`[[metrics]]` の `target` と、異体字の `glyph` と `alternate` はこの三つの形を受け、`[[replace]]` の `target` は前の二つだけを受ける。
元の cmap に無い文字、元の字形の数以上の番号、無い名前は `unknown_glyph` の誤りにする。

### 編集の決まり

`[[replace]]` は字形番号を変えずに輪郭を置き換え、`[[glyph]]` は元の字形の後にマニフェストの順に字形を足す。
カラーグリフの層の字形は、足した字形の後に並ぶ。
`[[metrics]]` の `advance` は送り幅だけを変え、`left_side_bearing` は輪郭を横に動かして、外接の箱の左端をその値にする。
同じ字形に `[[replace]]` と `[[metrics]]` があれば、置き換えの後にメトリクスを変える。
`[[unmap]]` は cmap からその文字の対応と、その文字を基底とする異体字シーケンスを消し、字形は消さない。

次の入力は誤りにする。

- 同じ字形を二つの `[[replace]]` か二つの `[[metrics]]` が指すか、同じ文字を二つの `[[unmap]]` が指す: `duplicate_edit`。
- `[[unmap]]` の文字が元の cmap に無い: `not_mapped`。
- `[[glyph]]` の `codepoint` が、`[[unmap]]` で消していない元の cmap の文字である: `duplicate_codepoint`。
- 輪郭の空の字形か、`glyf` のフォントの複合の字形に `left_side_bearing` を指す: `invalid_manifest`。

`glyf` のフォントでは、編集する字形を部品として直接か間接に指す複合の字形も形が変わる。
そのような複合の字形は、字形の頭の外接の箱だけを書き直し、ほかのバイト列を写す。
`hmtx` の左のサイドベアリングは外接の箱の左端との差を、`vmtx` の上のサイドベアリングは外接の箱の上端との和を、元と同じに保つ。
部品の記録の旗 `USE_MY_METRICS` (その部品の送り幅を複合の字形の送り幅にする旗) を持つ部品の送り幅が変われば、その複合の字形の送り幅も同じ値にする。
`glyf` のフォントで動かした単純な字形は、命令を落とす。

SVG の座標は、「SVG からフォントを作る」の式で、`ascender` と `descender` に `[font]` の値か元の `sTypoAscender` と `sTypoDescender` を使って換算する。
置き換えた字形と足した字形に `vmtx` があれば、縦の送りは `ascender - descender`、上のサイドベアリングは `ascender` から字形の上端を引いた値にし、元に `VORG` があれば縦の原点を `ascender` にする。
元の `OS/2` と `hhea` の縦のメトリクスは変えない。

### 受けるフォント

元のフォントは、`glyf` か `CFF ` の輪郭を持つ sfnt である。
次のフォントと編集は、`unsupported_source` の誤りにする。

- `CFF2` か `fvar` を持つ。
- cmap に Unicode の部分表 ((3, 10)、(0, 4)、(0, 6)、(3, 1)、(0, 3)) が無い。
- `OS/2` が無い。
- `sTypoAscender` が 0 以下か `sTypoDescender` が正で、`[font]` が `ascender` と `descender` の両方を持たない。
- `sbix` を持つフォントに字形を足す。
- 元の `GSUB` を合成フォントの `read_layout` で読めない (`FeatureVariations` を持つ表など)。
- 置き換えかメトリクスの変更の対象の字形か、それを部品として指す複合の字形が、`COLR`、`SVG `、`sbix`、`CBDT` に載るか、`EBDT` と `EBLC` のビットマップを持つ。
- 部品の位置を点の番号の組で決める複合の字形が、編集する字形を部品として指す。
- 色を持つ SVG を `monochrome = true` 無しで、色の表を持つフォントに足すか置き換える。
- 元のフェイスの `sofel_validate::validate` の指摘に、重大度が `error` のものがある。
- `CFF ` のフォントで、編集しない字形を読めないか、その送り幅が 32767 を超える。

### 出力の形

出力の輪郭の形は元と同じである。
`glyf` のフォントは `font.ttf` に書き、編集の届かない字形のデータは命令を含めてそのまま写す。
SVG の三次の曲線は、fontTools `cu2qu` の手順を移植した近似で二次の曲線にし、許容の誤差は `units_per_em` の 1000 分の 1、区間の数の上限は 100 である。
近似した点は 0.5 を 0 から遠い方へ丸め、`int16` に収まらなければ `coordinate_out_of_range`、100 区間で近似できなければ `approximation_failed` の誤りにする。
`CFF ` のフォントは `font.otf` に書き、全字形を合成フォントと同じ `cff_table` で書き直すので、ヒント、サブルーチン、ROS、CID、字形の名前、`Notice` と `Copyright`、複数の FD、Private DICT の値は失われる。

書き直す表は次のとおりである。

| 表 | 書き直すこと |
| --- | --- |
| `glyf` と `loca`、または `CFF ` | 編集した字形と足した字形の輪郭と、複合の字形の外接の箱。`loca` は短い形に収まらなければ長い形にする |
| `hmtx`、`hhea` | すべての字形の送り幅と左のサイドベアリングの組と、`hhea` の `advanceWidthMax`、`minLeftSideBearing`、`minRightSideBearing`、`xMaxExtent`、`numberOfHMetrics` |
| `vmtx`、`vhea`、`VORG` | 元にあれば、上の決まりのとおりの縦の送りと上のサイドベアリングと縦の原点。`vmtx` はすべての字形に組を書き、`vhea` は `advanceHeightMax`、`minTopSideBearing`、`minBottomSideBearing`、`yMaxExtent`、`numOfLongVerMetrics` を求め直す |
| `cmap` | 元の Unicode の対応に編集を合わせ、「SVG からフォントを作る」と同じ format 4、12、14 で書く。format 14 は元かマニフェストが異体字シーケンスを持つときだけ書く |
| `maxp` | `glyf` のフォントは版 1.0 で字形の数と点や部品の最大を求め直し、命令の値を写す。`CFF ` のフォントは版 0.5 |
| `head` | 全字形の外接の箱、`indexToLocFormat`、`checkSumAdjustment`、`version` があれば `fontRevision` |
| `OS/2` | `xAvgCharWidth`、`usFirstCharIndex`、`usLastCharIndex`、`ulUnicodeRange1` から `4`、`usWinAscent`、`usWinDescent`、版 2 以上の `usMaxContext` |
| `name` | 後の「名前」のとおり |
| `post` | 版 1 と 2 で字形を足せば、版 2 にして足した字形の名前を後に足す。ほかの版は写す |
| `GSUB` | `[[alternate]]` があるときだけ、後の「異体字」のとおり |
| `COLR`、`CPAL` | 色の表を持たないフォントにカラーグリフを足すときだけ |

`hdmx`、`LTSH`、`VDMX`、`DSIG` は出力に含めず、ほかの表はそのまま写す。
`post` の版 2 で、足した字形の名前か層の字形の名前が元の字形の名前と重なれば (版 1 では標準の 258 個の名前と重なれば)、`duplicate_glyph_name` の誤りにする。
層を含めた字形の数が 65535 を超えれば、`too_many_glyphs` の誤りにする。

### 名前

サブファミリーは、元の名前 ID 17 の (3, 1, 0x409) の記録、無ければ名前 ID 2 の同じ記録、それも無ければ `Regular` である。
`Regular`、`Italic`、`Bold`、`Bold Italic` のサブファミリーでは、名前 ID 1 は `family`、2 はサブファミリー、4 は `family` (`Regular` のとき) か `family` と空白とサブファミリーであり、名前 ID 16 と 17 を消す。
ほかのサブファミリーでは、末尾の型 (`Bold Italic`、`Italic`、`Bold`) を除いた残りを `family` の後に付けて名前 ID 1 にし、名前 ID 2 を末尾の型 (無ければ `Regular`)、4 を `family` と空白とサブファミリー、16 を `family`、17 をサブファミリーにする。
名前 ID 3 は `<version>;<PostScript 名>` で、`<version>` は `[font]` の `version` か、元の `fontRevision` を小数点以下 3 桁で書いたものである。
名前 ID 5 は `version` があれば `Version <version>` にし、無ければ元の記録を残す。
名前 ID 18、20、21、25 は消す。
PostScript 名 (名前 ID 6) は、空白を除いた `family` と `-` と空白を除いたサブファミリーをつないだもので、ASCII の英字と数字と `-` のほかの文字を含むか 63 文字を超えれば、`Ktav-` に `<family>-<サブファミリー>` の SHA-256 の先頭 24 桁をつないだものにする。
書き直す名前 ID の記録はすべてのプラットフォームと言語から消し、(3, 1, 0x409) に書き、元にプラットフォーム 1 の記録があれば、Mac Roman で表せる値を (1, 0, 0) にも書く。

### 異体字

元の format 14 の異体字シーケンスは残し、マニフェストの `[[variation_sequence]]` が同じ `base` と `selector` の組を持てば、マニフェストの字形で置き換える。
`base` は、元の対応と編集を合わせた出力の cmap に載らなければ `base_not_mapped` の誤りにする。

`[[alternate]]` があれば、元の `GSUB` を `read_layout` で読み、元の lookup をそのままの番号で書き、その後に [ADR 0046](adr/0046-add-glyph-variants.md) の lookup を足して、合成フォントの `write_layout` で書く。
足した機能は、元のすべての用字系のすべての言語 (既定の言語を含む) に登録し、同じタグの機能があればその lookup の後に加える。
元が `GSUB` を持たなければ、`DFLT` と `latn` の既定の言語に登録する。
`write_layout` は機能の `FeatureParams` を書かないので、`FeatureParams` を持っていた機能のタグを `edit.json` の `dropped_feature_params` に記録する。
元の `GSUB` で、`feature` と同じタグの機能か `aalt` の機能が `glyph` を覆えば、`alternate_conflict` の誤りにする。
機能が字形を覆うとは、その機能が指す lookup のサブテーブル (拡張の lookup の中と、型 5、6、8 を含む) の最初の入力の Coverage がその字形番号を含むことをいう。

### ライセンスと書き出し

書き出しの前に、合成フォントの構成フォントと同じ確かめ (`font_changed`、`fsType`、ライセンスの文書、ライセンスが確かめ済みの OFL 1.1 か MIT であること、OFL の予約名と `family` の語の重なり) を行う。
ktav は OS のフォントを編集しない。
問題が一つでもあれば、書き出さずに `edit_preflight_failed` の誤りを返し、問題のコード (`rfn_unverified`、`reserved_font_name` など) を文言に添える。
`[source]` の `font` が管理データに無ければ `missing_font_source` の誤りにする。
書き出した後も、出力の名前 ID 1、3、4、6、16、18、20、21、25 を予約名と照らし、重なれば `reserved_font_name` の誤りにする。

公開の前に、出力を読み直して、字形の数、cmap、異体字シーケンス、送り幅、編集しない `glyf` の字形のバイト列、`GPOS` と `GDEF`、`GSUB` の元の lookup と足した lookup と登録を確かめる。
さらに出力を `sofel_validate::validate` で検証し、重大度が `error` の指摘か、テーブルと種類の組が元のフェイスの指摘に無い `warning` の指摘があれば、`invalid_output` の誤りにする。
`GSUB` が `write_layout` に収まらなければ `layout_overflow` の誤りにする。

出力先には、`font.ttf` か `font.otf`、`edit.json`、`notices/` を置く。
`edit.json` は、マニフェスト、元のフォントの ID と SHA-256 とフェイスの番号、各 SVG の SHA-256、出力の SHA-256、ライセンスの確かめの結果、`dropped_feature_params` を持つ。
`notices/` には元のフォントのライセンスの文書を置く。
書き出しは、一時ディレクトリに作ってから `renameat` の `NOREPLACE` で公開し、どの誤りでも出力先に何も作らない。
「SVG からフォントを作る」の誤りのコード (`svg_unreadable`、`svg_unsupported`、`too_many_layers`、`duplicate_variation_sequence`、`duplicate_alternate` など) も同じ意味で使う。

### 変更列による一括編集

`Library::inspect_font_for_batch(id)` は、元のフォントの SHA-256、フェイス番号、UPM、名前、文字と字形番号の対応、メトリクス、輪郭を返す。
TrueType の輪郭は曲線上かどうかのフラグを付けた点列、または複合字形の参照と変換を返す。
点列では二つの曲線外の点が続く箇所に暗黙の中点がある。
CFF の輪郭は移動、直線、三次曲線の制御点と閉じる操作を返す。
また、可変軸、字形単位のペア、クラスの条件、文脈の条件、GPOS の軸範囲による機能の置換を返す。
[ADR 0055](adr/0055-batch-font-edits.md)

`Library::edit_font_batch(id, &batch, dir)` は、変更列の原本の SHA-256 とフェイス番号を照合した後、全操作を検証してから別のディレクトリに発行する。
変更列の JSON は `version` に 1、`sha256` に原本の SHA-256、`face` にフェイス番号、`edits` に操作の配列を入れる。
操作の `op` は `addGlyph`、`replaceOutline`、`setAdvance`、`mapCharacter`、`setName`、`setPair` のいずれかとする。
字形の参照は `existing` に元の字形番号、または `added` に先行する操作で追加した字形の名前を入れたオブジェクトとする。
輪郭の点はフォント単位で Y が上に増える座標とし、輪郭ごとに `move` で始め、`line`、`quad`、`cubic` をつなぎ、`close` で閉じる。
新しい字形の送り幅は既定で UPM とし、`setAdvance` で指定できる。

一括編集で新たに変換する TrueType の輪郭は、SVG から作る場合と同じトポロジー検査を通す。
診断には字形番号と原本のファイルパスを含める。
[ADR 0060](adr/0060-require-verified-topology-for-rounded-outlines.md)

元の著作権、製造元、ライセンスの名前レコードを残す。
ファミリー名を保持する場合にも、予約フォント名とライセンスの検査を行う。
操作が空なら、原本と同じバイト列を書き出す。
`setPair` は横組みの `kern` の個別ペアの第一字の `xAdvance` を変える。
固定の `xAdvance` が無い個別ペアは固定の欄を足し、同じ部分表の他のペアに足した欄は 0 にする。
既存の Device または VariationIndex の参照は、[OpenType の PairSet の規則](https://learn.microsoft.com/en-us/typography/opentype/spec/gpos) に従って移し、元の調整を保つ。
対象のペアにクラスや文脈の調整が重なる場合は書き出せない。
発行した `edit.json` の `batch` に元の操作列を記録する。

macOS と Linux の `ktav font batch inspect FONT_ID --json` は、管理下のフォントを `Library::inspect_font_for_batch` と同じ読み方で読み、`FontView` を JSON で返す。
`--variations` と `--glyphs` は、下の「軸の値」と「一部の字形」に書く。
`ktav font batch apply FONT_ID EDITS_JSON --to DIR --json` は、版 1 の変更列 JSON を読み、`Library::edit_font_batch` に渡す。
成功時の JSON では、`font` が発行したフォントのパス、`record` が編集記録のパスを示す。
`--state-dir` で管理データの場所を指定できる。
解析か検査に失敗したときは診断を JSON で標準エラーに出し、原本と出力先を変更しない。
ライブラリが操作番号つきの診断を返したときは、その番号を残す。
[ADR 0061](adr/0061-expose-font-batches-to-cli-clients.md)

#### 基準の値

`FontView` の `metrics` は、フォントの表にある基準の値を持つ。
推定した値は持たず、フォントに無い値は `null` か空の列にする。
値はどれもフォント単位の整数である。
[ADR 0091](adr/0091-report-metrics-and-axis-values-in-batch-inspect.md)

| 欄 | 値 | 値が無いとき |
| --- | --- | --- |
| `x_height`、`cap_height` | OS/2 の `sxHeight` と `sCapHeight` | OS/2 が無い、版が 2 より前、保存された値が 0 のどれかなら `null`。値が 0 なら、MVAR に差分があっても `null` |
| `typo` | OS/2 の `[sTypoAscender, sTypoDescender, sTypoLineGap]` | OS/2 が無ければ `null` |
| `win` | OS/2 の `[usWinAscent, usWinDescent]` | OS/2 が無ければ `null` |
| `hhea` | hhea の `[ascender, descender, lineGap]` | hhea が無いフォントは `unsupported_source` で拒む |
| `vhea` | vhea の、`hhea` と同じ並び | vhea が無ければ `null` |
| `baselines` | BASE の値。要素は `axis` (`horizontal` か `vertical`)、`script`、`tag`、`value` を持つ。横、縦の順で、その中は BASE の表の順に並べる | BASE が無ければ空の列 |
| `cjk` | OS/2 の `ulCodePageRange1` のビット 17 から 21 のどれかが立つか | OS/2 が無いときと版 0 では `false` |

各字形の `vertical_origin` は、VORG が定める縦組みの原点の y 座標である。
VORG が無ければ `null` とする。

#### 軸の値

`ktav font batch inspect` の `--variations LIST` と `Library::inspect_font_for_batch_at(id, &axes)` は、輪郭、送り、サイドベアリング、`metrics` を、渡した軸の値で返す。
`LIST` の書式は `ktav font render` の `--variations` と同じである。
`axis_values` には、すべての軸の値を入れる。
渡さなかった軸は既定値とし、静的なフォントでは空とする。
すべての軸が既定値なら、軸の値を渡さないときと同じ結果を返す。
`sha256`、`face`、`names`、`characters`、`axes`、`pairs` は、軸の値によらず原本のままとする。
[ADR 0091](adr/0091-report-metrics-and-axis-values-in-batch-inspect.md)

受けられない軸の値は診断で拒む。
書式の誤りは `invalid_shape_option` とする。
軸の範囲を外れた値、フォントに無い軸、二度書いた軸、静的なフォントに渡した軸の値は、`invalid_axes` とする。
`ktav font render` は範囲を外れた値を軸の端に寄せるが、`ktav font batch inspect` は寄せない。

`glyf` の可変フォントでは、輪郭、送り、サイドベアリングを、静的なフォントを作るときと同じ計算で求める。
このとき複合字形のフラグは書き直したものになる。
存在しない部品と、32 段を超える部品の連鎖は、`unsupported_source` で拒む。

CFF2 の可変フォントでは、輪郭に軸の値の重みを使い、送りに HVAR と VVAR の差分を足す。
左サイドベアリングには HVAR の `LsbMap` の差分を足す。
`LsbMap` が無ければ、輪郭の左端が既定の軸の値から動いた量を足す。
上側サイドベアリングには VVAR の `TsbMap` の差分を足す。
`TsbMap` が無ければ、縦組みの原点が動いた量を足し、輪郭の上端が動いた量を引く。
輪郭の端は、制御点の端ではなく、曲線そのものの端である。
対応表も輪郭も無い字形では、保存された値のままとする。

ほかの値は、差分を足してから一度だけ整数に丸める。
`vertical_origin` には VVAR の差分を、OS/2 と vhea の値には MVAR の差分を、`baselines` には BASE の差分を足す。
hhea の値には MVAR に対応するタグが無いので、既定のままとする。

#### 一部の字形

`ktav font batch inspect` の `--glyphs LIST` と `Library::inspect_glyphs_for_batch(id, &glyphs, &axes)` は、指定した字形だけを読み、`GlyphsView` を返す。
`LIST` は、`34,3977` のようにグリフ ID をコンマで区切った列である。
`--variations` と組み合わせても、単独でも使える。
[ADR 0091](adr/0091-report-metrics-and-axis-values-in-batch-inspect.md)

`GlyphsView` は `sha256`、`face`、`units_per_em`、`axis_values`、`metrics`、`glyphs` を持ち、`names`、`characters`、`pairs` などの全体の情報を持たない。
`glyphs` には、指定した字形と、それらが部品として直接または間接に使う字形を、グリフ ID の順に一度ずつ入れる。
ほかの字形は、輪郭を読まず、軸の値での計算もしない。

既定の軸の値では、存在しない部品の ID を飛ばし、循環する部品を一度だけたどる。
既定以外の軸の値では、どちらも「軸の値」と同じ診断で拒む。
空の列、数でない値、フォントに無いグリフ ID は、`invalid_glyphs` で拒む。

## フォントファイルを調べる

`ktav font inspect` は `--file` でディレクトリ、`composition.json`、または `virtual-composite.toml` を受け取った場合に `probe::inspect_composite` を呼び、`CompositeInspection`（`kind: "materialized"` または `"virtual"`）を判定して返す。宣言された `kind` と実ファイル構成が矛盾する場合は `inconsistent_composite_artifact` エラーを返す。[ADR 0080](adr/0080-virtual-composite-fonts.md)

`ktav font` の `inspect`、`validate`、`shape`、`render` は、一つのフォントファイルの中身を調べる。
`inspect` はフェイスのメタデータを、`validate` は検証の指摘を、`shape` はシェーピングの結果を出し、`render` はグリフか文字列を PNG に描く。
四つの操作は既定で sofel のライブラリを使い、WASI 版の CLI でも使える。
[ADR 0033](adr/0033-inspect-validate-shape-and-render-font-files.md)

調べる対象は、`FONT_ID` か `--file PATH [--face N]` のどちらか一つで指定する。
`FONT_ID` では、ライブラリが記録と SHA-256 を確かめたバイト列と、記録したフェイスの番号を使う。
カタログのフォントはカタログのアーカイブから読み、キャッシュには取り出さない。
`--file` で `--face` を省くと、`inspect` はすべてのフェイスを、`shape` と `render` はフェイス 0 を調べる。
`validate` は `--face` を取らず、ファイル全体を調べる。
出力の `source` は、フォント ID か `--file` のパスである。

入力の誤りは、決まった順に確かめ、最初に当たった誤りで止まる。
最初に、引数の組み合わせと、整数や `U+XXXX` の値の型と範囲を確かめ、合わなければ終了コード `2` で止まる。
次に、文字列とシェーピングのオプションを確かめ、`invalid_text` か `invalid_shape_option` で止まる。
その後でファイルを読み、読めなければ `font_file_unreadable` で止まる。
`inspect`、`shape`、`render` は、単体の sfnt かコレクションでないファイル、無いフェイスの番号、開けないフェイスを `invalid_font` で止める。
WOFF、WOFF2、gzip などの入れ物と dfont を受けつけるのは `validate` だけである。
`render` は、無いグリフ ID や `cmap` に無い符号位置を `render_failed` で止める。

`inspect` は、フェイスごとに名前、版、PostScript 名、units per em、グリフ数、行の寸法、`fsType`、`cmap` の文字数、アウトラインとカラーのテーブル、可変軸、テーブルの一覧を返す。
加えて、`gsub` と `gpos` のスクリプト、言語システム、機能の参照を返す。
出どころのテーブルが無いか読めない値は、`null` か空の配列にし、操作は止めない。

各フェイスの `emoji` は、絵文字の文字種の表の Unicode の版 `unicode_version` と符号位置の総数 `class_size` を返す。
`mapped` は、`compose` が選ぶ Unicode の `cmap` サブテーブルで、グリフ 0 以外に対応する絵文字の符号位置の数である。
その符号位置のうち、アウトラインのある字形に対応する数を `outline`、カラーの字形に対応する数を `color` に返す。
字形に両方があれば、両方に数える。
対応するテーブルを読めないときは、`outline` または `color` を `null` にする。
WASI、フェイスや `cmap` を読めない場合、または `compose` が使える Unicode サブテーブルが無い場合には、`emoji` 全体を `null` にする。

`emoji.composable` は、`compose` が絵文字の書体として一つのフェイスを受け付けるかを `accepted` で返す。
受け付けないときは、最初に該当した検査の `reason` と `message` を返す。
受け付けるときは、両方とも `null` である。
ほかの書体との組み合わせなど、合成設定に依存する条件は `compose` で検査する。
人が読める出力では、`color` の行の直後に `emoji` の行を表示する。
[ADR 0043](adr/0043-report-emoji-coverage-in-font-inspect.md) を参照。

`emoji.local_preview_backend` は、macOS で Core Text が PostScript 名 `AppleColorEmoji` から解決したシステムフォントの正規化済みパスが、対象のフェイス 0 のパスと等しいときに `"core-text"` を返す。
ほかのフェイスや OS では `null` を返す。
人が読める出力では、利用できる場合に `emoji` の行へ `preview core-text` を添える。
合成への適合は `emoji.composable.accepted` で確認する。
[ADR 0057](adr/0057-preview-apple-color-emoji-on-macos.md) を参照。

`inspect` の人が読める出力は、`--json` の出力と違い、タグの終わりの空白を書かず、値が無いことを `none` で表す。
テーブル、スクリプト、言語、機能のタグは、終わりの空白を除いて書く (`CFF ` は `CFF` と書く)。
値が `null` か空の配列のキーの行は `  <キー>: none` と書くので、人が読める出力では `null` と空の配列を区別しない。
`axes` の要素は `<tag> <min>/<default>/<max>` と書き、数は Rust の `f64` の `Display` の形 (`100`、`0.5` など) にする。
言語システムの行は、必須の機能を `required <tag>` と、機能の配列を `<tag>, <tag>` と書き、両方があれば `; ` でつなぐ。
両方とも無い言語システムの行は `none` で終わるので、どの行も空白で終わらない。
`--json` の出力は、タグを 4 バイトのまま書き、空の配列と `null` を区別する。
[ADR 0037](adr/0037-settle-font-probe-details.md)

`validate` は、指摘ごとにフェイスの番号、テーブル、位置、重大度 (`error` か `warning`)、種類、文、詳しい値を返し、レイアウトの損傷のまとめを添える。
`error` の指摘があれば、結果を標準出力に書いたうえで終了コード `3` を返す。
終了コードは、`0` が成功、`1` が操作を完了できなかった、`2` が使い方の誤り、`3` が検証を終えて `error` の指摘があった、を表す。
終了コード `3` のときは、`--json` を付けても標準エラー出力に何も書かない。

`shape` は、`--text` の文字列を、`--variations` の軸の値か既定のインスタンスで、フォントのユニットでシェーピングする。
各グリフについて、グリフ ID、クラスター (文字の番号)、送り、ずれ、配置位置、グリフの範囲を返す。
配置位置は、前にあるグリフの送りの和にずれを足した値である。
グリフの範囲 `extents` は sofel の `Outlines::glyph_extents` が返した値であり、値が返らないときに限り `null` になる。
そのため、`glyf` のスペースのようにアウトラインを持たないグリフの範囲は、0 のオブジェクトになる。
[ADR 0037](adr/0037-settle-font-probe-details.md)

`--features`、`--direction`、`--script`、`--language` で機能と区切りの性質を指定でき、読めない値は推し量らずに `invalid_shape_option` で止める。
機能の一覧は、`sofel shape --features` と同じく、両端の対になった引用符を外し、`,` と空白で区切り、空の項目を捨てる。
残った各項目を sofel の `Feature::parse` で読み、読めない項目 (`toolong`、`liga=x` など) が一つでもあれば `invalid_shape_option` で止める。
ktav はタグの中身の文字を確かめないので、`!!!` のようにどのルックアップにも当たらないタグも止めない。
CLI の `--features` は、`-liga` のように `-` で始まる値も値として受けつける。
[ADR 0037](adr/0037-settle-font-probe-details.md)

`shape` と、`sofel` のバックエンドの `render` は、`--variations wght=700,wdth=75` で可変フォントの軸の値を受ける。
一覧は、機能の一覧と同じく `,` と空白で区切る。
読めない項目と有限の数でない値はフォントを読む前に、フォントに無い軸のタグは読んだ後に、`invalid_shape_option` で止める。
軸の範囲の外の値は範囲の端に丸め、書かない軸は既定の値にする。
`render` では、`--text`、`--glyph`、`--char` のどれとも組み合わせられる。
ライブラリでは、`Variations::parse` で読んだ値を `shape_at` と `render_at` に渡す。
[ADR 0087](adr/0087-build-variable-fonts-and-profiles.md)

`render` の既定値は `--backend sofel` である。
このバックエンドでは、`--ppem` の大きさで、`--text`、`--glyph`、`--char` のどれか一つを `--output` の PNG に描く。
`--color` を付けないとアウトラインをグレースケールで描き、インクを黒、地を白にする。
`--color` を付けると、カラーのグリフとビットマップのストライクを描き、パレットを `--palette` で選べる。
`--color` を付けた `--text` の画像は、必ず RGBA になる。
描いた画像がすべて地のときは `render_failed` で止まる。
PNG は同じディレクトリの一時ファイルに書いてから名前を変えるので、失敗したときの `--output` は前のままである。

`--backend core-text` は、macOS に付属する Apple Color Emoji のフェイス 0 に対して、空でない `--text` をカラーの PNG に描く。
`--ppem` はポイントサイズで、1 ポイントを 1 ピクセルとして扱う。
シェーピングのオプション、`--variations`、既定以外のパレット指定はエラーになる。
入力を一行としてシェーピングした結果にフォールバックしたランや `.notdef` が含まれれば、出力先を作る前にエラーを返す。
[ADR 0057](adr/0057-preview-apple-color-emoji-on-macos.md) を参照。

公開 API の `ktav_fonts::probe` は、CLI と同じ四つの操作を持つ。
`Target::from_file` と `Library::probe_target` が調べる対象を作り、`inspect`、`validate`、`shape`、`render` がそれを受け取る。
ローカルのプレビューにもフォント ID を使う場合は、`Library::probe_target_with_path` が返すパスを `inspect_at` と `render_core_text` に渡す。
`inspect` と `inspect_at`、`validate`、`shape` の結果は、CLI の `--json` と同じ形式で JSON にできる。
`render` はファイルを書かず、`Image` を返し、`Image::png` が PNG のバイト列を返す。
`Image::pixels` は、`is_color` が `false` なら行の順の被覆率 (0 が地、255 がインク) を、`true` なら行の順の乗算していない RGBA を返す。
その長さは、グレースケールで `width × height`、RGBA で `width × height × 4` である。

CLI と同じ順で入力を確かめるため、`ShapeRequest::check` と `RenderRequest::check` は、`shape` と `render` がフォントを読む前に行う確かめを、フォントを読まずに行う。
二つの `check` は `Target` を引数に取らないので、フォントを読まないことは型で決まる。
返す誤りは、同じ要求を受けた `shape` か `render` がフォントを読む前に返すものと同じであり、誤りが無ければ `Ok(())` を返す。
`shape` と `render` は、`check` を呼ばなくても同じ確かめを行う。
[ADR 0037](adr/0037-settle-font-probe-details.md)

## 依存

ktav は、使う機能が限られ、再実装が容易な依存を外し、使う機能だけを自前で持つ。
再実装したものは次のとおりである。

| モジュール | 置き換えた依存 | 範囲 |
| --- | --- | --- |
| `sha256` | `sha2` | FIPS 180-4 の SHA-256。`Sha256`（`new`、`update`、`finalize`）、`digest`、16 進の文字列 |
| `deflate` | `zip` の圧縮器 | LZ77（ウィンドウ 32 KiB、ハッシュチェーン）と動的ハフマン符号。全体が格納のブロックの列より長くなるときは、格納のブロックの列を出す |
| `zip` | `zip` | 格納と deflate の読み書き、ZIP64、CRC-32 の確かめ。伸長には `sofel-inflate` を使う |
| `tempfile` | `tempfile` | `NamedTempFile`、`TempDir`、`Builder`。Unix の一時ファイルの権限は 0o600 |
| `platform::dirs` | `dirs` | `data_local_dir()`。`HOME` と `XDG_DATA_HOME` だけを読む |
| `base64` | `base64` | RFC 4648 の標準の字母とパディングの `STANDARD.encode` と `STANDARD.decode`。復号は、字母のほかの文字、パディングの誤り、最後のバイトの後の 0 でないビットを誤りにする |
| `gzip` | `flate2` | gzip の伸長。`sofel-inflate` を使い、伸長した列が 1 GiB を超えたら誤りにする |
| `tar` | `tar` | ustar（`prefix` を含む）、pax の `path`、GNU の `L` の名前、base-256 の大きさの読み。ヘッダーのチェックサムを確かめ、`/` で始まる名前と `..` を含む名前を誤りにし、`.` の要素を除く。ディレクトリとリンクは読み飛ばす |
| カタログの URL の確かめ | `http` | `https://`、authority の有無、`@` の有無、使えない文字 |

AArch64 と x86-64 の実行ファイルは、CPU が対応するとき SHA-256 のブロック処理に CPU の命令を使う。
WASI と必要な命令が使えない CPU ではスカラー処理を使い、どの環境でも同じ SHA-256 を返す。
[ADR 0064](adr/0064-accelerate-sha256-on-native-cpus.md)

`zip` の読みは、メンバーごとに圧縮した列と伸長した列の両方をメモリに載せる。
`zip` の書きは、メンバーの中身を書くまでメモリに持ち、一つのメンバーの圧縮前か圧縮後が 4 GiB 以上のときは誤りにする。
ZIP の読みは WASI でも使うので、`sofel-inflate` はすべての対象の依存である。
`tempfile` と `zip` はテストからも使えるように、ライブラリで公開する。

カタログの URL は、空白か制御文字を含むか、authority に ASCII のほかの文字か、`<`、`>`、`"`、`{`、`}`、`|`、`\`、`^`、`` ` `` のどれかを含むと「Invalid upstream URL」になる。
scheme が大文字と小文字を区別せずに `https` でないか、authority が空か `@` を含むと「An upstream archive requires an HTTPS URL」になる。

次の依存は残す。
`clap`、`serde`、`serde_json`、`toml`、`ureq` は、規模が大きいか、マクロや TLS を含む。
`rustix` と `core-foundation` は、再実装すると OS の関数を呼ぶ `unsafe` のコードが増える。
`lzma-rust2` は、Debian の `Packages.xz` と `data.tar.xz` の伸長に使い、LZMA2 と xz のコンテナは規模が大きい。
[ADR 0039](adr/0039-reimplement-small-dependencies.md)

フォントの表の読みと CFF の輪郭の取得には `sofel` を使い、`read-fonts` と `skrifa` には依存しない。
[ADR 0040](adr/0040-read-fonts-with-sofel.md)

## 開発時のプロファイリング

CPU サンプルを採る開発用の実行ファイルは `cargo build --locked --profile profiling --bin ktav` でビルドする。
`profiling` は `release` の最適化設定を継承し、行番号のデバッグ情報を加えてシンボルを残す。
Cargo の既定の出力先では `target/profiling/ktav` にできる。
[ADR 0063](adr/0063-profile-ktav-rust-workloads.md)

macOS の計測では、ktav が使うライブラリとシステムフォント索引を一時ディレクトリに置く。
`--state-dir` でライブラリを指定し、対象の ktav プロセスの `HOME` で索引の保存先を指定する。
次の例は、システムフォントを読み直す検索の CPU サンプルを Xcode Instruments の Time Profiler で採る。

```sh
profile_dir=$(mktemp -d)
mkdir -p "$profile_dir/home"
xcrun xctrace record --template 'Time Profiler' \
  --env "HOME=$profile_dir/home" --output "$profile_dir/search.trace" \
  --launch -- "$PWD/target/profiling/ktav" --state-dir "$profile_dir/state" \
    --json search --source system --refresh-system-index
```

同じ引数で、サンプリングなしの経過時間を別に測る。
索引を再利用する検索では、`--refresh-system-index` を外して同じ計測用の状態で最初に一度検索しておく。
合成では固定したフォントとレシピを使い、試行ごとに新しい出力先を指定する。
計測条件、各試行の値、CPU サンプルの集計、再現手順は `docs/research/` に記録する。

## リリース

Release ワークフローは Linux x86-64、Linux AArch64、macOS Apple silicon の CLI を `cargo build --locked --release --bin ktav` でビルドし、版の照合と `--help` のスモーク検査を経てパッケージを作る。
全ターゲットの単体テストと結合テストは通常 CI で実行する。Linux 2 ターゲットは `clang` と `mold` リンカを使い、キャッシュは `restore-keys` と `sccache` を併用する。
[ADR 0069](adr/0069-split-release-ci-and-speed-up-builds.md)
WASI 向けには `wasm32-wasip1` をビルドし、Wasmtime で `ktav.wasm` が起動し、ローカルカタログを検索できることを確認する。
WASI 版の利用時は、Wasmtime にディレクトリを公開し、ハッシュを検証したカタログ ZIP の保管先を `--state-dir` で指定する。
`ktav font` の四つのコマンドも WASI 版で使える。
ネットワークからのカタログ取得、OS フォント列挙、フォント合成、ワークスペースの個別許可の判定と管理にはネイティブ版を使う。

配布アーカイブは、実行ファイル、`LICENSE`、`README.md`、`THIRD_PARTY_LICENSES/` を一番上に持つ。
`THIRD_PARTY_LICENSES/` は、組み込んだ第三者のコードのライセンス文書を集めたもので、どのターゲットのアーカイブでも同じ中身を持つ。
`MANIFEST.tsv` は、組み込んだものの名前、版かコミット、ライセンスの式、取得元を、タブで区切って一行ずつ書く。
配布 CI の `version` ジョブが `bin/third-party-licenses <出力先>` で一度だけ作り、`build` ジョブがアーカイブに入れる。
`publish` ジョブは、すべてのアーカイブの `THIRD_PARTY_LICENSES/` に `MANIFEST.tsv` があり、中身が同じであることを、公開の前に確かめる。

`bin/third-party-licenses` は、配布するターゲットごとの `cargo tree` から組み込むクレートを求め、クレート、git の依存のリポジトリの根、Rust のツールチェーン、このリポジトリの `licenses/` から文書を写す。
文書の見つからないものがあるとき、出力先がすでにあるときは、終了コード 1 で止まる。
通常 CI の `rust` ジョブも同じスクリプトを動かすので、文書の無い依存を足した変更はプルリクエストで失敗する。

第三者のコードを ktav に移植するときは、ファイルの頭に取得元とライセンスを書き、文書を `licenses/<名前>/` に足す。
`licenses/<名前>/SOURCE` には、取得元のリポジトリ（`repository`）、コミット（`commit`）、ライセンスの式（`license`）を、名前と値をタブで区切って書く。
WASI 版に組み込まれる wasi-libc の文書も `licenses/` に置く。Rust の `wasm32-wasip1` が使う wasi-libc の版が変わったら、文書と `SOURCE` を更新する。
[ADR 0092](adr/0092-ship-third-party-licenses-with-the-cli.md)

Release ワークフローは、版の確認、各ターゲットのパッケージ化、配布アーカイブの SHA-256 検証までにかかった各ジョブの時間を足し、合計 480 秒以内かを確かめる。
計測は各ジョブの最初の計測ステップから始まる。
ランナー割り当て前の待ち時間、キャッシュの保存、Actions へのアーティファクトのアップロード、ジョブ後処理、GitHub Releases への公開は計測の対象外とする。

手動実行では、四つの配布物を Actions から取得できる。版を更新したコミットが `main` に入った後に手動実行すると、配布タグの実行で復元する Rust のビルドキャッシュを用意できる。注釈付きタグの push で、四つのビルドとテスト、チェックサム、予算の検査がすべて成功すると、GitHub Releases にアーカイブと SHA-256 ファイルを添付する。
[ADR 0012](adr/0012-build-and-publish-cli-releases.md)、[ADR 0024](adr/0024-retire-intel-mac-release-artifacts.md)、[ADR 0025](adr/0025-package-the-wasi-cli.md)、[ADR 0029](adr/0029-limit-release-ci-and-cache-rust-builds.md)、[ADR 0056](adr/0056-raise-the-release-ci-budget.md)

配布 CI は、タグの push の実行で満たさなかった確認を、`ci-failure` の GitHub Issue に記録する。
記録する確認は、`version`、`build`、`publish` の三つのジョブの成功、四つのターゲットそれぞれの Rust ビルドキャッシュの復元、同じタグの GitHub Release の公開（`gh release view` の成功）である。
`build` の各ターゲットは、キャッシュの復元の結果を `release-check-<ターゲット>` のアーティファクトに一行で残す。復元の段が成功し、キャッシュが一致したときは `hit`、それ以外は `miss` とする。このアーティファクトは配布物（`ktav-<ターゲット>`）とは別であり、ジョブが失敗しても取り消されなければ残す。
`report-release-check` ジョブは、三つのジョブの結果、キャッシュの結果、GitHub Release を調べ、満たさない確認があれば `bin/report-ci-failure` で Issue を立てるかコメントする。このジョブは ktav のビルド、テスト、計測を動かさない。
予算の超過は、これまでどおり `report-budget` が予算の Issue に記録する。
[ADR 0068](adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)

## CI

`adr` ジョブは `main` への push と pull request で、adr-guard v0.14.0 を使って ADR と変更不可の記録、文書のリンクを検査する（[ADR 0053](adr/0053-update-adr-guard-to-v0.14.0.md)）。文書だけの差分では `rust` をスキップする。ルートの `LICENSE` はテストの入力として扱う。
Rust の検査が必要な場合は、`adr` が成功した後に `rust` で `clang` と `mold` リンカおよび `sccache` を有効にして、整形、依存の確かめ、clippy、ビルド、統合した結合テスト群を含む全テストを実行する。依存の確かめでは、`cargo tree -i` で `read-fonts` と `skrifa` が依存に無いことを確かめる。テストの後に、四つの結果をすべて含む[フォントの一覧](#出力のフォントの一覧)を、版と SHA-256 を固定した cyclonedx-cli で CycloneDX 1.6 として検査する。clippy は既定の lint で動き、警告が一つでもあればジョブが失敗する。Cargo の依存取得物、ビルド出力、`sccache` のキャッシュはキャッシュから復元できる。
実行したジョブの計測時間の合計を 300 秒以内とし、各ジョブのランナー割り当て前の待ち時間を除く。
[ADR 0013](adr/0013-separate-adr-and-rust-ci.md)、[ADR 0029](adr/0029-limit-release-ci-and-cache-rust-builds.md)、[ADR 0038](adr/0038-run-clippy-in-ci.md)、[ADR 0040](adr/0040-read-fonts-with-sofel.md)、[ADR 0069](adr/0069-split-release-ci-and-speed-up-builds.md)、[ADR 0093](adr/0093-write-a-font-bill-of-materials.md)

通常 CI の `main` への push と、配布 CI の配布条件を満たすタグの push または `main` での手動実行で、合計が予算を超えたら GitHub Issue に記録する。通常 CI と配布 CI は別の Issue で追跡する。超過の悪化、回復、回復後の再超過は、開いている Issue にコメントする。
[ADR 0030](adr/0030-report-ci-budget-violations-in-github-issues.md)

配布 CI の確認と定期の fuzz の失敗は、予算の Issue とは別の、`ci-failure` のラベルの Issue に記録する。
記録には `bin/report-ci-failure <release|fuzz> <名前> <失敗の項目のファイル>` を使う。名前は、`release` ではタグの名前、`fuzz` では fuzz の対象の名前である。
失敗の項目のファイルの、空白でない文字を含む各行が一つの項目である。項目が無ければ、スクリプトは `gh` を呼ばずに終わる。
Issue の題は、`release` では `配布 CI の確認の失敗: <名前>`、`fuzz` では `定期の fuzz の失敗: <名前>` とする。本文は、失敗の項目の箇条書き、コミットの SHA、Actions の実行の URL を含む。
題が完全に一致する開いた `ci-failure` の Issue があれば、番号の最も小さい Issue にコメントし、無ければ Issue を作る。このため、Issue はタグか fuzz の対象ごとに一つ開き、同じ対象の失敗はその Issue にコメントとして積もる。
Issue を自動では閉じない。記録された失敗を直し、Issue を閉じるのはメンテナーである。
通常 CI の失敗は Issue にせず、プルリクエストの結果で見る。
[ADR 0068](adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)

通常 CI の Rust テストは、`fuzz/seeds/` と `fuzz/regressions/` にある入力を対象ごとの ktav のパーサーに通す。
定期ワークフローは、月曜と木曜のスケジュールと手動実行で、固定した nightly の libFuzzer を使って各対象を 600 秒テストする。
各対象のジョブは 30 分で打ち切り、正常に終えた実行のコーパスを次の実行に引き継ぐ。
[ADR 0052](adr/0052-fuzz-ktav-input-parsers.md)

定期ワークフローは、スケジュールの実行と `main` での手動実行で、失敗した fuzz の対象を `ci-failure` の Issue に記録する。
各対象のジョブは、取り消されなければ、ジョブの結果（`job.status`）を `fuzz-result-<対象>` のアーティファクトに一行で残す。nightly と cargo-fuzz のインストール、ビルド、実行のどの段の失敗でも、結果は `failure` になる。
`report-fuzz-failure` ジョブは、結果が無いか `success` でない対象ごとに、`bin/report-ci-failure fuzz <対象>` で記録する。30 分の打ち切りで結果を残せなかった対象は、結果が無いので失敗に数える。このジョブは ktav のビルドと fuzz を動かさない。
[ADR 0068](adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)

CI が満たさない結果を Issue に記録する受けいれ条件は、ADR の採択と実装の完了を待たせない。
記録の仕組みは、`ci-failure` の Issue（配布 CI と定期の fuzz）と予算の Issue の二つである。これらで確かめる条件のほかを満たした ADR は、その条件の結果を待たずに `accepted`（後の ADR が変えた ADR では `superseded`）にする。満たさない結果が Issue に記録されたら、メンテナーが直す。
記録の仕組みが無い条件、たとえばベンチマークの記録だけで確かめる条件は、この扱いの外にある。
[ADR 0068](adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)

パーサーのファズテスト導入時の予算確認では、通常 CI と配布 CI を別々に計測する。
各実行の合計を、それぞれの実行で使ったコミットの[予算表](budgets.md)にある上限と照合する。
配布 CI の照合と、キャッシュの復元と GitHub Release の公開の確認は、次の新規リリースのタグの実行で行う。満たさない結果は、予算の Issue と `ci-failure` の Issue に記録され、手で記録する手順は無い。
[ADR 0059](adr/0059-verify-release-budget-on-the-next-release.md)、[ADR 0068](adr/0068-accept-ci-checked-conditions-and-report-failures-in-issues.md)
