# ADR 0072: システムフォント索引更新の並列化と SHA-256 のストリーミング計算

Status: accepted-pending

## 文脈

`ktav search --source system --refresh-system-index` は、システム上のフォントファイルを走査して SHA-256 ダイジェストとメタデータを索引へ保存する。[プロファイリング調査](../research/2026-12-17-ktav-runtime-profiling.md)では、689 件 / 263 ファイル（合計 1.77 GiB）の読み直しに 5.9 秒を要し、CPU サンプルの 87.4% が `Sha256::update_with::compress_blocks` の単一スレッド直列実行に、10.3% が `std::fs::read` による全ファイル一括ヒープ読み込みに費やされていた。

単体ベンチマークでは `Sha256` が約 1.98 GiB/s を達成しているのに対し、この経路では実効約 340 MiB/s に留まっている。そのため、ファイル処理の並列化、全量一括確保の排除、およびハードウェア判定の重複削減を行う必要がある。

## 調査した事項

`src/system.rs` の `visit_selected`（122〜229 行）は、`BTreeMap<PathBuf, bool>` に正規化済みパスを格納して決定的な順序を保ち、Unix では `(dev, ino)` のセットでハードリンクの重複を排除しながら 1 ファイルずつ順番に検査している。各ファイルに対して `fs::read(&path)` で全量を `Vec<u8>` に確保した上で、`inspect_for_index` 内の `FontInspection::new`、`FontFile::new`、`EmbeddedLicense::inspect`、および `sha256(bytes)` を直列に実行している。

また、`src/sha256.rs` の `Sha256` はすでに `update` と `finalize` によるストリーミング計算に対応している。しかし、`compress_blocks`（150〜165 行）を呼び出すたびに `Backend::detect()` を実行して CPU 機能（aarch64 SHA2 / x86_64 SHA-NI）を再判定しており、`Sha256` 構造体に判定結果を保持していない。

なお、`sofel_font` の `FontInspection::new` と `FontFile::new` はファイル全体のバイト列 `&[u8]` を要求する。そのため、`inspect_for_index` を行う経路では最終的に解析用バッファが必要となるが、固定チャンクバッファ（例: 128 KiB）で読み込みながら逐次 `Sha256::update` を進めることで、I/O とハッシュ計算を 1 パスに統合できる。さらに、`visit_indexed` の `include_text == true` におけるハッシュ照合や、`Sha256` 単体のファイルハッシュ計算では、ファイル全体の保持自体が不要になる。

## 実装すること

### `Sha256` における `Backend` 判定の初期化時固定

`Sha256` 構造体（`src/sha256.rs`）に `backend: Backend` フィールドを追加し、`Sha256::new()` で `Backend::detect()` を 1 回だけ実行して保持する。`compress_blocks` はこの保持された `Backend` を受け取って分岐し、ブロック単位での再判定をなくす。

### 固定バッファによるストリーミング読み込み

`std::fs::read` による無制限の一括読み込みを置き換え、固定サイズ（128 KiB）のチャンクバッファを用いて読み込むヘルパーを導入する。単なるハッシュ検証（`visit_indexed` で `include_text` 向けに検証のみ行う場合や将来のファイルハッシュ用途）では固定バッファの使い回しのみで `Sha256::update` を完了し、メタデータ解析のためにバイト列全体が必要な `inspect_for_index` では、`metadata.len()` で事前確保（`Vec::with_capacity`）したバッファへ 128 KiB 単位で読み込みつつ同時に `Sha256::update` を進める。

### `visit_selected` におけるファイル検査の並列化

`visit_selected`（`src/system.rs`）では、まず `BTreeMap` 順での Unix `(dev, ino)` 重複排除と、`IndexUse::Reuse` による既存索引のヒット判定を直列で済ませ、実際にファイル読み込みと検査が必要な対象のみをインデックス付きの一覧として抽出する。

次に、`std::thread::scope` を用いて、利用可能コア数（`std::thread::available_parallelism()`、取得不可時は 1）を上限とするワーカースレッド群で抽出対象を並列処理する。各ワーカーは原子インデックス（`AtomicUsize`）から次の対象を取得する動的負荷分散を行い、ファイルサイズ差によるスレッド間の待ち時間を抑える。

