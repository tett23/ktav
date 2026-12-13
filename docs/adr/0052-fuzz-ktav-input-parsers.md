# ADR 0052: ktav が自分で読む外からの入力をファジングする

Status: superseded-pending [{"part":"A4 とそのテスト設計（配布 CI の予算）","by":["docs/adr/0059-verify-release-budget-on-the-next-release.md"],"kind":"replace"}]

## 文脈

ktav は、ネットワークとユーザーのファイルから来るバイト列を、自分のコードで読む。
カタログの ZIP、Debian のパッケージ、上流の一覧の JSON、ライセンスの文、マニフェストの TOML、字形の編集で読むフォントの表がそれにあたる。
[ADR 0039](0039-reimplement-small-dependencies.md) で ZIP などの小さな依存を再実装したので、ZIP と tar の読み手も ktav のコードになった。
今のテストは、決まった入力と、決まった種の擬似乱数の入力だけを使う。
ヘッダーの長さやオフセットが壊れた入力で、ktav が panic しないこと、大きなメモリーを確保しないこと、止まらなくならないことは、確かめていない。

一方で、フォント、SVG、PNG、伸長の読み手は sofel にあり、sofel はそれらをファジングしている。
ktav の ADR では、sofel が受け持つ読み手を重ねてファジングせず、ktav のコードだけを対象にする。

## 調査した事項

### ktav の中で外からの入力を読むコード

コミット 52d34657297e0c472baf9fa9b45953d033462fd7 で調べた。

| 入力 | 読む関数 | 入力の来る先 | 実装 |
| --- | --- | --- | --- |
| ZIP (中央ディレクトリ、ZIP64、CRC) | `ZipArchive::new` ([`src/zip.rs:178`](../../src/zip.rs))、`by_index` (230 行目)、`by_name` (240 行目) | カタログの ZIP (`src/catalog.rs:809`)、`--from` の ZIP、上流の ZIP (`src/catalog/sync.rs:366`) | ktav の手書き。伸長は `sofel_inflate` (`src/zip.rs:370`) |
| tar (ustar、pax、GNU の長い名前) | `tar::Archive::files` と `select` (`src/tar.rs:26`、32 行目) | Debian のパッケージの data.tar | ktav の手書き |
| ar と data.tar の選び方 | `data_member` (`src/catalog/sync/debian.rs:261`) | Debian のパッケージ | ar は ktav の手書き。xz は `lzma_rust2`、gzip は `sofel_inflate` |
| カタログの `index.json` | `parse_index`、`check_index` (`src/catalog.rs:950`、958 行目) | カタログの ZIP | `serde_json` と、ktav の手書きの検査 |
| Debian の control と copyright の段落、日付 | `paragraphs`、`field`、`copyright_kind`、`timestamp` (`src/catalog/sync/debian.rs:376`、399、316、408 行目) | Debian のスナップショット | ktav の手書き |
| 上流の一覧の記録 (JSON) | `fontsource::release` (`src/catalog/sync/fontsource.rs:41`)、`sil::candidate` (`src/catalog/sync/sil.rs:163`)、`Deb::from_record` (`src/catalog/sync/debian.rs:38`) | ネットワーク | `serde_json` の値を ktav が判定する |
| ライセンスの文 | `license::kind`、`notice` (`src/catalog/sync/license.rs:95`、111 行目)、`sil::check_ofl` (`src/catalog/sync/sil.rs:376`) | 上流のライセンスのファイル | ktav の手書き |
| マニフェストとレシピ (TOML) | `glyphs::manifest::Manifest::parse` (`src/glyphs/manifest.rs:210`)、`EditManifest::parse` (`src/glyphs/edit/manifest.rs:264`)、`compose::Recipe::parse` (`src/compose.rs:90`) | ユーザーのファイル | `toml` と、ktav の手書きの検査 |
| 字形の編集で読むフォントの表 | `glyf::parse` (`src/glyphs/edit/glyf.rs:102`)、`Post::read` (`src/glyphs/edit/tables.rs:244`)、`Names::read` (`src/glyphs/edit/names.rs:38`)、`read_format14` (`src/glyphs/edit.rs:212`) | ユーザーのフォント | ktav の手書き |
| 合成で読むフォントの表 | `compose_color` の `read` (`src/compose_color.rs:201`) と `read_node` (1151 行目)、`compose_emoji` の `read` (`src/compose_emoji.rs:129`) と `check_context_offsets` (513 行目)、`compose_layout::gsub` の `read` (`src/compose_layout/gsub.rs:54`)、`compose_identity::read_string` (`src/compose_identity.rs:335`) | ユーザーとカタログのフォント | sofel で開いたフォントの表を、ktav の手書きで辿る |
| 書き手と読み手の組 | `deflate::compress` (`src/deflate.rs:54`)、`base64::Standard` (`src/base64.rs:28`、48 行目)、`ZipWriter` (`src/zip.rs:494`) | ktav の出力 | ktav の手書き |

