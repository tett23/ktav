#!/bin/sh
set -eu

repo_root=$(pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

mkdir -p "$scratch/fixture/docs" "$scratch/fixture/.dotfiles/bin" "$scratch/fixture/bin"
cp .dotfiles/bin/budget-check "$scratch/fixture/.dotfiles/bin/"
cp bin/check-ci-budget bin/ci-elapsed-seconds "$scratch/fixture/bin/"
if [ -f bin/test-skip-count ]; then
  cp bin/test-skip-count "$scratch/fixture/bin/"
fi
git -C "$scratch/fixture" init -q

cat > "$scratch/gh" <<'SH'
#!/bin/sh
set -eu
case "$1 $2" in
  'issue list')
    jq -s '{number:1,title:.[0],body:.[1]} | [.]' \
      "$GH_STUB_DIR/title.json" "$GH_STUB_DIR/body.json"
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

RUNNER_TEMP="$scratch"
GITHUB_OUTPUT="$scratch/outputs"
GITHUB_SHA=0123456789012345678901234567890123456789
GITHUB_SERVER_URL=https://github.com
GITHUB_REPOSITORY=example/ktav
GITHUB_RUN_ID=456
GH_STUB_DIR="$scratch/issues"
export RUNNER_TEMP GITHUB_OUTPUT GITHUB_SHA GITHUB_SERVER_URL GITHUB_REPOSITORY GITHUB_RUN_ID GH_STUB_DIR

write_budgets() {
  {
    printf '%s\n' '| 名前 | 指標と単位 | 比較 | 値 | 計測のコマンド | ADR |'
    printf '%s\n' '| --- | --- | --- | --- | --- | --- |'
    printf '%s\n' '| GitHub Actions CI | 通常 CI の対象ジョブの計測時間の合計（秒） | <= | 300 | `bin/ci-elapsed-seconds` | ADR 0013 |'
    printf '%s\n' '| Test Skips | テストの skip 件数（件） | <= | 0 | `bin/test-skip-count` | ADR 0081 A1 |'
  } > "$scratch/fixture/docs/budgets.md"
}

reset_issues() {
  mkdir -p "$GH_STUB_DIR"
  : > "$GH_STUB_DIR/title.json"
  : > "$GH_STUB_DIR/body.json"
  : > "$GH_STUB_DIR/comments.json"
  : > "$GH_STUB_DIR/writes"
}

expect_writes() {
  test "$(wc -l < "$GH_STUB_DIR/writes" | tr -d ' ')" = "$1"
}

adr0081_i1_sums_ignored_counts_from_test_output() {
  cat > "$scratch/zero.log" <<'LOG'
running 3 tests
test a ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
LOG
  out=$(KTAV_TEST_OUTPUT_FILE="$scratch/zero.log" sh "$repo_root/bin/test-skip-count")
  last_line=$(printf '%s\n' "$out" | tail -n 1)
  test "$last_line" = 0

  cat > "$scratch/multi.log" <<'LOG'
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 1 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  out=$(KTAV_TEST_OUTPUT_FILE="$scratch/multi.log" sh "$repo_root/bin/test-skip-count")
  last_line=$(printf '%s\n' "$out" | tail -n 1)
  test "$last_line" = 2
}

