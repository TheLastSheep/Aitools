#!/usr/bin/env bash
# SPEC-009-R8 — the executable form of docs/verification/mcp-external-agent-acceptance.md §7.
#
# Why this file exists: four recorded green readings in the node 10/11/12 logs meant nothing,
# because each step's only assertion was "exit == 0". A passing `pnpm --filter <pkg> test` for a
# package that defines no `test` script produced exit 0 and 0 bytes; `npx --no-install tsc`
# resolved npm's placeholder program; a plugin-audit glob silently skipped three fixtures; a grep
# prefix that did not match this machine's reporter printed counts of nothing. Here a step passes
# only if the command succeeded AND its declared readings were extracted AND at least one
# assertion proved a positive amount of work. Verify the harness itself with --selftest.
#
#   bash scripts/aitools-gate.sh                    # every step
#   bash scripts/aitools-gate.sh --list             # step ids only, no execution
#   bash scripts/aitools-gate.sh --only mcp         # subset by substring match
#   bash scripts/aitools-gate.sh --selftest         # SPEC-009-R8 rule 3, needs no toolchain
#   bash scripts/aitools-gate.sh --log-dir <path>   # default: target/gate/<timestamp>/
#
# Read-only with respect to tracked files. Exit code = number of failed steps.
# The expectations below are deliberately hard numbers: when a node changes the suite, this file
# and the checklist get updated in the same commit, otherwise the gate reports LOUD, not smaller.
set -u

GATE_MODEL="${GATE_MODEL:-strict}"
GATE_REPO_ROOT="${GATE_REPO_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
GATE_VERSION="1.0.0"

# ---------------------------------------------------------------- expectations
EXPECT_CLI_PASSED=169          # nodes 9-12: 148 -> 153 -> 159 -> 169
EXPECT_CLI_SUMMARIES=20
EXPECT_R3E_CASES=10            # 5 mcp::tests + 4 mcp_protocol + 1 mcp_client_conformance
EXPECT_CONFORMANCE=6
EXPECT_PROTOCOL=19
EXPECT_EXECUTION=5
EXPECT_LIB=37
EXPECT_WORKSPACE_PASSED=546    # node 12: 536 -> 546
EXPECT_WORKSPACE_SUMMARIES=59
EXPECT_RENDERER_TESTS=80
EXPECT_TRACES=6
EXPECT_PLUGIN_DIRS=11
EXPECT_CHECKLIST_ITEMS=46
EXPECT_CHECKLIST_AUTOMATED=32
EXPECT_CHECKLIST_SOURCE_ONLY=5
EXPECT_CHECKLIST_BLOCKED=9
CHECKLIST_DOC="docs/verification/mcp-external-agent-acceptance.md"
SPEC_DOC="docs/specs/SPEC-009-cli-mcp-skills-and-dsh.md"
LINK_DOC_LIST="README.md docs/README.md docs/progress/README.md $SPEC_DOC $CHECKLIST_DOC docs/design/agent-native-execution-roadmap.md docs/design/agent-native-execution-issues/06-progressive-discovery.md"

# ------------------------------------------------------------------ primitives
gate_reset() {
  GATE_DIR="$1"; mkdir -p "$GATE_DIR"
  GATE_PASS=0; GATE_FAIL=0; GATE_OPEN_ID=""
}

gate_step() { # <id> <label>
  gate_close_if_open
  GATE_OPEN_ID="$1"
  GATE_LABEL="$2"
  GATE_STEP_LOG="$GATE_DIR/$1.log"
  : > "$GATE_STEP_LOG"
  GATE_EXIT=""; GATE_EXITS=""; GATE_BYTES=0; GATE_WANT_EXIT0=0
  GATE_READINGS=""; GATE_PROBLEMS=""; GATE_ASSERTS=0; GATE_POSITIVE=0
  GATE_MARK=0
  GATE_RUNS=0
}

gate_close_if_open() {
  [ -n "${GATE_OPEN_ID:-}" ] || return 0
  GATE_PROBLEMS="$GATE_PROBLEMS step_not_closed"
  gate_close
}

