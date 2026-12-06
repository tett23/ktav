#!/bin/sh
set -eu

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

cat > "$scratch/date" <<'DATE'
#!/bin/sh
[ "$1" = +%s ]
printf '1000\n'
DATE
chmod +x "$scratch/date"

PATH="$scratch:$PATH"
KTAV_CI_STARTED_AT=990
RUNNER_TEMP="$scratch"
GITHUB_OUTPUT="$scratch/output"
export PATH KTAV_CI_STARTED_AT RUNNER_TEMP GITHUB_OUTPUT

write_timings() {
  printf '75\n' > "$scratch/x86_64-unknown-linux-gnu.elapsed"
  printf '75\n' > "$scratch/aarch64-unknown-linux-gnu.elapsed"
  printf '75\n' > "$scratch/aarch64-apple-darwin.elapsed"
  printf '%s\n' "$1" > "$scratch/wasm32-wasip1.elapsed"
}

budget() {
  sh bin/check-release-ci-budget "$1" "$scratch"
}

adr0029_i1_accepts_300_seconds() {
  write_timings 60
  : > "$GITHUB_OUTPUT"
  budget 5
  grep -Fxq 'report_ready=true' "$GITHUB_OUTPUT"
  grep -Fxq 'elapsed_seconds=300' "$GITHUB_OUTPUT"
}

expect_failure() {
  rm -f "$scratch/ktav-budget-report"
  : > "$GITHUB_OUTPUT"
  if budget "$1" > "$scratch/stdout" 2> "$scratch/stderr"; then
    printf '%s\n' 'Expected the release budget check to fail' >&2
    exit 1
  fi
}

expect_invalid_measurement() {
  expect_failure "$1"
  test ! -s "$GITHUB_OUTPUT"
  test ! -e "$scratch/ktav-budget-report"
}

adr0029_i1_i2_rejects_301_seconds() {
  write_timings 61
  expect_failure 5
  test "$(cat "$GITHUB_OUTPUT")" = 'report_ready=true'
  test -s "$scratch/ktav-budget-report"
}

adr0029_i1_i2_rejects_missing_or_invalid_measurements() {
  write_timings 60
  expect_invalid_measurement ''
  expect_invalid_measurement 0005
  mv "$scratch/wasm32-wasip1.elapsed" "$scratch/extra.elapsed"
  expect_invalid_measurement 5
  write_timings -1
  expect_invalid_measurement 5
  write_timings 10000000000000000000
  expect_invalid_measurement 5
  write_timings '60
0'
  expect_invalid_measurement 5
}

adr0029_i1_accepts_300_seconds
adr0029_i1_i2_rejects_301_seconds
adr0029_i1_i2_rejects_missing_or_invalid_measurements
