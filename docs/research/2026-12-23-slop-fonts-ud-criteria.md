# Slop UD の設計基準と、小さい字とぼかしの検査

## 概要

Slop UD の字形の基準を文献から決め、似た字の組がどれだけ区別できるかを画像の差で調べた。

**人による可読性の試験は行っていない。**
Slop UD は「判別しやすさを意図した設計」であり、読みやすさを実証したものでも、認証を受けたものでもない。

- 文献の根拠が比較的強いのは、十分な字の大きさ、細すぎない線、詰めすぎない字間である。開いた字形の効果は、文字と条件で割れている。
- 画像の差は、I と l、I と 1、l と 1、O と 0、rn と m で Slop Sans より大きい。ほかの組では、ほとんど変わらない。
- 似た字の組を直接比べた実験は、検索では見つからなかった。

## 範囲と方法

2026-12-23 に Web を検索し、見つけた資料を読んだ。
[一次] は本文を直接読んだもの、[一次・要約] は自動の要約を通して読んだもの、[検索] は検索結果の要約だけを見たものである。

## 文献から分かること

### 要素ごとの根拠
| 要素 | 分かっていること | 強さ | 出典 |
| --- | --- | --- | --- |
| x-height | 最高速で読める範囲は視角で約 0.2–2 度。40 cm なら 1.4–14 mm | 強 (総説) | Legge & Bigelow, J. Vision 11(5):8, 2011, 要旨 [一次] [a] |
| 字間 | 標準まで広げると速くなり、それ以上は横ばいか微減。n=6、健常視 | 中 (小規模) | Chung, IOVS 43:1270–1276, 2002, 要旨 [一次] [b] |
| 字間 (黄斑変性) | 字間は成績を予測したが、字形の複雑さは予測しなかった。n=19、健常 40 | 中 | Xiong ほか, IOVS 59:4182–4189, 2018, 要旨 [一次] [c] |
| 線の太さ | 太いほど判読しやすいが、効果は最も細い条件だけ | 中 | Sheedy ほか, Human Factors 47, 2005, 要旨 [一次・要約] [d] |
| 太さ・幅・字間の組 | 広く太い書体は小さい字で有利。ただし高齢者の速さは Gill Sans Light が上 | 中 (混在) | Beier & Oderkerk, Visible Language 53.3, 2019 [一次] [e] |
| 狭い文字 (j, l, t) | 幅を広げるとおおむね誤読が減る | 中 | Beier & Larson, IDJ 18(2):118–137, 2010, p.132–135 [一次] [f] |
| i の上のセリフ | 遠くから見るとき有利。下のセリフは不利になりうる | 弱–中 | 同 p.131 |
| 1 階建ての a | q や o と誤読されやすい | 中 | 同 p.124–125 |
| 開いた字形 (c, a, s) | c はほぼ差なし、s は閉じた形が上回った例もある (背骨の角度の影響)。e は一部の条件で開いた形が有利 | 混在 | 同 p.125–130 |
| 開いた字形 (別実験) | a c e r s t f で、閉じると認識が落ちた | 中 | Beier & Oderkerk, Applied Ergonomics 101:103709, 2022 [検索、本文 403] |
| 数字 | 3 と 9 は開いた形、1 は下の横棒なしの細い形、7 はまっすぐな脚がよい (周辺視) | 中 | Beier ほか, DRS 2018, 要旨 [一次・要約] [g] |
| セリフの有無 | 判読性に実質的な差は無い | 中 | Arditi & Cho, 2005 [検索] |

- Beier & Larson は 2 実験で各 41 人。短時間提示の側は 19–34 歳の健常視の学生で、高齢者や弱視者への一般化はできない。
- 数字の「1」は、単独では横棒なしが有利だが、I や l との区別には旗や台が役立つ。目的によって答えが逆になる。

### 専用書体への否定的な結果
- **ディスレクシア用書体のメタ分析**: 15 研究、91 効果量、N=688。効果は g=-0.04 (95% CI -0.15–0.07) で無いに等しい。出版バイアスを補正すると -0.20 に動く。Azzarello ほか, Annals of Dyslexia, 2026 [一次、受理原稿] https://strathprints.strath.ac.uk/97732/1/Azzarello-etal-AD-2026-Does-font-improve-reading-in-dyslexic-children-meta-analysis.pdf
  - Dyslexie (Kuster ほか、Marinus ほか) と OpenDyslexic (Wery & Diliberto) を含む。Lexend の語は原稿に無い。3 本の原論文は PMC と PubMed の自動取得拒否で未読。
  - Marinus ほかでは、字間を揃えると Dyslexie の利点が消えたとされる。[検索]
- **黄斑変性用の Eido / Maxular Rx**: 小さい字は読めるが、Courier を上回らない [c]。
- **ACT Easy**: 最大読書速度に書体の差なし。健常視 21 人で、弱視はシミュレーション。Atkinson は対象外。PLOS ONE, 2026 [一次・要約] https://journals.plos.org/plosone/article?id=10.1371/journal.pone.0345068
- **Atkinson Hyperlegible**: 弱視者で効果を示した査読論文は見つからなかった。
- **Lexend**: 約 20 人の児童の研究が元とされるが、査読論文は見つからなかった。[検索]
- **Tiresias / APHont**: 一般書体に勝る明確な証拠は無いとされる。[検索] https://pmc.ncbi.nlm.nih.gov/articles/PMC4612630