# Build a sed substitution that extracts group 1, honouring anchors in the caller's pattern.
gate_sed_expr() { # <ERE> -> echo sed program
  local ere="$1" prefix=".*" suffix=".*"
  case "$ere" in ^*) ere="${ere#^}"; prefix="" ;; esac
  case "$ere" in *\$) ere="${ere%\$}"; suffix="" ;; esac
  printf 's/%s%s%s/\\1/p' "$prefix" "$ere" "$suffix"
}

gate_log_lines() {
  if [ -s "$GATE_STEP_LOG" ]; then wc -l < "$GATE_STEP_LOG" | tr -d ' '; else echo 0; fi
}

gate_run() { # <argv...>
  local rc=0
  GATE_MARK=$(gate_log_lines)
  "$@" >> "$GATE_STEP_LOG" 2>&1 || rc=$?
  GATE_EXIT=$rc
  GATE_RUNS=$((GATE_RUNS + 1))
  # Every command in a step is asserted, not just the last one: a loop that overwrote GATE_EXIT hid
  # a failing `cargo test --test mcp_conformance` behind the next green run (node 13 first pass).
  GATE_EXITS="$GATE_EXITS $rc"
  GATE_BYTES=$(wc -c < "$GATE_STEP_LOG" | tr -d ' ')
  return 0
}

gate_run_dir() { # <dir> <argv...>
  local dir="$1"; shift
  local rc=0
  GATE_MARK=$(gate_log_lines)
  ( cd "$dir" && "$@" ) >> "$GATE_STEP_LOG" 2>&1 || rc=$?
  GATE_EXIT=$rc
  GATE_RUNS=$((GATE_RUNS + 1))
  GATE_EXITS="$GATE_EXITS $rc"
  GATE_BYTES=$(wc -c < "$GATE_STEP_LOG" | tr -d ' ')
  return 0
}

# Readings scoped to the command that just ran, so a loop cannot sum its own history.
gate_reading_since_mark() { # <key> <ERE>
  [ "$GATE_MODEL" = naive ] && return 0
  local key="$1" val=""
  if [ -s "$GATE_STEP_LOG" ]; then
    val=$(tail -n "+$((GATE_MARK + 1))" "$GATE_STEP_LOG" 2>/dev/null \
          | sed -n -E "$(gate_sed_expr "$2")" 2>/dev/null | head -1)
  fi
  case "$val" in
    ''|*[!0-9]*) GATE_PROBLEMS="$GATE_PROBLEMS no_reading"; GATE_ASSERTS=$((GATE_ASSERTS + 1)); return 0 ;;
  esac
  gate_set_reading "$key" "$val"
}

gate_reading_count_since_mark() { # <key> <ERE>
  [ "$GATE_MODEL" = naive ] && return 0
  local n=0
  if [ -s "$GATE_STEP_LOG" ]; then
    n=$(tail -n "+$((GATE_MARK + 1))" "$GATE_STEP_LOG" 2>/dev/null | grep -Ec "$2" 2>/dev/null || true)
  fi
  case "$n" in ''|*[!0-9]*) n=0 ;; esac
  gate_set_reading "$1" "$n"
}

gate_set_reading() { # <key> <integer>
  GATE_READINGS="$GATE_READINGS $1=$2"
  GATE_ASSERTS=$((GATE_ASSERTS + 1))
}

gate_get_reading() {
  printf '%s\n' "$GATE_READINGS" | tr ' ' '\n' | sed -n "s/^$1=//p" | head -1
}

gate_reading() { # <key> <ERE with one capture group>  -> no_reading when absent
  [ "$GATE_MODEL" = naive ] && return 0
  local key="$1" val=""
  if [ -s "$GATE_STEP_LOG" ]; then
    val=$(sed -n -E "$(gate_sed_expr "$2")" "$GATE_STEP_LOG" 2>/dev/null | head -1)
  fi
  case "$val" in
    ''|*[!0-9]*) GATE_PROBLEMS="$GATE_PROBLEMS no_reading"; GATE_ASSERTS=$((GATE_ASSERTS + 1)); return 0 ;;
  esac
  gate_set_reading "$key" "$val"
}

