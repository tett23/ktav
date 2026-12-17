# ADR 0076: Windows (`x86_64-pc-windows-msvc`) 対応と CI ビルド・配布の整備

Status: accepted-pending

## 文脈

`ktav` は現在、macOS・Linux・WASI Preview 1（`wasm32-wasip1`）を配布対象としており、Windows 環境でのビルド・テスト・配布に対応していない。しかし、デスクトップ環境における日本語組版やフォント管理の需要を踏まえると、Windows（`x86_64-pc-windows-msvc`）を第一級の対応プラットフォームとして位置づける必要がある。

現状のコードベースには、`cfg(any(target_vendor = "apple", target_os = "linux"))` による Unix 限定の条件分岐や、`std::os::unix::fs::MetadataExt` および `rustix` への直接依存が複数箇所に残っている。そのため、本 ADR では Windows 向けの状態ディレクトリ、ファイル指紋、システムフォント走査、ファイルシステム操作を実装し、通常 CI（`.github/workflows/adr.yml`）および配布 CI（`.github/workflows/release.yml`）に Windows ターゲットを組み込む方針を定める。

## 調査した事項

対象ソースおよび CI ワークフローを精査した結果、Windows 対応における障壁と現行実装の制約は次のとおり確認できた。

| 対象ファイル | 現行の実装と制約 | Windows 対応で必要な変更 |
| --- | --- | --- |
| `Cargo.toml` | `rustix` が `cfg(any(target_vendor = "apple", target_os = "linux"))` 限定 | `#[cfg(unix)]` 系の抽象化または非 Unix フォールバックの整備 |
| `src/lib.rs`・`src/bin/ktav.rs`・`src/library.rs` | `compose`、`glyphs`、`permissions` 等が Apple/Linux 限定の `cfg` に依存 | プラットフォーム非依存機能は `cfg(not(target_os = "wasi"))` 等へ整理 |
| `src/platform/dirs.rs` | `Os` 列挙型が `Mac`・`Linux`・`Other` のみで、`HOME` と `XDG_*` を参照 | `Os::Windows` を追加し、`LOCALAPPDATA` から状態・キャッシュディレクトリを解決 |
| `src/catalog/search_index.rs` | `std::os::unix::fs::MetadataExt` の `dev`/`ino`/`mtime`/`mtime_nsec` に直接依存 | `#[cfg(unix)]` に限定し、`#[cfg(windows)]` 用の `Fingerprint` 生成を実装 |
| `src/system.rs` | `platform_paths()` が `macos` と `linux` のみ実装され、他 OS は `system_fonts_unavailable` | `%WINDIR%\Fonts` および `%LOCALAPPDATA%\Microsoft\Windows\Fonts` の走査を追加 |
| `src/tempfile.rs`・`src/compose_ttf.rs`・`src/glyphs.rs`・`src/glyphs/edit.rs` | `create_file` の `mode(0o600)` は `#[cfg(unix)]` 分離済みだが、ディレクトリ公開等で `rustix::fs::renameat_with` を使用 | 非 Unix 環境向けの排他ディレクトリ公開・リネーム処理へ抽象化 |
| `.github/workflows/release.yml` | 対象が Linux 2 種・macOS・WASI の 4 ターゲットのみ | `windows-latest`（`x86_64-pc-windows-msvc`）を追加し、480 秒予算内で配布 |
| `.github/workflows/adr.yml` | `ubuntu-latest` 単一ジョブで 300 秒予算（`docs/budgets.md`）を運用 | 300 秒予算を維持しつつ Windows のビルド・テストを検証する構成を策定 |

## 実装すること

### 1. プラットフォーム抽象化と `cfg` 整理

`Cargo.toml`、`src/lib.rs`、`src/bin/ktav.rs`、`src/library.rs`、`src/catalog.rs` などに散在する `cfg(any(target_vendor = "apple", target_os = "linux"))` を、機能の要件に応じて整理する。具体的には、POSIX 固有のシステムコール（`rustix`）に依存しない処理は `cfg(not(target_os = "wasi"))`（または全プラットフォーム共通）へ移し、OS 固有 API が必要な箇所のみ `#[cfg(unix)]`・`#[cfg(windows)]`・`#[cfg(target_os = "macos")]` で分岐する。

また、`src/compose_ttf.rs`・`src/glyphs.rs`・`src/glyphs/edit.rs` が利用するディレクトリの上書き禁止公開（`renameat_with(..., RenameFlags::NOREPLACE)`）および `src/permissions.rs` の `rustix` 呼び出しは、共通のファイルシステム抽象化モジュールへ切り出す。Windows 環境では標準ライブラリ（`std::fs`）を用いた存在確認とリネーム・原子的置換によって同等の振る舞い（既存出力先の保護と `destination_exists` エラー返却）を実現する。

### 2. Windows 状態・キャッシュディレクトリ（`src/platform/dirs.rs`）

