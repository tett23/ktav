#!/bin/sh
set -eu

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/fixture/docs" "$scratch/fixture/.dotfiles/bin" "$scratch/fixture/bin"
cp .dotfiles/bin/budget-check "$scratch/fixture/.dotfiles/bin/"
cp bin/check-ci-budget bin/ci-elapsed-seconds bin/test-skip-count "$scratch/fixture/bin/"
git -C "$scratch/fixture" init -q
cd "$scratch/fixture"

cat > "$scratch/date" <<'SH'
#!/bin/sh
test "$1" = +%s
printf '1000\n'
SH
chmod +x "$scratch/date"
cat > "$scratch/gh" <<'SH'
#!/bin/sh
set -eu
case "$1 $2" in
  'issue list')
    if [ "${GH_STUB_ERROR:-}" = list ]; then exit 1; fi
    jq -s '{number:1,title:.[0],body:.[1]} | [.]'       "$GH_STUB_DIR/title.json" "$GH_STUB_DIR/body.json"
    ;;
  'label create') test "$3" = budget-violation ;;
  'issue create')
    test "$3" = --title
    test "$5" = --label
    test "$6" = budget-violation
    test "$7" = --body
    jq -n --arg s "$4" '$s' > "$GH_STUB_DIR/title.json"
    jq -n --arg s "$8" '$s' > "$GH_STUB_DIR/body.json"
    printf 'create\n' >> "$GH_STUB_DIR/writes"
    ;;
  'api --paginate') jq -s '[.]' "$GH_STUB_DIR/comments.json" ;;
  'issue comment')
    test "$3" = 1
    test "$4" = --body
    jq -cn --arg s "$5" '{body:$s}' >> "$GH_STUB_DIR/comments.json"
    printf 'comment\n' >> "$GH_STUB_DIR/writes"
    ;;
  *) exit 1 ;;
esac
SH
chmod +x "$scratch/gh"

PATH="$scratch:$PATH"
RUNNER_TEMP="$scratch"
GITHUB_OUTPUT="$scratch/outputs"
GITHUB_SHA=0123456789012345678901234567890123456789
GITHUB_SERVER_URL=https://github.com
GITHUB_REPOSITORY=example/ktav
GITHUB_RUN_ID=123
GH_STUB_DIR="$scratch/issues"
unset KTAV_CI_PREVIOUS_SECONDS
export PATH RUNNER_TEMP GITHUB_OUTPUT GITHUB_SHA GITHUB_SERVER_URL GITHUB_REPOSITORY GITHUB_RUN_ID GH_STUB_DIR

normal='GitHub Actions CI'
release='GitHub Actions Release CI'
skips='Test Skips'
normal_row='| GitHub Actions CI | seconds | <= | 300 | `bin/ci-elapsed-seconds` | ADR 0013 |'
release_row='| GitHub Actions Release CI | seconds | <= | 300 | `bin/ci-elapsed-seconds` | ADR 0029 |'
skips_row='| Test Skips | テストの skip 件数（件） | <= | 0 | `bin/test-skip-count` | ADR 0081 A1 |'

write_budgets() {
  {
    printf '%s\n' '| 名前 | 指標と単位 | 比較 | 値 | 計測のコマンド | ADR |'
    printf '%s\n' '| --- | --- | --- | --- | --- | --- |'
    printf '%s\n' "$@"
  } > docs/budgets.md
}

measure() {
  KTAV_CI_STARTED_AT=$((1000 - $1)) sh bin/check-ci-budget "$2" 2> "$scratch/measurement-log"
}

reject_measurement() {
  if measure "$1" "$2"; then
    printf '%s\n' 'Expected budget measurement to fail.' >&2
    return 1
  fi
}

report() {
  sh .dotfiles/bin/budget-check --report-from "$scratch/ktav-budget-report"
}

expect_writes() {
  test "$(wc -l < "$GH_STUB_DIR/writes" | tr -d ' ')" = "$1"
}

