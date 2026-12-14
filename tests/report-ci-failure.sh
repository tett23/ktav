#!/bin/sh
# Tests for ADR 0068: bin/report-ci-failure and the reporting jobs in the
# release and scheduled fuzz workflows. Requires jq and yq (mikefarah).
set -eu

root=$(pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/bin"

cat > "$scratch/bin/gh" <<'SH'
#!/bin/sh
set -eu
printf '%s %s\n' "$1" "$2" >> "$GH_STUB_DIR/calls"
if [ "${GH_STUB_FAIL:-}" = "$1 $2" ]; then exit 1; fi
case "$1 $2" in
  'label create')
    test "$#" -eq 8
    test "$3" = ci-failure
    test "$4" = --color
    test "$5" = B60205
    test "$6" = --description
    test -n "$7"
    test "$8" = --force
    ;;
  'issue list')
    test "$#" -eq 10
    test "$3" = --state
    test "$4" = open
    test "$5" = --label
    test "$6" = ci-failure
    test "$7" = --search
    printf '%s' "$8" > "$GH_STUB_DIR/search"
    test "$9" = --json
    test "${10}" = number,title
    cat "$GH_STUB_DIR/list.json"
    ;;
  'issue create')
    test "$#" -eq 8
    test "$3" = --title
    printf '%s' "$4" > "$GH_STUB_DIR/title"
    test "$5" = --label
    test "$6" = ci-failure
    test "$7" = --body
    printf '%s' "$8" > "$GH_STUB_DIR/body"
    ;;
  'issue comment')
    test "$#" -eq 5
    printf '%s' "$3" > "$GH_STUB_DIR/number"
    test "$4" = --body
    printf '%s' "$5" > "$GH_STUB_DIR/body"
    ;;
  *) exit 1 ;;
esac
SH
chmod +x "$scratch/bin/gh"

PATH="$scratch/bin:$PATH"
GH_STUB_DIR="$scratch/gh"
GITHUB_SHA=0123456789012345678901234567890123456789
GITHUB_SERVER_URL=https://github.com
GITHUB_REPOSITORY=example/ktav
GITHUB_RUN_ID=123
run_url=https://github.com/example/ktav/actions/runs/123
unset GH_STUB_FAIL
export PATH GH_STUB_DIR GITHUB_SHA GITHUB_SERVER_URL GITHUB_REPOSITORY GITHUB_RUN_ID

release_title='配布 CI の確認の失敗: v1.2.3'
fuzz_title='定期の fuzz の失敗: roundtrip'
failures="$scratch/failures"

reset_gh() {
  rm -rf "$GH_STUB_DIR"
  mkdir -p "$GH_STUB_DIR"
  : > "$GH_STUB_DIR/calls"
  printf '[]\n' > "$GH_STUB_DIR/list.json"
}

report() {
  "$root/bin/report-ci-failure" "$@" > "$scratch/stdout" 2> "$scratch/stderr"
}

reject() {
  if report "$@"; then
    printf '%s\n' 'Expected bin/report-ci-failure to fail.' >&2
    return 1
  fi
}

expect_calls() {
  printf '%s' "$1" > "$scratch/expected-calls"
  if ! cmp -s "$scratch/expected-calls" "$GH_STUB_DIR/calls"; then
    printf 'Unexpected gh calls:\n%s\n' "$(cat "$GH_STUB_DIR/calls")" >&2
    return 1
  fi
}

expect_body() {
  for item in "$@" "$GITHUB_SHA" "$run_url"; do
    grep -Fq -- "$item" "$GH_STUB_DIR/body"
  done
}

created='label create
issue list
issue create
'
commented='label create
issue list
issue comment
'

adr0068_i1_empty_file() {
  reset_gh
  : > "$failures"
  report release v1.2.3 "$failures"
  expect_calls ''
}

adr0068_i1_blank_lines() {
  reset_gh
  printf '\n   \n\t\n \t \n' > "$failures"
  report fuzz roundtrip "$failures"
  expect_calls ''
}

adr0068_i2_one_item_without_issue() {
  reset_gh
  printf '%s\n' 'publish ジョブの結果: failure' > "$failures"
  report release v1.2.3 "$failures"
  expect_calls "$created"
  test "$(cat "$GH_STUB_DIR/title")" = "$release_title"
  test "$(cat "$GH_STUB_DIR/search")" = "$release_title in:title"
  expect_body 'publish ジョブの結果: failure'
}

adr0068_i2_three_items_without_issue() {
  reset_gh
  printf '%s\n' 'first check' '' 'second check' '   ' 'third check' > "$failures"
  report fuzz roundtrip "$failures"
  expect_calls "$created"
  test "$(cat "$GH_STUB_DIR/title")" = "$fuzz_title"
  expect_body 'first check' 'second check' 'third check'
}

adr0068_i2_prefix_match_only() {
  reset_gh
  jq -n --arg t "$release_title-rc" '[{number: 4, title: $t}]' > "$GH_STUB_DIR/list.json"
  printf '%s\n' 'missing release' > "$failures"
  report release v1.2.3 "$failures"
  expect_calls "$created"
  test "$(cat "$GH_STUB_DIR/title")" = "$release_title"
  expect_body 'missing release'
}

