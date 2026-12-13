# macOS での ktav の Rust ビルドと CPU プロファイル（2026-12-13）

## 概要

ktav の通常版と計測版を Rust でビルドし、macOS のシステムフォント検索と Andika の合成を測った。
通常版の初回ビルドは 239.82 秒、計測版は 100.60 秒だった。
Instruments と同じ条件で通常版を実行すると、索引再利用の中央値は 64 ms、読み直しは 12.91 秒、合成は 41 ms だった。
索引を読み直した実行では、CPU サンプルの 96.3% が SHA-256 の圧縮関数を指していた。

## 測定経路

```mermaid
flowchart LR
  input["同じ索引・カタログ・レシピ"] --> release["Rust release ビルド"]
  input --> profiling["Rust profiling ビルド"]
  release --> wall["サンプリングなしで経過時間を測定"]
  profiling --> wall
  profiling --> sample["Instruments で別に CPU サンプルを採取"]
  release --> check["終了ステータスと生成物を比較"]
  profiling --> check
```

## 環境と方法

実行ソースは ktav の `2c9567f87081a8d850e79ee0427e5092080ef732`、依存の sofel は `v1.0.0-rc5` の `cec71815` である。
実機は Apple M1 Max、メモリ 64 GiB、macOS 27.0（26A428）である。
Rust と Cargo は 1.100.0、ターゲットは `aarch64-apple-darwin`、Instruments は Xcode 27.2（27B52）、CLI の時計は Node.js 26.13.1 の `process.hrtime.bigint()` を使った。
ビルド時には Cargo の依存ソースが取得済みで、両プロファイルのビルド成果物がない一時ターゲットを使った。
通常の `release` に続けて `profiling` をビルドした。
`profiling` は `release` の最適化設定を継承し、行番号のデバッグ情報を付けてシンボルを残す。

検索は空の検索語で全システムフォントを JSON に出力した。
ktav の索引は計測専用の `HOME` に作成し、索引を使う検索と `--refresh-system-index` でファイルを読み直す検索を測った。
OS のファイルキャッシュを削除する操作は行わず、計測前に検索を一巡させた。
合成は公開カタログ第1版の Andika Regular を六つの文字種に同じ設定で割り当てた。
合成の出力は試行ごとに新しいディレクトリに作った。

各条件について両ビルドでウォームアップを1回ずつ行い、計測ではビルドの順を交互に変えた。
最初にサンドボックス内で7回ずつ測り、Instruments の結果と比較した後、サンドボックス外で5回ずつ測り直した。
経過時間には CLI プロセスの起動、処理、標準出力をパイプで読み終えるまでが含まれる。
CPU サンプルは最初の経過時間計測と再計測の間に、Instruments から別に起動して採った。

## 結果

### Rust のビルド

| プロファイル | 回数 | 経過時間（秒） | ユーザー CPU（秒） | カーネル CPU（秒） | 実行ファイル（バイト） |
| --- | ---: | ---: | ---: | ---: | ---: |
| `release` | 1 | 239.82 | 371.61 | 17.46 | 12,861,616 |
| `profiling` | 1 | 100.60 | 302.00 | 14.09 | 14,159,208 |

両方の Cargo ビルドが完了し、計測版の実行ファイルは 1,297,592 バイト（約 10.1%）大きかった。
ビルドは1回ずつ順番に実行した。
ホストで別のビルドも動いていたため、時間差からデバッグ情報を加えるコストは推定できない。
`/usr/bin/time -lp` は `real`、`user`、`sys` を出力した後、サンドボックスで `kern.clockrate` の読み込みを拒まれた。
Cargo の完了ログと両ファイルの実行でビルドの成功を確かめた。
メモリ指標はこの計測から省いた。

### CLI の経過時間

Instruments と同じフォント集合を参照できる環境で、各条件を5回ずつ測った。
通常版の索引再利用は中央値 64.365 ms、読み直しは 12,908.619 ms だった。
この条件の中央値では、読み直しに索引再利用の約 201 倍の時間がかかった。
合成は通常版で 41.387 ms、計測版で 46.146 ms だった。