`data_member` は引数に `&mut &std::fs::File` を取り (`src/catalog/sync/debian.rs:262`)、バイト列から直接は呼べない。
`check_index`、`paragraphs`、`copyright_kind` などはモジュールの中だけで、`fontsource::release`、`Deb::from_record`、`license::kind` などは `pub(super)` で見える関数である。
これらを含むモジュール (`src/catalog.rs:23` の `sync`、`src/catalog/sync.rs:28-35` の `debian` ほか、`src/lib.rs:10-16` の `compose_*`) も、外から見えない。
`src/`、`tests/`、`Cargo.lock` を `rg -i 'proptest|quickcheck|arbitrary|fuzz'` で探すと、0 件だった。
`tests/reimplemented_dependencies.rs` は、決まった種の xorshift の入力で deflate と SHA-256 を確かめる (22 行目)。

ライブラリの crate の名前は `ktav_fonts` である (`Cargo.toml:2` の `name = "ktav-fonts"`)。
ルートの `Cargo.toml` に `[workspace]` は無い。
いくつかのモジュールは対象の OS で絞られている。
`catalog::sync` と `parse_index` は `cfg(not(target_os = "wasi"))` (`src/catalog.rs:22-23`、948 行目)、`compose_*` と `glyphs` は `cfg(any(target_vendor = "apple", target_os = "linux"))` (`src/lib.rs:7-23`) である。
配布 CI は `wasm32-wasip1` もビルドし (`.github/workflows/release.yml:74`)、`cargo test --workspace --all-targets` を動かす (110 行目)。

ZIP の読み手は、読む前に、記録された大きさのバッファーを確保する。
`read_at` は `vec![0; length]` を作ってから `read_exact` する (`src/zip.rs:164-168`)。
`read_member` はメンバーの圧縮後の大きさを (`src/zip.rs:365-367`)、`ZipArchive::new` は中央ディレクトリの大きさを (200-202 行目)、そのまま `read_at` に渡す。
ar と tar は `Read::take` で読み、記録された大きさを先に確保しない (`src/catalog/sync/debian.rs:288`、`src/tar.rs:140-142`)。

`glyf::parse` は一つの字形のバイト列だけを読み、複合字形の参照は辿らない (`src/glyphs/edit/glyf.rs:102`、182 行目)。
参照を辿るのは `expanded` で、深さが 32 を超えると誤りにする (`src/glyphs/edit/glyf.rs:242-250`)。

### sofel のファジング

sofel の `origin/main` (コミット f888072ee87bba1d7e024a7e629745cb85cbbf2b) で調べた。

- 道具は cargo-fuzz (libFuzzer) である。
  fuzz の crate は `fuzz/` にあり、本体と別の workspace を持つ。
  `libfuzzer-sys` は 0.4.13 (`fuzz/Cargo.toml:12`)、ツールチェーンは `nightly-2026-11-01` (`fuzz/nightly.txt:1`)、CI の cargo-fuzz は 0.13.2 (`.github/workflows/ci.yml:577`) である。
- 実行の制限は `-max_len=20000 -timeout=10 -rss_limit_mb=2048 -malloc_limit_mb=256` である (`fuzz/run.sh:77-79`)。
  この値は sofel の [root ADR 0184](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0184-fuzz-limits-seeds-and-dictionaries.md) と [root ADR 0186](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0186-fuzz-default-rss-limit-and-per-change-artifacts.md) で決めた。
