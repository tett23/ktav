#!/bin/sh
# Tests for ADR 0092: bin/third-party-licenses with a stub cargo and rustc,
# and the jobs that ship its output. Requires git, jq and yq (mikefarah).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/stub" "$scratch/project/bin"
cp "$root/bin/third-party-licenses" "$scratch/project/bin/"

fail() {
  echo "$1" >&2
  exit 1
}

cat > "$scratch/stub/cargo" <<'SH'
#!/bin/sh
set -eu
case "$1" in
  tree)
    case " $* " in *' -e normal,no-proc-macro '*) ;; *) exit 9 ;; esac
    while [ "$1" != --target ]; do shift; done
    echo 'ktav-fonts v1.0.0 (/ktav)'
    cat "$STUB/tree-all"
    if [ -f "$STUB/tree-$2" ]; then cat "$STUB/tree-$2"; fi
    ;;
  metadata) cat "$STUB/metadata" ;;
  *) exit 9 ;;
esac
SH
cat > "$scratch/stub/rustc" <<'SH'
#!/bin/sh
set -eu
case "$*" in
  '--print sysroot') echo "$STUB/sysroot" ;;
  --version) echo 'rustc 1.2.3 (abc 2026-01-01)' ;;
  *) exit 9 ;;
esac
SH
chmod +x "$scratch/stub/cargo" "$scratch/stub/rustc"

crates=$scratch/crates
document() { mkdir -p "$(dirname "$1")"; echo "$2" > "$1"; }
for crate in both-1.0.0 both-2.0.0 windows-only-0.1.0 deep-0.1.0 bare-0.1.0 macro-0.1.0; do
  document "$crates/$crate/Cargo.toml" "$crate"
done
document "$crates/both-1.0.0/LICENSE" 'both 1'
document "$crates/both-2.0.0/license-mit" 'both 2'
document "$crates/windows-only-0.1.0/COPYING" 'windows'
document "$crates/deep-0.1.0/src/data/NOTICE.txt" 'deep'
document "$crates/deep-0.1.0/src/license.rs" 'source'
document "$crates/bare-0.1.0/README.md" 'bare'
document "$crates/bare-0.1.0/src/license.rs" 'source'
document "$scratch/repo/crates/inner/Cargo.toml" 'inner'
document "$scratch/repo/LICENSE" 'repo'
document "$scratch/repo/THIRD_PARTY_NOTICES.md" 'repo notices'
document "$scratch/repo/other/LICENSE" 'another part of the repository'
git -C "$scratch/repo" init -q
document "$scratch/empty/crates/orphan/Cargo.toml" 'orphan'
git -C "$scratch/empty" init -q
document "$scratch/project/licenses/ported/LICENSE" 'ported'
printf 'repository\thttps://example.com/ported\ncommit\tabc123\nlicense\tMIT\n' \
  > "$scratch/project/licenses/ported/SOURCE"

jq -n --arg crates "$crates" --arg scratch "$scratch" '
  def crate($name; $version):
    {name: $name, version: $version, license: "MIT",
     source: "registry+https://github.com/rust-lang/crates.io-index",
     manifest_path: "\($crates)/\($name)-\($version)/Cargo.toml"};
  def inside($name; $repository):
    {name: $name, version: "0.3.0", license: null,
     source: "git+https://example.com/\($repository).git?rev=1#1",
     manifest_path: "\($scratch)/\($repository)/crates/\($name)/Cargo.toml"};
  {packages: [crate("both"; "1.0.0"), crate("both"; "2.0.0"),
    crate("windows-only"; "0.1.0"), crate("deep"; "0.1.0"),
    crate("bare"; "0.1.0"), crate("macro"; "0.1.0"),
    inside("inner"; "repo"), inside("orphan"; "empty")]}' > "$scratch/metadata"

# setup CASE: a stub directory with crates that all have documents.
setup() {
  STUB=$scratch/$1
  out=$STUB/out
  export STUB
  mkdir -p "$STUB/sysroot/share/doc/rust"
  echo std > "$STUB/sysroot/share/doc/rust/COPYRIGHT-library.html"
  cp "$scratch/metadata" "$STUB/metadata"
  printf 'both v1.0.0\nboth v2.0.0\nboth v1.0.0 (*)\ndeep v0.1.0\ninner v0.3.0 (https://example.com/repo.git?rev=1#1)\n' > "$STUB/tree-all"
  echo 'windows-only v0.1.0' > "$STUB/tree-x86_64-pc-windows-msvc"
}
collect() {
  PATH="$scratch/stub:$PATH" "$scratch/project/bin/third-party-licenses" "$out" > "$STUB/log" 2>&1
}
# rejects MESSAGE: exits with 1 and the message.
rejects() {
  status=0
  collect || status=$?
  [ "$status" -eq 1 ] || fail "$STUB: exit code $status"
  grep -qF "$1" "$STUB/log" || fail "$STUB: no message '$1': $(cat "$STUB/log")"
}

