# Slop フォントの名前、権利、ライセンスの調査

## 概要

名前の衝突、AI が作った書体の権利、合うライセンスの表示を調べた。

- 「Slop Sans」という名前のフォントは、少なくとも三つ公開されている。Serif、Mono、Code、Math、UD の同名は、Web の検索では見つからなかった。
- 「AI が作ったので著作権は無い」は、どの国でも通る断定ではない。字形の権利は日本と米国では認められにくいが、英国と EU には保護の余地がある。
- 権利が残っていれば放棄する CC0 1.0 なら、権利の有無を断定せずに配布できる。

名前は、衝突を知ったうえで元の名前を使い、「Slop Source」だけを「Slop Code」に変えると指示者が決めた (2026-12-23)。
後で変えられるように、名前は、書体ごとのマニフェストの `[font]` の `family` の 1 か所に置く。

この文書は法的な助言ではない。

## 範囲と方法

2026-12-23 に Web を検索し、見つけた資料の本文を読んだ。
確かめ方の違いを、次の印で示す。

- [一次]: 発行元の文書の本文を直接読んだ。
- [一次・要約]: 発行元のページを、自動の要約を通して読んだ。
- [二次]: 解説や報道を読んだ。
- [検索]: 検索結果の要約だけを見た。本文は読んでいない。

USPTO、J-PlatPat、EUIPO の商標の検索画面は開けなかったか、見ていない。
そのため、「Slop」の商標の有無は未確認である。

## 名前の衝突

| 名前 | 内容 | 根拠 |
| --- | --- | --- |
| Slop Sans (Mixfont) | OFL。322 文字。日本語版もある | [一次・要約] <https://www.mixfont.com/experiments/slop-sans> |
| Slop Sans (slop-font) | AI がスクリプトで描いたサンセリフ。OFL 1.1 | [一次・要約] <https://github.com/curtisgalloway/slop-font> |
| Slop Sans (Context.dev) | Inter の輪郭を使い、決まり文句に下線を引く | [一次・要約] <https://github.com/context-dot-dev/slopsans> |
| slop tm | 有料の見出し用書体 | [検索] <https://www.youworkforthem.com/font/T30588/slop-tm> |

OS とアプリケーションはファミリー名でフォントを選ぶ。
したがって、同名のフォントを両方入れた環境では、取り違えが起きうる (推測)。

