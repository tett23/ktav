# ADR 0018: OS フォントと取り込んだフォントの埋め込みライセンスを読む

Status: superseded [{"part":"フォントの選択と利用時に判定する（macOS 同梱フォントの検索時の判定）","by":["docs/adr/0019-assess-macos-fonts-by-search-purpose.md"]},{"part":"フォントの選択と利用時に判定する（macOS 同梱フォントの PDF 配布条件の判定）","by":["docs/adr/0020-check-macos-system-fonts-for-pdf-subsetting.md"],"kind":"replace"},{"part":"フォントの選択と利用時に判定する（macOS 同梱フォントの PDF 出力準備）","by":["docs/adr/0023-prepare-macos-fonts-for-pdf-subsetting.md"],"kind":"replace"}]

## 文脈

Aleph でフォントを選ぶとき、カタログに載っていない OS フォントも探せるようにする。フォントファイルそのものに記録されたライセンス情報と、選んだ用途で利用できるかどうかを、CLI と公開 API で同じように確認できるようにする。

[ADR 0007](0007-import-local-fonts.md) は、取り込んだフォントに手元の契約書や表示用文書を関連付ける操作を定めている。取り込んだフォントでも、ファイル内にライセンスがあれば読み取る。ファイル内に記録がないときも、取り込みや、そのフォントの検索はできるようにする。

## 調査した事項

OpenType の `name` テーブルでは、ID 13 がライセンスの説明、ID 14 がライセンス情報の URL、ID 0 が著作権表示である。ID 13 には全文、要約、ライセンス名のいずれも記録できる。埋め込みの条件に使う `fsType` は `OS/2` テーブルにある。[OpenType の name テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/name) と [OpenType の OS/2 テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/os2)

sofel の `Font::new` と `Name::records` を使い、macOS の Helvetica コレクションと Arial の先頭フェイスを読めた。Helvetica には ID 0 があり、ID 13 と ID 14 はなかった。Arial には三つのエンコードの ID 13 があり、`fsType` は 8 だった。この箇所の確認には sofel のコミット `3025695e857250dac177dd84b0fb5e134f83f5d4` を使った。

sofel の `Name::string` は各レコードの元のバイト列を返す。`Font::names` と `name_utf8` は HarfBuzz 互換の API で、同じ言語の複数のレコードから一つを選ぶ。調査した Arial では、`Name::records` から得た ID 13 は 3 件、`Font::names` から得た ID 13 は 1 件だった。ライセンスの判定には、各レコードを選別前に読み、個別にデコードできたかどうかが必要になる。

調査した macOS では、`CTFontManagerCopyAvailableFontURLs` が Helvetica を含む 516 個のファイル URL を返した。

## 実装すること

### 検索するフォントを選ぶ

`ktav search` と対応する公開 API は、公開カタログ、登録元ファイル、import、OS の全出所を検索する。検索語を省略すると全件を返す。`--source import` と `--source system` で、それぞれ import と OS フォントだけを選べる。`--source local` は従来どおり登録と import の両方を返す。

OS フォントは macOS の Core Text または Linux の Fontconfig が返した項目を対象にする。同じ実ファイルの同じフェイスは OS フォントとして一度だけ返す。異なるフェイスや内容の異なるファイルは、ファミリー名が同じでも別の項目として返す。同じフォントが import と OS の両方にあれば、出所ごとに返す。一覧の取得時は OS のファイルを読み取り専用で扱う。

読み取れないファイルや未対応の形式であっても、OS の一覧から識別できる項目は、理由付きで無効な項目として返す。OS の一覧自体を取得できない場合、`--source system` ではエラーとする。全出所を指定した検索では、取得に成功した出所の結果を返し、OS の一覧を取得できなかったことを診断で伝える。CLI は一覧を標準出力、診断を標準エラーに出す。公開 API も一覧と診断を取得できるようにする。

### フォントファイルから根拠を取り出す

フォント構造の読み取りには sofel を使う。`name` の ID 13 と ID 14 をフェイスごとに読み、言語とエンコードが異なるレコードを保持する。ID 0 の著作権表示と `OS/2.fsType` も取得する。`show` と公開 API は取得した本文、URL、著作権表示をフェイス単位で返す。埋め込みライセンスの根拠には、フォントファイルの SHA-256 とフェイス番号を付ける。許諾の判定や成果物に使ったファイルは、そのハッシュで照合する。