echo 'ADR 0092 I1: one line for each linked crate of any target'
setup linked
collect || fail "$(cat "$STUB/log")"
cut -f 1,2 "$out/MANIFEST.tsv" > "$STUB/names"
printf 'both\t1.0.0\nboth\t2.0.0\ndeep\t0.1.0\ninner\t0.3.0\nported\tabc123\nrust\t1.2.3\nwindows-only\t0.1.0\n' |
  cmp - "$STUB/names"
awk -F '\t' 'NF != 4 || $3 == "" || $4 == "" { exit 1 }' "$out/MANIFEST.tsv"
[ ! -e "$out/macro-0.1.0" ] || fail 'a procedural macro has documents'

echo 'ADR 0092 I2: each line has a document at its path'
grep -qx 'both 1' "$out/both-1.0.0/LICENSE"
grep -qx 'both 2' "$out/both-2.0.0/license-mit"
grep -qx windows "$out/windows-only-0.1.0/COPYING"
grep -qx deep "$out/deep-0.1.0/src/data/NOTICE.txt"
[ ! -e "$out/deep-0.1.0/src/license.rs" ] || fail 'a source is copied as a document'
grep -qx repo "$out/repo/LICENSE"
grep -qx 'repo notices' "$out/repo/THIRD_PARTY_NOTICES.md"
[ ! -e "$out/repo/other" ] || fail 'a document below the root of a repository is copied'
grep -qx std "$out/rust/COPYRIGHT-library.html"
grep -qx ported "$out/ported/LICENSE"
[ -s "$out/ported/SOURCE" ]
[ -s "$out/README" ]

echo 'ADR 0092 I3: a component without a document stops with its name'
setup bare
echo 'bare v0.1.0' >> "$STUB/tree-all"
rejects 'bare 0.1.0'
setup orphan
echo 'orphan v0.3.0 (https://example.com/empty.git?rev=1#1)' >> "$STUB/tree-all"
rejects 'orphan 0.3.0'
setup no-library
rm "$STUB/sysroot/share/doc/rust/COPYRIGHT-library.html"
rejects COPYRIGHT-library.html
setup no-ported
mv "$scratch/project/licenses/ported/LICENSE" "$STUB/kept"
rejects licenses/ported
mv "$STUB/kept" "$scratch/project/licenses/ported/LICENSE"
setup no-commit
cp "$scratch/project/licenses/ported/SOURCE" "$STUB/kept"
printf 'license\tMIT\n' > "$scratch/project/licenses/ported/SOURCE"
rejects licenses/ported/SOURCE
mv "$STUB/kept" "$scratch/project/licenses/ported/SOURCE"

echo 'ADR 0092 I3: an existing output is left as it is'
setup existing
mkdir "$out"
echo mine > "$out/file"
rejects 'already exists'
[ "$(ls "$out")" = file ] && grep -qx mine "$out/file" || fail 'the output changed'

echo 'ADR 0092 I4: every archive gets the one collected directory'
release=$root/.github/workflows/release.yml
targets=$(yq -r '.jobs.publish.env.RELEASE_TARGETS' "$release" | tr ' ' '\n' | sort)
[ "$targets" = "$(yq -r '.jobs.build.strategy.matrix.include[].target' "$release" | sort)" ]
[ "$targets" = "$(sed -n "s/^targets='\(.*\)'$/\1/p" "$root/bin/third-party-licenses" | tr ' ' '\n' | sort)" ]
yq -r '.jobs.version.steps[].run // ""' "$release" | grep -q 'bin/third-party-licenses '
yq -r '.jobs.build.steps[].run // ""' "$release" | grep -q 'tar .* THIRD_PARTY_LICENSES$'
yq -r '.jobs.publish.steps[] | select(.name == "Verify release assets") | .run' "$release" > "$scratch/verify"
verify() ( # directory of a case: runs the step on its archives
  cd "$1"
  RUNNER_TEMP=$1 RELEASE_TAG=v1 RELEASE_TARGETS='a b' bash -eo pipefail "$scratch/verify"
)
archive() { # case target manifest
  mkdir -p "$1/stage-$2"
  echo ktav > "$1/stage-$2/ktav"
  if [ -n "$3" ]; then document "$1/stage-$2/THIRD_PARTY_LICENSES/MANIFEST.tsv" "$3"; fi
  tar -czf "$1/ktav-v1-$2.tar.gz" -C "$1/stage-$2" .
  (cd "$1" && printf '%s  %s\n' "$(sha256sum "ktav-v1-$2.tar.gz" | cut -d ' ' -f 1)" "ktav-v1-$2.tar.gz" > "ktav-v1-$2.tar.gz.sha256")
}
archive "$scratch/same" a one
archive "$scratch/same" b one
verify "$scratch/same" > /dev/null || fail 'archives with the same licenses are refused'
archive "$scratch/missing" a one
archive "$scratch/missing" b ''
if verify "$scratch/missing" > /dev/null 2>&1; then fail 'an archive without licenses is accepted'; fi
archive "$scratch/differs" a one
archive "$scratch/differs" b two
if verify "$scratch/differs" > /dev/null 2>&1; then fail 'archives with different licenses are accepted'; fi