adr0068_i3_one_matching_issue() {
  reset_gh
  jq -n --arg t "$fuzz_title" '[{number: 5, title: $t}]' > "$GH_STUB_DIR/list.json"
  printf '%s\n' 'roundtrip の結果: failure' > "$failures"
  report fuzz roundtrip "$failures"
  expect_calls "$commented"
  test "$(cat "$GH_STUB_DIR/number")" = 5
  expect_body 'roundtrip の結果: failure'
}

adr0068_i3_two_matching_issues() {
  reset_gh
  jq -n --arg t "$release_title" '[
    {number: 7, title: $t},
    {number: 1, title: ($t + "-rc")},
    {number: 3, title: $t}
  ]' > "$GH_STUB_DIR/list.json"
  printf '%s\n' 'x86_64-unknown-linux-gnu の Rust ビルドキャッシュ: miss' > "$failures"
  report release v1.2.3 "$failures"
  expect_calls "$commented"
  test "$(cat "$GH_STUB_DIR/number")" = 3
  expect_body 'x86_64-unknown-linux-gnu の Rust ビルドキャッシュ: miss'
}

adr0068_i4_help() {
  reset_gh
  report --help
  expect_calls ''
  cat > "$scratch/expected-help" <<'EOF'
Usage: bin/report-ci-failure <release|fuzz> <name> <failures-file>

Open or update a ci-failure issue for a failed release check or scheduled fuzz run.
Each line of <failures-file> with a non-blank character is one failed check.
A file without such lines does nothing.
An open ci-failure issue with the same title gets a comment instead of a new issue.
Requires GITHUB_SHA, GITHUB_SERVER_URL, GITHUB_REPOSITORY and GITHUB_RUN_ID.
EOF
  cmp "$scratch/expected-help" "$scratch/stdout"
}

adr0068_i4_unknown_kind() {
  reset_gh
  printf '%s\n' 'item' > "$failures"
  reject nightly v1.2.3 "$failures"
  expect_calls ''
}

adr0068_i4_two_arguments() {
  reset_gh
  printf '%s\n' 'item' > "$failures"
  reject release "$failures"
  expect_calls ''
  reject
  expect_calls ''
  reject release v1.2.3 "$failures" extra
  expect_calls ''
  reject --help extra
  expect_calls ''
}

adr0068_i4_missing_file() {
  reset_gh
  reject release v1.2.3 "$scratch/missing"
  expect_calls ''
  reject release v1.2.3 "$scratch"
  expect_calls ''
}

adr0068_i4_empty_environment() {
  printf '%s\n' 'item' > "$failures"
  for variable in GITHUB_SHA GITHUB_SERVER_URL GITHUB_REPOSITORY GITHUB_RUN_ID; do
    reset_gh
    if env "$variable=" "$root/bin/report-ci-failure" release v1.2.3 "$failures" > /dev/null 2>&1; then
      printf 'Expected a failure without %s.\n' "$variable" >&2
      return 1
    fi
    expect_calls ''
  done
}

adr0068_i5_issue_list_fails() {
  reset_gh
  printf '%s\n' 'item' > "$failures"
  (GH_STUB_FAIL='issue list'; export GH_STUB_FAIL; reject release v1.2.3 "$failures")
  expect_calls 'label create
issue list
'
}

adr0068_i5_label_create_fails() {
  reset_gh
  printf '%s\n' 'item' > "$failures"
  (GH_STUB_FAIL='label create'; export GH_STUB_FAIL; reject fuzz roundtrip "$failures")
  expect_calls 'label create
'
}

release_workflow="$root/.github/workflows/release.yml"
fuzz_workflow="$root/.github/workflows/fuzz-scheduled.yml"

# Print a YAML expression of a workflow as compact JSON.
yaml() {
  yq -o=json -I=0 "$2" "$1"
}

expect_json() {
  actual=$(yaml "$1" "$2")
  if [ "$actual" != "$3" ]; then
    printf '%s in %s: expected %s, got %s\n' "$2" "$1" "$3" "$actual" >&2
    return 1
  fi
}

# Check that a reporting job only checks out ktav, downloads results and runs
# bin/report-ci-failure without cargo.
expect_reporting_job() {
  expect_json "$1" ".jobs[\"$2\"].permissions" '{"contents":"read","issues":"write"}'
  expect_json "$1" ".jobs[\"$2\"][\"timeout-minutes\"]" 5
  expect_json "$1" "[.jobs[\"$2\"].steps[].uses | select(.) | sub(\"@.*\", \"\")] | unique" \
    '["actions/checkout","actions/download-artifact"]'
  yaml "$1" ".jobs[\"$2\"].steps[].run | select(.)" > "$scratch/runs"
  grep -Fq bin/report-ci-failure "$scratch/runs"
  if grep -Fq cargo "$scratch/runs"; then
    printf '%s runs cargo.\n' "$2" >&2
    return 1
  fi
}