「Source」は、Adobe の Source Sans、Source Serif、Source Code Pro のライセンス文が、予約された名前であり商標でもあると書いている [一次・要約]。
予約された名前の制限は改変版に掛かるので、一から描いた字形には直接は及ばない。
しかし、Source ファミリーの派生と誤解されるおそれがある (推測)。
根拠は [Source Sans](https://raw.githubusercontent.com/adobe-fonts/source-sans/release/LICENSE.md)、[Source Serif](https://raw.githubusercontent.com/adobe-fonts/source-serif/release/LICENSE.md)、[Source Code Pro](https://raw.githubusercontent.com/adobe-fonts/source-code-pro/release/LICENSE.md) のライセンス文である。

「UD」は、モリサワ、イワタ、NEC などが製品の種類の名として使っている [検索]。
単独の商標の有無は未確認である。

## 権利

### 法令と裁判所の判断
| 項目 | 内容 | 根拠 |
| --- | --- | --- |
| 日本: 書体 | 著作物になるには、従来の書体に比べた顕著な特徴という独創性と、それ自体が美術鑑賞の対象となる美的特性の両方が要る。ゴナは該当しないとされた | 最高裁第一小法廷 2000-09-07 (民集54巻7号2481頁) p.1–2 [一次] https://www.courts.go.jp/assets/hanrei/hanrei-pdf-54774.pdf |
| 日本: フォントのプログラム | 海賊版のインストールについて、著作権侵害を理由に差止めと賠償を命じた (主文の賠償は 8055 万 5500 円)。著作物性そのものを争点として詳しく論じた箇所は見当たらない | 平成15年(ワ)第2552号、弁論終結 2004-03-05 [一次] https://www.courts.go.jp/assets/hanrei/hanrei-pdf-10339.pdf |
| 米国: 書体 | 「Typeface as typeface」は著作権の対象外の例に挙がる | 37 CFR 202.1(e) [一次・要約] https://www.copyright.gov/title37/202/37cfr202-1.html |
| 米国: 書体の登録 | どれほど新規で創作的でも、文字の形の登録は原則拒む | Compendium 3rd ed. §906.4 (2021-01-28) [一次] https://www.copyright.gov/comp3/chap900/ch900-visual-art.pdf |
| 米国: AI だけの著作者 | 人の著作者が必要とした D.C. 巡回区の判断 (2025-03-18) が残り、最高裁は 2026-03-02 に上告を受理しなかった (No. 25-449)。不受理は最高裁が理由を支持したことを意味しない | 最高裁の事件記録 [一次・要約] https://www.supremecourt.gov/search.aspx?filename=/docket/docketfiles/html/public/25-449.html |
| 英国: 9(3) | 人の著作者がいないコンピュータ生成物は、必要な手配をした人を著作者とみなす。法令サイトに改廃の記載は無い | CDPA 1988 s.9(3) [一次・要約] https://www.legislation.gov.uk/ukpga/1988/48/section/9 |
| 英国: 書体 | 通常の組版や印刷での使用は侵害にならない (s.54)。書体用の物品を販売した後の保護は 25 年 (s.55) | [一次・要約] https://www.legislation.gov.uk/ukpga/1988/48/section/54 , /section/55 |
| EU: 意匠 | 「製品」に typographic typefaces を含み、コンピュータプログラムは除く。非登録意匠は公開から 3 年 | 規則 6/2002 第 3 条(b)、第 11 条。英国法令サイトの保存版で確認 [一次・要約] https://www.legislation.gov.uk/eur/2002/6/article/3 , /article/11 |

### 行政の見解 (拘束力は無いか限定的)
- **日本、文化庁「AIと著作権に関する考え方について」(2024-03-15) 本文 p.39–40** [一次] https://www.bunka.go.jp/seisaku/bunkashingikai/chosakuken/pdf/94037901_01.pdf
  - アイデアにとどまる指示では著作物性は認められない。創作的表現を具体的に示す詳しい指示は、認められる可能性を高める。
  - 試行回数の多さや、単なる選択だけでは影響しない。ただし、結果を見て指示を直しながら繰り返すと、認められることもありうる。
  - 人が創作的に加筆・修正した部分は、通常は著作物になる。
- **米国 Copyright Office, Part 2: Copyrightability (2025-01-29) II 章の分析と p.41** [一次] https://www.copyright.gov/ai/Copyright-and-Artificial-Intelligence-Part-2-Copyrightability-Report.pdf
  - 現在の技術では、プロンプトだけでは著作者になれない。人の表現が見て取れる部分や、創作的な選択・配列・改変は保護されうる。
- **日本の意匠法**: 書体は「物品性の無い文字の形状」で現行法になじまない、とする調査がある。知的財産研究所、知財研紀要 2008、p.7–8 [一次、当時の見解] https://www.iip.or.jp/summary/pdf/detail07j/19_05.pdf
  - 2020 年施行の改正で画像や建築物が対象に加わった。[検索] 書体が加わったという資料は見つからなかったが、現行の審査基準の本文は未読。

### 未確定・争いがあること
- **米国、フォントのプログラム**: Compendium §723 は、人が書いた生成プログラムは登録できるが、出力の書体には及ばないとする。読んだのは 2019-03-15 の公開草案。[一次] https://www.copyright.gov/comp3/chap700/chap700-draft-3-15-19.pdf
  - Laatz v. Zazzle は 2025-08 に著作権の請求を退けた。登録手続きの問題による判断で、一般論は決着していない。[二次] https://matthewbutterick.com/chron/the-copyrightability-of-fonts-revisited.html
- **米国、AI 支援作品**: Allen v. Perlmutter (D. Colo. 1:24-cv-2665) の判決は見つからなかった。[検索]
- **日本、AI 生成物**: 千葉県警が 2025-11-20 に、AI 画像を著作物とみて書類送検したと報じられた。警察の判断で、裁判所の判断ではない。[検索] https://kumanichi.com/articles/1927176
- **EU**: AI 生成物に特化した規則は無く、人の知的創作を求める判例から考える。欧州議会調査局 2025-12 [検索] https://www.europarl.europa.eu/thinktank/en/document/EPRS_BRI(2025)782585
- **英国**: 政府は 2026-03-18 の報告書 Section I で、継続的な価値の証拠が無ければ 9(3) の保護を廃止すると提案した。廃止法案は見つからなかった。[一次・要約] https://www.gov.uk/government/publications/report-and-impact-assessment-on-copyright-and-artificial-intelligence/report-on-copyright-and-artificial-intelligence
- **ドイツ**: DesignG §61 は旧書体法で出願された書体の経過規定。[一次・要約] https://www.gesetze-im-internet.de/geschmmg_2004/__61.html
  - 1959 年頃の Candida 判決は、書体の著作権を理論上は認めつつ、その書体には認めなかったとされる。[検索、検索結果の表示は 1958 年] 旧法の 25 年という期間は未確認。

### Slop フォントへの当てはめ (推測)

字形の輪郭の権利は、日本と米国では残りにくい。
英国には人の著作者がいない生成物の規定があり、EU では書体が意匠の対象になる。
マニフェストと文書のうち、人が創作的に書いた部分には権利が残りうる。

「誰にも権利が無い」ことと「他人の権利を侵害しない」ことは別である。
既存の書体に似ていれば、意匠などが問題になりうる。
既存の書体との類似は、機械でも人でも確かめていない。

SIL の OFL FAQ 1.25 は、OFL のフォントを入力や学習に使った AI の出力を派生物とみなすべきだとする [一次・要約] <https://openfontlicense.org/ofl-faq/>。
法として確定した見解ではない。
Slop フォントでは、既存のフォントの輪郭を入力せず、寸法の数値から座標を計算した。
一方、字形を決めた AI の学習データに何が含まれるかは確かめられない。

## ライセンスの表示

CC0 1.0 は、第 2 条で権利を放棄し、放棄できない場合は第 3 条で無条件に許諾し、第 4 条で商標と特許を対象から外す [一次・要約] <https://creativecommons.org/publicdomain/zero/1.0/legalcode.en>。
権利の有無が不明なものに OFL を付けると、著作権に基づく条件を課すように見え、実態と食い違う。
そのため、フォントのディレクトリを CC0 1.0 とし、ktav の本体は MIT のままにする案が合う。

| 項目 | 値 |
| --- | --- |
| 名前 ID 0 | `No copyright is claimed. Dedicated to the public domain under CC0 1.0.` |
| 名前 ID 7、8、9 | 書かない (商標、製造者、デザイナー) |
| 名前 ID 13 | `CC0 1.0 Universal (SPDX: CC0-1.0). To the extent any rights exist, they are waived. Provided as-is.` |
| 名前 ID 14 | `https://creativecommons.org/publicdomain/zero/1.0/` |
| `OS/2` の `fsType` | 0 (埋め込みとインストールを制限しない) |

FSF は、特許を許諾しない条項があるため CC0 をソフトウェアには勧めず、ソフトウェア以外の作品には勧める [一次・要約] <https://www.gnu.org/licenses/license-list.html>。
フォントへの言及は無い。
Google Fonts は OFL を前提とする [検索] <https://googlefonts.github.io/gf-guide/requirements.html>。
掲載を目指すなら、ライセンスを決め直すことになる。

フォントのファイルから作者と道具の名前を消しても、リポジトリには AI が作ったことと工程を書く。
来歴を隠すと、既存のフォントを写したという疑いに答えられないからである (推測)。