sofel 側には、選別前の `NameRecord` を一つ指定し、そのエンコードでデコードする API が必要となる。少なくとも Unicode、Windows の Unicode、Macintosh Roman を扱い、未対応のエンコードや不正なバイト列を結果で区別する。ライセンスの判定用に、重複レコードの省略や置換文字による補完を行わない。

埋め込みライセンスの状態は次の上から順に適用する。`name` テーブルそのものが存在しない場合、ID 13 と ID 14 はどちらも欠けていると扱う。

| 条件 | 状態 |
| --- | --- |
| `name` テーブルの構造、または ID 13 と ID 14 のいずれかのレコードを読み取れない | `unreadable` |
| ID 13 と ID 14 がどちらも欠けているか、空白だけである | `missing` |
| 記録されている許諾条件どうしが矛盾している | `unverified` |
| 全文と規則の適用に必要な著作権表示を確認できる | `verified` |
| URL、ライセンス名、要約だけがある | `incomplete` |
| ほかに照合できない条件や文面がある | `unverified` |

`import` にも同じ読み取り規則を適用する。既存の取り込みでは保存済みのフォントファイルから根拠を取り出し、既存の ID を維持する。`--license`、`--notice`、`local set-license` で関連付けた文書は従来どおり参照できる。関連文書を追加しても、ファイル内にライセンスがなければ埋め込みライセンスの状態は `missing` のままとする。利用者が条件を確認した上で行う import の `copy --local-use` は、利用者が管理するフォントのコピーとして引き続き使える。

### 検索結果にライセンスを表示する

`search` はフォントごとに出所、ライセンス名または状態、選択可否を表示する。OS と import では埋め込みライセンスの状態を表示し、確認できたライセンス名も添える。ライセンス情報が URL だけの場合は、その URL を返す。JSON は結果の配列を維持し、ライセンス名、状態、URL、選択不可の理由をフィールドで取得できるようにする。

取得した本文を一覧に含める場合は `search --license-text` を使う。OS と import ではファイル内のライセンス本文と著作権表示を、カタログでは検証したライセンス文書を返す。import で関連付けた非公開契約の本文はこの指定の対象に含めない。個々のフォントの詳細は `show FONT_ID` でも取得できる。

### フォントの選択と利用時に判定する

CLI と公開 API は、ファイルの読み取り可否と、指定した用途での選択可否を別のフィールドで返す。選択可否は `enabled` または `disabled` とし、`disabled` のときは理由コードを添える。Aleph は無効な行を表示したまま、その用途で選べないようにできる。`search --for` では `project`、`pdf-embed`、`html-bundle`、`epub-bundle`、`compose` のいずれかを指定する。用途を省略した OS フォントの検索では、ファイルをその端末のプロジェクトから参照する `project` の選択可否を返す。

OS フォントと import のフォントの自動判定は、確認した埋め込みライセンスを根拠にする。カタログとバイト列や文書が一致しても、埋め込みライセンスの代わりには使わない。参照先のフォントに対して、カタログとの照合を行う従来の登録元フォントの規則は [ADR 0008](0008-aleph-font-integration.md) に従う。