gate_reading_count() { # <key> <ERE>  -> matching line count; zero is a legitimate value
  [ "$GATE_MODEL" = naive ] && return 0
  local n=0
  if [ -s "$GATE_STEP_LOG" ]; then
    n=$(grep -Ec "$2" "$GATE_STEP_LOG" 2>/dev/null || true)
  fi
  case "$n" in ''|*[!0-9]*) n=0 ;; esac
  gate_set_reading "$1" "$n"
}

gate_expect() { # <key> <eq|ne|ge|le> <n>
  [ "$GATE_MODEL" = naive ] && return 0
  local key="$1" op="$2" want="$3" got
  got=$(gate_get_reading "$key")
  if [ -z "$got" ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS missing_reading"
    return 0
  fi
  case "$op" in
    ge) if [ "$got" -lt "$want" ]; then GATE_PROBLEMS="$GATE_PROBLEMS reading_below_minimum"
        elif [ "$want" -ge 1 ]; then GATE_POSITIVE=1; fi ;;
    le) if [ "$got" -gt "$want" ]; then GATE_PROBLEMS="$GATE_PROBLEMS reading_above_maximum"
        elif [ "$got" -ge 1 ]; then GATE_POSITIVE=1; fi ;;
    eq) if [ "$got" -ne "$want" ]; then GATE_PROBLEMS="$GATE_PROBLEMS reading_mismatch"
        elif [ "$want" -ge 1 ]; then GATE_POSITIVE=1; fi ;;
    ne) if [ "$got" -eq "$want" ]; then GATE_PROBLEMS="$GATE_PROBLEMS reading_mismatch"; fi ;;
    *)  GATE_PROBLEMS="$GATE_PROBLEMS unknown_operator" ;;
  esac
}

gate_expect_exit0() {
  [ "$GATE_MODEL" = naive ] && return 0
  GATE_WANT_EXIT0=1
  GATE_ASSERTS=$((GATE_ASSERTS + 1))
}

