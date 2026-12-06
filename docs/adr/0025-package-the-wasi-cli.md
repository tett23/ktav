# ADR 0025: WASI 版の CLI を配布する

Status: accepted-pending

## 文脈

[ADR 0012](0012-build-and-publish-cli-releases.md) の CLI リリースに WebAssembly を追加する。
`ktav` の CLI を WASI ランタイムから起動し、ホストから渡したローカルカタログを検索できるようにする。

## 調査した事項

Rust の `wasm32-wasip1` は WASI Preview 1 を使う WebAssembly モジュールを生成する。
Wasmtime は CLI 引数と、明示的に公開したディレクトリを WASI モジュールに渡せる。
既存コードの `cargo build --release --offline --locked --bin ktav --target wasm32-wasip1` は、WASI では無効な `compose_ttf` を `library.rs` が参照しているため、コンパイルに失敗した。

## 実装すること

Release ワークフローに `wasm32-wasip1` を加え、`ktav.wasm`、`LICENSE`、`README.md` を収録したアーカイブと SHA-256 を配布する。
ワークフローは Wasmtime で CLI のバージョンと、ハッシュを確認したローカルカタログの検索を検証する。
WASI で利用できないフォント合成の CLI コマンドと合成用途の選択を、対応プラットフォームに限定する。
WASI では、実行環境が公開したディレクトリと `--state-dir` を使う方法を README で案内する。

## 実装しないこと

ブラウザ向けの API や、WASI での OS フォント列挙、ネットワークからのカタログ取得、合成フォントの生成は対象外とする。

## 不変条件

- I1: WASI 版は Wasmtime で起動でき、公開されたディレクトリのカタログを通常の検証を通して検索できる。
- I2: WASI のアーカイブも公開前に SHA-256 を照合し、公開処理にはネイティブの配布物と一緒に渡す。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `ktav.wasm` と確認済みのカタログを公開したディレクトリ | バージョン取得とローカルカタログ検索に成功する | I1 |
| `ktav.wasm` 用のアーカイブまたは SHA-256 が欠ける | 公開処理が失敗する | I2 |

## 受けいれ条件

- A1: `wasm32-wasip1` のリリースビルドを Wasmtime で起動し、カタログのフォントを検索できる。
- A2: Release ワークフローのビルド行列、パッケージ化、公開で `wasm32-wasip1` のアーカイブ名が一致する。

## テスト設計

- I1、A1: `cargo build --release --locked --target wasm32-wasip1 --bin ktav` の成果物を Wasmtime で起動する。`--version` とカタログ版 `1` の検索結果を確認する。
- I2、A2: YAML のビルド行列と公開スクリプトの配布先を照合する。小さいアーカイブで公開引数を確かめ、WASI のチェックサムが欠けたときの拒否を確かめる。

## トレードオフ

CLI のローカル機能を WASI でも使える。利用者は実行時に、CLI が利用できるディレクトリを指定する必要がある。

## 参考文献

- [Rust の wasm32-wasip1 ターゲット](https://doc.rust-lang.org/rustc/platform-support/wasm32-wasip1.html)
- [Wasmtime の CLI](https://docs.wasmtime.dev/cli-options.html#running-webassembly-cli-programs)
