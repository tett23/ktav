# 合成前検査を再利用したフォント合成の計測

## 概要

[ADR 0065](../adr/0065-reuse-verified-composition-inputs.md) の回帰テストでは、管理下の合成で元フォントとライセンス文書に対する SHA-256 計算が各3回から各1回になった。
実機の5試行の中央値は Andika の合成で 51.374 ms から 38.695 ms に、Source Serif 4 と League Spartan の合成で 71.175 ms から 62.940 ms になった。

## 測定経路

```mermaid
flowchart LR
    Fixture["同じカタログとレシピ"] --> Old["変更前の profiling ビルド"]
    Fixture --> New["検証結果を引き渡す profiling ビルド"]
    Old --> Compare["生成物と経過時間を比較"]
    New --> Compare
```

## 環境と方法

Apple M1 Max、macOS 27.0、Rust 1.100.0 で、[ADR 0063 のプロファイル](2026-12-13-ktav-rust-profiling.md)を使った。
ベースラインは `dce7f6b` と同じ Rust ソースで、変更後は `6df82e2` である。
同じレシピ、カタログ、状態で、ウォームアップの後に前後を交互に各5回実行した。
経過時間は CLI の開始から標準出力をパイプから取得するまでである。
別の実行で各条件の Instruments Time Profiler を1回記録した。

## 結果

| レシピ | 変更前の実行順（ms） | 変更後の実行順（ms） | 中央値（変更前 → 変更後） |
| --- | --- | --- | --- |
| Andika | 47.802, 47.885, 56.244, 51.374, 54.133 | 38.967, 36.841, 38.313, 42.646, 38.695 | 51.374 → 38.695 ms |
| Source Serif 4 と League Spartan | 77.112, 66.724, 65.609, 71.175, 81.825 | 59.379, 65.680, 62.940, 60.413, 63.866 | 71.175 → 62.940 ms |

| レシピ | SHA-256 がスタック先頭だった件数と総数（変更前） | 変更後 |
| --- | ---: | ---: |
| Andika | 20 / 42 | 12 / 48 |
| Source Serif 4 と League Spartan | 10 / 85 | 5 / 86 |

標準出力、フォント、`composition.json`、添付文書は、同じ出力パスを使った両ビルドでバイト単位で一致した。
公開 API に渡す改変文書、カタログのハッシュ不一致、ローカルフォントの変更と権利不足を含む、対象の回帰テスト5件が通過した。

## 再現と限界

公開カタログ第1版の ZIP の SHA-256 は `c6645ad948358398181ad2814e738151bb0bcd7b866e7e8cf907924efc251275` である。
単一のレシピは [ADR 0063 の計測記録](2026-12-13-ktav-rust-profiling.md#再現手順)と同じである。
複数のレシピでは、六つの文字種に Source Serif 4 Regular、次の特例文字に League Spartan Regular を使った。
この六つの文字種の調整は既定値で、ファミリ名は `Profile Composite` である。

```toml
[[special]]
characters = "AĬĭŦŧǄǅǆǇǈǉǊǋǌǪǫǺǻǼǽǾǿȀȁȂȃȄȅȆȇȈȉȊȋȌȍȎȏȐȑȒȓȔȕȖȗȪȫȬȭȰȱȲȳ̏̑̒₣₭₼"
font = "catalog:8f03de3a0756be113564fbd3833ff4685e5b2ed2c4b2f79cc9dc006bbbd88720"
```

Source Serif 4 Regular の ID は `catalog:efea5be818d6b8350cba03f6a81af4cc4c36478543ae0918dd2af4d25b413980` である。
生ログは計測機の `/tmp/ktav-opt-0064-0067/timing-0065.jsonl` と `compose-cpu/` にあり、レシピも同じ作業領域にある。
CPU サンプルは各条件で一回分なので、サンプル数から合成の時間差を算出しない。