- 変更ごとの CI で各対象を 60 秒、定期の実行 (月曜と木曜) で各対象を 600 秒動かす (`.github/workflows/ci.yml:580`、`.github/workflows/fuzz-scheduled.yml:11`、62 行目)。
  定期の実行は、コーパスを `actions/cache` で次の実行へ持ち越し、失敗した入力を artifact に残す (`.github/workflows/fuzz-scheduled.yml:55-75`)。
- ktav が使う読み手の対象は、次のとおりである。
  SVG は `svg` (`fuzz/src/lib.rs:2012`)、PNG は `png` (2004 行目)、フォントの読み込みは `font` と `face` (100 行目、2024 行目)、文字の組み立ては `shape` (1383 行目)、輪郭と描画は `outline` (563-618 行目)、色は `color` (1969-1978 行目) である。
  `sofel-validate` の対象は、[root ADR 0203](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0203-fuzz-uncovered-entry-points.md) で足すと決めたが、まだ実装されていない。
  `sofel-inflate` を直接呼ぶ対象は無く、`container` (`fuzz/src/lib.rs:1797-1807`) が間接に通す。
- sofel の `fuzz/` は `.gitignore` と `Cargo.lock` をコミットしている (`git ls-tree --name-only f888072 fuzz/`)。
- ktav が依存する sofel の版 (a76793a) は `rust-version = "1.99"` を求める (sofel の `Cargo.toml:13`)。
  `nightly-2026-11-01` がこの版より新しいかは、手元にそのツールチェーンが無く、確かめていない (未確認)。

### ktav の CI と予算

- 通常 CI は `main` への push と pull request で動き (`.github/workflows/adr.yml:1-6`)、`rust` ジョブは 5 分で打ち切る (95 行目)。
  ツールチェーンは stable だけである (111 行目)。
- 通常 CI の `adr` と `rust` の計測時間の合計は 300 秒以内である ([ADR 0013](0013-separate-adr-and-rust-ci.md) の A2、`docs/budgets.md:5`)。
  計測は `adr` から `rust` へ経過秒数を引き継いで足す (`bin/ci-elapsed-seconds`)。

## 実装すること

### 対象の範囲

ktav のコードが外からの入力を読む経路だけを対象にする。
sofel の読み手 (フォント、SVG、PNG、伸長、文字の組み立て、描画) は、sofel のファジングに任せる。
ktav の対象が sofel のコードを通ることはあるが、sofel の読み手そのものを呼ぶための対象は作らない。

### 入口の関数

`ktav_fonts` のライブラリに `#[doc(hidden)] pub mod fuzzing` を置く。
このモジュールは、対象ごとに `pub fn <対象>(data: &[u8])` を一つ持つ。
入口の関数は、入力を対象の関数に渡し、`Result` の誤りは捨てる。
入口の関数が panic するのは、下の不変条件が破れたときだけである。
このモジュールは、対象の名前と入口の関数の組の表 `pub const TARGETS: &[(&str, fn(&[u8]))]` も持つ。
テストは、この表で名前から入口を選ぶ。

このモジュールは `cfg(fuzzing)` で隠さない。
stable の `cargo test` で、種と回帰の入力を同じ関数に通すためである。
ただし、入口ごとに、呼ぶモジュールと同じ `cfg` を付ける。
`TARGETS` にも、その `cfg` の下でだけ入口を並べる。
入口が呼ぶ関数と、それを含むモジュールの見える範囲は、`pub(crate)` まで広げてよい。
`pub` にして公開の API に加えることはしない。

### 読み手の直し

`read_at` は、大きさが入力の残りを超えるときは、バッファーを確保せずに `ZipError::InvalidArchive` を返す。
入力の残りは、`Seek` で入力の終わりの位置を求めて決める。
壊れた ZIP の記録が、記録された大きさのメモリーを確保させないためである。
今のコードも、確保した後の `read_exact` で `ZipError::Io` を返すので、誤りの種類で直したかを見分ける。

`data_member` は、`&mut &std::fs::File` の代わりに `Read` を取る形に直す。
呼び出し側の振る舞いは変えない。

