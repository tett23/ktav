# OFL 以外のフォントライセンス

2026-12-05 調査

## フォントカタログで見つかる分類

Font Library のカタログに表示された件数を、OFL 以外のライセンスを探す手掛かりにした。
調査に用いたカタログの表示では、OFL 938 件のほか、GNU GPL 138 件、MIT (X11) 48 件、CC BY 39 件、Apache 2.0 30 件、Bitstream Vera 25 件、CC BY-SA 22 件、フォント例外付き GPL 7 件があった。
Freeware 47 件とライセンス不明または独占的ライセンスの分類 33 件もあった。
これらは掲載サイトの分類件数であり、フォント全体の分布や個々の配布版のライセンスは、配布元の文書で別に確認する。
[Font Library のカタログ](https://fontlibrary.org/catalogue/)

## 配布元と原文を確認した例

| ライセンス | フォントの例 | 判定規則を作るときに必要な情報 |
| --- | --- | --- |
| Apache-2.0 | [Roboto 2](https://github.com/googlefonts/roboto-2/blob/main/LICENSE) | 第 4 条は再配布時にライセンス写しを求める。改変ファイルの表示、派生物のソースに残す表示、配布元に `NOTICE` がある派生物での帰属表示には、それぞれ別の条件がある。PDF 埋め込みに OFL の規則を流用する根拠は原文に見当たらない。[Apache-2.0 原文](https://www.apache.org/licenses/LICENSE-2.0) |
| MIT | [ET Book](https://github.com/edwardtufte/et-book) | 著作権表示と許諾文を、ソフトウェアのコピーまたは実質的な部分に含めるという条件がある。`MIT (X11)` と表示された項目も、版に対応する本文を見て規則を選ぶ。[ET Book のライセンス](https://github.com/edwardtufte/et-book/blob/gh-pages/LICENSE) |
| GPL とフォント例外 | [GNU FreeFont](https://www.gnu.org/software/freefont/) | GNU FreeFont の Debian 版のパッケージは GPL-3.0-or-later と個別のフォント例外を掲げる。文書内の埋め込みに付く例外の本文は、フォントファイルの同梱に使う条件と分けて読む。再配布するフォントには、該当する GPL の版、例外原文、対応するソースの提供方法の確認が要る。[Debian の該当版の著作権情報](https://sources.debian.org/copyright/license/fonts-freefont/20211204%2Bsvn4273-4/)、[GNU のライセンス FAQ](https://www.gnu.org/licenses/gpl-faq.html#FontException) |
| Bitstream Vera と Arev の条件 | [DejaVu Fonts](https://github.com/dejavu-fonts/dejavu-fonts) | 原文は Bitstream 由来の部分、DejaVu での追加、Arev 由来のグリフを区別する。著作権・商標表示と許諾文の保持、改変時の名前の条件を、配布版の文書一式から確認する。[DejaVu Fonts のライセンス](https://github.com/dejavu-fonts/dejavu-fonts/blob/master/LICENSE) |
| Ubuntu Font Licence 1.0 | [Ubuntu Sans](https://github.com/canonical/Ubuntu-Sans-fonts/blob/main/LICENCE.txt) | 条件 1 はフォントの各コピーに著作権表示とライセンスを含めるよう求める。改変版の名前に関する条件や例外も、UFL の原文で確認する。[Canonical の UFL 原文](https://canonical.com/legal/font-licence) |
| IPA フォントライセンス 1.0 | [IPAmj 明朝](https://moji.or.jp/mojikiban/font/) | 第 2 条第 5 項は、当該の文書内の表示にだけ使う埋め込みフォントを含む文書の利用について追加義務を課さない。未改変のフォント本体を再配布する場合は、第 3 条第 2 項の条件として契約書の写しを添える。派生プログラムの配布は同条第 1 項の別の条件を持つ。[IPA フォントライセンス原文](https://moji.or.jp/ipafont/license/) |

Creative Commons の CC BY 4.0 と CC BY-SA 4.0 は、対象の素材を共有するとき、指定された帰属情報、改変の有無、ライセンス本文またはリンクを示すよう求める。
CC BY-SA 4.0 は、翻案物を共有するときに継承の条件も加わる。
今回のカタログの分類名からは配布物に適用されたライセンスの版と対象素材を特定できないため、この調査では個別のフォントの判定規則を決めない。
[CC BY 4.0 原文](https://creativecommons.org/licenses/by/4.0/legalcode.en)、[CC BY-SA 4.0 原文](https://creativecommons.org/licenses/by-sa/4.0/legalcode.en)

## 個別契約のフォント

Dalton Maag の案内は、デスクトップでの制作、Web でのセルフホスト、電子書籍などへの埋め込みと配布を別の契約として扱う。
同社の契約書には、PDF を含む文書への埋め込みでも、文書の用途やフォントの取り出しを抑える手段について条件がある。
このようなフォントでは、書体名や「商用利用可」という表示に加えて、入手時の契約、許諾範囲、対象の配布方法を確認する必要がある。
[Dalton Maag のライセンス案内](https://www.daltonmaag.com/help/font-licences.html)、[ライセンス契約書](https://www.daltonmaag.com/download/dama/LicenceAgreement.pdf)

## ktav の判定規則に足す順の案

IPA フォントライセンス 1.0 は、和文フォントの実例があり、文書内の埋め込みとフォントファイルの同梱を原文で区別しているため、次の候補にする。
Apache-2.0 と MIT は、同梱時に必要な文書の規則から着手し、PDF 埋め込みにどう適用するかは根拠を別に集める。
GPL とフォント例外は、用いた例外とソース提供条件を配布版ごとに特定してから扱う。
個別契約、未確認の Creative Commons の配布例、Freeware は、フォントと対応文書を保存し、判定を人による確認に回す。