### 規格と認証
- **JIS S 0032:2003**: 日本語 1 文字の最小可読サイズを推定する方法で、書体の認証基準ではない。対象は明朝とゴシック。[一次・要約は書誌のみ、範囲は検索] https://www.dinmedia.de/en/standard/jis-s-0032/68654972
- **ISO 24509:2019**: 同じく 1 文字の最小可読サイズの推定法。単語や文は対象外。[検索、本文 403]
- **DIN 1450:2024-11**: 書体の読みやすさの規格で、UD に最も近い。要求値は有料で未読。[一次・要約] https://www.dinmedia.de/en/standard/din-1450/384386718
- **DIN 1451-1 の発表 (2018-12-10)**: 線の太さの差が小さく、I・l・a・q・g を区別でき、a・e・s が開いた形を勧める。[一次] https://www.din.de/resource/blob/317896/df49e6201e9bba01e38d8bd6bfcebeb2/leserlichkeit-schriften-data.pdf
- **UCDA 認証**: 日本の民間団体の認証で、公的規格ではない。イワタとの共同開発書体を扱う。2011-10-28 発表 [一次] https://ucda.jp/wp-content/uploads/fontrelease1.pdf 数値基準は未確認。

## Slop UD の基準

Slop UD は、Slop Sans の骨格を使い、次の点だけを変えた書体である。
今は標準の太さだけがある。
指示者が UD を保留にしたので (2026-12-23)、太さの軸は作っていない。

| 基準 | 実際の字形 | 根拠の種類 |
| --- | --- | --- |
| 小文字を大きくする | x の高さは 530 (Slop Sans は 518)。大文字の高さはどちらも 714 | 文献 |
| 線を細くしすぎない | 標準の太さの縦線は 86、横線は 75 で、Slop Sans と同じ | 文献 |
| 字間を詰めない | 縦線の脇の余白は 75 (Slop Sans は 66) | 文献 |
| I、l、1 を形で分ける | I は上下に横棒、l は右への尾、1 は旗を持つ。1 に台は付けない | DIN の勧めからの類推。1 は文献 |
| O と 0 を分ける | 0 の幅を O の 0.62 倍にする (Slop Sans は 0.68 倍)。`zero` の機能で斜線入りに変えられる | 類推 |
| a、c、e、s、C、G、S、3、5、6、9 を開く | 口の端を Slop Sans より早く切る | 文献は混在 |
| a を 2 階建てにする | `ss01` で 1 階建てに変えられる | 文献 |

## 画像の検査

標準の太さの Slop Sans と Slop UD を比べた。

方法は次のとおりである。
二つの字を 40 ppem で描き、横に最大 10 画素ずらして最もよく重なる位置を探した。
その位置での画素の差の和を、二字の黒さの和で割った。
0 は同じ形、1 は重なりが無いことを表す。
ぼかしは、[1, 2, 1] の重みのぼかしを縦横に 18 回掛けた。

| 組 | Sans | Sans、ぼかし | UD | UD、ぼかし |
| --- | ---: | ---: | ---: | ---: |
| I / l | 0.05 | 0.04 | 0.20 | 0.17 |
| I / 1 | 0.18 | 0.13 | 0.31 | 0.18 |
| l / 1 | 0.23 | 0.13 | 0.28 | 0.19 |
| O / 0 | 0.51 | 0.26 | 0.54 | 0.30 |
| C / G | 0.16 | 0.09 | 0.16 | 0.11 |
| c / e | 0.21 | 0.11 | 0.21 | 0.13 |
| 6 / 8 | 0.20 | 0.06 | 0.21 | 0.07 |
| 8 / 9 | 0.30 | 0.09 | 0.30 | 0.09 |
| 3 / 8 | 0.14 | 0.09 | 0.15 | 0.10 |
| 5 / 6 | 0.33 | 0.11 | 0.33 | 0.11 |
| a / o | 0.28 | 0.10 | 0.29 | 0.11 |
| rn / m | 0.27 | 0.09 | 0.36 | 0.12 |
| S / 5 | 0.49 | 0.17 | 0.50 | 0.16 |
| B / 8 | 0.33 | 0.13 | 0.33 | 0.13 |
| Z / 2 | 0.32 | 0.14 | 0.32 | 0.14 |

差がはっきり開いたのは、I と l、I と 1、rn と m である。
l と 1、O と 0 の差も少し開いた。
口を開いた字の組 (C と G、c と e、6 と 8 など) は、Slop Sans とほとんど変わらない。
6 と 8、8 と 9 は、ぼかすと UD でも差が 0.10 を下回る。
0 を O と必ず分けたい場面では、斜線入りの 0 を使う方がよい。

画素の差は、人の見分けやすさと同じではない。
この表は字形を変えた効果を比べる目安で、可読性の証拠にはならない。

## 参考文献

表の中に URL が無い資料は次のとおりである。

- [a] <https://legge.dl8.umn.edu/sites/legge.psych.umn.edu/files/2020-08/Legge%20Bigelow%202011%20Does%20size%20matter%20for%20reading%3F%20A%20review%20of%20findings%20from%20vision%20science%20and%20typography.pdf>
- [b] <https://lists.w3.org/Archives/Public/public-low-vision-a11y-tf/2017Jun/att-0048/STChungg.pdf>
- [c] <https://legge.dl8.umn.edu/sites/legge.psych.umn.edu/files/files/media/xiong18_fonts_designed_for_macular_degeneration-_impact_on_reading.pdf>
- [d] <https://api.crossref.org/works/10.1518%2F001872005775570998>
- [e] <https://journals.uc.edu/index.php/vl/article/download/4654/3510/5608>
- [f] <https://www.microsoft.com/en-us/research/uploads/prod/2021/06/Beier-Larson-2010-Design-Improvements-for-Frequently-Misrecognized-Letters.pdf>
- [g] <https://dl.designresearchsociety.org/drs-conference-papers/drs2018/researchpapers/126>