adr0081_i2_rejects_missing_empty_malformed_or_unconfigured_inputs() {
  : > "$scratch/empty.log"
  if KTAV_TEST_OUTPUT_FILE="$scratch/empty.log" sh "$repo_root/bin/test-skip-count" 2>/dev/null; then
    printf '%s\n' 'Expected empty test output to fail' >&2
    return 1
  fi

  if KTAV_TEST_OUTPUT_FILE="$scratch/nonexistent.log" sh "$repo_root/bin/test-skip-count" 2>/dev/null; then
    printf '%s\n' 'Expected missing test output file to fail' >&2
    return 1
  fi

  printf '%s\n' 'test result: ok. 1 passed; 0 failed; 0 measured' > "$scratch/malformed.log"
  if KTAV_TEST_OUTPUT_FILE="$scratch/malformed.log" sh "$repo_root/bin/test-skip-count" 2>/dev/null; then
    printf '%s\n' 'Expected malformed test result line to fail' >&2
    return 1
  fi

  mkdir -p "$scratch/empty-bin"
  if (
    unset KTAV_TEST_OUTPUT_FILE
    GITHUB_ACTIONS=true PATH="$scratch/empty-bin:/bin:/usr/bin" \
      sh "$repo_root/bin/test-skip-count" 2>/dev/null
  ); then
    printf '%s\n' 'Expected GITHUB_ACTIONS=true without KTAV_TEST_OUTPUT_FILE to fail' >&2
    return 1
  fi

  # Also ensure GITHUB_ACTIONS=true does not invoke cargo even if cargo exists in PATH.
  cat > "$scratch/empty-bin/cargo" <<'SH'
#!/bin/sh
exit 0
SH
  chmod +x "$scratch/empty-bin/cargo"
  if (
    unset KTAV_TEST_OUTPUT_FILE
    GITHUB_ACTIONS=true PATH="$scratch/empty-bin:/bin:/usr/bin" \
      sh "$repo_root/bin/test-skip-count" 2>/dev/null
  ); then
    printf '%s\n' 'Expected GITHUB_ACTIONS=true to skip cargo and fail' >&2
    return 1
  fi

  rm -f "$scratch/empty-bin/cargo"
  if (
    unset KTAV_TEST_OUTPUT_FILE GITHUB_ACTIONS
    PATH="$scratch/empty-bin:/bin:/usr/bin" \
      sh "$repo_root/bin/test-skip-count" 2>/dev/null
  ); then
    printf '%s\n' 'Expected missing cargo without KTAV_TEST_OUTPUT_FILE to fail' >&2
    return 1
  fi
}

adr0081_i3_check_ci_budget_isolates_test_skips_and_ignores_other_errors() {
  write_budgets
  cat > "$scratch/ok.log" <<'LOG'
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  : > "$GITHUB_OUTPUT"
  (
    cd "$scratch/fixture"
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/ok.log" \
      sh bin/check-ci-budget 'Test Skips' 2> "$scratch/check-ok.log"
  )
  grep -Fq 'Test Skips: 0 <= 0' "$scratch/check-ok.log"
  grep -Fq 'Test Skips' "$scratch/ktav-budget-report"
  if grep -Fq 'GitHub Actions CI' "$scratch/ktav-budget-report"; then
    printf '%s\n' 'Expected report to exclude other budgets' >&2
    return 1
  fi

  cat > "$scratch/skip1.log" <<'LOG'
test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  : > "$GITHUB_OUTPUT"
  if (
    cd "$scratch/fixture"
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/skip1.log" \
      sh bin/check-ci-budget 'Test Skips' 2> "$scratch/check-fail.log"
  ); then
    printf '%s\n' 'Expected Test Skips = 1 to fail check-ci-budget' >&2
    return 1
  fi
  grep -Fq 'Test Skips: 1 <= 0' "$scratch/check-fail.log"
  grep -Fq 'Test Skips' "$scratch/ktav-budget-report"
}

adr0081_a1_budget_check_reports_violation_and_recovery_for_test_skips() {
  write_budgets
  reset_issues
  cat > "$scratch/skip1.log" <<'LOG'
test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  if (
    cd "$scratch/fixture"
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/skip1.log" \
      sh bin/check-ci-budget 'Test Skips' 2>/dev/null
  ); then
    return 1
  fi

  (
    cd "$scratch/fixture"
    PATH="$scratch:$PATH" sh .dotfiles/bin/budget-check --report-from "$scratch/ktav-budget-report"
  )
  expect_writes 1
  test "$(jq -r . "$GH_STUB_DIR/title.json")" = '予算違反: Test Skips (docs/budgets.md)'
  jq -r . "$GH_STUB_DIR/body.json" | grep -Fq 'https://github.com/example/ktav/actions/runs/456'

  cat > "$scratch/ok.log" <<'LOG'
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
LOG
  (
    cd "$scratch/fixture"
    unset KTAV_CI_STARTED_AT
    KTAV_TEST_OUTPUT_FILE="$scratch/ok.log" \
      sh bin/check-ci-budget 'Test Skips' 2>/dev/null
  )
  (
    cd "$scratch/fixture"
    PATH="$scratch:$PATH" sh .dotfiles/bin/budget-check --report-from "$scratch/ktav-budget-report"
  )
  expect_writes 2
}

adr0081_i1_sums_ignored_counts_from_test_output
adr0081_i2_rejects_missing_empty_malformed_or_unconfigured_inputs
adr0081_i3_check_ci_budget_isolates_test_skips_and_ignores_other_errors
adr0081_a1_budget_check_reports_violation_and_recovery_for_test_skips
