# ADR 0075: システムフォント読み込み時の事前確保バッファへの直接読み出し

Status: accepted-pending

## 文脈

[ADR 0072](0072-parallelize-system-font-refresh-and-stream-sha256.md) によりシステムフォント索引更新（`search --source system --refresh-system-index`）は 5.9 秒から 775.7 ms へ短縮されたが、依然として不要なメモリコピーが残っている。[今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)（基準コミット `0c60971`）の `xcrun xctrace` Time Profiler（1,884 サンプル）では、`compress_blocks`（64.3%）と `read`（20.8%）に続き `_platform_memmove` が 10.1%（191 サンプル）を占めていた。

この `_platform_memmove` コストを削減するため、128 KiB の中間バッファを介したコピーを廃し、事前確保した出力先バッファへ直接読み込む方式へ改める必要がある。

## 調査した事項

`src/system.rs` の `read_open_font_file`（L418-L434）は、`metadata.len()` をもとに `Vec::with_capacity` で出力先 `bytes` を確保しているにもかかわらず、別途 `vec![0u8; sha256::STREAM_BUFFER_SIZE]`（128 KiB）の中間バッファを用意し、`std::io::Read::read` で読み込んだ後に `hash.update(chunk)` と `bytes.extend_from_slice(chunk)` を実行している。

この構成では 1.77 GiB のシステムフォント全量に対して、カーネルから中間バッファへの `read` に加えて中間バッファから `bytes` へのメモリコピーが毎回発生している。`bytes` の未読領域スライスへ直接 `read` し、読み込んだスライスをそのまま `Sha256::update` に渡せば、中間バッファ確保と `extend_from_slice` による `_platform_memmove` をなくせる。

## 実装すること

`read_open_font_file`（`src/system.rs`）において、128 KiB の中間バッファと `bytes.extend_from_slice` を廃止し、`metadata.len()` を基準に確保した `Vec<u8>` の未読領域スライスへ直接 `std::io::Read::read` する。`Ok(n)`（`n > 0`）を受け取ったら、直ちに `&bytes[filled..filled + n]` を `Sha256::update` へ渡して `filled += n` を進める。

ファイルサイズ変動や異常値に対する安全策として、次の境界処理を実装する。

1. **サイズ上限**: 事前確保および読み込みの総バイト数に上限（例: `MAX_FONT_FILE_BYTES`）を設け、過大な `metadata.len()` による過度なメモリ確保や上限超過の読み込みは `None` を返して拒否する。
2. **ファイル縮小および EOF**: `filled` が目標長に達する前に `Ok(0)`（EOF）へ達した場合は、`bytes.truncate(filled)` で実読込長のみを確定し、未読のゼロ埋め領域を残さない。
3. **ファイル伸長**: `filled == bytes.len()` に達しても `Ok(0)` にならない場合は、チャンク単位（例: `sha256::STREAM_BUFFER_SIZE`）で `bytes` を拡張しながら読み込みを続け、最終的な `Ok(0)` 時に `bytes.truncate(filled)` を行う（上限超過時は `None`）。
4. **I/O エラー**: `ErrorKind::Interrupted` のみ再試行し、それ以外の I/O エラーは `None` を返す。

## 実装しないこと

`mmap` を用いたファイルマッピングは導入しない（読み込み中のファイル切り詰め等による `SIGBUS` リスクおよび `unsafe` コードの追加を避けるため）。また、`Sha256` の計算アルゴリズムやシステムフォント索引のデータ形式は変更しない。

## 不変条件

- I1: `read_open_font_file` は、任意のサイズの正常ファイルに対して、中間バッファ経由の従来実装と同一のバイト列および同一の 64 文字 SHA-256 16 進文字列を返す。
- I2: 空ファイル、読み込み中のサイズ縮小・伸長、またはサイズ上限超過・I/O エラーのいずれにおいても、未読のゼロ埋め余剰バイトを返さず、上限超過やエラー時は安全に `None` を返す。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| 0 バイトの空ファイル | 空の `Vec<u8>` と空入力の SHA-256 文字列を返す | I1, I2 |
| 128 KiB 未満・ちょうど・超の正常ファイル | 従来実装と同一のバイト列と SHA-256 を返す | I1 |
| `metadata.len()` より実際の読み取り長が短い（縮小した）入力 | 実際に読めたバイト列のみを返し、ゼロ埋め領域を含まない | I2 |
| `metadata.len()` より実際の読み取り長が長い（伸長した）入力 | 上限内であれば全量を正しく読み込み、SHA-256 も一致する | I1, I2 |
| サイズ上限を超える入力 | パニックや無制限確保を行わず `None` を返す | I2 |

## 受けいれ条件

- A1: `search --source system --refresh-system-index`（1.77 GiB / 689 件相当）をプロファイル計測し、`_platform_memmove` のサンプル比率が従来（10.1%）から削減されることを実測で確認する。
- A2: `I1`〜`I2` を検証する単体テストがすべて通過する。

## テスト設計

`adr0075_i1_direct_read_matches_contents_and_sha256` は、0 バイト・128 KiB 境界・128 KiB 超のファイルおよび短い `read` 分割を模擬する入力に対して、`read_open_font_file` の返り値が元のバイト列および `sha256::digest` の 16 進文字列と一致することを確かめる。`adr0075_i2_handles_size_mismatch_and_limits` は、渡した `len` より短い入力（縮小）・長い入力（伸長）・上限超過時に、余剰ゼロバイトが混入しないことおよび上限超過で `None` が返ることを確かめる。

## トレードオフ

`Vec::resize` によるゼロ初期化コストは残るものの、128 KiB 中間バッファの確保と `extend_from_slice` による二重コピーを解消できる。システムフォントのほとんどは実ファイルサイズが `metadata.len()` と一致して不変であるため、追加の再確保を発生させずに `_platform_memmove` を削減できる。

## 参考文献

- [ktav の今後の高速化余地調査（2026-12-18）](../research/2026-12-18-ktav-future-performance-opportunities.md)
- [ADR 0072: システムフォント索引更新の並列化と SHA-256 のストリーミング計算](0072-parallelize-system-font-refresh-and-stream-sha256.md)
- `src/system.rs`、`src/sha256.rs`