用途に適用される `fsType` の制限に従う。`fsType` が取得できない場合は値が 0 の場合と区別し、値だけから利用を許可しない。たとえば、アウトラインの埋め込みに禁止があれば `pdf-embed` は無効になる。サブセット化禁止のフォントを埋め込むには、フォント全体を埋め込む出力設定が必要になる。[OpenType の fsType](https://learn.microsoft.com/en-us/typography/opentype/spec/os2#fstype)

`show`、`license check` と公開 API は、列挙した OS フォントの ID を受け付ける。`compose` は加工の許諾を確認してからフォントを読む。Aleph は PDF、HTML、EPUB の出力前に、出力設定と候補の ID を ktav に渡し、無効の判定を受けた候補を成果物に渡さない。フォントファイルの照合は、許諾の判定と実行に使うファイルを結び付ける。[ADR 0006](0006-report-font-license-requirements.md)、[ADR 0010](0010-assess-additional-font-licenses.md)、[ADR 0011](0011-compose-font-files.md)

## 実装しないこと

フォント内の URL からの自動取得、カタログの同名フォントからのライセンスの推定、任意の契約文の自動解釈は対象外とする。OS フォントと取り込んだフォントは公開カタログの同期対象に含めない。

## 不変条件

- I1: OS の一覧を取得できたとき、発見した各フェイスの識別可能な項目は、選択可否にかかわらず一覧に一度だけ現れる。
- I2: 埋め込みライセンスの状態と根拠は該当するファイルの該当フェイスから決まり、関連文書の追加やファミリー名の一致では変わらない。
- I3: 選んだ用途で無効な項目に対しては、その用途の操作を実行してもフォントや成果物を書き出さない。
- I4: 既存の取り込みを読み直しても、保存したフォント、関連文書、取り込み ID は変わらない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| OS の一覧が空で `--source system` を指定する | 検索は成功し、項目は 0 件 | I1 |
| OS の一覧を取得できず、カタログと import がある | 全出所の検索はカタログと import の項目を返し、OS の診断を出す | I1 |
| 同じファイルの同じフェイスを OS が二度返す | 一覧に 1 件 | I1 |
| 同じフォントが import と OS の両方にある | 各出所に 1 件ずつ出る | I1 |
| ファイル内にライセンスの記録がなく、関連文書だけがある | 埋め込みライセンスは `missing` | I2、I4 |
| TTC の一方のフェイスでのみ埋め込みが認められる | フェイスごとに選択結果を返し、無効なフェイスは出力しない | I1、I2、I3 |
| `fsType` が 0 で ID 13 と ID 14 がない | 埋め込みライセンスは `missing`。許諾を要する出力は無効 | I2、I3 |

## 受けいれ条件

- A1: macOS と Linux で、出所を指定しない一回の検索に OS フォントと import が両方出る。選べないフォントにはその理由が付く。
- A2: CLI と公開 API から、検索した各フォントのライセンス名または状態を確認できる。OS と import でファイル内に記録がない場合は `missing` と表示する。ライセンス本文も指定して取得できる。
- A3: Aleph が一覧に出した項目について、CLI と公開 API の選択可否が一致する。許諾の根拠に使ったファイルが後から差し替わっていた場合は、出力開始前に変更を検出する。

## テスト設計

- I1、A1: OS の一覧の代わりに、空の一覧、重複したパス、同名異版、複数フェイス、読み取れないファイルを返す入力を使う。全出所の検索と `--source import`、`--source system`、`--source local` の結果を比較する。macOS と Linux では実際の一覧取得も確認する。
- I2、A2: 全文のみ、URL のみ、記録なし、壊れたエンコード、同じ言語で異なる二つの ID 13、異なるライセンスを持つ二つのフェイスを含む入力を使う。通常の一覧、JSON、`--license-text`、`show` の結果を比較し、以前の形式で保存した import も確かめる。
- I3、A3: OS フォントと import で同じフォントファイルを使い、同じ用途に対する判断を比べる。用途に適用される `fsType` の制限と、選択後のファイルの差し替えも、CLI と公開 API から確認する。
- I4、A2: 既存の取り込みの ID とフォント、関連文書の SHA-256 を読み直しの前後で比較する。

## トレードオフ

OS にインストール済みでも、ktav が選んだ用途に対する許諾を確認できない場合は、選択画面で無効になる。どのフォントが候補にあるかを確かめながら、ライセンスの確認が必要な理由を一覧から調べられる。

## 参考文献

- [OpenType の name テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/name)
- [OpenType の OS/2 テーブル](https://learn.microsoft.com/en-us/typography/opentype/spec/os2)
- [Core Text のフォント URL 一覧](https://developer.apple.com/documentation/coretext/ctfontmanagercopyavailablefonturls())
- [Fontconfig の開発者リファレンス](https://fontconfig.pages.freedesktop.org/fontconfig/fontconfig-devel/)
- [sofel の name レコード API](https://github.com/tett23/sofel/blob/3025695e857250dac177dd84b0fb5e134f83f5d4/crates/sofel-read/src/name.rs)