各ワーカーはファイル読み込み・`Sha256` 計算・`inspect_for_index`（または未索引時の検査準備）の結果を元のインデックス位置へ格納する。全ワーカー完了後（または `range.end` による早期打ち切りがある場合は一定のバッチ単位で）、親スレッドが元の `BTreeMap` 順に結果を走査して `updated` 索引の更新と `visit` コールバックの呼び出しを行う。

## 実装しないこと

システムフォント索引のファイル形式（`Entry`、`Stamp`、`path_key`）、フォント ID の生成規則、および macOS / Linux におけるシステムフォント走査対象のパス一覧は変更しない。また、`sofel_font` 自体のパーサーインターフェースの変更も行わない。

## 型とデータ構造

`Sha256` への `backend` フィールド追加を次のように行う。

```rust
// src/sha256.rs
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    filled: usize,
    length: u64,
    backend: Backend,
}
```

## 不変条件

- I1: `Sha256::new()` で `Backend` を 1 回判定する実装は、任意のバイト列および任意のチャンク分割（1 バイト、64 バイト、128 KiB、一括）に対して、従来の `sha256::digest` と同一の 32 バイトダイジェストを返す。
- I2: 並列化とストリーミング読み込みを用いた `visit_selected` は、同じフォントファイル集合、`Selection`、および `IndexUse` に対して、直列実行と同一の順序で同一の `FontInfo` と `EmbeddedLicense` を返し、同一のシステムフォント索引を書き出す。
- I3: 並列処理中に読み取り不能または不正なフォントファイルが含まれていても、該当ファイルのみが未索引扱いまたはスキップとなり、他のファイルの処理結果と索引全体の整合性を損なわない。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 空、64 バイト境界、128 KiB 超のバイト列をチャンク分割してハッシュ化 | 一括 `sha256::digest` と同一の 32 バイトを返す | I1 |
| 複数スレッド下でのシステムフォント索引の更新・再利用・`--range` 指定 | 出力順・JSON・保存される索引が直列実行と一致する | I2 |
| 正常ファイルと破損ファイル・権限エラーファイルが混在するディレクトリ | 破損・読取不可を安全に除外し、正常ファイルの索引のみを保存する | I3 |

## 受けいれ条件

- A1: `search --source system --refresh-system-index`（689 件 / 263 ファイル / 1.77 GiB 相当）をマルチコア実機（Apple M1 Max 等）で計測し、並列化前（5.9 秒）から有意に短縮されることを実測で確認する。
- A2: `I1`〜`I3` を検証するテストがすべて通過する。

## テスト設計

`adr0072_i1_streamed_sha256_matches_oneshot` は空データ・ブロック境界・128 KiB 超データを異なるチャンクサイズで分割入力し、一括 `sha256::digest` との一致を確かめる。`adr0072_i2_parallel_refresh_matches_serial_order_and_index` は複数フォントファイル（TTC 含む）と `--range` 指定に対して、並列実行と直列基準の結果および索引内容の一致を確かめる。`adr0072_i3_unreadable_or_corrupt_files_do_not_break_index` は不正ファイル混在時にも正常ファイルの索引が正しく保存されることを確かめる。A1 は `docs/research/2026-12-17-ktav-runtime-profiling.md` と同一のワークロードで実測する。

## トレードオフ

`std::thread::scope` による並列化は、多数のフォントファイルを同時にメモリへ展開する可能性があるため、同時実行数を `available_parallelism()` 以下に制限する。また、`Selection::range` が小さい場合（例: `--range 0..10`）で索引を使わないときは、全件を一括並列処理すると不要な I/O が増えるため、必要に応じてバッチ単位で処理するか、`IndexUse::Refresh` のように全件更新が必要な場合に全件並列化する調整余地を残す。

## 参考文献

- [プロファイリング調査（2026-12-17）](../research/2026-12-17-ktav-runtime-profiling.md)
- [ADR 0064: ネイティブ CPU での SHA-256 高速化](0064-accelerate-sha256-on-native-cpus.md)
- [ADR 0066: システムフォント検索で索引の複製と不要な確認を省く](0066-reduce-redundant-system-index-work.md)
- `src/system.rs`、`src/sha256.rs`
