# ADR 0063: Rust の関数名付きで ktav の CPU 使用箇所を計測する

Status: accepted-pending

## 文脈

ktav の処理が遅いとき、コマンドの経過時間と、どの関数が CPU を使ったかを同じ条件で調べたい。
システムフォントの検索では、索引の再利用、フォントの読み直し、OS のファイルキャッシュが計測結果に影響する。
変更前と変更後を比べるには、これらの条件を記録し、出力が等しいことも確かめる必要がある。

## 調査した事項

コミット `de819b4df2b9a873818350d807d417da0d021168` の Cargo マニフェスト、ソース、テスト、文書を調べた。
ktav の CPU サンプルを採取する専用の手順や Cargo プロファイルは見つからなかった。
[ADR 0041](0041-index-system-fonts-per-machine.md) はシステムフォント検索の経過時間を `/usr/bin/time -p` で測っている。
[ADR 0062](0062-allow-an-uncached-system-font-search.md) は、既存の索引を使わずに検索する `--refresh-system-index` を定めている。

この Mac の Xcode では、`xcrun xctrace list templates` に `Time Profiler` があり、`xcrun xctrace help record` に `--launch` がある。
Cargo は `release` を継承し、デバッグ情報を含めた独自のビルドプロファイルを定義できる。

## 実装すること

`release` の最適化設定を継承し、`debug = "line-tables-only"` と `strip = "none"` を指定した Cargo プロファイル `profiling` を追加する。
開発者は `cargo build --locked --profile profiling --bin ktav` で計測用の実行ファイルを作る。

初回は macOS で、システムフォント検索と合成の二つを計測する。
検索は既存の索引を使う場合と `--refresh-system-index` を指定する場合を比べる。
計測用の状態ディレクトリとキャッシュを用意し、索引を使う計測の前に一度検索して索引を作る。
OS のファイルキャッシュの状態は、ktav の索引の有無とは別に記録する。
合成では、コミットまたは SHA-256 で固定した再配布可能なフォントとレシピを使い、試行ごとに新しい出力先を指定する。

各条件で、同じ計測用バイナリと引数を使い、サンプリングなしの経過時間と Instruments Time Profiler の CPU サンプルを別々に採る。
CPU サンプルには Rust の関数名とサンプル数を残す。
経過時間と CPU サンプルは単位と測定範囲を明記し、サンプル比率から待ち時間を求めない。
比較する条件、ビルドのコミット、Rust と OS の版、実行コマンド、試行ごとの値、生ログの場所、観測と解釈を `docs/research/` に記録する。

## 実装しないこと

製品 CLI への計測オプションの追加、新しい Rust 依存関係の導入、通常の CI での計測、性能予算の追加は扱わない。
Linux と WASI のサンプリングは初回の対象外とする。

## 不変条件

- I1: 同じ入力と初期状態で、通常の release ビルドと profiling ビルドの終了ステータスと標準出力が一致し、生成するフォントとライセンス文書のバイト列も一致する。
- I2: 計測は一時ディレクトリ内の ktav 状態と出力先を使い、通常使用する ktav の索引とライブラリを書き換えない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 索引を作った後の検索 | 両ビルドが同じ JSON を返す | I1、I2 |
| 再読み込みを指定した検索 | 両ビルドが同じ JSON を返し、計測用の索引だけを更新する | I1、I2 |
| 有効な合成レシピ | 両ビルドが同じフォントとライセンス文書を生成する | I1、I2 |
| 存在しない合成レシピ | 両ビルドが同じ失敗ステータスを返す | I1、I2 |

## 受けいれ条件

- A1: macOS のシステムフォント検索と合成で、実行ファイルの Rust 関数名が付いた CPU サンプルを少なくとも一つずつ採取できる。
- A2: A1 の各操作についてサンプリングを付けない経過時間を各条件で 5 回以上測り、全試行の値と中央値を再現手順とともに `docs/research/` に記録する。

## テスト設計

I1 と I2 は、同じシステムフォント集合と同じ合成入力を使い、二つのビルドを境界の表に従って動かす。
終了ステータス、標準出力、生成物を比較し、索引と生成物の書き込み先を確認する。
macOS では対象の ktav プロセスに一時ディレクトリを `HOME` として渡し、`--state-dir` にも一時ディレクトリ内のパスを指定する。
システムフォント索引は計測用の `HOME` の `Library/Caches/ktav/system-fonts.json` にできることを確認する。
Instruments で起動するときは、対象の ktav プロセスに `xctrace record --env` で同じ `HOME` を渡す。

A1 は `xcrun xctrace record --template 'Time Profiler' --output TRACE --launch -- KTAV ARGS…` で記録し、採取したスタックに ktav または依存する Rust クレートの関数名が出ることを確認する。
一回の実行が短くてサンプルを取れない場合は、同じ操作の反復を記録し、反復回数と集計したプロセスの範囲を記す。
A2 は各条件でプロファイラを起動せずに測る。
索引を作るための実行とサンプリングを付けた実行は中央値の集計から外す。

## トレードオフ

開発用のビルドを別にすることで、通常の配布設定を保ちながら Rust のスタックを読める。
サンプリングの分解能は実行時間と採取間隔に依存する。
短い関数ごとの時間や I/O 待ちの内訳は CPU サンプルから求められないため、必要になった時点で追加の測定方法を検討する。

## 参考文献

- Rust Project, [The Cargo Book の Profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) の `debug`、`strip`、Custom profiles。
- Apple, Xcode の `xctrace list templates` と `xctrace help record` のローカル出力。