### 対象

テキストを取る関数には、入力を UTF-8 として読んで渡す。
UTF-8 として読めない部分は、置き換え文字にする (`String::from_utf8_lossy`)。
バイト列のほかの引数は、次の表のとおり、入力の先頭のバイトか定数から決める。
数は、ビッグエンディアンで読む。
先頭のバイトが足りない入力では、その関数を呼ばない。

| 対象 | 入口が呼ぶもの | ほかの引数 | `cfg` |
| --- | --- | --- | --- |
| `zip` | `ZipArchive::new` に `Cursor` で入力を渡し、各メンバーを `by_index` で開いて中身を最後まで読み、名前で `by_name` も引く | なし | なし |
| `tar` | `tar::Archive::files` で各ファイルを読み、`select` も呼ぶ | `select` は、どのパスも選ばない関数と上限 `u64::MAX` で一度、どのパスも選ぶ関数と上限 0 で一度呼ぶ | なし |
| `deb` | `data_member` で data.tar を選び、それを `tar::Archive::files` で読む | なし | `not(target_os = "wasi")` |
| `catalog_index` | `parse_index` (中で `check_index` を呼ぶ) | 版は定数 `"1"` | `not(target_os = "wasi")` |
| `debian_text` | `paragraphs`、各段落の `field`、`copyright_kind`、`timestamp` | `field` の鍵は定数 `"License"` | `not(target_os = "wasi")` |
| `upstream_record` | 入力を JSON として読めたときだけ、`fontsource::release`、`sil::candidate`、`Deb::from_record` | `from_record` の URL は定数 `"https://example.invalid/fuzz.deb"` | `not(target_os = "wasi")` |
| `license` | `license::kind`、`notice`、バイト列のまま `sil::check_ofl` | なし | `not(target_os = "wasi")` |
| `manifest` | `Manifest::parse`、`EditManifest::parse`、`Recipe::parse` | 基準のパスは定数 `/nonexistent`。どの関数もファイルを読まない | `any(target_vendor = "apple", target_os = "linux")` |
| `edit_tables` | 入力を一つの字形として `glyf::parse` し、どの字形番号にもその結果を返す関数で `expanded(0, ..., 0)` を呼ぶ。先頭 2 バイトを除いた残りを `Post::read`、入力を `Names::read` と `read_format14` に渡す | `Post::read` の字形の数は先頭 2 バイト | `any(target_vendor = "apple", target_os = "linux")` |
| `compose_tables` | `FontRef::from_index(入力, 0)` で開けたときだけ、`compose_color`、`compose_emoji`、`compose_layout::gsub` の `read`。開けなくても、先頭 4 バイトを除いた残りを表として `read_node`、`check_context_offsets`、`read_string` に渡す | バイトは先頭を 1 バイト目と数える。`read_node` は 1 バイト目を 3 で割った余りで `Kind` を、2-3 バイト目で位置を決める。`check_context_offsets` は 1-2 バイト目を型にする。`read_string` は 1-2 バイト目を位置、3-4 バイト目を長さにする | `any(target_vendor = "apple", target_os = "linux")` |
| `roundtrip` | 下の I2 の三つの往復を確かめる | ZIP のメンバーの名前は定数 `member`、書き方は既定の `FileOptions` | なし |

対象を足すときは、この ADR か後の ADR で決める。

### fuzz の crate と動かし方

- `fuzz/` に cargo-fuzz の crate `ktav-fonts-fuzz` を置き、`fuzz/Cargo.toml` に自分の `[workspace]` を書いて、本体と別の workspace にする。
  依存は `ktav-fonts` (パス `..`) と `libfuzzer-sys` 0.4.13 である。
  `fuzz/Cargo.lock` をコミットする。
  `fuzz/.gitignore` に `corpus/`、`artifacts/`、`target/` を書く。
- 対象ごとに `fuzz/fuzz_targets/<対象>.rs` を置き、`ktav_fonts::fuzzing::<対象>` を呼ぶ。
- ツールチェーンは `fuzz/nightly.txt` に書き、sofel と同じ `nightly-2026-11-01` にする。
  そのツールチェーンで ktav の依存をビルドできなければ、ビルドできる一番古い nightly にし、その日付と理由を実装の pull request に書く。
  cargo-fuzz は 0.13.2 を `--locked` で入れる。
