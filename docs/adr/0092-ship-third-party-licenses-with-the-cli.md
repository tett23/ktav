# ADR 0092: 配布アーカイブに、組み込んだ第三者のライセンス文書を入れる

Status: accepted-pending

## 文脈

ktav の配布アーカイブに入っているライセンス文書は、ktav 自身の `LICENSE` だけである（[ADR 0012](0012-build-and-publish-cli-releases.md)、[ADR 0025](0025-package-the-wasi-cli.md)）。
一方、`ktav` の実行ファイルには、第三者のコードが静的に組み込まれている。
MIT、ISC、BSD-3-Clause、Apache-2.0、FreeType License は、どれもバイナリの配布に、著作権表示、条件文、クレジットのどれかを添えるよう求めている。

Aleph は、このアーカイブから取り出した `ktav` とライセンス文書を同梱する。
アーカイブに文書が無ければ、Aleph の利用者にも届かない。

この ADR は、配布アーカイブに `THIRD_PARTY_LICENSES/` を加え、組み込んだものから機械的に作る。

## 調査した事項

確かめたのは、main のコミット [35be2c1](https://github.com/tett23/ktav/tree/35be2c140008b482c9b79c50fe1274937d4731c3) である（2026-12-30）。

- Release ワークフローは、実行ファイル、`LICENSE`、`README.md` だけをアーカイブに入れる（[release.yml](https://github.com/tett23/ktav/blob/35be2c140008b482c9b79c50fe1274937d4731c3/.github/workflows/release.yml) の「Package and checksum the CLI」）。
  公開済みの v1.0.0-rc7 の macOS のアーカイブも、この三つだけだった。
- `cargo tree --locked -e normal,no-proc-macro` で数えると、組み込まれるクレートは、macOS で 82、Linux x86-64 と Windows で 80、WASI で 47 である。
- crates.io のクレートは、どれもパッケージの中にライセンス文書を持つ。
- Sofel のクレートは git の依存で、クレートのフォルダーではなく、リポジトリの根に `LICENSE` と `THIRD_PARTY_NOTICES.md` を持つ。
  FreeType、HarfBuzz、Unicode などの表示は後者にある。
- `sofel-brotli` は、辞書の BSD-3-Clause の文書（Dropbox）を `src/dictionary/LICENSE` に持つ。
  この表示は、Sofel の `THIRD_PARTY_NOTICES.md` には無い。
- ktav の `src/glyphs/edit/cu2qu.rs` は、fontTools の `cu2qu` の移植である（[cu2qu.rs:1-2](https://github.com/tett23/ktav/blob/35be2c140008b482c9b79c50fe1274937d4731c3/src/glyphs/edit/cu2qu.rs#L1-L2)）。
  ファイルの頭は MIT と書いているが、元の `cu2qu.py` の表示は Apache-2.0（Google Inc.）である。
  リポジトリに、fontTools の著作権表示と許諾の文は無い。
- Rust の標準ライブラリの著作権表示は、ツールチェーンの `share/doc/rust/COPYRIGHT-library.html` にある。
  この文書は、WASI 版に組み込まれる wasi-libc には触れていない。
- 配布 CI の予算は 480 秒で、v1.0.0-rc9 の実行は 501 秒だった（[Issue 115](https://github.com/tett23/ktav/issues/115)）。

クレートと標準ライブラリの文書を集めるスクリプトを試作し、作業用の Linux で動かした。

| ターゲット | 時間 | ファイル | gzip 後の大きさ |
| --- | --- | --- | --- |
| `aarch64-apple-darwin` | 2 秒 | 121 | 約 158 KB |
| `x86_64-unknown-linux-gnu` | 2 秒 | 119 | 約 158 KB |
| `x86_64-pc-windows-msvc` | 2 秒 | 115 | 約 156 KB |
| `wasm32-wasip1` | 1 秒 | 49 | 約 140 KB |

macOS、Windows、WASI の分も Linux で作れた。
時間は、依存を取り終えた状態の値である。

## 実装すること

### 1. アーカイブの中身

五つの配布アーカイブすべての一番上に `THIRD_PARTY_LICENSES/` を置く。
中身は五つとも同じで、配布するターゲットのどれかに組み込まれるものをすべて含む。

```
THIRD_PARTY_LICENSES/
  README                       何の文書か、FreeType のクレジット
  MANIFEST.tsv                 名前、版、ライセンスの式、取得元
  <クレート>-<版>/             crates.io のクレートの文書
  sofel/                       Sofel の LICENSE と THIRD_PARTY_NOTICES.md
  sofel-brotli-<版>/           クレートの中にある文書
  fonttools/                   cu2qu の移植の元
  wasi-libc/                   WASI 版だけに組み込まれる libc
  rust/                        COPYRIGHT-library.html
```

### 2. 文書を集めるスクリプト

`bin/third-party-licenses <出力先>` を足す。
スクリプトは次の順で集める。

1. 配布する五つのターゲットごとに、`cargo tree` で組み込むクレートを求め、合わせる。手続きマクロとビルドだけの依存は、実行ファイルに入らないので除く。
2. クレートのフォルダーの中から、名前が `LICENSE`、`LICENCE`、`COPYING`、`NOTICE`、`COPYRIGHT`、`UNLICENSE`、`THIRD_PARTY_` で始まるファイルを、相対パスを保って写す。大文字と小文字は区別しない。
3. git の依存では、リポジトリの根の同じ名前のファイルも写す。
4. ツールチェーンの `COPYRIGHT-library.html` を写す。
5. クレートから取れない文書は、リポジトリの `licenses/` に置き、そこから写す。いま要るのは fontTools と wasi-libc である。それぞれ、取得元のコミットを書いた `SOURCE` を添える。

crates.io のクレート、git の依存のリポジトリ、標準ライブラリ、`licenses/` のどれかで文書が一つも見つからなければ、名前を出して終了コード 1 で止まる。
出力先がすでにあるときも、上書きせずに止まる。

### 3. CI とリリース

配布 CI の `version` ジョブで一度だけスクリプトを動かし、結果を各ターゲットの `build` ジョブに渡す。
`build` ジョブは、受け取ったフォルダーをそのままアーカイブに入れる。
`publish` ジョブは、公開の前に、五つのアーカイブに `THIRD_PARTY_LICENSES/MANIFEST.tsv` があることを確かめる。

通常の CI の `rust` ジョブでもスクリプトを動かす。
文書の無い依存を足した変更は、リリースのときではなく、プルリクエストで失敗する。

### 4. 移植したコードの決まり

第三者のコードを ktav に移植するときは、ファイルの頭に取得元とライセンスを書き、文書を `licenses/<名前>/` に足す。
この決まりを、仕様書のリリースの節に書く。

## 実装しないこと

- `ktav` に、ライセンスを表示するコマンドを足すこと。文書はアーカイブにあれば足りる。
- 公開済みのアーカイブを差し替えること。Aleph が SHA-256 で照らしているので、同じ名前の差し替えは照合を壊す。
- 移植したコードの表示の漏れを、機械で見つけること。レビューで確かめる。
- ライセンスどうしの組み合わせが許されるかを、機械で判定すること。
- Sofel の `THIRD_PARTY_NOTICES.md` を直すこと。Sofel のリポジトリで扱う。
- 配布 CI の予算を変えること。

## 型とデータ構造

`MANIFEST.tsv` は、タブで区切った四つの欄を持ち、名前と版の順に並べる。

```
<名前>	<版>	<ライセンスの式>	<取得元>
```

ライセンスの式は `Cargo.toml` の `license` の値である。
`licenses/` から写したものは、版の欄に `SOURCE` のコミットを書く。

## 不変条件

- I1: 配布するターゲットのどれかに組み込まれるクレートは、すべて `MANIFEST.tsv` に一行ずつある。
- I2: `MANIFEST.tsv` の各行には、対応する文書が一つ以上ある。
- I3: 文書が見つからないものがあれば、スクリプトは名前を出して終了コード 1 で止まり、公開に進まない。
- I4: 公開する五つのアーカイブは、どれも同じ `THIRD_PARTY_LICENSES/` を含む。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 一つのターゲットだけで使うクレート | 一行と文書がある | I1、I2 |
| 手続きマクロだけのクレート | 行が無い | I1 |
| 同じ名前で版の違う二つのクレート | 二行と二つのフォルダーがある | I1、I2 |
| 根にだけ文書がある git の依存 | 根の文書を写す | I2 |
| 下のフォルダーに文書があるクレート | 相対パスを保って写す | I2 |
| 文書の無いクレート | 終了コード 1、クレートの名前を出す | I3 |
| `COPYRIGHT-library.html` の無いツールチェーン | 終了コード 1 | I3 |
| 出力先がすでにある | 終了コード 1、中身を変えない | I3 |

## 受けいれ条件

- A1: 手動で動かした配布 CI の五つのアーカイブに、同じ `THIRD_PARTY_LICENSES/` がある。
- A2: 通常の CI が予算の 300 秒に収まる。
- A3: 次のリリースの後、Aleph の同梱スクリプトが、`THIRD_PARTY_LICENSES/` を ktav のライセンスのフォルダーに写す。

## テスト設計

I1 から I3 は、`tests/third-party-licenses.sh` で確かめる。
小さな偽の `cargo` と `rustc` を `PATH` に置き、境界の表の行ごとに、出力と終了コードを見る。
本物の依存に対しては、通常の CI がスクリプトを動かして確かめる。
I4 と A1 は、`publish` ジョブの検査と、配布 CI の手動の実行で確かめる。
A2 は、予算の仕組みが記録する。
A3 は、Aleph で ktav の版を上げるときに確かめる。

## トレードオフ

- 使っていないものの文書も入る。
  たとえば macOS のアーカイブに、wasi-libc と Windows 用のクレートの文書が入る。
  ターゲットごとに分けると正確になるが、集める処理と検査が五倍になる。余分な文書は害が無いので、一つにまとめる。
- アーカイブは、圧縮して 160 KB 前後大きくなる。
- 配布 CI の時間が延びる。
  今の配布 CI は予算を 21 秒超えており、公開はこの検査を通らないと行われない。
  次のリリースまでに、別の変更で時間を減らす必要がある。
- 集めた文書をリポジトリにコミットする案は採らない。
  配布 CI は速くなるが、依存を上げるたびに 100 を超えるファイルが変わり、更新を忘れると実物と食い違う。
- `cargo-about` などの道具を使う案も採らない。
  git の依存の根の文書と、クレートの下のフォルダーの文書を拾うための設定が要り、外の道具の版も固定しなければならない。

## 参考文献

- [ADR 0012: GitHub Actions で CLI をビルドして配布する](0012-build-and-publish-cli-releases.md)
- [ADR 0025: WASI 版の CLI を配布する](0025-package-the-wasi-cli.md)
- [ADR 0056: 配布 CI の予算を480秒に上げる](0056-raise-the-release-ci-budget.md)
- [tett23/golem ADR 0007: 配布物の THIRD_PARTY_LICENSES にリンクしたものをすべて入れる](https://github.com/tett23/golem/blob/v0.1.0-rc4/docs/adr/0007-third-party-licenses.md)
- [The Cargo Book: cargo tree](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)
- [FreeType License](https://freetype.org/license.html)