gate_require_package_script() { # <pkgdir> <script>
  [ "$GATE_MODEL" = naive ] && return 0
  GATE_ASSERTS=$((GATE_ASSERTS + 1))
  if [ ! -f "$1/package.json" ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS missing_package_json"; return 0
  fi
  if ! python3 -c '
import json, sys
d = json.load(open(sys.argv[1]))
sys.exit(0 if sys.argv[2] in (d.get("scripts") or {}) else 1)
' "$1/package.json" "$2" 2>/dev/null; then
    GATE_PROBLEMS="$GATE_PROBLEMS missing_package_script"
  fi
}

gate_require_real_binary() { # <binary-name>
  [ "$GATE_MODEL" = naive ] && return 0
  GATE_ASSERTS=$((GATE_ASSERTS + 1))
  local path out major
  path=$(command -v "$1" 2>/dev/null || true)
  if [ -z "$path" ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS missing_binary"; return 0
  fi
  out=$("$path" --version 2>&1 || true)
  if printf '%s' "$out" | grep -qiE 'this is not the .* command you are looking for|command not found|No such file'; then
    GATE_PROBLEMS="$GATE_PROBLEMS placeholder_binary"; return 0
  fi
  major=$(printf '%s' "$out" | tr -c '0-9.' ' ' | awk '{for(i=1;i<=NF;i++) if ($i ~ /^[0-9]+\./) {split($i,a,"."); print a[1]; exit}}')
  case "$major" in
    ''|*[!0-9]*) GATE_PROBLEMS="$GATE_PROBLEMS placeholder_binary"; return 0 ;;
  esac
  gate_set_reading "${1}_version_major" "$major"
  gate_expect "${1}_version_major" ge 1
}

gate_discover() { # <expected> [item...]  (0 items is a failure, never a quiet pass)
  [ "$GATE_MODEL" = naive ] && return 0
  local want="$1"; shift
  GATE_ASSERTS=$((GATE_ASSERTS + 1))
  if [ "$#" -eq 0 ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS empty_discovery"; return 0
  fi
  if [ "$#" -ne "$want" ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS discovery_mismatch"; return 0
  fi
  gate_set_reading discovered "$#"
  gate_expect discovered ge 1
}

gate_discover_count() { # <expected> <count>
  [ "$GATE_MODEL" = naive ] && return 0
  if [ "$2" -eq 0 ]; then
    # Deliberately no items: gate_discover turns "globbed to nothing" into empty_discovery.
    # Passing `$(seq 1 0)` instead would make it a count mismatch and hide the real cause.
    gate_discover "$1"
  else
    gate_discover "$1" $(seq 1 "$2")
  fi
}

gate_close() {
  local id="${GATE_OPEN_ID:-unknown}" verdict reason="" line
  GATE_OPEN_ID=""
  if [ "$GATE_MODEL" = naive ]; then
    # Faithful model of the pre-node-13 practice: exit code was the whole assertion.
    if [ "${GATE_EXIT:-0}" -eq 0 ]; then verdict=PASS; reason=""; else verdict=FAIL; reason=command_failed; fi
    printf 'RESULT %s %s exit=%s bytes=%s%s\n' "$id" "$verdict" "${GATE_EXIT:-na}" "$GATE_BYTES" "${reason:+ reason=$reason}"
    if [ "$verdict" = PASS ]; then GATE_PASS=$((GATE_PASS + 1)); else GATE_FAIL=$((GATE_FAIL + 1)); fi
    return 0
  fi
  # Reported first: when the command itself failed, that is the cause and the missing readings
  # are its consequence. A step whose binary is absent must not blame `no_reading`.
  # Every command in the step is checked, not only the last one.
  if [ "$GATE_WANT_EXIT0" -eq 1 ]; then
    local e
    for e in $GATE_EXITS; do
      if [ "$e" -ne 0 ]; then GATE_PROBLEMS="command_failed $GATE_PROBLEMS"; break; fi
    done
  fi
  if [ "$GATE_ASSERTS" -eq 0 ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS no_assertions"
  fi
  if [ -z "$GATE_PROBLEMS" ] && [ "$GATE_POSITIVE" -ne 1 ]; then
    GATE_PROBLEMS="$GATE_PROBLEMS no_positive_evidence"
  fi
  if [ -z "$GATE_PROBLEMS" ]; then
    verdict=PASS; reason=""
  else
    verdict=FAIL
    reason=$(printf '%s\n' "$GATE_PROBLEMS" | tr ' ' '\n' | sed '/^$/d' | head -1)
  fi
  line=$(printf 'RESULT %s %s exit=%s runs=%s bytes=%s %s%s' "$id" "$verdict" "${GATE_EXIT:-na}" \
         "$GATE_RUNS" "$GATE_BYTES" "$(printf '%s' "$GATE_READINGS" | sed 's/^ *//')" "${reason:+ reason=$reason}")
  printf '%s\n' "$line"
  if [ "$verdict" = PASS ]; then GATE_PASS=$((GATE_PASS + 1)); else GATE_FAIL=$((GATE_FAIL + 1)); fi
  return 0
}

gate_summary() {
  gate_close_if_open
  printf 'gate passed=%d failed=%d model=%s log_dir=%s\n' "$GATE_PASS" "$GATE_FAIL" "$GATE_MODEL" "$GATE_DIR"
  return "$GATE_FAIL"
}

if [ "${1:-}" = "--lib" ]; then
  GATE_LIB_ONLY=1
  return 0 2>/dev/null || exit 0
fi

# ------------------------------------------------------------------- repo steps
# Exact cargo target names: crates/aitools-cli/tests/mcp_client_conformance.rs is `client_conformance`,
# not `conformance` — a guessed `--test mcp_conformance` fails with "no test target named".
MCP_TARGETS="client_conformance protocol execution lib"

step_fmt() {
  gate_step fmt "cargo fmt --all --check stays silent"
  gate_require_real_binary cargo
  gate_run cargo fmt --all --check
  gate_expect_exit0
  gate_reading_count diff_lines '^Diff in '
  gate_expect diff_lines eq 0
  gate_close
}

step_clippy() {
  gate_step clippy "strict Clippy on aitools-cli (all targets, all features, -D warnings)"
  gate_require_real_binary cargo
  gate_run cargo clippy --offline -p aitools-cli --all-targets --all-features -- -D warnings
  gate_expect_exit0
  gate_reading_count error_lines '^error'
  gate_expect error_lines eq 0
  gate_close
}

step_rustdoc() {
  gate_step rustdoc "rustdoc resolves every link for aitools-cli"
  gate_require_real_binary cargo
  gate_run cargo doc --offline -p aitools-cli --no-deps
  gate_expect_exit0
  gate_reading_count error_lines 'unresolved link|^error'
  gate_expect error_lines eq 0
  gate_reading_count work_lines 'Documenting|Finished'
  gate_expect work_lines ge 1
  gate_close
}

# Sum cargo's per-target "test result:" lines instead of trusting the first one.
gate_cargo_test_sum() {
  local sums
  sums=$(awk '/^test result:/ {p+=$4; f+=$6; i+=$8; n++} END {printf "passed=%d failed=%d ignored=%d summaries=%d", p, f, i, n}' "$GATE_STEP_LOG")
  printf '%s\n' "$sums" | tr ' ' '\n' >> "$GATE_STEP_LOG"
}

step_cli_tests() {
  gate_step cli_tests "full aitools-cli suite (--all-features, --no-fail-fast)"
  gate_require_real_binary cargo
  gate_run cargo test --offline -p aitools-cli --all-features --no-fail-fast
  gate_expect_exit0
  gate_cargo_test_sum
  gate_reading passed '^passed=([0-9]+)$'
  gate_reading failed '^failed=([0-9]+)$'
  gate_reading ignored '^ignored=([0-9]+)$'
  gate_reading summaries '^summaries=([0-9]+)$'
  gate_reading_count r3e_ok 'spec_009_r3e_[a-z0-9_]* \.\.\. ok'
  gate_expect passed ge "$EXPECT_CLI_PASSED"
  gate_expect failed eq 0
  gate_expect ignored eq 0
  gate_expect summaries ge "$EXPECT_CLI_SUMMARIES"
  gate_expect r3e_ok ge "$EXPECT_R3E_CASES"
  gate_close
}

step_workspace_tests() {
  gate_step workspace_tests "whole workspace (regressions outside the CLI crate)"
  gate_require_real_binary cargo
  gate_run cargo test --offline --workspace --no-fail-fast
  gate_expect_exit0
  gate_cargo_test_sum
  gate_reading passed '^passed=([0-9]+)$'
  gate_reading failed '^failed=([0-9]+)$'
  gate_reading ignored '^ignored=([0-9]+)$'
  gate_reading summaries '^summaries=([0-9]+)$'
  gate_expect passed ge "$EXPECT_WORKSPACE_PASSED"
  gate_expect failed eq 0
  gate_expect ignored eq 0
  gate_expect summaries ge "$EXPECT_WORKSPACE_SUMMARIES"
  gate_close
}

step_mcp_targets() {
  gate_step mcp_targets "per-target MCP suites (the §7 command chain, --no-fail-fast)"
  local t sums want
  gate_discover 4 $MCP_TARGETS
  for t in $MCP_TARGETS; do
    case "$t" in
      client_conformance) want="$EXPECT_CONFORMANCE" ;;
      protocol)           want="$EXPECT_PROTOCOL" ;;
      execution)          want="$EXPECT_EXECUTION" ;;
      lib)                want="$EXPECT_LIB" ;;
      *)                  want=0; GATE_PROBLEMS="$GATE_PROBLEMS unknown_target" ;;
    esac
    if [ "$t" = lib ]; then
      gate_run cargo test --offline -p aitools-cli --lib --no-fail-fast
    else
      gate_run cargo test --offline -p aitools-cli --test "mcp_$t" --no-fail-fast
    fi
    gate_expect_exit0
    # Sum only this command's output (GATE_MARK is the log length before it ran). Summing the whole
    # step log made later targets inherit earlier counts: 19+5 read as "execution passed 24".
    sums=$(tail -n "+$((GATE_MARK + 1))" "$GATE_STEP_LOG" \
           | awk '/^test result:/ {p+=$4; f+=$6; n++} END {printf "%d %d %d", p+0, f+0, n+0}')
    set -- $sums
    gate_set_reading "passed_$t" "$1"
    gate_set_reading "failed_$t" "$2"
    gate_set_reading "summaries_$t" "$3"
    gate_expect "summaries_$t" ge 1
    gate_expect "passed_$t" ge "$want"
    gate_expect "failed_$t" eq 0
  done
  gate_close
}