- `fuzz/run.sh <対象> <秒>` で一つの対象を動かす。
  `fuzz/seeds/<対象>` と、あれば `fuzz/regressions/<対象>` を、いつも追加のコーパスとして渡す。
  制限は sofel と同じ `-max_len=20000 -timeout=10 -rss_limit_mb=2048 -malloc_limit_mb=256` にする。
  `zip`、`tar`、`deb` には、魔法の数とヘッダーの文字列を並べた辞書 `fuzz/dict/<対象>.dict` を渡す。
- 種の入力を `fuzz/seeds/<対象>/` に、回帰の入力を `fuzz/regressions/<対象>/` に置き、コミットする。
  どの対象にも種を一つ以上置く。
  一つのファイルは 20000 バイト以内にする。
- 実行中に増えるコーパス (`fuzz/corpus/`) と失敗の入力 (`fuzz/artifacts/`) はコミットしない。
  見つかった失敗の入力は、直したときに `fuzz/regressions/<対象>/` へ移す。

### stable の CI で種と回帰を通す

`tests/fuzz_inputs.rs` で、`fuzz/seeds/` と `fuzz/regressions/` のすべてのファイルを、ディレクトリの名前の対象の入口に通す。
このテストは、通常 CI の `rust` ジョブと、配布 CI のテストの `cargo test` で動く。
通常 CI では、ファジングそのものは動かさない。

### 定期の実行

`.github/workflows/fuzz-scheduled.yml` を足す。

- トリガーは、月曜と木曜の `schedule` と `workflow_dispatch` だけにする。
  push と pull request では動かさない。
- 対象ごとの行列で、各対象を 600 秒動かし、ジョブは 30 分で打ち切る。
- 種の入力をコーパスに加えて始める。
- コーパスは `actions/cache` で次の実行へ持ち越す。
- 失敗したときは、`fuzz/artifacts/<対象>` を artifact に残し、ジョブを失敗させる。

### sofel のコードで起きた失敗

ktav の対象が sofel のコードの中で失敗したときは、その入力と、失敗した sofel の関数を記録して sofel に直させる。
ktav は、直った sofel の版に依存を上げてから、その入力を `fuzz/regressions/` に移す。

### 文書

- 仕様書の「CI」の節に、定期の実行と、種と回帰の入力のテストを書く。
- README の「Contributing」に、`sh fuzz/run.sh <対象> <秒>` の動かし方と、nightly のツールチェーンが要ることを書く。
  `fuzz/seeds/` と `fuzz/regressions/` もテストの入力であることを、同じ節に書く。

## 実装しないこと

- 変更ごとの CI でのファジング。
  通常 CI の予算は 300 秒で、対象ごとに 60 秒動かすと、予算を超えるためである。
- sofel の読み手を呼ぶための対象と、HarfBuzz や fontTools と比べる差分のファジング。
  sofel の [root ADR 0205](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0205-differential-fuzz-against-harfbuzz.md) が受け持つ。
- ネットワークの応答 (`ureq`) と、ktav が自分で書いた状態のファイル (`src/local.rs`、`src/imports.rs`、`src/permissions.rs` の JSON) の読み手。
  前者は依存の crate が読み、後者は外から来ないためである。
- `arbitrary` で構造を作る対象。
  まずバイト列の入力と種で始め、届かない経路が見つかったら後の ADR で足す。

## 不変条件

- I1: どの対象の入口も、20000 バイト以内のどの入力でも panic せず、libFuzzer の制限 (`-timeout=10 -rss_limit_mb=2048 -malloc_limit_mb=256`) の中で戻る。
- I2: `roundtrip` の入口は、20000 バイト以内のどの入力 `b` でも、次の三つが成り立つことを確かめる。
  `sofel_inflate` で `deflate::compress(b)` を伸長すると `b` に戻る。
  `base64::Standard` で `b` を符号化して復号すると `b` に戻る。
  `ZipWriter` で `b` を名前 `member` の一つのメンバーとして既定の `FileOptions` で書き、`ZipArchive` で読むと、メンバーは一つだけで、名前は `member`、中身は `b` である。
