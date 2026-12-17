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
  printf '60\n' > "$scratch/x86_64-unknown-linux-gnu.elapsed"
  printf '60\n' > "$scratch/aarch64-unknown-linux-gnu.elapsed"
  printf '60\n' > "$scratch/aarch64-apple-darwin.elapsed"
  printf '60\n' > "$scratch/x86_64-pc-windows-msvc.elapsed"
  printf '%s\n' "$1" > "$scratch/wasm32-wasip1.elapsed"
}

budget() {
  sh bin/check-release-ci-budget "$1" "$scratch"
}

adr0056_i1_accepts_479_and_480_seconds() {
  for elapsed in 479 480; do
    # Add the version job (5 s), four targets (60 s each), and the final job (10 s).
    write_timings "$((elapsed - 255))"
    : > "$GITHUB_OUTPUT"
    budget 5
    grep -Fxq 'report_ready=true' "$GITHUB_OUTPUT"
    grep -Fxq "elapsed_seconds=$elapsed" "$GITHUB_OUTPUT"
  done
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

adr0056_i1_adr0029_i2_rejects_481_seconds() {
  write_timings 226
  expect_failure 5
  grep -F 'GitHub Actions Release CI: 481 <= ' "$scratch/stderr"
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

adr0056_i2_normal_ci_accepts_300_and_rejects_301_seconds() {
  : > "$GITHUB_OUTPUT"
  KTAV_CI_PREVIOUS_SECONDS=290 sh bin/check-ci-budget 'GitHub Actions CI'
  grep -Fxq 'report_ready=true' "$GITHUB_OUTPUT"
  grep -Fxq 'elapsed_seconds=300' "$GITHUB_OUTPUT"

  : > "$GITHUB_OUTPUT"
  if KTAV_CI_PREVIOUS_SECONDS=291 sh bin/check-ci-budget 'GitHub Actions CI'; then
    printf '%s\n' 'Expected the normal CI budget check to fail' >&2
    exit 1
  fi
  test "$(cat "$GITHUB_OUTPUT")" = 'report_ready=true'
  test -s "$scratch/ktav-budget-report"
}

adr0056_i1_accepts_479_and_480_seconds
adr0056_i1_adr0029_i2_rejects_481_seconds
adr0029_i1_i2_rejects_missing_or_invalid_measurements
adr0056_i2_normal_ci_accepts_300_and_rejects_301_seconds