`src/platform/dirs.rs` の `Os` 列挙型に `Os::Windows` を追加し、`CURRENT` を `cfg!(target_os = "windows")` に対応させる。`data_local_dir_for` および `cache_dir_for` において、`Os::Windows` 時は `LOCALAPPDATA` 環境変数を優先参照し、空でないパスが取得できた場合にそのパスを返す。

これにより、`Library::default_state_dir()` は Windows 上で `%LOCALAPPDATA%\ktav` を状態ディレクトリとして解決する。`default_system_font_index()` も同様に `%LOCALAPPDATA%\ktav\system-fonts.json`（またはキャッシュ用途のサブディレクトリ）として解決される。

### 3. `Fingerprint` の Windows 対応（`src/catalog/search_index.rs`）

`src/catalog/search_index.rs` の `std::os::unix::fs::MetadataExt` 依存を `#[cfg(unix)]` に限定する。そのうえで、`#[cfg(windows)]` における `From<Metadata> for Fingerprint` を実装し、`size`（`metadata.len()`）と `modified`（`Metadata::modified()` から `UNIX_EPOCH` 基準の秒・ナノ秒へ変換、または `std::os::windows::fs::MetadataExt::last_write_time()` の変換）を設定する。

`device` および `inode` フィールドには、Windows の標準 `MetadataExt` で安定して取得可能な範囲の識別子を用いるか、取得手段を用いない場合は `0` 埋めとする。`FINGERPRINT_BYTES`（40 バイト）のバイナリレイアウトおよび既存の Unix バイナリ互換性は維持し、テスト内の `PermissionsExt` 依存にも `#[cfg(unix)]` を付与する。

### 4. Windows システムフォント走査と一時ファイル（`src/system.rs`・`src/tempfile.rs`）

`src/system.rs` に `#[cfg(target_os = "windows")]` の `platform_paths()` を追加する。走査対象はシステム全体フォントディレクトリ（`%WINDIR%\Fonts`、未設定時は `C:\Windows\Fonts`）およびユーザーローカルフォントディレクトリ（`%LOCALAPPDATA%\Microsoft\Windows\Fonts`）とし、配下のフォントファイル（`.ttf`、`.otf`、`.ttc`、`.otc` 等）を再帰的または直下から列挙する。

あわせて、`src/system.rs` の重複排除処理（`metadata.dev(), metadata.ino()`）および `src/tempfile.rs` の Unix パーミッション設定（`OpenOptionsExt::mode(0o600)`）と Unix 固有テストが `#[cfg(unix)]` に閉じていることを保証する。`src/tempfile.rs` の `rename_noclobber` は、Windows では既に `#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]` 側の `link_and_remove`（`fs::hard_link` + `fs::remove_file`）で動作する。

### 5. CI（`release.yml`・`adr.yml`）への Windows 追加と予算両立

[`.github/workflows/release.yml`](../../.github/workflows/release.yml) の `build` マトリクスに `os: windows-latest` / `target: x86_64-pc-windows-msvc` を追加する。Windows ジョブでは `sccache` と `actions/cache` を適用したうえで `ktav.exe` をビルドし、`ktav.exe --version` および `ktav.exe --help` のスモークテストを実行する。パッケージ化は Windows 標準の `.zip`（または統一された `.tar.gz`）と `.sha256` チェックサムを生成し、`publish` ジョブの `RELEASE_TARGETS` と `report-release-check` の対象に加える。

配布 CI の合計計測時間は [docs/budgets.md](../budgets.md) の 480 秒以下（[ADR 0056](0056-raise-the-release-ci-budget.md)・[ADR 0069](0069-split-release-ci-and-speed-up-builds.md)）を維持する。また、通常 CI（[`.github/workflows/adr.yml`](../../.github/workflows/adr.yml)）では 300 秒予算（[ADR 0013](0013-separate-adr-and-rust-ci.md)）との両立を図るため、Linux の `rust` ジョブと並列に `windows-latest` で `cargo +stable test --workspace --locked --all-targets` を実行し、`bin/check-ci-budget` の計測対象時間を超過しないよう `sccache` および依存キャッシュを共有・適用する方針とする（並列実行によりクリティカルパスが 300 秒を超える場合は、`main` push 時や特定パス変更時の実行分離、あるいはテスト単位の最適化を検討する）。

## 実装しないこと

- `aarch64-pc-windows-msvc`（Windows ARM64）や `x86_64-pc-windows-gnu` のサポートおよび配布バイナリ生成。
- Windows DirectWrite API や Windows Registry（`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`）の直接参照によるフォント列挙。
- `search-index.v2` フォーマットのバージョン変更。

## 型とデータ構造

`src/platform/dirs.rs` の `Os` 列挙型および `data_local_dir_for` のシグネチャを次のように拡張する。

```rust
// src/platform/dirs.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Mac,
    Linux,
    Windows,
    Other,
}

pub(crate) fn data_local_dir_for(
    os: Os,
    home: Option<&OsStr>,
    xdg_data_home: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> Option<PathBuf>
```

## 不変条件