| 条件 | ビルド | 全5試行（ms、実行順） | 中央値（ms） |
| --- | --- | --- | ---: |
| システムフォント検索（索引を再利用） | `release` | 66.978, 52.708, 84.472, 55.354, 64.365 | 64.365 |
| システムフォント検索（索引を再利用） | `profiling` | 68.581, 440.122, 85.940, 51.969, 69.461 | 69.461 |
| システムフォント検索（読み直し） | `release` | 12908.619, 11935.368, 11201.387, 13939.932, 13162.439 | 12908.619 |
| システムフォント検索（読み直し） | `profiling` | 13558.617, 15889.353, 12738.045, 12840.695, 12969.727 | 12969.727 |
| Andika の合成 | `release` | 35.461, 99.852, 38.541, 47.625, 41.387 | 41.387 |
| Andika の合成 | `profiling` | 36.352, 57.234, 38.166, 46.745, 46.146 | 46.146 |

最初の測定はサンドボックス内で行った。
その検索が返した 563 件は Instruments が返した 689 件の部分集合だったため、CPU サンプルとの照合には上の5試行を使った。
サンドボックス内で採った7試行の値も、別の実行条件として記録する。
この実行では計測版の読み直しが 6.837〜95.346 秒の範囲に広がった。

| 条件 | ビルド | 全7試行（ms、実行順） | 中央値（ms） |
| --- | --- | --- | ---: |
| システムフォント検索（索引を再利用） | `release` | 62.968, 93.419, 133.410, 73.437, 69.193, 56.742, 191.973 | 73.437 |
| システムフォント検索（索引を再利用） | `profiling` | 68.964, 82.541, 131.925, 83.965, 105.494, 57.709, 228.339 | 83.965 |
| システムフォント検索（読み直し） | `release` | 7672.977, 8322.450, 24585.751, 19546.038, 19478.728, 14230.108, 26067.878 | 19478.728 |
| システムフォント検索（読み直し） | `profiling` | 6836.701, 17228.554, 91266.636, 15747.393, 20490.593, 41215.148, 95346.316 | 20490.593 |
| Andika の合成 | `release` | 56.456, 374.830, 109.169, 117.256, 59.122, 167.891, 78.740 | 109.169 |
| Andika の合成 | `profiling` | 64.249, 383.669, 119.898, 70.289, 84.617, 113.710, 111.676 | 111.676 |

### CPU サンプル

Time Profiler の `time-profile` をエクスポートし、プロセス名が `ktav` の行を操作ごとに1回分集計した。
各行は実行中のスレッドのサンプルであり、スタック先頭は採取時点の実行箇所を表す。
XML 内のスタックとフレームの参照を解決し、Rust のマングル名は `xcrun llvm-cxxfilt` で復元した。
スタックの無い行も総数に含める。

| 条件 | CPU サンプルの総数 | ktav または sofel の Rust フレームを含む数 | 主なスタック先頭 |
| --- | ---: | ---: | --- |
| 索引を再利用 | 57 | 47 | `__getattrlist` 24、`ktav_fonts::sha256::compress` 1 |
| 読み直し | 13,197 | 12,913 | `ktav_fonts::sha256::compress` 12,715、`read` 87 |
| Andika の合成 | 64 | 50 | `ktav_fonts::sha256::compress` 26、`sofel_inflate::blocks::compressed` 9 |

