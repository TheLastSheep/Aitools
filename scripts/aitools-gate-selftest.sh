#!/usr/bin/env bash
# SPEC-009-R8 — verification of the gate harness itself (scripts/aitools-gate.sh primitives).
#
# Run directly:  bash scripts/aitools-gate-selftest.sh
# Or via the gate: bash scripts/aitools-gate.sh --selftest
#
# Every scenario is a *pair*: the same body executed under the real harness and under a
# faithful model of the pre-node-13 practice (a runner that treats `exit == 0` as the whole
# assertion). The strict run must produce the declared verdict and reason; the naive run must
# be wrong on the named cases. If the naive model agreed everywhere, these scenarios would be
# asserting nothing.
set -u

GATE_SCRIPT="${GATE_SCRIPT:-$(dirname "$0")/aitools-gate.sh}"
if [ ! -f "$GATE_SCRIPT" ]; then
  printf 'FATAL gate library not found: %s\n' "$GATE_SCRIPT" >&2
  exit 70
fi
# shellcheck source=./aitools-gate.sh
. "$GATE_SCRIPT" --lib

WORK="$(mktemp -d "${TMPDIR:-/tmp}/aitools-gate-selftest.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

STRICT_OK=0
STRICT_BAD=0
NAIVE_TOTAL=0
NAIVE_WRONG=0
NAIVE_EXPECTED=0
MISSING_ASSERTIONS=""