step_renderer() {
  gate_step renderer "renderer unit tests via the command that actually runs"
  gate_require_real_binary node
  # The historical false green: this package defines no `test` script, so
  # `pnpm --filter @aitools/renderer-svelte test` exits 0 with 0 bytes. Recording the absence as
  # an invariant means adding a `test` script must update this step instead of slipping past it.
  gate_run python3 -c "import json;print('has_test_script', 1 if 'test' in json.load(open('packages/renderer-svelte/package.json')).get('scripts',{}) else 0)"
  gate_expect_exit0
  gate_reading has_test_script 'has_test_script ([0-9]+)'
  gate_expect has_test_script eq 0
  # sh -c so the shell expands tests/*.test.ts *inside* the package: unquoted, the outer shell
  # would leave the literal pattern here (no such path at the repo root) and node's own glob
  # handling would decide what runs.
  gate_run_dir packages/renderer-svelte sh -c 'node --test tests/*.test.ts'
  gate_expect_exit0
  gate_reading tests '^ℹ tests ([0-9]+)$'
  gate_reading fails '^ℹ fail ([0-9]+)$'
  gate_expect tests ge "$EXPECT_RENDERER_TESTS"
  gate_expect fails eq 0
  gate_close
}

step_svelte_check() {
  gate_step svelte_check "svelte-check reports zero errors and zero warnings"
  PATH="$GATE_REPO_ROOT/packages/renderer-svelte/node_modules/.bin:$PATH" gate_require_real_binary svelte-check
  gate_run_dir packages/renderer-svelte ./node_modules/.bin/svelte-check --tsconfig ./tsconfig.json
  gate_expect_exit0
  # The tool prints "svelte-check found 0 errors and 0 warnings"; both counts are legitimately
  # zero, so the summary line itself is the positive evidence that the run reached its end.
  gate_reading_count summary_lines 'svelte-check found [0-9]+ errors and [0-9]+ warnings'
  gate_reading errors 'svelte-check found ([0-9]+) errors'
  gate_reading warnings 'svelte-check found [0-9]+ errors and ([0-9]+) warnings'
  gate_expect summary_lines eq 1
  gate_expect errors eq 0
  gate_expect warnings eq 0
  gate_close
}

