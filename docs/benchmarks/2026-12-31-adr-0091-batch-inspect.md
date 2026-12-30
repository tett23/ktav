# `font batch inspect` の軸の値と基準の値の確認（2026-12-31）

[ADR 0091](../adr/0091-report-metrics-and-axis-values-in-batch-inspect.md) の、手で確かめる受けいれ条件 A1 と A3 は通った。
A2 は、テスト `adr0091_a2_cff2_glyphs_match_sofel_at_the_ends_of_the_axis` が CI で確かめている。

## 条件

- macOS 27.0（26A428）、Apple M1 Max（10 コア）
- [2027bc7c](https://github.com/tett23/ktav/tree/2027bc7c) のリリースビルド（SHA-256 `f053bb44e230b0bf224c56e85a2276eb2771370f97f5cd31a319d143d332ad2f`）
- フォントは、確認用の状態ディレクトリに取り込んで開いた。

## A1：ヒラギノ明朝 ProN W3

`ktav font batch inspect` の `metrics` は、受けいれ条件の値と一致した。

| 値 | 結果 |
| --- | --- |
| `x_height` | 538 |
| `cap_height` | 743 |
| `hani` の `icfb`（横） | -76 |
| `hani` の `icft`（横） | 836 |
| `hani` の `ideo`（横） | -120 |

## A3：可変フォントの一字を読む速さ

`--glyphs 3977 --variations wght=900` を付けた呼び出しの、起動から終了までの時間を計った。
10 回を一組とし、三組計った。
03:02 に計り、負荷平均（1 分）は 8.22 だった。

| フォント | 1 組目の中央値 | 2 組目の中央値 | 3 組目の中央値 |
| --- | --- | --- | --- |
| Source Han Sans JP VF（CFF2） | 0.0164 秒 | 0.0165 秒 | 0.0163 秒 |
| Source Han Sans JP VF（TrueType） | 0.0178 秒 | 0.0174 秒 | 0.0171 秒 |

一回ごとの最大は 0.0353 秒だった。
どの組の中央値も、上限の 0.06 秒を下回った。
