# ADR 0016: 複数の配布元から一つのカタログを生成する

Status: accepted-pending

## 文脈

[ADR 0015](0015-sync-upstream-font-catalogs.md) の一括同期は、最初の配布元として SIL Global のフォント一覧を収録する。
この ADR は、版と SHA-256 を固定した三つの配布物を一括同期に足し、一つの操作で複数の配布元を同期できるようにする。
配布元の一覧を列挙して配布物を足すことは、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) で決める。

## 調査した事項

[オープンソースフォントの配布元調査](../research/2026-12-05-open-font-catalog-sources.md) は、次の三つの配布物の ZIP の URL と SHA-256 を記録している。

- Adobe の Source Serif 4.005R。
  ライセンス文書は、ZIP の中の `source-serif-4.005_Desktop/LICENSE.md` である。
- The League of Moveable Type の League Spartan 2.220。
  ライセンス文書は、ZIP の中の `LeagueSpartan-2.220/OFL.md` である。
- Font Library の Bagnard。
  ライセンス文書は、ZIP の中の `Bagnard-master/OFL.txt` である。
  配布 URL は、Font Library の詳細データの `commit.hash`（`9747d80ddaf841eb2779ed45ea1d8ac2`）を含む。

文書の位置と URL は調査の記録によるもので、この ADR を書くときに取得し直してはいない。

## 実装すること

`catalog sync --all --version CATALOG_VERSION --to FILE` は、[ADR 0015](0015-sync-upstream-font-catalogs.md) の SIL の一覧に加えて、配布版、ZIP の URL、SHA-256、ライセンス文書のパスを ktav に固定した配布物を集め、ZIP を一つ生成する。
固定配布物の最初の登録は、Source Serif 4.005R、League Spartan 2.220、Bagnard とする。
Bagnard は、配布 URL と詳細データの `commit.hash` を版として記録する。
GitHub のリリースの資産（Source Serif 4.005R と League Spartan 2.220）の URL は、`https://github.com/<owner>/<repo>/releases/download/<タグ>/<資産の名前>` の形（GitHub の API の `browser_download_url` の形）で固定する。
各配布物は、[ADR 0015](0015-sync-upstream-font-catalogs.md) の拡張子（TTF、OTF、TTC、OTC）を持つ ZIP の中の全フォントを収録する。
ZIP の SHA-256 が固定値と一致したときにだけ、固定したライセンス文書のパスを使う。

出力の `upstream.json`（[ADR 0015](0015-sync-upstream-font-catalogs.md) の形）には、固定配布物を、`publisher` が `fixed` の一つの配布元として記録する。
`publishers` の `fixed` の項目は、`revision` を `null`、`responses` を空の配列とする。
`entries` には、固定配布物ごとに一つのエントリーを足す。
`id` は配布物の名前と版（`source-serif-4.005R`、`league-spartan-2.220`、`bagnard-9747d80ddaf841eb2779ed45ea1d8ac2`）とする。
`metadata` には、配布元の名前、版、URL、固定した SHA-256、ライセンス文書のパスを記録し、`files` には取得した ZIP を記録する。
`metadata` の配布元の名前は、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の `publisher` の値（`adobe`、`theleague`、`fontlibrary`）とする。
固定配布物から収録したフォントの、索引とアセットの識別の配布元には、`fixed` ではなく、この名前を使う。
`fixed` は、`upstream.json` の中でだけ使う。
全配布元の収集と検証が終わった後にだけ、新しい ZIP を出力する。
Rust ライブラリは、同じ同期の結果を CLI と Aleph から使えるようにする。

同期の ZIP は、配布元から取得して収録の条件を満たしたフォントだけを含み、import したフォントを含まない。
同期とカタログの選択は、import したフォントと関連文書を変えない。

なお、今の振る舞いとして、`search` は、選んだカタログ、登録、import、OS の項目を返し（[ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md)、[ADR 0027](0027-stream-font-search-and-select-a-range.md)）、`search --source local` は、登録と import の項目だけを返す。
この ADR は、これを変えない。

## 実装しないこと

- Adobe、The League、Font Library が公開するほかの配布物と、Google Fonts、Debian、Fontsource。[ADR 0017](0017-discover-complete-upstream-font-inventories.md) で、配布元の一覧から足す。
- 固定配布物と、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の列挙が同じ配布物を指すときの扱い。[ADR 0017](0017-discover-complete-upstream-font-inventories.md) で決める。

## 不変条件

- `I1`: 一括同期の ZIP には、登録した全配布元の `upstream.json` のエントリーと、ライセンス文書との対応を確かめたフォントが入る。
- `I2`: 固定配布物の ZIP の SHA-256 が固定値と一致しないときは、新しいカタログを作らない。
- `I3`: 一括同期とカタログの選択の前後で、import 済みのフォント ID、フォント本体、関連文書が一致する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 複数の配布元の版と、対応するフォントと文書が取得できる | 配布元ごとの由来を記録した ZIP を一つ返す | I1 |
| 固定した ZIP が異なるバイト列で返る | SHA-256 の不一致を返し、出力先を作らない | I2 |
| 同じフォントが import 済みで、配布元の ZIP にも含まれる | ローカルの ID を保ち、それぞれの出所の項目として検索できる | I3 |

## 受けいれ条件

- `A1`: 一回の `catalog sync --all` で、SIL、Adobe、The League、Font Library を出所に含むカタログを作り、選択した後に検索できる。
- `A2`: import 済みの項目と文書を、カタログを切り替えた後も同じ ID で参照できる。

## テスト設計

- I1、I2、A1：テスト用の複数の配布物を取得し、検索の結果の出所と、ZIP の中のライセンス文書を比べる。
  一つの配布物だけハッシュを変え、指定先に ZIP ができないことを確かめる。
- I3、A2：文書付きでフォントを `import` する。
  カタログを切り替える前後で、`show` の出力と `search --source local` の項目を比べる。
- テストの名前は `adr0016_i<番号>_…` の形とする。

## トレードオフ

- 固定配布物の登録では、配布元のリリースを列挙する処理が要らない。
  その代わり、配布物を足すたびに ktav を変える。
  配布元の全体を自動で列挙するには、一覧の取得の方法と、ファミリーごとの文書を検査する処理が要り、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) で決める。

## 参考文献

- [ADR 0005](0005-build-and-update-catalog.md)
- [ADR 0015](0015-sync-upstream-font-catalogs.md)
- [ADR 0017](0017-discover-complete-upstream-font-inventories.md)
- [ADR 0018](0018-read-embedded-licenses-for-system-and-imported-fonts.md)
- [ADR 0027](0027-stream-font-search-and-select-a-range.md)
- [オープンソースフォントの配布元調査](../research/2026-12-05-open-font-catalog-sources.md)
