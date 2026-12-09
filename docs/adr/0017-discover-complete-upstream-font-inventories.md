# ADR 0017: 配布元の全件一覧から同期する

Status: superseded-pending [{"part":"二度の列挙で比べるもの","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"},{"part":"配布元ごとの列挙","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"},{"part":"I3","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"一覧の取得と記録","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"}]

## 文脈

[ADR 0016](0016-sync-multiple-font-publishers.md) は、ライセンス全文を確かめた三つの配布物を、ktav に固定して一括同期に足す。
配布物を手作業で増やす方法では、配布元が公開するフォントの全体を追えない。
この ADR は、`catalog sync --all` が配布元の一覧を全ページ読んで配布物を見つけ、取得した一覧を記録して同期する方法を決める。

## 調査した事項

次の事実は、2026-12-05 に取得した値である（[配布元の調査](../research/2026-12-05-open-font-catalog-sources.md#自動同期のための一覧)）。

- Adobe と The League の公開リポジトリの一覧を、GitHub から 1 ページあたり最大 100 件で取得した。
  Adobe は 40 件、The League は 20 件で、どちらにも次のページは無かった。
- Font Library は、画面が使う JSON を 24 ページ取得し、応答の総数と、取得した異なるプロジェクト名が、どちらも 1417 件だった。
- Bagnard の詳細データには、配布 ZIP のパスと、配布を識別するハッシュ（`commit.hash`）がある。
- Google Fonts の Git リポジトリには、ファミリーとライセンス文書を対応付けるディレクトリの構成がある。

以前のブランチ（`adr/system-font-licenses` の未コミットの `src/catalog/sync/`）に、この方式の実装がある。
その実装で生成した全件版 `all-1` は 29,404,398,009 バイトだった（[ADR 0026](0026-distribute-large-catalogs-in-parts.md)）。
その実装は、Fontsource の版を `zip-<ZIP の SHA-256>` とし、強い ETag の無い ZIP を見送る。
main の `c95fe3e` に `catalog sync` は無い。

## 実装すること

### 一覧の取得と記録

`catalog sync --all` は、実行のたびに、登録した配布元の一覧を全ページ取得する。
記録は [ADR 0015](0015-sync-upstream-font-catalogs.md) の `upstream.json` の形に従う。

- 一覧を得るために受けた応答は、ページごとに、`publishers` のその配布元の `responses` に一つずつ記録する。
- 版を選んだ配布元（下の表の「版の選び方」）は、選んだ版を `revision` に記録する。
- 配布物は、`entries` に一つずつ記録する。`id` の形は下の表のとおりとする。
- `entries` の `files` の `url` は、[ADR 0015](0015-sync-upstream-font-catalogs.md) のとおり、取得を要求した URL（リダイレクトの前の URL）である。
  Debian では、ミラーと Snapshot のうち取得できたほうの URL を記録する。

`files` に記録するものは、配布物の形で決まる。

| 配布物 | `files` の項目 |
| --- | --- |
| ZIP の配布物（Adobe と The League のリリースの資産、Font Library、Fontsource） | ZIP そのものを一つ。`path` は `null`。取得した後にフォントが無いと分かって見送ったときも記録する |
| ツリーの配布物（Adobe と The League の `.zip` の資産が無いリリース）と Google Fonts | 取得したファイルごとに一つ。`path` はリポジトリの中のパス |
| Debian のパッケージ | `.deb` を一つ。`path` は `null` |
| 見送った配布物で、配布物を取得しなかったもの | 無し（空の配列） |

重複、欠落、ページの取得の失敗、件数の不一致があれば、その一覧を完了した一覧として扱わず、同期を失敗させる。
下の表で「二度の列挙」が「する」の配布元は、全件の列挙を二度行い、下の「二度の列挙で比べるもの」が二度とも一致したときだけ採用する。
`responses` には、一度目の列挙の応答を記録する。
配布版、ライセンス、ファイルの選択に使わない、時刻付きの表示用のメタデータは比較から外し、元の応答には残す。

| 配布元 | 二度の列挙で比べるもの |
| --- | --- |
| Adobe、The League | 公開リポジトリの名前の集合。リポジトリごとの下書きでないリリースのタグの集合。リリースごとの資産の ID、名前、大きさ。ツリーの配布物では、タグが指すコミット ID と、選んだファイルのパスと blob の SHA |
| Font Library | プロジェクト名の集合。プロジェクトごとの `commit.hash` と配布 ZIP の URL |
| Fontsource | ファミリー ID の集合。ファミリーごとの ZIP の URL と強い ETag。npm のパッケージの版 |

`catalog sync --all --inventory FILE` は、一覧を取得せず、`FILE` に記録した一覧から同期する。
`FILE` は、前に `catalog sync` で作ったカタログの ZIP で、その中の `upstream.json` の `format` が `1` のものである。
`upstream.json` の無い ZIP と、`format` が `1` でない `upstream.json`（`format` の無いカタログ版 `2` を含む）は、終了コード 1 の誤りにする。
出力の `upstream.json` の `publishers` と `entries` は、`FILE` のものと JSON の値として等しい。
`exclusion` が `null` のエントリーは、`files` に記録した各 `url` から取得し直し、記録した SHA-256 と照合する。
一つでも、SHA-256 が一致しないか、取得に失敗した（HTTP 404 と 410 を含む）ときは、同期を失敗させる。
収録と見送りは、`FILE` の `exclusion` に従う。
`exclusion` が `null` のエントリーは、取得し直した配布物でライセンスと収録の条件を確かめ直し、結果が記録と食い違えば（見送ることになったときを含む）、同期を失敗させる。
`exclusion` が `null` でないエントリーは、`files` があっても取得し直さず、記録した見送りの理由のまま記録する。
取得し直すのは記録した `url` だけで、Debian のミラーから Snapshot への切り替えはしない。
固定配布物は、[ADR 0016](0016-sync-multiple-font-publishers.md) の ktav の中の登録ではなく、`FILE` の `fixed` のエントリーだけから取得する。
`--inventory` は、`--all` といっしょにだけ指定でき、`--publisher` との併用は引数エラーにする。
同じ結果を作り直すときは、この方法を使う。

### 配布元ごとの列挙

| 配布元（`publisher`） | 版の選び方 | 列挙の単位 | 配布物の `id` | 二度の列挙 |
| --- | --- | --- | --- | --- |
| SIL（`sil`） | 既定のブランチの先頭のコミット ID（[ADR 0015](0015-sync-upstream-font-catalogs.md)） | `families.json` のエントリー | エントリーのキー | しない |
| Adobe（`adobe`）、The League（`theleague`） | 選ばない（`revision` は `null`） | 組織の公開リポジトリを全ページ読み、各リポジトリの下書きでない全リリースを読む。リリースの `.zip` の資産を、一つの配布物とする。`.zip` の資産が無いリリースは、タグが指すコミットのツリーの TTF、OTF、TTC、OTC と対応する文書の組を、一つの配布物とする。`.zip` の資産は、一つのリリースに複数あれば、資産ごとに一つの配布物とする。取得した `.zip` の資産にフォントが無ければ、`id` を `asset:` のまま、取得した ZIP を `files` に記録して見送る。下書きでないリリースが一つも無いリポジトリと、`.zip` の資産が無くツリーにフォントも無いリリースは、`files` を空にして見送りの理由を記録する。資産は `browser_download_url` から取得する | 資産は `asset:<資産の ID>`、ツリーは `tree:<owner>/<repo>@<タグ>`、下書きでないリリースが無いリポジトリは `repo:<owner>/<repo>`、`.zip` の資産が無くツリーにフォントも無いリリースは `release:<owner>/<repo>@<タグ>`。ツリーのコミット ID は `metadata` に記録する | する |
| Font Library（`fontlibrary`） | 選ばない | 一覧のページとプロジェクトの詳細を読み、プロジェクトの配布 ZIP を一つの配布物とする | `<プロジェクト名>@<commit.hash>` | する |
| Google Fonts（`googlefonts`） | 既定のブランチの先頭のコミット ID | git の trees の API（`/repos/google/fonts/git/trees/<コミット ID>?recursive=1`）の応答を `responses` に記録し、`ofl/`、`apache/`、`ufl/` の直下のディレクトリを、一つのファミリーとして一つの配布物とする | `<ライセンスのディレクトリ>/<ファミリー>` | しない |
| Debian（`debian`） | `deb.debian.org` の `dists/stable/Release` の `Date` の時刻 | `dists/stable/main/binary-all/Packages.xz` の索引から、`Section` が `fonts` のパッケージを列挙し、パッケージを一つの配布物とする | `<パッケージ名>_<版>` | しない |
| Fontsource（`fontsource`） | 選ばない | 公式のファミリーの一覧と npm のパッケージの一覧を読み、ファミリーのデスクトップ用 ZIP を一つの配布物とする。強い ETag の無い ZIP は見送る。npm の版と ETag は `metadata` に、ZIP の SHA-256 は `files` に記録する | `<ファミリー ID>` | する |

Git のリポジトリの一覧（SIL、Google Fonts）は、コミット ID で中身が決まるので、二度列挙しない。
Debian は、時刻で決まる索引を読むので、二度列挙しない。

[ADR 0016](0016-sync-multiple-font-publishers.md) の固定配布物と、列挙の配布物が、同じ URL と同じ SHA-256 を指すときは、固定配布物のエントリーで一度だけ収録する。
GitHub のリリースの資産は、`browser_download_url` の形の URL で比べる（[ADR 0016](0016-sync-multiple-font-publishers.md) の固定配布物も同じ形で固定する）。
列挙の側のエントリーは、`files` を記録し、`exclusion` に `duplicate of fixed:<固定配布物の id>` を記録する。
同じ URL で SHA-256 が違うときは、同期を失敗させる。
URL が違う配布物どうしが同じフォントを含むときは、配布物ごとに別のアセットとして収録する（[ADR 0015](0015-sync-upstream-font-catalogs.md) のアセットの識別は URL を含む）。

### ライセンスの検証と種類

どの配布元でも、フォントと同じ配布物に含まれるライセンス全文、著作権表示、適用対象を確かめる。
索引の `license_kind` は、ライセンス全文から次のとおりに決める。

| ライセンス全文 | `license_kind` |
| --- | --- |
| SIL Open Font License 1.1 | `OFL-1.1` |
| MIT License | `MIT` |
| Apache License 2.0 | `Apache-2.0` |
| IPA Font License 1.0 | `IPA` |
| Ubuntu Font Licence、GPL（フォントの例外つきを含む） | `Other` |

全文がどれとも一致しないフォントと、適用範囲が分からないフォントが一つでもある配布物は、配布物ごと見送り、その理由をエントリーの `exclusion` に記録する。
`report` の `excluded_entries` は、見送ったエントリーの数である。
読む側は `license_kind` の無い項目を拒否する（`src/catalog.rs:587`）ので、収録したフォントは必ず `license_kind` を持つ。

### 取得と検証

配布元の SHA-256 か既知の固定値があれば、取得した配布物と照合する。
既知の値が無ければ、取得した配布物を一時ファイルに書いて SHA-256 を計算する。
検証を通ったフォントには、同じ一時ファイルから取り出したフォントとライセンス文書を結び付ける。
配布元、版、ハッシュ、収録したファイルと見送りの理由は、`upstream.json` に残す。
収録したフォントの出所（配布元、版、URL）は、カタログの索引にも残す。

大きな配布物は一時ファイルに書いて完全性を検証する。
Font Library の一覧の照合は、大きな配布物の取得より先に行う。
全配布元のフォント本体を一度にメモリに読み込まず、検証した資産を順にスナップショットに書く。
同期は、利用中のカタログを変えない。

名前解決や接続の一時的な障害、HTTP 408、500、502、503、504、転送の途中の切断では、最初の取得に加えて最大 3 回、1 秒、3 秒、8 秒の間隔を空けて再試行する。
回数は、取得の要求ごとに数える。
二度の列挙のそれぞれの回の取得と、`--inventory` の取得し直しは、別の要求である。
転送の途中で切れたときは、不完全なデータを捨てて、配布物を先頭から取得する。
版やハッシュの不一致、ローカルへの書き込みの失敗、HTTP 404、408、410 のほかの 4xx、HTTP 500、502、503、504 のほかの 5xx は、再試行せず、すぐに同期を失敗させる。
再試行を使い切っても続いたときの失敗と、404 と 410 の見送りは、[ADR 0015](0015-sync-upstream-font-catalogs.md) の「失敗と見送り」のとおりとする。
ただし、Debian のパッケージのファイルをミラーから取得するときは、下の段落のとおり Snapshot を試す。

Debian では、索引が指定するパッケージのファイルを、`deb.debian.org` の公式ミラーから先に取得する。
ミラーが HTTP 404 か 410 を返したか、ミラーへの再試行を使い切ったときは、Debian Snapshot の同じファイルを試す。
Snapshot の時刻は、索引の `Release` の `Date` の時刻と同じか、それより後の最初の取り込みの時刻とする。
Snapshot も 404 か 410 を返したときは、そのパッケージを見送る。
Snapshot でそのほかの失敗が起きたときは、同期を失敗させる。
どちらから取得しても、索引に記録されたパッケージの SHA-256 と照合する。
公開カタログの出所には、その時刻の Snapshot の URL を使い、実際の取得先は `files` の `url` に記録する。
索引（`Release` と `Packages`）は、`deb.debian.org` から取得し、`responses` に記録する。

### 出力の大きさ

全配布元の同期の出力は大きく、以前の実装の `all-1` は約 29.4 GB だった。
README に、出力の大きさと、出力先と一時ファイルの置き場に要る空きの目安を書く。
空きの目安は、実装の後に `catalog sync --all` を動かして測った値とする。

## 実装しないこと

- 公開の一覧から取得できないフォントの推定。
- ライセンスの適用範囲が不明なフォントの収録。
- ローカルに import したフォントの同期。
- WASI の CLI での同期（[ADR 0025](0025-package-the-wasi-cli.md)）。
- Fontsource の WOFF と WOFF2 の収録。用途と出力の形式に応じた対応の範囲を、別に決める。

## 不変条件

- `I1`: `upstream.json` の `entries` には、列挙した配布物が、配布元と `id` の組ごとに一度ずつ記録される。
- `I2`: 同期したフォントから、配布元、版、ファイルと対応する文書のハッシュをたどれる。
- `I3`: ページの欠落、二度の列挙の不一致、資産の SHA-256 の不一致があれば、出力先を作らず、利用中のカタログを変えない。
- `I4`: 収録したフォントは、上の表のどれかの `license_kind` を持つ。
- `I5`: `--inventory` で同期すると、一覧を取得しない。
- `I6`: 取得の試行は、取得の要求ごとに、最初の取得を含めて最大 4 回である。
- `I7`: `--inventory` で同期が成功したとき、出力の `upstream.json` の `publishers` と `entries` は、`FILE` のものと JSON の値として等しい。記録した SHA-256 と違うか、取得に失敗した URL が一つでもあれば、出力先を作らない。
- `I8`: `--inventory` の `FILE` が `format` が `1` の `upstream.json` を持たないときは、終了コード 1 で失敗し、出力先を作らない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 最終ページを含む複数のページがそろう | 確かめた全項目を一度ずつ記録する | I1 |
| Debian の `Packages.xz`（バイナリーの応答） | `responses` の `body` を Base64 で復号したバイト列が、受けた本文と等しい | I1 |
| 二度の列挙で、同じ項目の内容が違う | 出力先を作らない | I3 |
| 同じファミリーの公開版が二つあり、文書が違う | 対応する文書を版ごとに記録する | I2 |
| 次のページの取得の失敗、または配布 ZIP の SHA-256 の不一致 | 出力先を作らない | I3 |
| どの表の全文とも一致しないライセンス | 見送りの理由を記録し、収録しない | I4 |
| 固定配布物と列挙が同じ URL と SHA-256 を指す | 一度だけ収録する | I1 |
| 固定配布物と列挙が同じ URL で違う SHA-256 を指す | 出力先を作らない | I3 |
| `--inventory` と、記録した SHA-256 と同じ配布物 | 一覧を取得せずに同期し、`publishers` と `entries` が `FILE` と等しい | I5, I7 |
| `--inventory` と、記録した SHA-256 と違う配布物が一つ | 出力先を作らない | I7 |
| `--inventory` と、HTTP 404 を返す記録した URL | 出力先を作らない | I7 |
| `--inventory` に `format` の無い `upstream.json` のカタログ | 終了コード 1 で失敗し、出力先を作らない | I8 |
| `--inventory` に `upstream.json` の無い ZIP | 終了コード 1 で失敗し、出力先を作らない | I8 |
| 収録したエントリーで、取得し直した配布物のライセンスが表のどれとも一致しない | 出力先を作らない | I7 |
| Debian のミラーが 503 を 4 回返し、Snapshot が一致する | パッケージを収録する | I1, I6 |
| HTTP 503 が 4 回続く | 4 回目の後に失敗する | I6 |
| HTTP 403 | 再試行せずに失敗する | I6 |
| Debian のミラーが 404、Snapshot が 404 | そのパッケージを見送る | I1 |
| ライセンスを確かめられないフォントを一つ含む配布物 | 配布物ごと見送り、`excluded_entries` に一つ数える | I4 |

## 受けいれ条件

- `A1`: 登録した配布元の一覧を全件取得し、収録の結果か見送りの理由を項目ごとに得られる。
- `A2`: 収録したフォントと文書を、ネットワークなしで `catalog list --from`、`catalog update --from`、`fetch` から使える。
- `A3`: README に、`catalog sync --all` の出力の大きさと、要る空きの目安が書かれている。

## テスト設計

- I1、I3、A1：テスト用の配布元で、複数ページの一覧、重複、欠落、途中で変わる総数を試す。
  総数が一致していても、二度の取得で同じ項目の内容が違うときは採用しないことを確かめる。
  バイナリーの応答（`Packages.xz`）の `body` を Base64 で復号したバイト列が、受けた本文と等しいことを確かめる。
  同じ名前のフォントが、URL の違う二つの配布元の配布物にある入力では、二つのアセットとして収録されることを確かめる。
  固定配布物と同じ URL と SHA-256 の列挙の配布物では、固定配布物のエントリーで一度だけ収録され、列挙の側に `duplicate of fixed:` の見送りが記録されることを確かめる。
- I2、I3、A2：二つの版に違うライセンス文書を対応付け、選択した後に各版を取得する。
  配布物の SHA-256 が違う場合は、出力先が無く、利用中のカタログが変わらないことを確かめる。
- I4：表の各ライセンス全文と、どれとも一致しない全文で、`license_kind` と見送りを確かめる。
- I5：`--inventory` で同期し、テスト用の配布元に一覧の取得が届かないことを確かめる。
- I7：`--inventory` で同期した出力の `publishers` と `entries` が入力と等しいことを確かめる。
  記録と違う SHA-256 の配布物、404 を返す記録した URL、ライセンスの確かめ直しで見送ることになる収録したエントリーで、出力先が無いことを確かめる。
- I8：`format` の無い `upstream.json` と、`upstream.json` の無い ZIP の入力で、終了コード 1 と、出力先が無いことを確かめる。
  `--all` の無い `--inventory` と、`--publisher` との併用が、終了コード 2 になることを確かめる。
- I6：HTTP 503 を返し続けるテスト用の配布元で、取得の回数が 4 回であることを確かめる。
  間隔は、テストでは短い値に差し替える。
  HTTP 403 を返す配布元では、取得の回数が 1 回で失敗することを確かめる。
- 転送が途中で切れたときは再取得したデータの SHA-256 を計算し、ローカルへの書き込みに失敗したときは再試行せずにエラーを返すことを確かめる。
- Debian のパッケージについて、ミラーの一致、ミラーの 404 に続く Snapshot の一致、ミラーの 503 の再試行を使い切った後の Snapshot の一致、ミラーと Snapshot の両方の 404 による見送り、取得したデータの SHA-256 の不一致を試す。
- A3：メンテナーが `catalog sync --all` を一度動かし、出力の大きさと、一時ファイルを含む最大の使用量を測って README に書く。
- テストの名前は `adr0017_i<番号>_…` の形とする。

## トレードオフ

- 配布元ごとに、一覧とライセンス文書の形式に対応する作業が要る。
- 実行のたびに一覧を取得するので、配布元が足したリリースは、次の同期に現れる。
  その代わり、同じ操作でも結果が変わる。
  同じ結果を作り直すには、前に作ったカタログの ZIP を `--inventory` に渡す。
- 全件の同期は、出力と一時ファイルに数十 GB の空きを要する。

## 参考文献

- [オープンソースフォントの配布元調査](../research/2026-12-05-open-font-catalog-sources.md#自動同期のための一覧)
- [ADR 0015](0015-sync-upstream-font-catalogs.md)
- [ADR 0016](0016-sync-multiple-font-publishers.md)
- [ADR 0025](0025-package-the-wasi-cli.md)
- [ADR 0026](0026-distribute-large-catalogs-in-parts.md)
- [GitHub の組織リポジトリ API](https://docs.github.com/en/rest/repos/repos#list-organization-repositories)
- [Debian の機械可読な著作権形式](https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/)
- [Debian の公式ミラー](https://deb.debian.org/)
