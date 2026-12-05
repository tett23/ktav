# ktav の仕様

## カタログ

`ktav catalog update CATALOG_VERSION` は、指定したカタログ版を取得し、フォントとライセンス文書の SHA-256 を確かめてから切り替える。
カタログ版 `1` には Andika Regular、League Spartan Regular、Source Serif 4 Regular を収録する。
メンテナーは `ktav catalog build DEFINITION --to FILE` で、固定した配布物からカタログを作成できる。
同名のフォントでも配布版と文書の組をフォント ID で区別する。
[ADR 0005](adr/0005-build-and-update-catalog.md)

## 検索、コピー、キャッシュ

`ktav search` はカタログと手元のフォントを同じ一覧に出す。
`--source catalog` と `--source local` で出所を選べる。
`ktav show FONT_ID` は、その ID の出所、版、ライセンス文書を示す。
`ktav copy FONT_ID --to DIR` は、選んだフォントと文書をプロジェクトまたは Aleph の共有ライブラリのフォントディレクトリに置く。
同名のファイルがあるときは、内容が同じなら再利用し、違えば衝突を返す。
[ADR 0001](adr/0001-cli-library-and-aleph.md)、[ADR 0002](adr/0002-manage-catalog-and-local-fonts.md)、[ADR 0003](adr/0003-cli-commands.md)

利用中のカタログからは、ネットワークに接続せずにコピーできる。
`ktav fetch FONT_ID` はフォントと文書をキャッシュに用意する。
`ktav cache clear` はキャッシュから取り出し済みの組を消す。
カタログ、利用者の取り込み、プロジェクトへコピーしたファイルはそれぞれの場所に残る。
[ADR 0004](adr/0004-fetch-and-cache-fonts.md)

## 手元のフォント

`ktav local register PATH` は、元の場所を参照してファイルまたはフォルダを登録する。
`ktav local rescan` は登録元を読み直し、元ファイルがなくなった場合は一覧に利用不可として残す。
`ktav local list`、`ktav local unregister REGISTRATION_ID`、`ktav local set-license FONT_ID PATH` は、一覧、登録解除、ライセンス文書の関連付けを行う。
[ADR 0002](adr/0002-manage-catalog-and-local-fonts.md)、[ADR 0003](adr/0003-cli-commands.md)

`ktav import FONT_FILE` は、フォントと明示した文書のコピーを利用者の管理データに保存する。
`--license FILE` は私用の証拠資料、`--notice FILE` は配布に添える文書として記録する。
取り込んだフォントを `copy --local-use` でコピーすると、フォントだけが指定先に置かれる。
[ADR 0007](adr/0007-import-local-fonts.md)

## 配布条件

`ktav license check --format FORMAT --font-use MODE [FONT_ID ...]` は、必要な文書と確認事項を返す。
確認済み OFL 1.1 と IPA フォントライセンス 1.0 のフォントは、PDF の文書内だけに埋め込む場合と、HTML または EPUB に未改変で同梱する場合を区別する。
MIT と Apache-2.0 は、未改変で同梱する場合の文書を返し、PDF への埋め込みは確認事項とする。
ライセンスの根拠が確認できない組も確認事項とする。
[ADR 0006](adr/0006-report-font-license-requirements.md)、[ADR 0010](adr/0010-assess-additional-font-licenses.md)

## Rust ライブラリと Aleph

`Library` は、CLI と同じ管理データから検索、コピー、フォントと文書の照合、配布条件の判定を行う。
`copy_to` はフォント ID と、保存したか再利用したファイルのパスを返す。
`resolve` はフォントと文書の SHA-256 で候補を特定し、異なる版の候補が複数なら一覧で返す。
CLI は `--state-dir` で同じ管理データの場所を指定できる。
[ADR 0003](adr/0003-cli-commands.md)、[ADR 0008](adr/0008-aleph-font-integration.md)

### 合成フォントの事前判定

`compose::Recipe` は、六つの文字種の設定と、個々の Unicode 文字を指定する特例文字セットを TOML から読み込む。
文字とその分類を渡すと、該当する最後の特例文字セットの設定を返す。
`CharacterClass::from_indesign_2027` は、実機で照合した 28 文字の分類を返す。
[InDesign の調査](research/2026-12-05-indesign-composite-fonts.md)

`compose::preflight` は、構成フォントとライセンス原文の SHA-256、ライセンスの組み合わせ、出力名、埋め込み制限を確認する。
判定結果には、構成フォントの版、適用したライセンス、添える文書、確認事項が含まれる。
[ADR 0011](adr/0011-compose-font-files.md)

macOS と Linux では、Rust の `compose_ttf::export` が呼び出し側で分類した文字を受け取り、特例文字の指定を反映して TrueType フォントを生成する。
対象は、静的 TrueType の単純グリフで、ヒント命令や OpenType レイアウトを含まない構成に限る。
字形、送り幅、サイドベアリングは漢字書体の units per em にそろえる。
各文字の調整値には既定値を使う。
出力ディレクトリには `font.ttf`、構成と入力のハッシュを記録する `composition.json`、ライセンス文書を置く `notices/` が入る。
事前判定に通り、すべての文字のグリフを出力できた時点で新しいディレクトリを公開する。
