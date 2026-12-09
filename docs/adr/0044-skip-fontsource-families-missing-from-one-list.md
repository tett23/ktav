# ADR 0044: Fontsource の二つの一覧の片方にだけあるファミリーを見送る

Status: superseded [{"part":"二度の列挙での比べ方","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"I5","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"I2","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"supplement"}]

## 文脈

[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の `catalog sync --all` は、Fontsource のファミリーの一覧 (`/v1/fonts`) と npm のパッケージの一覧 (`/v1/packages`) を読む。
今の実装は、二つの一覧のファミリー ID の集合が一つでも違うと、同期の全体を失敗させる。
2026-12-09 の Fontsource は、片方の一覧にだけ一つのファミリーを載せている。
そのため、`--all` は、Fontsource と関わりの無い配布元の分も含めて、カタログを作れない。
[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の受けいれ条件 A3 の計測もできない。

この ADR は、片方の一覧にだけあるファミリーを、全体の失敗ではなく、そのファミリーの見送りとして扱う決まりを決める。

## 調査した事項

コードは、コミット [728d4e9](https://github.com/tett23/ktav/tree/728d4e974e01924be7106c3eea087e33e06a72d3) で読んだ。

### 今の振る舞い

- Fontsource の列挙は [`src/catalog/sync/fontsource.rs`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs) の `once` にある。
  `/v1/fonts` の行と `/v1/packages` のキーを読み、二つの ID の集合が違えば、`<fonts の URL> lists N families, but <packages の URL> lists M packages of other families` の誤りを返す ([72-78 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L72-L78))。
- `/v1/fonts` の ID は、英小文字か数字で始まり、英小文字、数字、`-`、`_` だけから成ることを確かめる ([`valid_id`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L118-L123)、[61-64 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L61-L64))。
  この確かめを通らない ID があれば、同期を失敗させる。
- Fontsource のエントリーは、`/v1/fonts` の ID の昇順に並ぶ ([59 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L59)、[82 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L82))。
- [ADR 0017](0017-discover-complete-upstream-font-inventories.md) の本文は、二つの一覧の ID の集合を比べることを書いていない。
  その重複、欠落、ページの取得の失敗、件数の不一致の決まり ([`docs/adr/0017-discover-complete-upstream-font-inventories.md:48`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/adr/0017-discover-complete-upstream-font-inventories.md#L48)) は、一覧ごとに当てはまる。
  二つの違う一覧の片方にだけあるファミリーは、どちらの一覧の欠落としても扱わない。
  今の誤りは、仕様書に書いてある ([`docs/specifications.md:104`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L104))。
- `once` は、強い ETag の無い ZIP と、HTTP 404 か 410 の ZIP を、`Plan::Excluded` で見送る ([96-97 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L96-L97)、[`src/catalog/sync.rs:806-808`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L806-L808))。
  見送りの理由は、`upstream.json` のエントリーの `exclusion` に記録される ([`src/catalog/sync.rs:305-317`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L305-L317))。
- Fontsource は、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の二度の列挙をする配布元である。
  二度の読みで比べるのは、ファミリー ID の集合と、ファミリーごとの ZIP の URL、強い ETag、`/v1/packages` のそのファミリーの値の全体である ([83 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L83)、[100 行目](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync/fontsource.rs#L100))。
- 収録したフォントが一つも無ければ、同期は `No fonts could be included in the catalog` の誤りで失敗する ([`src/catalog/sync.rs:223-225`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L223-L225))。
- `--inventory FILE` の同期は、`exclusion` が `null` のエントリーだけの配布物を取得し、出力の `entries` に `FILE` のものをそのまま使う ([`src/catalog/sync.rs:383`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L383)、[`src/catalog/sync.rs:407`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L407))。

### 実際の失敗

728d4e9 の ktav をリリースでビルドし、次を動かした。

```sh
$ ktav catalog sync --all --version all-a3 --to all-a3.zip
error: https://api.fontsource.org/v1/fonts lists 2193 families, but https://api.fontsource.org/v1/packages lists 2192 packages of other families
```

実行は 643 秒で終わり、出力の ZIP は作られなかった。
その後に二つの一覧を取得して ID を比べた。

```sh
$ curl -sS https://api.fontsource.org/v1/fonts | jq -r '.[].id' | sort > f.ids
$ curl -sS https://api.fontsource.org/v1/packages | jq -r 'keys[]' | sort > p.ids
$ wc -l f.ids p.ids
    2193 f.ids
    2192 p.ids
$ diff f.ids p.ids
2049d2048
< trickster
```

`trickster` は、`/v1/fonts` にあり、`/v1/packages` に無い。

## 実装すること

### 片方の一覧にだけあるファミリー

二つの一覧の ID の集合が違っても、同期を失敗させない。
片方の一覧にだけある ID は、そのファミリーの配布物を取得せずに見送り、`upstream.json` にエントリーを記録する。

| ある一覧 | `exclusion` | `metadata` |
| --- | --- | --- |
| `/v1/fonts` だけ | `not listed in /v1/packages` | `font` に `/v1/fonts` の行、`packages` と `etag` に `null` |
| `/v1/packages` だけ | `not listed in /v1/fonts` | `font` と `etag` に `null`、`packages` に `/v1/packages` の値 |

エントリーの `id` は、ほかの Fontsource のエントリーと同じくファミリー ID とする。
見送りのエントリーの `files` は、配布物を取得しなかったほかの見送りと同じく、空の配列である。
見送ったファミリーには、`/v1/download/<ID>` の HEAD を送らない。

`/v1/packages` にだけある ID も、`/v1/fonts` の ID と同じ `valid_id` の確かめをする。
通らなければ、今と同じく同期の全体を失敗させる。
片方の一覧にだけある ID の版は確かめない。

Fontsource のエントリーは、二つの一覧の ID の和集合の昇順に並べる。

両方の一覧にある ID は、今と同じく扱う。

### 二度の列挙での比べ方

二度の読みで比べる値を、ID ごとに、その ID がある一覧と値の組にする。
両方の一覧にある ID の値は、今と同じく `[ZIP の URL, 強い ETag, /v1/packages の値]` である。
片方の一覧にだけある ID の値は、その ID がある一覧と、`/v1/packages` の値 (`/v1/fonts` にだけあるときは `null`) である。
そのため、一度目と二度目で、片方にだけある ID の向きが変わったときや、その ID の `/v1/packages` の値が変わったときは、今の二度の列挙の不一致と同じく、同期を失敗させる。

### `--inventory`

`--inventory FILE` の同期のコードは変えない。
[ADR 0017](0017-discover-complete-upstream-font-inventories.md) I7 のとおり、出力の `entries` は `FILE` のものと等しく、見送りのエントリーは配布物を取得せずに写す ([`src/catalog/sync.rs:383`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L383)、[`src/catalog/sync.rs:407`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync.rs#L407))。

### 前の ADR のステータス

この ADR を採択したら、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) のステータスの行に、次の二つの変更を記録する。
[ADR 0017](0017-discover-complete-upstream-font-inventories.md) は `accepted-pending` なので、`superseded-pending` になる。

```json
[{"part":"二度の列挙で比べるもの","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"},{"part":"配布元ごとの列挙","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"}]
```

### 仕様書と README

仕様書は、次のとおり変える。

- [`docs/specifications.md:91`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L91): Fontsource の二つの一覧の片方にだけあるファミリーは、失敗ではなく見送りにすることを足す。
- [`docs/specifications.md:100`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L100): `fontsource` の行に、`not listed in /v1/packages` と `not listed in /v1/fonts` の二つの見送りの理由を足す。同じ行の「読む一覧」の列を「`https://api.fontsource.org/v1/fonts` と `/v1/packages`、両方の一覧にあるファミリーごとの `/v1/download/<ID>` の HEAD」にする。
- [`docs/specifications.md:102`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L102): Fontsource では、片方の一覧にだけある ID の向きと `/v1/packages` の値も比べることを足す。
- [`docs/specifications.md:104`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/docs/specifications.md#L104): 「`/v1/fonts` と `/v1/packages` のファミリー ID の集合が違うときも失敗させ」を、この ADR の見送りの決まりに書き換える。

README には、Fontsource の一覧の扱いの記述が無いので、変えない。

## 実装しないこと

- 両方の一覧にあり、`/v1/packages` に有効な版の無いファミリーを見送ること。
  今と同じく、同期を失敗させる。
- ほかの配布元の一覧の不整合を見送ること。
- Fontsource に、一覧の食い違いを知らせること。

## 不変条件

- `I1`: 一度の読みで二つの一覧の ID の集合が違っても、二度の読みが一致すれば、同期は Fontsource の一覧の食い違いを理由に失敗しない。
- `I2`: 片方の一覧にだけある ID ごとに、`upstream.json` に、`id` がその ID の見送りのエントリーがちょうど一つあり、`files` は空の配列で、`exclusion` と `metadata` は上の表のとおりである。
- `I3`: 片方の一覧にだけある ID には、`--all` の同期でも `--inventory` の同期でも、`/v1/download/<ID>` への要求を送らない。
- `I4`: 両方の一覧にある ID のエントリーは、二つの一覧の ID の集合が等しいときのエントリーと JSON の値として等しく、集合が等しいときの Fontsource のエントリーは、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の決まりのものから変わらない。
- `I5`: 二度の読みで、片方にだけある ID と、その ID がある一覧の組の集合、またはその値が違えば、同期は終了コード 1 で失敗し、出力先を作らない。
- `I6`: `/v1/packages` にだけある ID が `valid_id` の確かめを通らなければ、同期は終了コード 1 で失敗し、出力先を作らない。
- `I7`: Fontsource のエントリーは、二つの一覧の ID の和集合の昇順に並ぶ。
- `I8`: 収録したフォントが一つも無ければ、同期は今と同じく `No fonts could be included in the catalog` の誤りの終了コード 1 で失敗し、出力先を作らない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 二つの一覧の ID の集合が等しい | 今と同じエントリー | I4 |
| `/v1/fonts` にだけ ID が一つある | その ID を `not listed in /v1/packages` で見送る。HEAD を送らない | I1, I2, I3 |
| `/v1/packages` にだけ ID が一つある | その ID を `not listed in /v1/fonts` で見送る。HEAD を送らない | I1, I2, I3 |
| 両方の向きに一つずつ ID があり、両方にある ID と名前の順が入り混じる | 二つの見送りのエントリー。エントリーは和集合の昇順 | I2, I7 |
| `/v1/packages` にだけある ID に有効な版が無い | その ID を `not listed in /v1/fonts` で見送る | I1, I2 |
| `/v1/packages` にだけある ID が `valid_id` を通らない | 終了コード 1、出力先を作らない | I6 |
| 片方にだけある ID が二度の読みで同じ | 同期を続ける | I1 |
| 一度目は片方にだけあり、二度目は両方にある | 終了コード 1、出力先を作らない | I5 |
| 一度目は `/v1/fonts` にだけあり、二度目は `/v1/packages` にだけある | 終了コード 1、出力先を作らない | I5 |
| `/v1/packages` にだけある ID の値が、二度の読みで違う | 終了コード 1、出力先を作らない | I5 |
| `/v1/fonts` が空で、`/v1/packages` に ID が一つあり、ほかの配布元が一つのフォントを収録する | その ID を見送り、カタログを作る | I1, I2, I3 |
| `/v1/fonts` が空で、`/v1/packages` に ID が一つあり、ほかに収録するフォントが無い | `No fonts could be included in the catalog` で終了コード 1、出力先を作らない | I3, I8 |
| `/v1/packages` が空で、`/v1/fonts` に ID が一つあり、ほかに収録するフォントが無い | `No fonts could be included in the catalog` で終了コード 1、出力先を作らない | I3, I8 |
| 二つの一覧が空で、ほかに収録するフォントが無い | `No fonts could be included in the catalog` で終了コード 1、出力先を作らない | I8 |
| `--inventory` の `FILE` に、収録したエントリーが一つ以上と、片方にだけある ID の見送りのエントリーがある | 成功し、`entries` が `FILE` と等しい。片方にだけある ID の `/v1/download/<ID>` を送らない | I3, [ADR 0017](0017-discover-complete-upstream-font-inventories.md) I7 |

## 受けいれ条件

- `A1`: 2026-12-09 の Fontsource のように片方の一覧にだけファミリーがあっても、`catalog sync --all` がカタログを作り、そのファミリーの見送りを `upstream.json` に記録する。

## テスト設計

- I1、I2、I3、I4、I7：テスト用の配布元で、境界の表の成功する行の一覧を返す。
  `upstream.json` の Fontsource のエントリーと、送った要求の URL の一覧を確かめる。
  I4 は、両方にある ID のエントリーを、集合が等しい入力の結果と比べる。
  ほかの配布元が一つのフォントを収録する行は、Fontsource と、ほかの一つの配布元を一緒に列挙して確かめる。
- I6、I8：境界の表の失敗する行で、終了コード 1 と、出力先が無いことを確かめる。I8 は誤りの文と、`/v1/download/<ID>` への要求が無いことも確かめる。
- I5：一度目と二度目で違う一覧を返し、終了コード 1 と、出力先が無いことを確かめる。
- I3 (`--inventory`)：収録したエントリーを一つ以上と、片方にだけある ID の見送りを含む `FILE` で同期し、成功することと、`entries` が `FILE` と等しいことと、片方にだけある ID の `/v1/download/<ID>` への要求が無いことを確かめる。
- 今のテスト `adr0017_i1_i3_reads_fontsource_families_packages_and_strong_etags` は、`/v1/packages` がほかのファミリーを載せるときに失敗することを確かめている ([`src/catalog/sync_inventory_tests.rs:883-892`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync_inventory_tests.rs#L883-L892))。
  この確かめを外し、`adr0044_` のテストに置き換える。
  同じテストの前半 ([`src/catalog/sync_inventory_tests.rs:845-881`](https://github.com/tett23/ktav/blob/728d4e974e01924be7106c3eea087e33e06a72d3/src/catalog/sync_inventory_tests.rs#L845-L881)) は、集合が等しい行を確かめる。
- A1：Fontsource の一覧に食い違いがある日に、実装の後に `ktav catalog sync --all --version all-1 --to all-1.zip` を手で動かし、カタログが作られることと、`upstream.json` に片方の一覧にだけあるファミリーの見送りがあることを確かめる。
  食い違いの無い日は、I2 のテストと、`--all` がカタログを作ることで、A1 を満たしたとする。
  この実行で、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の A3 の計測もする。
- テストの名前は `adr0044_i<番号>_…` と `adr0044_a<番号>_…` の形とする。

## トレードオフ

- 片方の一覧にだけあるファミリーは、カタログに入らない。
  その代わり、一つのファミリーの食い違いで、ほかのすべての配布元の同期が止まらない。
- 見送りは `upstream.json` に残るので、食い違いが直った後の同期で、そのファミリーが入ったことを比べられる。
- 一覧の食い違いは、Fontsource がファミリーを足すか消す途中の状態かもしれない。
  二度の読みの間に変わったときは、今と同じく失敗するので、二度の読みの間に変わる途中の状態は記録しない。

## 参考文献

- [ADR 0016](0016-sync-multiple-font-publishers.md)
- [ADR 0017](0017-discover-complete-upstream-font-inventories.md)
- [Fontsource API](https://fontsource.org/docs/api/introduction)
