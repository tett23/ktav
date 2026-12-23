# Slop フォントのための OpenType の機能と表の範囲

## 概要

ASCII だけのフォントで意味を持つ OpenType の機能と表を分け、ktav に足りないものを調べた。
ktav 1.0.0-rc9 は、合字、異体字、文脈による置き換え、カーニングを書ける。
一方、小型大文字や分数のような機能のタグ、`GDEF`・`BASE`・`JSTF`・`MATH`、可変フォントの表は書けない。
この不足を埋めれば、登録済みの機能のうち、ASCII の字形で働くものをほぼすべて一つのフォントに入れられる。
かな漢字、縦書き、インド系とアラビア系の文字のための機能は、ASCII だけのフォントでは対象の字形が無い。

## 範囲と方法

- ktav はコミット [70584b8](https://github.com/tett23/ktav/tree/70584b8)、sofel は ktav が依存するコミット [0eea5aa](https://github.com/tett23/sofel/tree/0eea5aab015ed6974aec20f01a591c868075f49c) のソースを読んだ。
- 機能のタグは、OpenType の登録済みの機能の一覧 [P1] の全項目を対象にした。
- Adobe-Japan1 が使う機能は、配布元のコミット b42b377d の `GSUB/aj17-gsub.fea` [P2] から採った。
- 端末ごとの表示の違いと、アプリケーションの設定画面の対応は調べていない。

## 機能の分類

表の「ktav」の列は、70584b8 のマニフェストから書けるかを示す。
「入れる」は Slop フォントで使うことを、「入れない」は意味はあるが使わないことを表す。

| 働き | タグ | ktav | Slop |
| --- | --- | --- | --- |
| 合字 | `liga`、`dlig`、`rlig` | 書ける | 入れる |
| 合字 | `clig`、`hlig` | 書けない | 入れる |
| 異体字 | `aalt`、`salt`、`ss01`–`ss20`、`cv01`–`cv99` | 書ける。設定画面に出す名前は書けない | `ss01`、`ss02` と `cv01`–`cv07` を入れる |
| 文脈による異体 | `calt` | 書ける | 入れる |
| 必ず働く異体 | `rvrn` | 書けない | 可変フォントに入れる |
| 必ず働く異体 | `rclt` | 書けない | 入れない。`rvrn` と同じ仕組みで足りる |
| 飾りと旧字形 | `swsh`、`cswh`、`hist`、`ornm`、`rand` | 書けない | 入れる |
| 大文字の小型化 | `smcp`、`c2sc`、`pcap`、`c2pc`、`unic` | 書けない | 入れる |
| 大文字の組 | `case`、`cpsp` | 書けない | 入れる |
| 見出し用 | `titl` | 書けない | 入れない。専用の字形を描いていない |
| 数字 | `lnum`、`onum`、`pnum`、`tnum`、`zero` | 書けない | 入れる |
| 分数と上付き | `frac`、`afrc`、`numr`、`dnom`、`sups`、`subs`、`sinf`、`ordn` | 書けない | 入れる |
| 囲み数字 | `nalt` | 書けない | 入れる |
| 傾けた字形 | `ital` | 書けない | Sans と Serif に入れる |
| 言語ごとの字形 | `locl` | 書けない | トルコ語とアゼルバイジャン語の i に入れる |
| 合成と分解 | `ccmp` | 書けない | 入れる |
| 結合文字の位置 | `mark`、`mkmk` | 書けない | 入れる |
| 字間 | `kern` | 書ける。字形の集合と文脈は書けない | 入れる |
| 行端 | `lfbd`、`rtbd`、`opbd` | 書けない | 入れる |
| 数式 | `ssty`、`dtls`、`flac` | 書けない | Math に入れる |
| 光学サイズ | `size` | 書けない | 入れない。`STAT` と `opsz` の軸に置き換わった古い機能である |
| 専門の組 | `expt`、`mgrk` | 書けない | 入れない。対象の字形が ASCII に無い |
| 行末と両端そろえの異体 | `falt`、`jalt` | 書けない | 入れない。専用の字形を描いていない |
| 置き換えによる結合文字 | `mset` | 書けない | 入れない。`mark` で足りる |

### 書体ごとの機能

すべての書体が持つ機能は、`aalt`、`afrc`、`c2pc`、`c2sc`、`calt`、`case`、`ccmp`、`cswh`、`cv01`–`cv07`、`dnom`、`frac`、`hist`、`lnum`、`locl`、`mark`、`mkmk`、`nalt`、`numr`、`onum`、`ordn`、`ornm`、`pcap`、`rand`、`salt`、`sinf`、`smcp`、`ss01`、`ss02`、`subs`、`sups`、`swsh`、`unic`、`zero` である。
太さの軸を持つ書体 (UD のほか) は、`rvrn` も持つ。

| 書体 | 足す機能 |
| --- | --- |
| Sans、Serif | `clig`、`cpsp`、`dlig`、`hlig`、`ital`、`kern`、`lfbd`、`liga`、`opbd`、`pnum`、`rlig`、`rtbd`、`tnum` |
| UD | Sans の機能から `ital` を除いたもの |
| Math | UD の機能と、`dtls`、`flac`、`ssty` |
| Mono、Code | 無し |

等幅の Mono と Code には、送り幅を変える機能と、文字の合字を入れない。
例外は `afrc` で、`1/2` などの三字を一字の幅の分数に置き換える。

### ASCII だけでは意味が無い機能

| 理由 | タグ |
| --- | --- |
| 漢字とかなの字形が要る | `hkna`、`hngl`、`hojo`、`jp78`、`jp83`、`jp90`、`jp04`、`nlck`、`pkna`、`ruby`、`smpl`、`tnam`、`trad`、`vkna` |
| 縦書き | `valt`、`vapk`、`vchw`、`vert`、`vhal`、`vkrn`、`vpal`、`vrt2`、`vrtr` |
| 全角の約物と和文の字幅 | `apkn`、`chws`、`cpct`、`halt`、`palt` |
| 右から左に書く文字 | `rtla`、`rtlm`、`ltra`、`ltrm` |
| 続け書きとアラビア系、シリア系 | `curs`、`init`、`medi`、`med2`、`fina`、`fin2`、`fin3`、`isol`、`stch` |
| インド系と東南アジアの文字 | `abvf`、`abvm`、`abvs`、`akhn`、`blwf`、`blwm`、`blws`、`cfar`、`cjct`、`dist`、`half`、`haln`、`nukt`、`pref`、`pres`、`pstf`、`psts`、`rkrf`、`rphf`、`vatu` |
| ハングルの字母 | `ljmo`、`vjmo`、`tjmo` |

全角、半角、三分、四分の字幅 (`fwid`、`hwid`、`twid`、`qwid`、`pwid`) は、英数字にも字形がある。
ただし、和文と混ぜて組むための機能なので、Adobe-Japan1 に広げる段階で足す。

## 表の分類

| 表 | ktav 70584b8 | sofel の読み取り | Slop |
| --- | --- | --- | --- |
| `cmap`、`head`、`hhea`、`hmtx`、`maxp`、`name`、`OS/2`、`post` | 書ける。太さ、幅、斜体、x の高さなどの分類の値は固定 | 読む | 入れる |
| `CFF `、`glyf`、`loca` | 書ける | 読む | 入れる |
| `GSUB`、`GPOS` | 一部の型だけ書ける | 読む | 入れる |
| `GDEF`、`BASE`、`JSTF`、`MATH` | 書けない | 読む | 入れる。`JSTF` は Mono と Code に入れず、`MATH` は Math だけに入れる |
| `fvar`、`avar`、`gvar`、`HVAR`、`MVAR`、`STAT` | 書けない | 読む | 軸の無い UD のほかに入れる。`avar` は、軸の対応を曲げないので使わない |
| `CFF2` | 書けない | 読む | 入れない。可変フォントは `glyf` で作る |
| `COLR`、`CPAL` | 書ける | 読む | 入れない。色を持たない書体である |
| `vhea`、`vmtx`、`VORG` | 必ず書く。`VORG` は CFF だけ | 読む | 入る。値は ktav の既定のまま |
| `VVAR` | 書けない | 読む | 入れない。縦の送り幅は変えない |
| `cvt `、`fpgm`、`prep`、`gasp`、`cvar` | 書けない | 調べていない | 入れない。ヒントの命令を書かない |
| ビットマップ、`SVG `、AAT、Graphite の表 | 書けない | 調べていない | 入れない。OpenType のレイアウトとは別の仕組みである |

## lookup の型の使いどころ

検査とベンチマークの入力にするため、GSUB と GPOS の型をなるべく自然な組版の用途で使う。

| 型 | 用途 |
| --- | --- |
| GSUB 1 (一字の置き換え) | 小型大文字、数字、括弧 |
| GSUB 2 (分解) | U+0344 を二つの結合文字に分ける `ccmp` |
| GSUB 3 (選択肢) | `aalt`、`ornm`、`rand`、`ssty` |
| GSUB 4 (合字) | `liga` などと、Code の演算子 |
| GSUB 5 (文脈) | `cswh` |
| GSUB 6 (前後の文脈) | `frac`、`ordn`、Code の `calt` |
| GSUB 8 (後ろからの置き換え) | 桁数を決めない分子 |
| GPOS 1 (一字の位置) | `cpsp`、行端 |
| GPOS 2 (二字の組) | `kern` |
| GPOS 3 (続け書き) | 使わない。続け書きの字形が無い |
| GPOS 4、5、6 (結合文字) | `mark`、`mkmk` |
| GPOS 7 (文脈) | f の後の引用符と括弧 |
| GPOS 8 (前後の文脈) | 数字に挟まれたコロンの高さ |
| GSUB 7、GPOS 9 (拡張) | 書き手がすべての lookup を包む |

## ASCII の外に描く字形

機能を確かめるために、ASCII の外の文字を少しだけ描く。
結合文字 7 字 (U+0300–U+0304、U+0308、U+0344)、点の無い i と j (U+0131、U+0237)、長い s (U+017F)、分数の線 (U+2044) と、Math の負号 (U+2212) である。
根号、総和、積分などの数式の記号は描かない。
そのため、Math は `MATH` の仕組みを試す入力にはなるが、一般の数式を組むには字形が足りない。

## Adobe-Japan1-7 へ広げるときの条件

Adobe-Japan1-7 は CID 0 から 23059 までの 23,060 字形である [P3]。
ASCII の範囲で次の点を決めておくと、SVG を置き換えずに広げられる。

- 字形の名前は、ASCII では Adobe Glyph List の名前を使い、異体はその後ろに `.sc` のような接尾辞を付ける。CID は字形の名前に入れず、CID から字形の名前への対応表を後で足す。
- CID 1–230 はプロポーショナルのラテン文字、CID 231 からは半角の字形である。前者は Sans か Serif、後者は同じ太さの半角の字形に対応させる。
- CID の並びは ASCII と同じではない。CID 61 は円記号、CID 97 は逆斜線、CID 93 は切れた縦線、CID 95 は小さいチルダ、CID 100 が ASCII のチルダである [P3]。番号の足し算で対応させると誤る。
- 1 em は 1000 単位で、和文の仮想ボディは上 880、下 -120 になる。`BASE` の `ideo` に -120 を書いておく。
- Adobe-Japan1 の機能は `aalt`、`afrc`、`ccmp`、`dlig`、`dnom`、`expt`、`frac`、`fwid`、`hkna`、`hojo`、`hwid`、`ital`、`jp04`、`jp78`、`jp83`、`liga`、`nalt`、`nlck`、`numr`、`pkna`、`pwid`、`qwid`、`ruby`、`sinf`、`subs`、`sups`、`trad`、`twid`、`vert`、`vkna`、`vrt2`、`zero` である [P2]。
- 23,060 字形をすべての太さで SVG に描くと、ファイルの数が今の 1 書体の約 70 倍になる。1 字 1 ファイルの置き方を続けるかは、そのときに決める。

配布元の README は、無改変の複製と、元の文書の写しと名乗らない派生物の配布を許す [P4]。
例示の字形は Adobe の小塚明朝なので、輪郭を写さない。
今回は Adobe-Japan1 のデータを ktav に同梱しない。

## 残る問い

- ヒントの命令が無いので、低い解像度の Windows での見え方は未確認である。
- `rand` は HarfBuzz 14.5.1 が既定で有効にする。文字の字形に当てると、本文の中で `a` などの形が無作為に替わる。Slop フォントでは、`ornm` の飾りの一つ目だけに当てる。
- `JSTF`、`opbd`、`rand` に対応するアプリケーションは調べていない。表を正しく書けても、使われるとは限らない。

## 参考文献

- [P1] Microsoft, OpenType Specification, Registered features. <https://learn.microsoft.com/en-us/typography/opentype/spec/featurelist> 2026-12-23 に取得。
- [P2] Adobe, Adobe-Japan1, コミット b42b377d, `GSUB/aj17-gsub.fea`. <https://github.com/adobe-type-tools/Adobe-Japan1>
- [P3] 同上、`Adobe-Japan1-7_ordering.txt` と `README.md`。
- [P4] 同上、`README.md` 7–15 行目。