step_build() {
  gate_step build "renderer production build"
  gate_require_package_script packages/renderer-svelte build
  gate_run_dir packages/renderer-svelte npm run build
  gate_expect_exit0
  gate_reading built_ms 'built in ([0-9]+)ms'
  gate_expect built_ms ge 1
  gate_close
}

step_sdk_typecheck() {
  gate_step sdk_typecheck "SDK typecheck with the compiler the package actually resolves"
  # `npx --no-install tsc` here resolves npm's placeholder program and still exits 0 (node 12 log),
  # so the version is proven before the run and the placeholder text is asserted absent after it.
  local saved_path="$PATH"
  PATH="$GATE_REPO_ROOT/packages/renderer-svelte/node_modules/.bin:$PATH" gate_require_real_binary tsc
  PATH="$saved_path"
  gate_require_package_script packages/aitools-sdk typecheck
  gate_run_dir packages/aitools-sdk npm run typecheck
  gate_expect_exit0
  gate_reading_count ts_errors 'error TS'
  gate_expect ts_errors eq 0
  gate_reading_count placeholders 'This is not the tsc command'
  gate_expect placeholders eq 0
  gate_close
}

# Both loop steps go through gate_run rather than an inline `if cargo …`; the
# first draft discarded output to /dev/null and counted in shell, which left the
# RESULT line claiming `exit=na runs=0 bytes=0` for a step that had just run 6 or
# 11 commands. Same family of lie as the mcp_targets defect in §3 of the node-13
# report: the record has to describe what actually executed.
step_replay() {
  gate_step replay "per-file .ztrace replay with --assert-no-anomalies"
  local f ok=0 bad=0 n=0
  for f in tests/traces/*.ztrace; do
    [ -e "$f" ] || continue
    n=$((n + 1))
    gate_run cargo run --offline -q -p aitools-cli -- harness replay "$f" --assert-no-anomalies
    if [ "$GATE_EXIT" -eq 0 ]; then ok=$((ok + 1)); else bad=$((bad + 1)); fi
  done
  gate_discover_count "$EXPECT_TRACES" "$n"
  gate_set_reading replay_ok "$ok"
  gate_set_reading replay_fail "$bad"
  gate_expect replay_ok ge "$EXPECT_TRACES"
  gate_expect replay_fail eq 0
  gate_close
}

step_audit() {
  gate_step audit "per-directory plugin audit, accepting both manifest shapes"
  local d ok=0 bad=0 n=0
  for d in plugins/builtin/*/ examples/plugins/*/; do
    if [ -f "${d}aitools.manifest.json" ] || [ -f "${d}plugin.json" ]; then
      n=$((n + 1))
      gate_run cargo run --offline -q -p aitools-cli -- plugin audit "$d"
      if [ "$GATE_EXIT" -eq 0 ]; then ok=$((ok + 1)); else bad=$((bad + 1)); fi
    fi
  done
  gate_discover_count "$EXPECT_PLUGIN_DIRS" "$n"
  gate_set_reading audit_ok "$ok"
  gate_set_reading audit_fail "$bad"
  gate_expect audit_ok ge "$EXPECT_PLUGIN_DIRS"
  gate_expect audit_fail eq 0
  gate_close
}

step_checklist_recount() {
  gate_step checklist_recount "checklist §2 counts match the itemised rows ($CHECKLIST_DOC)"
  gate_run python3 - "$CHECKLIST_DOC" <<'PY'
import re, sys, collections
txt = open(sys.argv[1], encoding="utf-8").read()
pat = re.compile(r"^\*\*([A-E][0-9]+[a-z]?(?:/[A-E][0-9]+[a-z]?)*)\s*·.*?—\s*`(automated|source-only|blocked)`", re.M)
items = []
for token, st in pat.findall(txt):
    for i in token.split("/"):      # the shared "**B2/B3/B4 · …**" row is three items
        if i != "C8b":              # C8b is a sub-case of C8, not an item
            items.append((i, st))
items += [(e, "blocked") for e in re.findall(r"^\| (E[0-9]+) \|", txt, re.M)]
c = collections.Counter(st for _, st in items)
print("items %d" % len(items))
print("automated %d" % c["automated"])
print("source_only %d" % c["source-only"])
print("blocked %d" % c["blocked"])
print("unique %d" % len(set(i for i, _ in items)))
PY
  gate_expect_exit0
  gate_reading items '^items ([0-9]+)$'
  gate_reading automated '^automated ([0-9]+)$'
  gate_reading source_only '^source_only ([0-9]+)$'
  gate_reading blocked '^blocked ([0-9]+)$'
  gate_reading unique '^unique ([0-9]+)$'
  gate_expect items eq "$EXPECT_CHECKLIST_ITEMS"
  gate_expect automated eq "$EXPECT_CHECKLIST_AUTOMATED"
  gate_expect source_only eq "$EXPECT_CHECKLIST_SOURCE_ONLY"
  gate_expect blocked eq "$EXPECT_CHECKLIST_BLOCKED"
  gate_expect unique eq "$EXPECT_CHECKLIST_ITEMS"
  gate_close
}

step_links() {
  gate_step links "relative links inside the documents of record resolve"
  # shellcheck disable=SC2086
  gate_run python3 - $LINK_DOC_LIST <<'PY'
import re, sys, os
pat = re.compile(r"\]\(([^)\s]+)\)")
checked = broken = missing = 0
for name in sys.argv[1:]:
    if not os.path.exists(name):
        missing += 1
        print("broken_link <missing-file>", name)
        continue
    txt = open(name, encoding="utf-8").read()
    for m in pat.finditer(txt):
        t = m.group(1)
        if t.startswith(("http://", "https://", "mailto:", "#")):
            continue
        checked += 1
        path = t.split("#", 1)[0]
        if path and not os.path.exists(os.path.join(os.path.dirname(name), path)):
            broken += 1
            print("broken_link", name, t)
print("links_checked %d" % checked)
print("broken %d" % (broken + missing))
PY
  gate_expect_exit0
  gate_reading links_checked '^links_checked ([0-9]+)$'
  gate_reading broken '^broken ([0-9]+)$'
  gate_expect links_checked ge 100
  gate_expect broken eq 0
  gate_close
}

step_provenance() {
  gate_step provenance "hygiene: whitespace, tags on HEAD, branch bookkeeping"
  local saved_path="$PATH"
  PATH="/usr/bin:$PATH" gate_require_real_binary git
  PATH="$saved_path"
  gate_run git diff --check
  gate_expect_exit0
  gate_reading_count ws_lines '[[:space:]]$'
  gate_expect ws_lines eq 0
  gate_set_reading tags_on_head "$(git tag --points-at HEAD | grep -c . )"
  gate_expect tags_on_head eq 0
  gate_set_reading total_tags "$(git tag | grep -c .)"
  gate_expect total_tags ge 1
  printf 'branch=%s head=%s upstream=%s\n' "$(git rev-parse --abbrev-ref HEAD)" \
    "$(git rev-parse --short HEAD)" \
    "$(git rev-parse --short origin/codex/compat-gaps 2>/dev/null || echo none)" >> "$GATE_STEP_LOG"
  gate_close
}

step_bench() {
  gate_step bench "core latency bench stays inside the budgets the bench prints"
  # No "budget exceeded" string exists in wake_latency.rs, so grepping for one would be a vacuous
  # assertion that passes on an empty log. The numbers themselves are read and compared instead.
  gate_require_real_binary cargo
  gate_run cargo bench --offline -p aitools-core --features storage --bench wake_latency
  gate_expect_exit0
  gate_reading search_p50_us '1200-feature search: P50=([0-9]+)us'
  gate_reading search_p99_us '1200-feature search: P50=[0-9]+us, P99=([0-9]+)us'
  gate_reading lmdb_p50_us 'LMDB get_doc: +P50=([0-9]+)us'
  gate_reading lmdb_p99_us 'LMDB get_doc: +P50=[0-9]+us, P99=([0-9]+)us'
  gate_expect search_p50_us ge 1
  gate_expect search_p50_us le 5000
  gate_expect search_p99_us le 5000
  gate_expect lmdb_p50_us le 300
  gate_expect lmdb_p99_us le 5000
  gate_close
}

ALL_STEPS="step_fmt step_clippy step_rustdoc step_cli_tests step_workspace_tests step_mcp_targets \
step_renderer step_svelte_check step_build step_sdk_typecheck step_replay step_audit \
step_checklist_recount step_links step_provenance step_bench"

STEP_IDS="fmt clippy rustdoc cli_tests workspace_tests mcp_targets renderer svelte_check build \
sdk_typecheck replay audit checklist_recount links provenance bench"

# ------------------------------------------------------------------------ main
GATE_ONLY=""
GATE_LOGDIR=""
MODE="run"
while [ $# -gt 0 ]; do
  case "$1" in
    --lib) MODE="lib" ;;
    --list) MODE="list" ;;
    --only) shift; GATE_ONLY="${1:-}" ;;
    --selftest) MODE="selftest" ;;
    --log-dir) shift; GATE_LOGDIR="${1:-}" ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 64 ;;
  esac
  shift
done

if [ "$MODE" = list ]; then
  for s in $STEP_IDS; do printf '%s\n' "$s"; done
  exit 0
fi

if [ "$MODE" = selftest ]; then
  exec bash "$(cd "$(dirname "$0")" && pwd)/aitools-gate-selftest.sh"
fi

if [ ! -d "$GATE_REPO_ROOT/crates/aitools-cli" ]; then
  printf 'FATAL not an aitools checkout: %s\n' "$GATE_REPO_ROOT" >&2
  exit 66
fi

RUN_DIR="${GATE_LOGDIR:-$GATE_REPO_ROOT/target/gate/$(date +%Y%m%d-%H%M%S)}"
gate_reset "$RUN_DIR"
printf '# aitools-gate %s model=%s repo=%s\n' "$GATE_VERSION" "$GATE_MODEL" "$GATE_REPO_ROOT"
printf 'run_dir=%s only=%s\n\n' "$RUN_DIR" "${GATE_ONLY:-<all>}"
for s in $ALL_STEPS; do
  id="${s#step_}"
  if [ -n "$GATE_ONLY" ]; then
    case "$id" in *"$GATE_ONLY"*) : ;; *) printf 'RESULT %s SKIP filtered\n' "$id"; continue ;; esac
  fi
  "$s"
done
gate_summary
exit $?