- I1: `Os::Windows` において、`LOCALAPPDATA` が空でないパスとして与えられた場合、`data_local_dir_for` および `cache_dir_for` はそのパスを返し、`LOCALAPPDATA` が未設定または空の場合は `None` を返す。
- I2: `#[cfg(windows)]` の `Fingerprint` は、ファイルのサイズまたは最終更新時刻（`modified`）が変化したときに非等価と判定され、サイズと最終更新時刻が同一のファイルに対しては等価と判定される。
- I3: Windows 上の `system::platform_paths()` は、存在する `%WINDIR%\Fonts` および `%LOCALAPPDATA%\Microsoft\Windows\Fonts` 配下のフォントファイルのみを返し、ディレクトリが存在しない場合でもパニックやエラーにせずスキップする。
- I4: Windows ターゲット（`x86_64-pc-windows-msvc`）において、`ktav.exe` のビルド、全単体・結合テスト、および `release.yml` のスモークテスト（`--version` と `--help`）とチェックサム検証が成功し、CI 予算（通常 CI 300 秒以下、配布 CI 480 秒以下）を満たす。

境界の入力は次のとおりである。

| 入力 | 期待 | 不変条件 |
| --- | --- | --- |
| `Os::Windows` かつ `LOCALAPPDATA = "C:\\Users\\u\\AppData\\Local"` | `Some("C:\\Users\\u\\AppData\\Local")` を返す | I1 |
| `Os::Windows` かつ `LOCALAPPDATA` が `None` または `""` | `None` を返す | I1 |
| Windows 上でファイルサイズまたは `modified` を変更した前後 | `Fingerprint` が非等価となる | I2 |
| `%WINDIR%\Fonts` が存在し `%LOCALAPPDATA%\Microsoft\Windows\Fonts` が不在 | 存在する側のみ走査してパス一覧を返す | I3 |
| 配布 CI の `x86_64-pc-windows-msvc` ビルドと `--version` 検証 | `ktav.exe` とチェックサムが生成され、480 秒予算内で完了する | I4 |

## 受けいれ条件

- A1（成否の条件）: `windows-latest` 上で `cargo +stable test --workspace --locked --all-targets` および `cargo +stable clippy --workspace --locked --all-targets -- -D warnings` がすべて通過する。
- A2（成否の条件）: [`.github/workflows/release.yml`](../../.github/workflows/release.yml) の `workflow_dispatch` またはタグ実行で `x86_64-pc-windows-msvc` の `ktav.exe` ビルド、スモークテスト、アーカイブおよび `.sha256` 検証が成功する。
- A3（数の条件）: [予算一覧](../budgets.md) の `GitHub Actions CI <= 300` 秒および `GitHub Actions Release CI <= 480` 秒が、Windows ジョブ追加後も `bin/budget-check` で合格する。

## テスト設計

`adr0076_i1_windows_uses_local_app_data_and_rejects_empty` は、`src/platform/dirs.rs` の単体テストとして `Os::Windows` に対する `LOCALAPPDATA` の有効値・空文字・`None` の各境界値を検証する。`adr0076_i2_windows_fingerprint_tracks_size_and_mtime` は、`src/catalog/search_index.rs` のテストとして `Fingerprint` がファイルサイズと最終更新時刻の変化を検知し、不変時に一致することを確かめる。

`adr0076_i3_windows_system_font_roots_collect_and_skip_missing` は、`src/system.rs` において一時ディレクトリを `%WINDIR%\Fonts` および `%LOCALAPPDATA%\Microsoft\Windows\Fonts` に見立てたパス収集ヘルパを呼び出し、存在するディレクトリからの列挙と不在ディレクトリの安全なスキップを検証する。`adr0076_i4_windows_ci_build_and_release_smoke` は、`adr.yml` の `windows-latest` テスト実行と `release.yml` の `x86_64-pc-windows-msvc` ビルド・スモーク検査の通過をもって確認する。

## トレードオフ

Windows のシステムフォント走査において Win32 / DirectWrite API やレジストリではなく既定ディレクトリ（`%WINDIR%\Fonts` とユーザーローカルディレクトリ）のファイル走査を採用することで、外部 FFI クレート（`windows-sys` 等）への依存追加とビルド時間増加を回避できる。一方で、標準ディレクトリ外のカスタムパスにショートカット登録されたフォントは列挙対象外となるが、将来の ADR で必要時にレジストリ参照を追加できる余地を残している。

## 参考文献

- `Cargo.toml`、`src/platform/dirs.rs`、`src/catalog/search_index.rs`、`src/system.rs`、`src/tempfile.rs`
- [`.github/workflows/adr.yml`](../../.github/workflows/adr.yml)、[`.github/workflows/release.yml`](../../.github/workflows/release.yml)、[docs/budgets.md](../budgets.md)
- [ADR 0056: 配布 CI の予算を引き上げる](0056-raise-the-release-ci-budget.md)
- [ADR 0069: 配布 CI の責務分離とビルド・テストの高速化](0069-split-release-ci-and-speed-up-builds.md)