# --- scenarios -------------------------------------------------------------
# Each function body runs inside a fresh harness. It must leave exactly one RESULT line.
sc_happy() {
  gate_step happy "reports counts and a satisfied positive minimum"
  gate_run env printf 'tests %s\npass %s\nfail 0\n' 80 80
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_reading failed '^fail ([0-9]+)$'
  gate_expect tests ge 1
  gate_expect failed eq 0
  gate_close
}
sc_silent_zero_exit() {
  # models: `pnpm --filter @aitools/renderer-svelte test` — exit 0, 0 bytes (node 10/11 logs).
  gate_step silent "command exits 0 and prints nothing"
  gate_run true
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_failing_command() {
  gate_step failcmd "command exits non-zero"
  gate_run false
  gate_expect_exit0
  gate_reading any '.*'
  gate_expect any ge 0
  gate_close
}
sc_missing_package_script() {
  # models: `pnpm --filter @aitools/renderer-svelte test` on a package with no `test` script —
  # the command succeeds and prints a healthy-looking count, so only the pre-flight catches it.
  printf '{"name":"x","scripts":{"build":"echo build","check":"echo check"}}\n' > "$WORK/pkg.json"
  mkdir -p "$WORK/pkg" && cp "$WORK/pkg.json" "$WORK/pkg/package.json"
  gate_step pkgscript "runs a test script the package does not define"
  gate_require_package_script "$WORK/pkg" test
  gate_run sh -c 'printf "tests 80\nfail 0\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_reading failed '^fail ([0-9]+)$'
  gate_expect tests ge 1
  gate_expect failed eq 0
  gate_close
}
sc_present_package_script() {
  printf '{"name":"x","scripts":{"test":"node --test tests/*.test.ts"}}\n' > "$WORK/okpkg.json"
  mkdir -p "$WORK/okpkg" && cp "$WORK/okpkg.json" "$WORK/okpkg/package.json"
  gate_step pkgok "runs a test script the package does define"
  gate_require_package_script "$WORK/okpkg" test
  gate_run sh -c 'printf "tests 80\nfail 0\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_placeholder_binary() {
  # models: `npx --no-install tsc --noEmit` (node 12 log) — exit 0 while printing npm's
  # "This is not the tsc command you are looking for" stub.
  mkdir -p "$WORK/bin"
  cat > "$WORK/bin/tsc" <<'FAKE'
#!/bin/sh
echo "                This is not the tsc command you are looking for"
exit 0
FAKE
  chmod +x "$WORK/bin/tsc"
  gate_step phony "type-checks with a resolved binary that is an npm placeholder"
  PATH="$WORK/bin:$PATH" gate_require_real_binary tsc
  gate_run sh -c 'printf "ok\n"'
  gate_expect_exit0
  gate_reading ok '^ok$'
  gate_expect ok ge 0
  gate_close
}
sc_real_binary() {
  mkdir -p "$WORK/bin2"
  cat > "$WORK/bin2/tsc" <<'FAKE'
#!/bin/sh
echo "Version 5.9.3"
exit 0
FAKE
  chmod +x "$WORK/bin2/tsc"
  gate_step realbin "type-checks with a resolved binary that reports a version"
  PATH="$WORK/bin2:$PATH" gate_require_real_binary tsc
  gate_run sh -c 'printf "checked 12 files\n"'
  gate_expect_exit0
  gate_reading files 'checked ([0-9]+) files'
  gate_expect files ge 1
  gate_close
}
sc_missing_binary() {
  gate_step nobin "invokes a binary that is not installed"
  PATH="$WORK/empty" gate_require_real_binary definitely-not-here
  gate_run sh -c 'printf "tests 1\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_discovery_mismatch() {
  # models: the node 12 plugin-audit glob that matched 8 of 11 fixture directories and reported
  # a clean audit of the 8 it saw.
  mkdir -p "$WORK/plugins/a" "$WORK/plugins/b"
  : > "$WORK/plugins/a/aitools.manifest.json"
  : > "$WORK/plugins/b/aitools.manifest.json"
  gate_step disc "audits only the directories that match an over-narrow filter"
  gate_discover 3 "$WORK/plugins/a" "$WORK/plugins/b"
  gate_run sh -c 'printf "tests 5\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_empty_discovery() {
  # models: a fixture glob that matches nothing (renamed directory), where "0 failures" reads as
  # "all fixtures pass".
  gate_step nodisc "audits a fixture directory that globbed to nothing"
  gate_discover 11
  gate_run sh -c 'printf "tests 5\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_exact_discovery() {
  gate_step discok "discovers exactly the declared number of items"
  gate_discover 2 one two
  gate_run sh -c 'printf "ok 2\n"'
  gate_expect_exit0
  gate_reading ok '^ok ([0-9]+)$'
  gate_expect ok ge 1
  gate_close
}
sc_reading_below_minimum() {
  gate_step lowmin "reports fewer passing tests than the floor"
  gate_run sh -c 'printf "pass 5\nfail 0\n"'
  gate_expect_exit0
  gate_reading pass '^pass ([0-9]+)$'
  gate_expect pass ge 6
  gate_close
}
sc_zero_expected() {
  gate_step zerook "asserts a failure count that is legitimately zero"
  gate_run sh -c 'printf "fail 0\npass 80\n"'
  gate_expect_exit0
  gate_reading failed '^fail ([0-9]+)$'
  gate_expect failed eq 0
  gate_reading passed '^pass ([0-9]+)$'
  gate_expect passed ge 1
  gate_close
}
sc_no_positive_minimum() {
  # models: the node 12 renderer re-run that grepped `^# tests` while this reporter prints
  # `ℹ tests 80` — every count extracted as nothing, every "0 errors" assertion satisfied.
  gate_step nopos "every assertion accepts zero, so a run that did nothing passes"
  gate_run sh -c 'printf "no errors here\n"'
  gate_expect_exit0
  gate_reading_count errors '^error'
  gate_expect errors eq 0
  gate_close
}
sc_no_assertions() {
  gate_step nope "runs a command and reads, asserts, or requires nothing from it"
  gate_run sh -c 'printf "done\n"'
  gate_close
}
sc_count_zero_discovery() {
  gate_step disczero "a fixture directory that globbed to nothing"
  gate_discover_count 11 0
  gate_run sh -c 'printf "tests 5\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_count_exact_discovery() {
  gate_step disccount "a discovered count that equals the declared count"
  gate_discover_count 11 11
  gate_run sh -c 'printf "tests 5\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}

sc_loop_masks_failure() {
  # models: this node's own first gate run, where `cargo test --test mcp_conformance` failed with
  # "error: no test target named" and the step still reported exit=0 because only the last command's
  # status reached the assertion.
  gate_step mask "a failing command followed by a green one inside one step"
  gate_run sh -c 'printf "error: no test target named `x`\n"; exit 101'
  gate_run sh -c 'printf "tests 37\n"'
  gate_expect_exit0
  gate_reading tests '^tests ([0-9]+)$'
  gate_expect tests ge 1
  gate_close
}
sc_sum_over_log() {
  # models: the same first run, where per-target counts were summed over the whole step log, so a
  # 5-test suite reported 24 passed because it inherited the earlier targets' numbers.
  gate_step sumlog "two commands whose readings must not accumulate"
  gate_run sh -c 'printf "tests 19\n"'
  gate_run sh -c 'printf "tests 5\n"'
  gate_expect_exit0
  gate_reading_since_mark tests '^tests ([0-9]+)$'
  gate_expect tests ge 6
  gate_close
}

# --- drivers ---------------------------------------------------------------
run_scenario() { # <model> <scenario-fn> -> stdout: RESULT line(s)
  local model="$1" fn="$2"
  (
    gate_reset "$WORK/$model.$$"
    GATE_MODEL="$model"
    export GATE_MODEL
    "$fn"
  ) 2>&1
}

# -E, not BRE: BSD sed (macOS /bin/sed) has no `\|` alternation, so a BRE here silently matches
# nothing and every scenario reports verdict=none — a selftest that cannot read its own output.
verdict_of() { printf '%s' "$1" | sed -nE 's/^RESULT [^ ]* (PASS|FAIL).*/\1/p' | head -1; }
reason_of() { printf '%s' "$1" | sed -nE 's/.*reason=([a-z_]+).*/\1/p' | head -1; }

# name | strict verdict | strict reason ('-' = any)
CASES="
happy|PASS|-
silent_zero_exit|FAIL|no_reading
failing_command|FAIL|command_failed
missing_package_script|FAIL|missing_package_script
present_package_script|PASS|-
placeholder_binary|FAIL|placeholder_binary
real_binary|PASS|-
missing_binary|FAIL|missing_binary
discovery_mismatch|FAIL|discovery_mismatch
empty_discovery|FAIL|empty_discovery
exact_discovery|PASS|-
reading_below_minimum|FAIL|reading_below_minimum
zero_expected|PASS|-
no_positive_minimum|FAIL|no_positive_evidence
no_assertions|FAIL|no_assertions
count_zero_discovery|FAIL|empty_discovery
count_exact_discovery|PASS|-
loop_masks_failure|FAIL|command_failed
sum_over_log|FAIL|reading_below_minimum
"

printf '# SPEC-009-R8 harness selftest (bash %s)\n' "$(bash --version 2>/dev/null | head -1 | awk '{print $4}')"
printf 'gate_script=%s exists=true\n\n' "$GATE_SCRIPT"

for spec in $CASES; do
  name="${spec%%|*}"; rest="${spec#*|}"; want="${rest%%|*}"; want_reason="${rest#*|}"
  fn="sc_$name"
  if ! type "$fn" >/dev/null 2>&1; then
    printf 'CASE %-24s ERROR reason=missing_scenario\n' "$name"
    MISSING_ASSERTIONS="$MISSING_ASSERTIONS $name"
    STRICT_BAD=$((STRICT_BAD + 1))
    continue
  fi
  out="$(run_scenario strict "$fn")"
  got="$(verdict_of "$out")"; got_reason="$(reason_of "$out")"
  if [ "$got" = "$want" ] && { [ "$want_reason" = "-" ] || [ "$got_reason" = "$want_reason" ]; }; then
    printf 'CASE %-24s ok      strict=%s reason=%s\n' "$name" "$got" "${got_reason:--}"
    STRICT_OK=$((STRICT_OK + 1))
  else
    printf 'CASE %-24s WRONG   strict=%s reason=%s   want=%s reason=%s\n' \
      "$name" "${got:-none}" "${got_reason:--}" "$want" "$want_reason"
    printf '       raw=%s\n' "$(printf '%s' "$out" | tr '\n' '|')"
    STRICT_BAD=$((STRICT_BAD + 1))
  fi

  nout="$(run_scenario naive "$fn")"
  nverdict="$(verdict_of "$nout")"
  NAIVE_TOTAL=$((NAIVE_TOTAL + 1))
  if [ "$want" = "FAIL" ] && [ "$nverdict" = "PASS" ]; then
    printf '     naive=%s  <-- the pre-node-13 practice calls this green\n' "$nverdict"
    NAIVE_WRONG=$((NAIVE_WRONG + 1))
  else
    printf '     naive=%s\n' "${nverdict:-none}"
  fi
  if [ "$want" = "FAIL" ]; then NAIVE_EXPECTED=$((NAIVE_EXPECTED + 1)); fi
done

printf '\nstrict_correct=%d strict_wrong=%d scenarios=%d\n' "$STRICT_OK" "$STRICT_BAD" $((STRICT_OK + STRICT_BAD))
printf 'naive_misverdicts=%d failing_cases=%d\n' "$NAIVE_WRONG" "$NAIVE_EXPECTED"

rc=0
if [ "$STRICT_BAD" -ne 0 ]; then
  printf 'SELFTEST=FAIL reason=strict_verdicts_wrong missing_assertions=%s\n' "${MISSING_ASSERTIONS:--}"
  rc=1
fi
# The differential is the point: if the naive model agreed on every failing case, the suite
# would prove nothing about the harness.
if [ "$NAIVE_WRONG" -lt 5 ]; then
  printf 'SELFTEST=FAIL reason=no_differential_signal naive_misverdicts=%s\n' "$NAIVE_WRONG"
  rc=1
fi
if [ "$rc" -eq 0 ]; then
  printf 'SELFTEST=PASS scenarios=%d naive_misverdicts=%d\n' "$((STRICT_OK + STRICT_BAD))" "$NAIVE_WRONG"
fi
exit "$rc"