- I3: `fuzz/seeds/` と `fuzz/regressions/` のどのファイルも、そのディレクトリの名前の対象の入口に通すと panic せずに戻る。
- I4: `fuzz/fuzz_targets/` の対象の集合、`fuzzing::TARGETS` の名前の集合、`fuzz/seeds/` のディレクトリの集合、定期の実行の行列の集合は、すべて同じである。
  どの種のディレクトリにも、ファイルが一つ以上ある。
  `fuzz/regressions/` のディレクトリの名前は、どれも対象の集合に入る。
  ただし、この比べ方は、すべての `cfg` が成り立つ対象 (macOS と Linux) でだけ確かめる。
- I5: `.github/workflows/fuzz-scheduled.yml` のトリガーは `schedule` と `workflow_dispatch` だけである。
- I6: `read_at` は、長さが位置から入力の終わりまでを超えるとき、`ZipError::InvalidArchive` を返す。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空の入力 (すべての対象) | panic せずに戻る。`roundtrip` は三つの往復が成り立つ | I1、I2 |
| 1 バイトの入力 | panic せずに戻る | I1 |
| 種のファイル | panic せずに戻る | I1、I3 |
| 種のファイルの最後の 1 バイトを落とした入力 | panic せずに戻る | I1 |
| ちょうど 20000 バイトの入力 | panic せずに戻る | I1、I2 |
| ZIP のメンバーの圧縮後の大きさを 0xFFFFFFFF にした入力 | `by_index` が `ZipError::InvalidArchive` を返す | I1、I6 |
| ZIP の中央ディレクトリの大きさが入力より大きい入力 | `ZipArchive::new` が `ZipError::InvalidArchive` を返す | I1、I6 |
| `read_at` に、位置から入力の終わりまでとちょうど同じ長さを渡す | 読める | I6 |
| `read_at` に、位置から入力の終わりまでより 1 大きい長さを渡す | `ZipError::InvalidArchive` を返す | I6 |
| tar のパスに `..` を含む入力 | `tar::Archive::files` が誤りを返す | I1 |
| `data.tar` のメンバーの大きさが `9999999999` の ar | `data_member` が戻り、読むと入力の終わりで止まる | I1 |
| ほかのメンバーの大きさが `9999999999` の ar | `data_member` が誤りを返す | I1 |
| `glyf` の複合字形が自分を参照する入力 | `expanded` が誤りを返す | I1 |
| 種のディレクトリの集合に無い名前を含む集合 | I4 の比べる関数が失敗を返す | I4 |
| `TARGETS` に無い対象の名前を含む集合 | I4 の比べる関数が失敗を返す | I4 |
| `on:` の下に `push` を含む文字列 | I5 の比べる関数が失敗を返す | I5 |

## 受けいれ条件

- A1: I2 から I6 のテストが、通常 CI の `rust` ジョブで通る。
- A2: すべての対象を `sh fuzz/run.sh <対象> 60` で手元で動かし、どれも失敗しない。
  失敗が見つかったら、直して回帰の入力に加えてから、もう一度動かす。
- A3: 定期の実行を `workflow_dispatch` で一度動かし、すべての対象が 600 秒を終える。
  実行の URL を実装の pull request に書く。
- A4: 通常 CI と配布 CI の計測時間の合計が、この変更の後も、それぞれ 300 秒以内である。
- A5: `fuzz/nightly.txt` のツールチェーンで、`cargo fuzz build` がすべての対象をビルドできる。

## テスト設計

- I1: libFuzzer の実行で確かめる (A2、A3)。
  メモリーの確保の上限は、libFuzzer の `-malloc_limit_mb` が確かめる。
  境界の表の入力は、`fuzz/regressions/<対象>/` に置き、I3 のテストで stable でも panic しないことを通す。
  入口は `Result` を捨てるので、境界の表で誤りを期待する行は、入口ではなく、読む関数を直接呼ぶ単体テストで確かめる。
