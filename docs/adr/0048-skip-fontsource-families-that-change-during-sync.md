# ADR 0048: 同期の途中で変わった Fontsource のファミリーを見送る

Status: accepted-pending

## 文脈

[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の `catalog sync --all` は、Fontsource の一覧を二度列挙し、二度の結果が一つでも違えば、同期の全体を失敗させる。
Fontsource の一度の列挙は、ファミリーごとに ZIP の ETag を一件ずつ取得するので、時間がかかる。
2026-12-09 の実行は、ほかの配布元の列挙と Fontsource の二度の列挙を合わせて約 1 時間 51 分かかり、二度の列挙の不一致で失敗した。
そのため、列挙の途中で Fontsource が一つのファミリーを更新するだけで、ほかの配布元の分も含めて、カタログを作れない。
その結果、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の受けいれ条件 A3 の計測も、また失敗した。

この ADR は、Fontsource で二度の列挙の間に変わったファミリーと、列挙の後に ZIP の ETag が変わったファミリーを、全体の失敗ではなく、そのファミリーの見送りとして扱う決まりを決める。
[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) が、片方の一覧にだけあるファミリーを見送りにしたのと同じ考え方である。

## 調査した事項

コードは、コミット [206b2a6](https://github.com/tett23/ktav/tree/206b2a6360c670ffcf899d25be5c0e4927b4d121) で読んだ。

### 今の振る舞い

- Fontsource の列挙は [`src/catalog/sync/fontsource.rs`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs) の `once` (49 行目) にあり、`twice` で二度呼ばれる ([21 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L21))。
- `once` は、二つの一覧のどちらかにある ID ごとに、比べる値を作る ([84-107 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L84-L107))。
  両方の一覧にある ID の値は、ZIP の URL、その HEAD の応答の ETag、`/v1/packages` のその ID の値の組である ([`listed_in_both`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L122-L145))。
  片方の一覧にだけある ID の値は、その ID がある一覧の URL と、`/v1/packages` の値 (`/v1/fonts` にだけあるときは `null`) の組である (96 行目、101 行目)。
- ZIP の HEAD の応答に強い ETag が無ければ (140 行目)、または HEAD が HTTP 404 か 410 なら (141 行目)、ETag は `null` で、そのファミリーを見送る。
  HEAD の再試行を使い切ったとき (`Outcome::Exhausted`) は、同期を失敗させる (142 行目)。
- 一度の列挙の中の次の誤りは、同期を失敗させる。
  - `/v1/fonts` の ID が `valid_id` の確かめを通らない ([62-65 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L62-L65))。`/v1/packages` のキーも同じである ([72-76 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L72-L76))。
  - `/v1/fonts` に同じ ID が二度ある ([66-70 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L66-L70))。
  - `/v1/fonts` が配列でないか、`/v1/packages` がオブジェクトでない ([54-59 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L54-L59))。
  - 両方の一覧にある ID の `/v1/packages` の値に、有効な版が無い ([128-129 行目](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync/fontsource.rs#L128-L129))。
  - 一覧の取得が HTTP 404 か 410 を返すか、再試行を使い切るか、本文が JSON でない ([`src/catalog/sync.rs:820-837`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L820-L837))。
  - HEAD の再試行を使い切る (上の 142 行目)。
- `twice` は、二度の列挙の比べる値の全体を JSON の値として比べ、違えば `The <配布元> list differed between two enumerations` の誤りを返す ([`src/catalog/sync.rs:930-947`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L930-L947))。
  `twice` は、Font Library、Adobe と The League、Fontsource が使う (`fontlibrary.rs` 20 行目、`github.rs` 34 行目、`fontsource.rs` 21 行目)。
  誤りは、どのファミリーが違ったかを示さない。
  `twice` は一度目の列挙の結果を返すので、`responses` は一度目の列挙の応答である (`fontsource.rs` 21-26 行目)。
- `--all` は、すべての配布元を列挙した後に、配布物を取得する ([`src/catalog/sync.rs:265-279`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L265-L279))。
  列挙の順は `Publisher::ALL` の順で、Fontsource は最後である ([`src/catalog/sync.rs:56-64`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L56-L64))。
- 列挙の後に ZIP を取得したとき、応答の ETag が列挙のときと違えば、`<URL>: The ETag changed after the list was read` の誤りで同期を失敗させる ([`src/catalog/sync.rs:508-514`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L508-L514))。
  応答に ETag が無いときも、`None` と列挙のときの ETag が違うので、同じ誤りになる (509 行目)。
  この確かめは、固定配布物との重複の確かめ (499-507 行目) の後にある。
  重複のときは、取得した ZIP を `files` に記録し、`duplicate of fixed:<id>` の理由で見送る (506 行目)。
  計画に ETag があるのは Fontsource だけである。
  Font Library と GitHub の計画の `etag` は `None` である (`fontlibrary.rs` 122 行目、`github.rs` 161 行目)。
- `--inventory FILE` の同期は、`exclusion` が `null` のエントリーだけの配布物を取得し、出力の `entries` に `FILE` のものをそのまま使う ([`src/catalog/sync.rs:383`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L383)、[`src/catalog/sync.rs:407`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L407))。
  その同期の Fontsource の計画の `etag` は `None` なので、ETag を比べない ([`src/catalog/sync.rs:466-470`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L466-L470))。
- 収録したフォントが一つも無ければ、同期は `No fonts could be included in the catalog` の誤りで失敗する ([`src/catalog/sync.rs:223-225`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync.rs#L223-L225))。
- 見送りの理由は、`upstream.json` のエントリーの `exclusion` に記録される ([ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の「調査した事項」)。
- 仕様書は、二度の列挙が一致しなければ同期を終了コード 1 で失敗させ、ZIP の ETag が一覧のときと違うときも失敗させると書いている ([`docs/specifications.md:103-106`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/docs/specifications.md#L103-L106))。

### 今のテスト

- [`src/catalog/sync_inventory_tests.rs:883-897`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync_inventory_tests.rs#L883-L897) は、`adr0017_i1_i3_reads_fontsource_families_packages_and_strong_etags` の後半である。
  二度目の列挙で `content` の ETag を変え、同期が `differed` の誤りで失敗し、出力先を作らないことを確かめる。
- [`src/catalog/sync_inventory_tests.rs:1106-1156`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync_inventory_tests.rs#L1106-L1156) の `adr0044_i5_one_sided_families_must_agree_between_two_reads` は、片方の一覧にだけある ID の向きや値が二度で変わると、同期が失敗することを確かめる。

### 実際の失敗

[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) を実装した ktav をリリースでビルドし、2026-12-09 に次を動かした。

```sh
$ ktav catalog sync --all --version all-a3 --to all-a3.zip
error: The fontsource list differed between two enumerations
```

`/usr/bin/time -l` の値は、実時間が 6642.89 秒、最大のメモリーの使用量 (`peak memory footprint`) が 406438824 バイトだった。
この実時間は、ほかの配布元の列挙と Fontsource の二度の列挙を合わせた時間である。
出力の ZIP は作られなかった。
ktav は二度の列挙の値を残さないので、どのファミリーが違ったかは分からない (未確認)。

一方、[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の「実際の失敗」の実行は、Fontsource の一度目の列挙の一覧の誤りで、643 秒で終わった。
Fontsource は最後に列挙するので、ほかの配布元の列挙は、合わせて 643 秒より短い時間で終わった。

### Fontsource の一覧と ETag の安定

失敗の後に、`/v1/fonts`、`/v1/packages`、`/v1/fonts` のすべての ID の `/v1/download/<ID>` の HEAD の ETag を、二度取得して比べた。
取得は `curl` で、HEAD は 16 件ずつ並べて行った。

| 回 | 始まり (UTC) | 終わり (UTC) | `/v1/fonts` の件数 | ETag の件数 | ETag の無い応答 |
| --- | --- | --- | --- | --- | --- |
| 一度目 | 2026-12-09T11:15:06Z | 2026-12-09T11:30:09Z | 2193 | 2193 | 0 |
| 二度目 | 2026-12-09T11:30:21Z | 2026-12-09T11:36:14Z | 2193 | 2193 | 0 |

二度の `/v1/fonts` の本文と `/v1/packages` の本文は、それぞれ SHA-1 が同じだった。
二度のすべての ETag は、ID ごとに同じだった (`diff` の出力が空)。
そのため、約 21 分の間では、一覧も ETag も変わらなかった。
ktav の失敗のときに何が変わったかは、この取得からは分からない。
一覧が更新された、ETag が変わった、HEAD が一時的に HTTP 404 を返した、のどれもありうる (推測)。

## 実装すること

### 二度の列挙で変わったファミリー

Fontsource の二度の列挙は、全体ではなく、ファミリーの ID ごとに比べる。
比べる値は今と同じである ([ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md))。
両方の一覧にある ID では、ZIP の URL、ETag、`/v1/packages` の値の組である。
片方の一覧にだけある ID では、その ID がある一覧の URL と、`/v1/packages` の値の組である。

ある回に ID があるとは、その回の `/v1/fonts` か `/v1/packages` のどちらかにあることである。
ID ごとの扱いは次のとおりである。

| 二度の列挙での ID | 扱い |
| --- | --- |
| 二度ともあり、比べる値が同じ | 今と同じく、一度目の列挙の計画を使う |
| 二度ともあり、比べる値が違う | `changed between two enumerations` の理由で見送る |
| 一度目にだけある | `changed between two enumerations` の理由で見送る |
| 二度目にだけある | 見送りのエントリーも作らない |

一度目の列挙で別の理由で見送る ID も、二度の値が違えば、理由を `changed between two enumerations` に置き換える。
別の理由とは、[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の `not listed in /v1/packages` と `not listed in /v1/fonts`、強い ETag の無い応答の `The ZIP has no strong ETag`、`HTTP 404` と `HTTP 410` である。
たとえば、一度目は `/v1/fonts` にだけあり、二度目は両方にある ID は、`not listed in /v1/packages` ではなく、`changed between two enumerations` で見送る。

`changed between two enumerations` で見送るエントリーは、配布物を取得しないので、`files` は空の配列である。
その `metadata` は、一度目の列挙のものである。
その ID には、`/v1/download/<ID>` の GET を送らない。

二度目にだけある ID は、一度目の応答 (`responses`) に無いので、エントリーを作らない。
`responses` には、今と同じく一度目の列挙の応答を記録する。

### 失敗のままにする誤り

一度目と二度目のどちらの列挙でも、次の誤りは、今と同じく同期を失敗させる。

- ID が `valid_id` の確かめを通らない。
- `/v1/fonts` に同じ ID が二度ある。
- `/v1/fonts` が配列でないか、`/v1/packages` がオブジェクトでない。
- 両方の一覧にある ID の `/v1/packages` の値に、有効な版が無い。
- 一覧の取得が HTTP 404 か 410 を返すか、本文が JSON でない。
- 一覧か HEAD の取得が、再試行を使い切る (`Outcome::Exhausted`)。

ID の形、ID の重複、一覧の形の誤りは、一覧そのものの壊れで、時間とともに変わる中身ではないので、見送りにしない。
版の無いファミリーは、[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の「実装しないこと」で失敗させると決めたので、この ADR でも変えない。
再試行を使い切った取得は、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の「取得と検証」のとおり、同期を失敗させる。

### ZIP を取得したときの ETag

Fontsource の ZIP を取得したときの応答の ETag が、列挙のときの ETag と違えば、そのファミリーを `The ETag changed after the list was read` の理由で見送る。
応答に ETag が無いときも、違うものとして同じく見送る。
同期の全体は失敗させない。

取得した ZIP は、そのエントリーの `files` に記録する。
これは、固定配布物との重複で見送るときと同じで、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の `files` の表の、取得した後に見送ったものに当たる。
そのエントリーの `metadata` は、列挙のときのままとし、応答の ETag は記録しない。
固定配布物との重複の確かめは、今と同じく ETag の確かめより先に行う。

### 前の ADR のステータス

この ADR は、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の I3 と、「一覧の取得と記録」の節の、二度とも一致したときだけ採用する決まりを、Fontsource について変える。
I3 は、二度の列挙の不一致があれば出力先を作らないと決めているが、Fontsource の不一致は、この ADR のとおり見送りになる。
この ADR は、[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の I5 も変える。
I5 は、片方にだけある ID の向きや値が二度の読みで違えば失敗させると決めているが、この ADR のとおり見送りになる。
[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の I2 は、片方にだけある ID の `exclusion` を `not listed in …` と決めているが、二度の値が違う ID では `changed between two enumerations` になる。
I2 は二度の値が同じ ID では今のまま成り立つので、I2 への変更は補足である。
[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の境界の表の I5 の三行と、トレードオフの、二度の読みの間に変わったときは失敗するという項目も、I5 と同じく変わる。

この ADR を採択したら、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) のステータスの行の配列の最後に、二つの変更を足す。
[ADR 0017](0017-discover-complete-upstream-font-inventories.md) は今 `superseded-pending` なので、`superseded-pending` のままで、値は次のとおりになる。

```json
[{"part":"二度の列挙で比べるもの","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"},{"part":"配布元ごとの列挙","by":["docs/adr/0044-skip-fontsource-families-missing-from-one-list.md"],"kind":"supplement"},{"part":"I3","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"一覧の取得と記録","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"}]
```

[ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) は今 `accepted` なので、`superseded` にし、次の三つの変更を記録する。

```json
[{"part":"二度の列挙での比べ方","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"I5","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"replace"},{"part":"I2","by":["docs/adr/0048-skip-fontsource-families-that-change-during-sync.md"],"kind":"supplement"}]
```

### 仕様書と README

仕様書は、次のとおり変える。

- [`docs/specifications.md:101`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/docs/specifications.md#L101): `fontsource` の行に、`changed between two enumerations` と `The ETag changed after the list was read` の二つの見送りの理由を足す。
- [`docs/specifications.md:103-105`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/docs/specifications.md#L103-L105): 103 行は変えない。104 行に、Fontsource は ID ごとに比べ、比べる値が違う ID と一度目にだけある ID を `changed between two enumerations` の理由で見送り、二度目にだけある ID のエントリーは作らないことを、この ADR へのリンクとともに足す。105 行の「一致しなければ、同期を終了コード 1 で失敗させる」を、Fontsource 以外の配布元の決まりに書き換え、Fontsource で失敗のままにする誤りを足す。
- [`docs/specifications.md:106`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/docs/specifications.md#L106): 「Fontsource は、ZIP を取得したときの ETag が一覧のときと違うときも失敗させる」を、ETag が違うか無いときは `The ETag changed after the list was read` の理由で見送り、取得した ZIP を `files` に記録する、に書き換え、この ADR へのリンクを付ける。

README は、二度の列挙と ETag の扱いを書いていないので、変えない。

## 実装しないこと

- Font Library、Adobe、The League の二度の列挙は変えない。
  [ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) の実行では、ほかの配布元の列挙は合わせて 643 秒より短く、Fontsource の二度の列挙を含む約 1 時間 51 分よりずっと短い。
  列挙の途中に更新が入る時間の幅が狭いので、今の失敗の決まりのままにする。
- 変わったファミリーを取得し直したり、三度目の列挙をしたりしない。
  何度も読むと、どこで止めるかの決まりが要り、そのファミリーの採否が時刻で揺れるからである。
  見送ったファミリーは、次の同期でまた列挙する。
- 列挙を速くする (HEAD を並べる) ことはしない。
  速くしても、列挙の途中の更新は無くならない。
- `--inventory FILE` の同期のコードは変えない。
  その同期は一覧を読まず、`exclusion` が `null` のエントリーだけを取得し、Fontsource の ETag を比べない ([ADR 0017](0017-discover-complete-upstream-font-inventories.md))。

## 不変条件

- I1: Fontsource の二度の列挙で比べる値が違う ID があっても、同期はそのことだけでは失敗しない。
- I2: 二度ともあり比べる値が同じ ID のエントリーは、二度目の応答を変えない場合のエントリーと JSON の値として等しい。
- I3: 一度目にあり、二度目に無いか比べる値が違う ID のエントリーは、一度目の見送りの理由に関わらず、`exclusion` が `changed between two enumerations`、`files` が空の配列、`metadata` が一度目の列挙のものである。
- I4: I3 のエントリーの ID には、`/v1/download/<ID>` の GET を送らない。
- I5: 二度目にだけある ID のエントリーは、出力の `upstream.json` に無い。
- I6: Fontsource の `responses` は、一度目の列挙の応答である。
- I7: Fontsource の ZIP を取得したときの応答の ETag が列挙のときと違うか無ければ、そのエントリーは、`exclusion` が `The ETag changed after the list was read`、`files` が取得した ZIP の一つ、`metadata` が列挙のときのものであり、同期はそのことだけでは失敗しない。
- I8: 二度目の列挙に「失敗のままにする誤り」のどれかがあれば、同期は終了コード 1 で失敗し、出力先を作らない。
- I9: 収録したフォントが一つも無ければ、同期は今と同じく `No fonts could be included in the catalog` の誤りの終了コード 1 で失敗し、出力先を作らない。
- I10: `--inventory` の `FILE` に `changed between two enumerations` か `The ETag changed after the list was read` のエントリーがあれば、そのエントリーの配布物を取得せず、`FILE` の記録のまま出す。
- I11: Font Library、Adobe、The League の二度の列挙が違えば、今と同じく同期は失敗する。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 二度の列挙が同じ | 今と同じ出力 | I2, I6 |
| 一つのファミリーの ETag だけが二度目で違う | そのファミリーだけを見送り、ほかは収録する。そのファミリーの GET を送らない | I1, I2, I3, I4 |
| 一つのファミリーの `/v1/packages` の版だけが二度目で違う | そのファミリーだけを見送る | I1, I3 |
| 一つのファミリーの HEAD が一度目は強い ETag、二度目は HTTP 404 | そのファミリーを `changed between two enumerations` で見送る | I1, I3 |
| 一つのファミリーの HEAD が一度目は HTTP 404 か弱い ETag、二度目は強い ETag | そのファミリーを `changed between two enumerations` で見送る | I1, I3, I4 |
| 一つのファミリーが一度目にだけある | そのファミリーを見送る | I1, I3 |
| 一つのファミリーが二度目にだけある | そのファミリーのエントリーは無い | I5 |
| 一度目は `/v1/fonts` にだけあり、二度目は両方にある | `not listed in /v1/packages` ではなく `changed between two enumerations` で見送る。GET を送らない | I1, I3, I4 |
| 一度目と二度目で、片方にだけある ID の向きが変わる | `changed between two enumerations` で見送る | I1, I3 |
| `/v1/packages` にだけある ID の値が、二度目で違う | `changed between two enumerations` で見送る | I1, I3 |
| 片方にだけある ID が二度の列挙で同じ | [ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md) のとおり見送る | I2 |
| 二度目の `/v1/fonts` に `valid_id` を通らない ID がある | 終了コード 1、出力先を作らない | I8 |
| 二度目の列挙で、両方の一覧にある ID の版が無い | 終了コード 1、出力先を作らない | I8 |
| 二度目の列挙で、HEAD の再試行を使い切る | 終了コード 1、出力先を作らない | I8 |
| すべてのファミリーの値が違い、ほかの配布元に収録するフォントが無い | `No fonts could be included in the catalog` で終了コード 1、出力先を作らない | I3, I9 |
| ZIP を取得したときの ETag が列挙のときと違う | そのファミリーを見送り、`files` は取得した ZIP の一つ | I7 |
| ZIP を取得したときの応答に ETag が無い | そのファミリーを見送り、`files` は取得した ZIP の一つ。`metadata` の `etag` は列挙のときのまま | I7 |
| `--inventory` の `FILE` に、収録したエントリーが一つ以上と、`changed between two enumerations` のエントリーと、`files` が一つの `The ETag changed after the list was read` のエントリーがある | 成功し、`entries` が `FILE` と等しい。見送りのエントリーの `/v1/download/<ID>` を送らない | I10, [ADR 0017](0017-discover-complete-upstream-font-inventories.md) I7 |
| Font Library の二度の列挙が違う | 失敗する | I11 |

## 受けいれ条件

- A1: 不変条件 I1 から I11 のテストが通る。
- A2: 仕様書に、Fontsource の変わったファミリーの見送りが、この ADR へのリンクとともに書かれている。
- A3: メンテナーが `catalog sync --all` を一度動かし、Fontsource の二度の列挙の不一致でも ETag の変化でも失敗しないことを確かめる。
  見送ったファミリーの数を、理由ごとに記録する。

## テスト設計

テストは、今の Fontsource の同期のテストと同じく、差し替えた取得の関数で、回ごとに違う応答を返して確かめる。

- I1, I2, I3, I4: 二度目の列挙で、一つのファミリーの HEAD の ETag、`/v1/packages` の版、HEAD の HTTP 404 をそれぞれ変える。
  そのファミリーだけが `changed between two enumerations` で見送られ、ほかのファミリーのエントリーが二度目の応答を変えない場合のエントリーと等しいことと、そのファミリーの GET が無いことを確かめる。
- I3: 一度目は HTTP 404 か弱い ETag、二度目は強い ETag を返す ID と、片方にだけある ID の向きや値が変わる ID で、理由が `changed between two enumerations` に置き換わることを確かめる。
- I3, I5: 一度目にだけ、二度目にだけある ID を作り、エントリーの有無と理由を確かめる。
- I6: 二度目の `/v1/fonts` の本文を変え、`responses` が一度目の本文であることを確かめる。
- I7: ZIP の応答の ETag を列挙のときと違う値にした場合と、ETag を無くした場合で、同期が成功し、そのエントリーの `exclusion`、取得した ZIP の `files`、列挙のときの `metadata` を確かめる。
- I8, I9: 境界の表の失敗する行で、終了コード 1 と、出力先が無いことを確かめる。I9 は誤りの文も確かめる。
- I10: `changed between two enumerations` のエントリーと、`files` が一つの `The ETag changed after the list was read` のエントリーを含む `FILE` で `--inventory` の同期をし、成功することと、`entries` が `FILE` と等しいことと、見送りのエントリーの `/v1/download/<ID>` への要求が無いことを確かめる。
- I11: Font Library の二度目の応答を変え、今と同じ誤りで失敗することを確かめる。
- 今のテストのうち、次の二つは、この ADR が変える決まりを確かめているので、`adr0048_` のテストに置き換える。
  - `adr0017_i1_i3_reads_fontsource_families_packages_and_strong_etags` の後半 ([`src/catalog/sync_inventory_tests.rs:883-897`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync_inventory_tests.rs#L883-L897)) は、二度目の ETag を変えて `differed` の誤りを確かめる。この部分を外し、I1 と I3 のテストに置き換える。前半 (845-881 行目) は残す。
  - `adr0044_i5_one_sided_families_must_agree_between_two_reads` ([`src/catalog/sync_inventory_tests.rs:1106-1156`](https://github.com/tett23/ktav/blob/206b2a6360c670ffcf899d25be5c0e4927b4d121/src/catalog/sync_inventory_tests.rs#L1106-L1156)) は、同じ三つの入力で見送りを確かめる I3 のテストに置き換える。
- テストの名前は `adr0048_i<番号>_<内容>` と `adr0048_a<番号>_<内容>` の形とする。
  後の ADR が前の ADR の不変条件を変えたときは、変えた不変条件を確かめるテストの名前を、変えた側の ADR の番号に付け直す決まり (dotfiles ADR 0124) なので、置き換えたテストには `adr0017_` と `adr0044_` の名前を残さない。
- A3: 実装の後に、手で `ktav catalog sync --all --version all-1 --to all-1.zip` を動かし、カタログが作られることを確かめ、`upstream.json` の二つの新しい理由の見送りの数を記録する。
  列挙の間に Fontsource が変わらない日は、見送りが 0 件になりうる。
  そのときも、同期が失敗しないことを確かめ、0 件と記録する。
  変わったときの振る舞いは、I1 と I7 のテストで確かめる。
  この実行で、[ADR 0017](0017-discover-complete-upstream-font-inventories.md) の A3 の計測もする。

## トレードオフ

- 利点: Fontsource の一つのファミリーの更新で、ほかの二千を超えるファミリーとほかの配布元の分が作れなくなることが無くなる。
  見送りの理由が `upstream.json` に残るので、どのファミリーが変わったかが分かる。
- 欠点: 同期の途中に更新されたファミリーは、そのカタログに入らない。
  次の同期まで、そのファミリーは使えない。
- 欠点: 二度目の列挙にだけあるファミリーは、エントリーも `responses` も一度目のものなので、`upstream.json` のどこにも残らない。
  同期の途中に足されたファミリーがあったことは、出力からは分からない。
- 欠点: 版の無いファミリーは見送りにしないので、Fontsource の一つの更新で、同期の全体がまだ失敗しうる。
  列挙の途中に、あるファミリーの `/v1/packages` の値から有効な版が消えたときがそれに当たる。
- 欠点: Fontsource だけが、ほかの二度の列挙をする配布元と違う扱いになる。

## 参考文献

- [ADR 0017](0017-discover-complete-upstream-font-inventories.md)
- [ADR 0044](0044-skip-fontsource-families-missing-from-one-list.md)
- Fontsource API: https://api.fontsource.org/v1/fonts
