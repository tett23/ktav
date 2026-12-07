# ADR 0038: 通常 CI で clippy を動かす

Status: accepted-pending

## 文脈

通常 CI の `rust` ジョブは、整形、ビルド、テストを行うが、clippy を動かさない ([ADR 0013](0013-separate-adr-and-rust-ci.md))。
そのため、clippy の警告は手元で `cargo clippy` を動かした人だけが気づき、main に残っている。
この ADR は、`rust` ジョブで clippy を動かし、警告を一つでも残すと CI が失敗するようにする。

## 調査した事項

main (2ecb6d4) で、clippy 0.1.100 (0ef1bc3860 2026-11-09) の `cargo clippy --workspace --locked --all-targets` は、次の 12 件の警告を出した。

| ファイル | 件数 | lint の内容 |
| --- | --- | --- |
| `src/catalog.rs:299` | 1 | `if` を一つにまとめられる |
| `src/compose_cff.rs:383` | 1 | 定数の幅の `chunks_exact` は `as_chunks` にできる |
| `tests/compose_identity.rs:265` | 1 | 同上 |
| `tests/imports.rs:48`、`76`、`85` | 6 | 参照から一要素のスライスを作るのに `clone` は要らない |
| `tests/local.rs:193`、`200`、`203` | 3 | 借用しなくても型が合う |

`rust` ジョブの今の手順は、次のとおりである (`.github/workflows/adr.yml`)。

- `rustup toolchain install stable --profile minimal --component rustfmt` で、stable のツールチェインと rustfmt を入れる。
- 依存の取得物と `target` を、`ktav-ci-v2-<イメージ>-<ターゲット>-<コンパイラの版>-<ロックファイルのハッシュ>` のキーで復元する。キャッシュは、main への push で復元できなかったときだけ保存する。
- `cargo +stable fmt --all -- --check`、`cargo +stable build --workspace --locked --all-targets`、`cargo +stable test --workspace --locked --all-targets` を、この順に動かす。

プルリクエスト #39 の CI では、`rust` ジョブは 48 秒、`adr` ジョブは 6 秒だった ([実行](https://github.com/tett23/ktav/actions/runs/47796438941))。
予算は、二つのジョブの計測時間の合計で 300 秒である ([予算の一覧](../budgets.md))。

キャッシュの復元には `restore-keys` が無く、キーが完全に一致したときだけ復元する (`.github/workflows/adr.yml:120`〜`131`)。
予算の検査はプルリクエストでも動き、合計が予算を超えるとジョブが失敗する (`.github/workflows/adr.yml:168`〜`171`、`bin/check-ci-budget`)。

### 推測

clippy は、依存のクレートをビルドの成果物とは別の形 (メタデータだけ) でコンパイルすると考えている。
この推測が正しければ、今のキャッシュの `target` には clippy の依存の成果物が無く、キャッシュを作り直すまでは、clippy が依存を毎回コンパイルする。
CI での clippy の時間は計測していない。

## 実装すること

### CI の手順

`rust` ジョブに、次の変更を加える。

- ツールチェインを入れる手順で、`--component rustfmt,clippy` とし、clippy も入れる。
- 整形の検査の後、ビルドの前に、`cargo +stable clippy --workspace --locked --all-targets -- -D warnings` を動かす。警告が一つでもあれば、この手順が失敗し、ジョブが失敗する。
- キャッシュのキーの頭を `ktav-ci-v2` から `ktav-ci-v3` に変える。clippy の依存の成果物を含むキャッシュを、main への次の push で作り直すためである。
- キャッシュの復元に、`restore-keys` として、キーの頭を `ktav-ci-v2` にした同じキーを足す。v3 のキャッシュが無い間も、ビルドとテストの依存の成果物を v2 のキャッシュから復元するためである。

実装のプルリクエストの CI が、clippy の依存のコンパイルで予算を超えたときは、予算を緩めず、実装を止めて指示者に報告する。

clippy の lint の設定 (`Cargo.toml` の `[lints]` や `clippy.toml`) は足さない。
clippy の既定の lint をそのまま使う。

### 今ある警告

この ADR の実装は、実装の時点の main にある clippy の警告をすべて直す。
直し方は、clippy が示す書き換えに従い、振る舞いを変えない。
lint を `#[allow]` で黙らせるのは、書き換えると振る舞いが変わるか、書き換えた形が読みにくくなるときだけとし、その理由を同じ行の注釈に書く。

### 文書

`docs/specifications.md` の「CI」の節の `rust` の説明を、「整形、clippy、ビルド、テスト」とする。
README の「Contributing」の節に、`cargo +stable clippy --workspace --locked --all-targets -- -D warnings` を足す。

## 実装しないこと

- Release ワークフローで clippy を動かすこと。配布 CI の 300 秒の予算を、四つのターゲットの clippy の時間で延ばさないためである。
- ツールチェインの版を固定すること。今の CI と同じく stable を使う。
- clippy の `pedantic` や `nursery` の lint を有効にすること。

## 不変条件

なし。
この ADR は CI の手順と設定だけを決め、どの入力でも成り立つ性質を持たないためである。
確かめることは、受けいれ条件に書く。

## 受けいれ条件

- A1: この ADR を実装するプルリクエストの CI で、clippy の手順が動き、成功する。
- A2: 実装を入れた時点の stable で、実装のブランチの `cargo +stable clippy --workspace --locked --all-targets -- -D warnings` が終了コード 0 で終わる。
- A3: 手で確かめる。実装のブランチから使い捨てのブランチを作り、clippy の警告を一つ足したコミットで使い捨てのプルリクエストを作る。その CI の `rust` ジョブが clippy の手順で失敗することを見たら、プルリクエストを閉じ、ブランチを消す。
- A4: 実装を入れた main への最初の push (キャッシュを作り直す) と、その後の push (v3 のキャッシュを復元する) の CI の計測時間を、実装の報告に書く。後の push の両ジョブの合計が、予算の 300 秒以下である。

## テスト設計

CI の設定は自動のテストで確かめないので、受けいれ条件の A1、A3、A4 を、実装の後に実際に CI を動かして確かめる。
A2 は、実装のブランチで `cargo +stable clippy --workspace --locked --all-targets -- -D warnings` を動かして確かめる。
今ある警告を直した後に、`cargo test --workspace --locked --all-targets` が通ることで、振る舞いが変わっていないことを確かめる。

## トレードオフ

ツールチェインを固定しないので、stable の新しい版が lint を足すと、コードを変えていないプルリクエストでも CI が失敗することがある。
そのときは、新しい lint の警告を直すプルリクエストを先に入れる。
通常 CI と配布 CI のワークフローは、どちらも stable を使う (`.github/workflows/adr.yml:111`、`.github/workflows/release.yml:31`)。
版を固定すれば CI は安定するが、clippy だけを固定するとビルドとテストの版と食い違うので、両方のワークフローの版を同じに固定する必要がある。

clippy は通常 CI の Linux x86-64 のターゲットだけで動くので、ほかのターゲット (WASI など) でだけコンパイルするコードの警告は拾わない。

clippy の手順の分だけ、`rust` ジョブの時間が延びる。
キャッシュを作り直した後は、依存のメタデータを復元できるので、延びる時間は ktav のクレートの検査の分になると考えている (推測)。

## 参考文献

- [ADR 0013](0013-separate-adr-and-rust-ci.md)
- [ADR 0029](0029-limit-release-ci-and-cache-rust-builds.md)
- Clippy: https://doc.rust-lang.org/clippy/