- I2: `roundtrip` の入口を、境界の表の入力 (空、1 バイト、20000 バイト) と、決まった種の xorshift の入力で呼ぶ単体テストを書く。
  xorshift は `tests/reimplemented_dependencies.rs:22` の `random_bytes` と同じものを、テストのファイルに写す。
  入口が往復の失敗で panic することは、伸長の関数を壊れた結果を返す関数に差し替えずには起こせないので、`roundtrip` の比べる部分を、二つのバイト列を取る関数に分け、違うバイト列で panic することを確かめる。
- I3: `tests/fuzz_inputs.rs` で、二つのディレクトリのすべてのファイルを、`fuzzing::TARGETS` で選んだ入口に通す。
- I4: 四つの集合と、回帰のディレクトリの名前の集合を受け取って比べる関数を、`fuzzing` に置く。
  `tests/fuzz_inputs.rs` で、実物のツリーから集めた集合を渡して成り立つことを確かめる。
  定期の実行の行列は、ワークフローのファイルの行列の行を読んで集める。
  失敗する側は、作った集合を渡して確かめる。
- I5: `on:` の下のキーを文字列から読んで比べる関数を `tests/fuzz_inputs.rs` に置き、実物のワークフローのファイルで成り立つことと、`push` を含む文字列で失敗を返すことを確かめる。
- I6: `src/zip.rs` の単体テストで、境界の表の ZIP の行を確かめる。
- テストの名前は `adr0052_i<番号>_<内容>` とする。
- A2: 手元で、すべての対象を順に `sh fuzz/run.sh <対象> 60` で動かし、各対象の終了コードを実装の pull request に書く。
- A3: `gh workflow run fuzz-scheduled.yml` で動かし、結果の URL を実装の pull request に書く。
- A4: 実装の pull request の通常 CI のログと、配布 CI の手動実行のログで、予算の検査の合計を確かめる。
- A5: 手元で `cargo +"$(cat fuzz/nightly.txt)" fuzz build` を動かし、終了コードを実装の pull request に書く。

## トレードオフ

- 利点:
  - ktav の手書きの読み手のうち、ネットワークとユーザーのファイルから来るものを、壊れた入力で確かめられる。
  - sofel と同じ道具と制限なので、動かし方と失敗の読み方を一つ覚えれば両方に使える。
  - 種と回帰の入力は stable の通常 CI で通るので、一度直した失敗が戻らない。
  - 通常 CI の時間は、種と回帰のテストの分しか増えない。
- 欠点:
  - 変更ごとにはファジングしないので、壊れた変更は、次の定期の実行まで見つからない。
    月曜と木曜に動かすので、最大で 4 日遅れる。
  - nightly のツールチェーンを `fuzz/` のためだけに持つ。
    ktav の依存が、固定した nightly より新しい Rust を求めたら、`fuzz/nightly.txt` を上げる必要がある。
  - 入口の関数のために、いくつかの関数の見える範囲を `pub(crate)` に広げ、`data_member` の引数の型を変える。
  - `ktav_fonts::fuzzing` は `doc(hidden)` だが、`pub` なので、外の crate からも呼べる。
  - `fuzz/` は別の workspace なので、通常 CI の `cargo test --workspace` と `clippy --workspace` は `fuzz/fuzz_targets/` をコンパイルしない。
    対象のファイルは入口を一つ呼ぶだけだが、壊れたら次の定期の実行まで見つからない。

## 参考文献

- sofel の [root ADR 0177](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0177-fuzz-targets-for-untrusted-paths.md)、[root ADR 0184](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0184-fuzz-limits-seeds-and-dictionaries.md)、[root ADR 0186](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0186-fuzz-default-rss-limit-and-per-change-artifacts.md)、[root ADR 0203](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0203-fuzz-uncovered-entry-points.md)、[root ADR 0205](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0205-differential-fuzz-against-harfbuzz.md)、[root ADR 0206](https://github.com/tett23/sofel/blob/f888072ee87bba1d7e024a7e629745cb85cbbf2b/docs/adr/0206-fuzz-round-trip-checks.md)
- cargo-fuzz: https://github.com/rust-fuzz/cargo-fuzz
- libFuzzer の options: https://llvm.org/docs/LibFuzzer.html#options
