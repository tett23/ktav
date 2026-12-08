# Google Fonts 以外のオープンソースフォントの配布元

2026-12-05 調査

## 収録の条件

カタログには、取得するフォントと同じ配布版に対応するライセンス全文と著作権表示を取得できるものを収録する。
配布元、版またはリリースを指す URL、フォントのファイル、ライセンス文書の対応を収録前に確かめる。
Reserved Font Name（OFL の予約フォント名）の宣言がある場合は著作権表示とともに保存する。
配布ページにライセンス名だけがある場合は、配布物か対応する版のソースから全文と著作権表示を取得できるまで収録を保留する。

## 配布物を取得して確かめた候補

ZIP は `unzip` で開き、Debian パッケージは `ar` と `bsdtar` で開いた。
フォントファイルと同梱文書のパス、著作権表示、OFL 1.1 の本文を確認した。
結果は表の配布物に限る。
同じ配布元でも、収録する配布物ごとに対応を確かめる。

| 配布元 | 取得した配布物とフォントの例 | 同梱文書と確認した内容 |
| --- | --- | --- |
| [SIL Global のフォント一覧](https://software.sil.org/fonts/) | [Andika v7.000](https://github.com/silnrsi/font-andika/releases/tag/v7.000) の `Andika-7.000.zip`。例は `Andika-7.000/Andika-Regular.ttf` | `Andika-7.000/OFL.txt` に OFL 1.1 全文、著作権表示、予約名 `Andika` と `SIL` がある。 |
| [Adobe Fonts の公開フォントリポジトリ](https://github.com/adobe-fonts) | [Source Serif 4.005R](https://github.com/adobe-fonts/source-serif/releases/tag/4.005R) の `source-serif-4.005_Desktop.zip`。例は `source-serif-4.005_Desktop/VAR/SourceSerif4Variable-Roman.otf` | `source-serif-4.005_Desktop/LICENSE.md` に OFL 1.1 全文、著作権表示、予約名 `Source` がある。 |
| [The League of Moveable Type](https://www.theleagueofmoveabletype.com/manifesto) | [League Spartan 2.220](https://github.com/theleagueof/league-spartan/releases/tag/2.220) の `LeagueSpartan-2.220.zip`。例は `LeagueSpartan-2.220/variable/TTF/LeagueSpartan-VF.ttf` | `LeagueSpartan-2.220/OFL.md` に OFL 1.1 全文、著作権表示、予約名 `League Spartan` がある。 |
| [Font Library](https://fontlibrary.org/catalogue/) | [Bagnard](https://fontlibrary.org/en/font/bagnard) のページから取得した [bagnard.zip](https://fontlibrary.org/assets/downloads/bagnard/9747d80ddaf841eb2779ed45ea1d8ac2/bagnard.zip)。例は `Bagnard-master/Bagnard.otf` | `Bagnard-master/OFL.txt` に OFL 1.1 全文と著作権表示がある。著作権表示に予約名の宣言はなかった。 |
| [Debian のフォントパッケージ](https://packages.debian.org/stable/fonts/) | [fonts-junicode 2.211+ds-1](https://deb.debian.org/debian/pool/main/f/fonts-junicode/) の `fonts-junicode_2.211+ds-1_all.deb`。例は `usr/share/fonts/opentype/junicode/Junicode-Bold.otf` | `usr/share/doc/fonts-junicode/copyright` の `Files: *` にフォントの著作権表示と OFL 1.1 全文がある。`Files: debian/*` の GPL-2+ は Debian のパッケージングファイルに対応し、共通ライセンスファイルを参照する。 |

ZIP のフォントと文書は同じアーカイブから取り出せる。
Debian では、パッケージの著作権ファイルを読み、フォントに適用される段落とライセンス本文を特定する手順が加わる。
Debian の仕様では、著作権ファイルが別の場所の共通ライセンス本文を参照する場合もある。
[Debian Policy の著作権情報](https://www.debian.org/doc/debian-policy/ch-docs.html#copyright-information)、[機械可読な copyright の形式](https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/)

### 配布物の SHA-256

| ファイル | SHA-256 |
| --- | --- |
| `Andika-7.000.zip` | `88ba6ea41ef4a8e5214b090df8fa2983be1babe4843efaa99cdb6078b0e2c070` |
| `source-serif-4.005_Desktop.zip` | `549fdb8f9a682bd06944298621404969f6de77c2e422ff3b8244a1dcd6a0c425` |
| `LeagueSpartan-2.220.zip` | `7de07d919332c1e7a95744fdff78facf44588f093ce023dc34826bda12bf56d0` |
| `bagnard.zip` | `dfa594015765ca34eb52d3bab074385d3f6101306ffd821038576b4810cedefb` |
| `fonts-junicode_2.211+ds-1_all.deb` | `eefee2c1e4133df824ccab6ac13e8c436a43a244ef753a8cfe83270fb78bc94a` |

## 取り込み順の案

最初は SIL Global、Adobe、The League の公式リリースから、デスクトップ用フォントと対応するライセンス文書を同じ ZIP で取得できるものを選ぶ。
確認したサンプルでは三者で同じ取得手順を使え、SIL Global のような組織の配布と独立したファウンドリの配布を試せる。

候補の幅を広げるときは、Font Library と Debian を使う。
Font Library のカタログには Freeware やライセンス不明の分類もあるため、掲載されていることを収録の根拠にせず、配布物ごとに確認する。
Debian から追加するときは、パッケージ内の文書からフォントのライセンス本文を得られるものを先に扱う。
[Font Library のカタログ](https://fontlibrary.org/catalogue/)、[Debian のフォント一覧](https://packages.debian.org/stable/fonts/)

[Fontsource](https://fontsource.org/docs/getting-started/introduction) は Google Fonts 以外のフォントも含む npm の Web フォント配布元である。
今回はデスクトップ用フォントの配布物を確認した。
Fontsource のデスクトップ用 ZIP は、下の「自動同期のための一覧」の節で確かめた。
WOFF と WOFF2 は、Web フォントを扱う場合の調査候補に残す。

## 自動同期のための一覧

配布元ごとに、一覧の取得方法と、フォント本体およびライセンス全文を版に結び付ける方法を確認した。

| 配布元 | 一覧の取得方法 | 収録前に確かめること |
| --- | --- | --- |
| Adobe、The League | 2026-12-05 に GitHub の公開リポジトリを 1 ページあたり最大 100 件で取得した。[Adobe](https://api.github.com/orgs/adobe-fonts/repos?type=public&per_page=100) は 40 件、[The League](https://api.github.com/orgs/theleagueof/repos?type=public&per_page=100) は 20 件だった。どちらにも次ページはなかった。Adobe の一覧には仕様の資料も含まれる。 | フォントを配布するリポジトリを識別し、版ごとに公開資産の ZIP とライセンス文書の適用範囲を確定する。 |
| Google Fonts | Git リポジトリをコミットで固定し、ファミリーごとのフォント、`METADATA.pb`、ライセンス文書を読む。公式 README は全体 ZIP が 1 GB を超えると記載する。 | 資産を順に検証し、配布物全体をメモリに保持せずに生成する。 |
| Debian | 公式スナップショットのパッケージ索引から、配布ファイルのパスと SHA-256 を取得できる。 | パッケージの著作権ファイルで、フォントに適用される本文と著作権表示を確かめる。 |
| Font Library | 2026-12-05 にカタログ画面が読む `/api/catalogue` を `limit=100&order=new` で取得した。応答の上限は 60 件で、24 ページを通じて報告された全件数は 1417 件だった。取得した `project_name` も重複なしで 1417 件だった。Bagnard の詳細 JSON で、配布 ZIP のパスと `commit.hash` を確認した。 | 走査中のカタログ更新による重複や欠落を検出する。開発者向けの公開 API は告知されていないため、画面用の応答形式を検査する。 |
| Fontsource | 公式のファミリー一覧と npm パッケージ一覧はどちらも 2103 件だった。ファミリー「Content」の公式のデスクトップ用 ZIP から、TTF 2 ファイルと OFL 全文を取得した。応答に強い ETag があることを確かめた。ETag と ZIP の SHA-256 の値は、この文書に記録していない。 | デスクトップ用 ZIP の完全性と対応文書を検証する。WOFF と WOFF2 の収録仕様は別に決める。 |

参照先は、[GitHub の組織リポジトリ API](https://docs.github.com/en/rest/repos/repos#list-organization-repositories)、[Google Fonts のリポジトリ](https://github.com/google/fonts/blob/main/README.md)、[Debian のリポジトリ形式](https://wiki.debian.org/DebianRepository/Format)、[Font Library の開発者ページ](https://fontlibrary.org/developers/)、[Fontsource の API](https://fontsource.org/docs/api/introduction) にある。