システムフォントの読み直しでは、全サンプルの 96.3% が SHA-256 の圧縮関数をスタック先頭に持った。
ソースでは、索引を再利用できない分岐がファイルを開き、`inspect_for_index` がフォント全体の SHA-256 を計算する。
再利用した検索では `__getattrlist` が多かった。
圧縮関数が先頭に現れた1件は、索引に保存されたハッシュをもとにフォント ID を作る `system::identity` の呼び出しだった。
索引再利用と読み直しでは、ファイル全体をハッシュする経路の CPU サンプル数に差があった。
[検索時の分岐](https://github.com/tett23/ktav/blob/2c9567f87081a8d850e79ee0427e5092080ef732/src/system.rs#L162-L176) [索引のハッシュ計算](https://github.com/tett23/ktav/blob/2c9567f87081a8d850e79ee0427e5092080ef732/src/system.rs#L241-L257)

合成で SHA-256 の圧縮関数が先頭に現れた26サンプルは、祖先フレームから `compose_ttf::export` が13、`managed_preflight` が7、`Catalog::bytes` が6に分かれた。
カタログの展開と内容の検証、合成前の確認、書き出しの複数段階に CPU 使用が分布した。
このレシピでは `compose_identity::try_build` も観測した。
[カタログの内容検証](https://github.com/tett23/ktav/blob/2c9567f87081a8d850e79ee0427e5092080ef732/src/catalog.rs#L197-L206) [合成 CLI の呼び出し順](https://github.com/tett23/ktav/blob/2c9567f87081a8d850e79ee0427e5092080ef732/src/library.rs#L432-L451)

### 出力の照合

ホスト側では、索引再利用と読み直しの全20試行が 689 件を返した。
両ビルドの JSON は二つの Time Profiler 実行の JSON とバイト単位で一致した。
共通の SHA-256 は `723fb0cb99a7b8027353dfc0da52afcfd805f2202db08571a050a9f7ab9fa7d0` である。
サンドボックス内の全28試行の検索結果も、同じ実行環境内でバイト単位で一致した。
その SHA-256 は `771e6ac1e501fc71e3fd96077095b0bb8699c23cb509ff0b18283e86bea1f4f2` である。
合成は同じ出力パスで両ビルドを順番に実行し、標準出力と `font.ttf`、`composition.json`、`notices/` の全ファイルがバイト単位で一致した。
`font.ttf` の SHA-256 は `229ec2f4daec028fa9227e12856db3dfd48e692107d0fa7f4ca1090718e8c147` である。
存在しない合成レシピを指定した場合は両方とも終了コード 1 で、標準出力と標準エラーが一致した。
Instruments で採取した合成の `font.ttf` も一致した。
システムフォント索引は計測用 `HOME` の `Library/Caches/ktav/system-fonts.json` に作成された。

## 再現手順

ビルドは次のように、プロファイルごとに対象を指定する。
一時ターゲットに初回ビルドした経過時間にはコンパイルとリンクが含まれる。

```sh
root=$(mktemp -d)
mkdir -p "$root/home" "$root/inputs" "$root/outputs"
export CARGO_TARGET_DIR="$root/target" CARGO_INCREMENTAL=0
/usr/bin/time -p cargo build --offline --locked --release --bin ktav
/usr/bin/time -p cargo build --offline --locked --profile profiling --bin ktav
```

公開カタログを検証して選択し、Andika Regular の ID を合成レシピに記録する。
計測に使った ZIP の SHA-256 は `c6645ad948358398181ad2814e738151bb0bcd7b866e7e8cf907924efc251275`、フォント本体の SHA-256 は `52c2767f4a71a423a3dd242ab8536c55a803ce154f8968b453ea6411440e869d` である。
レシピの SHA-256 は `56bbb5e4f4d4151b7b7f3593db6607ef14cb22acb7356b81c83e94e4d3dc6a32` である。

```sh
gh release download catalog-1 --repo tett23/ktav --pattern 'catalog-1.zip*' --dir "$root/inputs"
(cd "$root/inputs" && shasum -a 256 -c catalog-1.zip.sha256)
digest=$(cut -d ' ' -f 1 "$root/inputs/catalog-1.zip.sha256")
ktav="$root/target/release/ktav"
ktav_run() {
  HOME="$root/home" "$ktav" --state-dir "$root/state" --json "$@"
}
ktav_run catalog update 1 --from "$root/inputs/catalog-1.zip" --sha256 "$digest"
id=$(ktav_run search --source catalog Andika | jq -er '.[0].id')
{
  printf 'family = "Profile Composite"\n'
  for kind in kanji kana fullwidth-punctuation fullwidth-symbols halfwidth-latin halfwidth-digits; do
    printf '%s = { font = "%s" }\n' "$kind" "$id"
  done
} > "$root/inputs/recipe.toml"
ktav_run search --source system > /dev/null
```

計測は次の三つの CLI 操作を、二つのビルドに対して行う。
この例では CLI の標準出力をファイルに保存する。
表の計測では標準出力を Node.js で取り込んだ。

```sh
ktav_run search --source system > "$root/cached.json"
ktav_run search --source system --refresh-system-index > "$root/refreshed.json"
ktav_run compose "$root/inputs/recipe.toml" --to "$root/outputs/compose-1" > "$root/compose.json"
```

次の Node.js の例は、索引を再利用する検索を1回測る。
`ktav` に二つのビルドを交互に指定し、同じ方法で `--refresh-system-index` と合成の条件を測る。

```sh
node - "$ktav" "$root" search --source system <<'JS'
const { spawnSync } = require('node:child_process');
const [ktav, root, ...args] = process.argv.slice(2);
const started = process.hrtime.bigint();
const result = spawnSync(ktav, ['--state-dir', root + '/state', '--json', ...args], {
  env: { ...process.env, HOME: root + '/home' },
  maxBuffer: 48 * 1024 * 1024,
});
const ms = Number(process.hrtime.bigint() - started) / 1e6;
if (result.status !== 0) throw result.error ?? new Error(result.stderr.toString());
console.log(ms.toFixed(3));
JS
```

CPU サンプルは `target/profiling/ktav` を Time Profiler の対象にして採る。
以下の例では索引を読み直す検索を指定している。
索引を再利用する検索では最後のフラグを外し、合成では `compose` の引数に置き換えて、それぞれ別のトレースに記録する。

```sh
xcrun xctrace record --template 'Time Profiler' --no-prompt --time-limit 120s \
  --env "HOME=$root/home" --output "$root/search.trace" \
  --target-stdout "$root/search-profiled.json" \
  --launch -- "$root/target/profiling/ktav" --state-dir "$root/state" \
  --json search --source system --refresh-system-index
xcrun xctrace export --input "$root/search.trace" \
  --xpath '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]' > "$root/search-samples.xml"
```

計測機の生ログは `/tmp/ktav-0063-performance/` の `build-release.log`、`build-profiling.log`、`wall.json`、`wall-native.json`、`*-samples.xml` と各 `.trace` にある。
この文書の表に CLI の全試行値を転記した。

## 限界

ホストの負荷は他のコンパイルなどで変動した。
ビルドと CLI の経過時間はその負荷を含むので、通常版と計測版の差をデバッグ情報のコストとして解釈できない。
CPU サンプルは1条件につき1回で、待ち時間、I/O の内訳、メモリ使用量を測っていない。
合成は単一の静的フォントを使ったので、複数フォントやカラーグリフを含むレシピに数値は適用できない。
Linux と WASI は計測していない。

## 参考文献

- [ADR 0063](../adr/0063-profile-ktav-rust-workloads.md) の不変条件、受けいれ条件、テスト設計。
- [ADR 0062](../adr/0062-allow-an-uncached-system-font-search.md) の索引を読み直す指定。
- ktav、[公開カタログ catalog-1](https://github.com/tett23/ktav/releases/tag/catalog-1) の ZIP、SHA-256、ZIP 内の `index.json`。
- Rust Project、[The Cargo Book の Profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) の最適化、デバッグ情報、独自プロファイル。
- Apple、Xcode 27.2 の `xcrun xctrace help record` と Time Profiler の `time-profile` テーブルの定義。