reset_issues() {
  mkdir -p "$GH_STUB_DIR"
  : > "$GH_STUB_DIR/title.json"
  : > "$GH_STUB_DIR/body.json"
  : > "$GH_STUB_DIR/comments.json"
  : > "$GH_STUB_DIR/writes"
}

adr0030_i1_i2_i4_a1_reports_only_the_selected_budget() {
  write_budgets "$normal_row" "$release_row"
  reset_issues
  measure 300 "$normal"
  report
  expect_writes 0

  reject_measurement 301 "$release"
  grep -Fq "$release: 301 <= 300" "$scratch/measurement-log"
  report
  expect_writes 1
  test "$(jq -r . "$GH_STUB_DIR/title.json")" = "予算違反: $release (docs/budgets.md)"
  jq -r . "$GH_STUB_DIR/body.json" | grep -Fq https://github.com/example/ktav/actions/runs/123

  report
  expect_writes 1
  reject_measurement 302 "$release"
  report
  expect_writes 2
  measure 300 "$release"
  report
  report
  expect_writes 3
  reject_measurement 301 "$release"
  report
  expect_writes 4

  reset_issues
  reject_measurement 301 "$normal"
  report
  expect_writes 1
  test "$(jq -r . "$GH_STUB_DIR/title.json")" = "予算違反: $normal (docs/budgets.md)"
}

adr0030_i2_rejects_missing_duplicate_and_invalid_measurements() {
  write_budgets "$normal_row"
  reject_measurement 301 "$release"
  test ! -e "$scratch/ktav-budget-report"
  write_budgets "$normal_row" "$release_row" "$release_row"
  reject_measurement 301 "$release"
  test ! -e "$scratch/ktav-budget-report"
  write_budgets "$normal_row" "$release_row"
  reject_measurement -1 "$release"
  test ! -e "$scratch/ktav-budget-report"
}

adr0030_a2_issue_api_failure_preserves_the_measurement_log() {
  write_budgets "$normal_row" "$release_row"
  reject_measurement 301 "$normal"
  if GH_STUB_ERROR=list report 2> "$scratch/report-error"; then return 1; fi
  grep -Fq 'gh issue list' "$scratch/report-error"
  grep -Fq "$normal: 301 <= 300" "$scratch/measurement-log"
}

adr0081_i3_a1_reports_test_skips_alongside_other_budgets() {
  write_budgets "$normal_row" "$release_row" "$skips_row"
  reset_issues

  cat > "$scratch/test-ok.log" <<'LOG'
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  (
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/test-ok.log" sh bin/check-ci-budget "$skips" 2> "$scratch/measurement-log"
  )
  grep -Fq "$skips: 0 <= 0" "$scratch/measurement-log"
  report
  expect_writes 0

  cat > "$scratch/test-skip.log" <<'LOG'
test result: ok. 1 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  if (
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/test-skip.log" sh bin/check-ci-budget "$skips" 2> "$scratch/measurement-log"
  ); then
    printf '%s\n' 'Expected Test Skips budget measurement to fail.' >&2
    return 1
  fi
  grep -Fq "$skips: 2 <= 0" "$scratch/measurement-log"
  report
  expect_writes 1
  test "$(jq -r . "$GH_STUB_DIR/title.json")" = "予算違反: $skips (docs/budgets.md)"
  jq -r . "$GH_STUB_DIR/body.json" | grep -Fq https://github.com/example/ktav/actions/runs/123

  (
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/test-ok.log" sh bin/check-ci-budget "$skips" 2> "$scratch/measurement-log"
  )
  report
  expect_writes 2
}

adr0030_i1_i2_i4_a1_reports_only_the_selected_budget
adr0030_i2_rejects_missing_duplicate_and_invalid_measurements
adr0030_a2_issue_api_failure_preserves_the_measurement_log
adr0081_i3_a1_reports_test_skips_alongside_other_budgets