adr0068_i6_issue_writers() {
  expect_json "$release_workflow" '[.jobs | to_entries[] | select(.value.permissions.issues == "write") | .key] | sort' \
    '["report-budget","report-release-check"]'
  expect_json "$fuzz_workflow" '[.jobs | to_entries[] | select(.value.permissions.issues == "write") | .key] | sort' \
    '["report-fuzz-failure"]'
  expect_json "$release_workflow" '.permissions' '{"contents":"read"}'
  expect_json "$fuzz_workflow" '.permissions' '{"contents":"read"}'
  expect_json "$release_workflow" '.jobs["report-budget"].uses' '"./.github/workflows/budget-report.yml"'
  expect_reporting_job "$release_workflow" report-release-check
  expect_reporting_job "$fuzz_workflow" report-fuzz-failure
}

adr0068_i7_release_report() {
  expect_json "$release_workflow" '.jobs["report-release-check"].needs' '["version","build","publish"]'
  expect_json "$release_workflow" '.jobs["report-release-check"].if' \
    "\"\${{ !cancelled() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/') }}\""
  # The reporting job checks the same targets as the build matrix.
  expect_json "$release_workflow" '.jobs["report-release-check"].env.RELEASE_TARGETS | split(" ")' \
    "$(yaml "$release_workflow" '[.jobs.build.strategy.matrix.include[].target]')"
  expect_json "$release_workflow" '[.jobs.build.steps[] | select(.with.name == "release-check-${{ matrix.target }}") | .if]' \
    '["${{ !cancelled() }}"]'
  expect_json "$release_workflow" '[.jobs.build.steps[] | select(.id == "release_check") | .if]' \
    '["${{ !cancelled() }}"]'
  result=$(yaml "$release_workflow" '.jobs.build.steps[] | select(.with.name == "release-check-${{ matrix.target }}") | .with.path')
  package=$(yaml "$release_workflow" '.jobs.build.steps[] | select(.with.name == "ktav-${{ matrix.target }}") | .with.path')
  test "$package" = '"dist/"'
  case $result in
    '"dist/'*|'"dist"'|'"./dist'*)
      printf 'The release check result %s is inside the package path.\n' "$result" >&2
      return 1 ;;
  esac
}

adr0068_i7_fuzz_report() {
  expect_json "$fuzz_workflow" '.jobs["report-fuzz-failure"].needs' '"fuzz"'
  expect_json "$fuzz_workflow" '.jobs["report-fuzz-failure"].if' \
    "\"\${{ !cancelled() && (github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main')) }}\""
  expect_json "$fuzz_workflow" '.jobs["report-fuzz-failure"].env.FUZZ_TARGETS | split(" ")' \
    "$(yaml "$fuzz_workflow" '.jobs.fuzz.strategy.matrix.target')"
  expect_json "$fuzz_workflow" '[.jobs.fuzz.steps[] | select(.with.name == "fuzz-result-${{ matrix.target }}") | .if]' \
    '["${{ !cancelled() }}"]'
  expect_json "$fuzz_workflow" '[.jobs.fuzz.steps[] | select(.id == "fuzz_result") | .if]' \
    '["${{ !cancelled() }}"]'
}

failed=0
check() {
  set +e
  (set -e; "$1")
  status=$?
  set -e
  if [ "$status" -eq 0 ]; then
    printf 'ok - %s\n' "$2"
  else
    printf 'not ok - %s\n' "$2"
    failed=1
  fi
}

check adr0068_i1_empty_file 'ADR 0068 I1: an empty file calls no gh'
check adr0068_i1_blank_lines 'ADR 0068 I1: a file of blank lines calls no gh'
check adr0068_i2_one_item_without_issue 'ADR 0068 I2: one item without a matching issue creates an issue'
check adr0068_i2_three_items_without_issue 'ADR 0068 I2: three items go into one new issue'
check adr0068_i2_prefix_match_only 'ADR 0068 I2: a prefix match on the title creates an issue'
check adr0068_i3_one_matching_issue 'ADR 0068 I3: a matching issue gets a comment'
check adr0068_i3_two_matching_issues 'ADR 0068 I3: the lowest matching issue number gets the comment'
check adr0068_i4_help 'ADR 0068 I4: --help prints the help and calls no gh'
check adr0068_i4_unknown_kind 'ADR 0068 I4: an unknown kind fails without gh'
check adr0068_i4_two_arguments 'ADR 0068 I4: a wrong argument count fails without gh'
check adr0068_i4_missing_file 'ADR 0068 I4: an unreadable failures file fails without gh'
check adr0068_i4_empty_environment 'ADR 0068 I4: an empty GitHub variable fails without gh'
check adr0068_i5_issue_list_fails 'ADR 0068 I5: a failed issue list stops before writing'
check adr0068_i5_label_create_fails 'ADR 0068 I5: a failed label create stops the later gh calls'
check adr0068_i6_issue_writers 'ADR 0068 I6: only the reporting jobs can write issues'
check adr0068_i7_release_report 'ADR 0068 I7: the release report job and its results'
check adr0068_i7_fuzz_report 'ADR 0068 I7: the fuzz report job and its results'

exit "$failed"
