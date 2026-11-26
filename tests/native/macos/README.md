# macOS native verification

Build the signed candidate using the command in [the verification record](../../../docs/verification/ztools-replacement.md). Close existing aitools instances first. Run only on an unlocked macOS desktop where the invoking terminal already has Accessibility, input-event posting, and Screen Recording permissions; these probes do not alter permissions. The GUI runners exit before launching a candidate if macOS reports a locked desktop. A visible AX element on a locked desktop is not evidence that the mouse or keyboard can reach it.

```sh
app=target/release/bundle/macos/aitools.app
python3 -I tests/native/macos/launcher_smoke.py "$app"
python3 -I tests/native/macos/launcher_smoke.py "$app" --html
python3 -I tests/native/macos/launcher_smoke.py "$app" --html-reuse
python3 -I tests/native/macos/launcher_smoke.py "$app" --url-to-app /path/to/trusted/url-to-app
python3 -I tests/native/macos/file_drag_smoke.py "$app"
```

The smoke runner first tries OS-injected Option+Space; the fixture modes may reopen the app if the shortcut misses. It launches the actual bundle with an isolated temporary home, asserts row text via Accessibility, and terminates only its own candidate. The default mode exercises the mixed-mode QuickJS fixture through entry, filter, and selection. `--html` requires the fixture's own entry script to render a marker only after receiving the expected first `pluginEnter` action in its real WebView. `--url-to-app` strictly verifies the signature and doesn't reopen on a miss. It observes an empty list, two different rows, and a return to empty; it never selects a URL or launches an external app and checks that the upstream tree is unchanged. No clipboard writes, screenshots, or accessibility tree dumps are performed. These are not physical-input, Finder drag, OCR recognition, or latency gates.

Add `--check-first-injected-key` to disallow reopening and verify that the
first injected key reaches the empty search field without a click, explicit
reactivation, or focus repair. This is a signed focus smoke after readiness,
not physical-key, IME, or wake-latency acceptance.

`--html-reuse` wakes the launcher over the already-open fixture and opens a different feature of the same plugin. The exact accumulated marker must contain both actions in order in one document. This covers reuse after readiness; the deterministic host tests cover actions queued before the first load finishes.

`file_drag_smoke.py` by default drives an actual `NSDraggingSession` from a temporary AppKit source window, without changing the general pasteboard. It requires AppKit to confirm a copy and the signed launcher to show a chip, a file-trigger hit, and a QuickJS result that checks the exact file path and its type. That default source is not Finder; run on an otherwise idle desktop to avoid transferring focus during the injected pointer sequence.

To check that the controlled drop restores keyboard input without clicking the search field or reactivating the app, run `file_drag_smoke.py "$app" --check-input-focus`. After AppKit reports the copy, the probe sends text only if the exact candidate is already frontmost, reads the exact search-field value, and verifies that the file chip and QuickJS action survive typing. This is an OS-injected input check, not a physical first key or system IME test.

To check a single real Finder-origin file drop with no synthetic pointer input:

```sh
python3 -I tests/native/macos/file_drag_smoke.py "$app" --finder
```

Follow the printed instructions and use Finder itself, not a replacement file viewer or the clipboard. The operator establishes the source; the script independently asserts the file chip, matching result and exact `files` action. This does not cover leave/cancel, directories or multi-selection.

To verify a separate Finder **copy and paste** flow on the same signed app:

```sh
python3 -I tests/native/macos/file_drag_smoke.py "$app" --finder-copy
```

The probe creates an isolated `.txt` fixture; copy only that file in Finder
with Cmd+C, wake the launcher and paste into its empty field with Cmd+V. The
operator updates the clipboard, not the script. The probe waits for the file
chip and rule, then checks that the selected QuickJS fixture receives the exact
absolute path, filename and file/directory flags. This does not cover copied
directories or multi-selection and does not satisfy the Finder-drag check.

For matched signed-build RSS comparisons (works without driving the desktop):

```sh
python3 -I tests/native/macos/idle_rss_ab.py /path/to/old/aitools.app \
  target/release/bundle/macos/aitools.app --plugin-root /path/to/trusted/plugin-root
```

This uses fresh isolated homes, checks identical index counts, and alternates
A/B/B/A. It measures RSS and private footprint after an identical idle delay.
`observed_index_ms` is elapsed process start to the first poll observing the
flushed index log; it includes polling and is not a hotkey or rendering metric.

To enforce the 45 MB main-process ceiling against one signed candidate:

```sh
python3 -I tests/native/macos/idle_rss_ab.py --gate "$app" \
  --plugin-root /path/to/trusted/plugin-root
python3 -I tests/native/macos/idle_rss_gate_test.py
```

The gate verifies the app signature, runs two isolated launches with matching
index counts, and compares the maximum of eight raw RSS samples with 45,000,000
bytes. An over-budget or incomplete run returns nonzero. It measures only the
main process; passing does not certify auxiliary process memory. Private
footprint is informational for this check. No unlocked desktop is required.

On an unlocked desktop, independently check idle RSS **after** a real native
list interaction using the same signed bundle:

```sh
python3 -I tests/native/macos/after_list_rss_gate.py "$app"
```

This runs the isolated QuickJS `enter → filter → select` fixture on two fresh
launches in the default preload mode, checks the result marker, and dismisses
the launcher. Each RSS read requires the observed window ID and any replacement
titled launcher of that process to be off-screen. Unavailable observations and
mismatched fixture index counts fail closed. An idle startup pass cannot stand
in for this check; an after-list pass still certifies only main-process RSS in
this one scenario, not auxiliary processes or upstream plugin behavior.

For a split-host diagnostic, add `--owned-group` to either signed gate command
(the startup command still needs `--gate`). This sums the candidate's POSIX group
and observable descendants from each single `ps` snapshot. It can detect local
helper processes hidden by a main-process-only reading, but it does not discover
OS-managed WebKit XPC helpers or processes that escape both ancestry and group.
The private footprint reported by the startup runner still refers to the main
process only.

For the AppKit versus `WKWebView` RSS control, compile `webkit_rss_probe.swift` with `swiftc -O`, run the resulting executable once with no arguments and once with `webkit`, and sample each hidden process using `ps -o rss= -p <pid>` and `vmmap -summary <pid>`. Run the two modes sequentially with the same warm-up and sample cadence. The private footprint listed by `vmmap` is a different metric from RSS; it must not replace the RSS result.

To test whether closing WebKit reclaims RSS in the same process, run:

```sh
python3 -I tests/native/macos/webkit_recycle_smoke.py
```

This strictly compiles an unbundled Swift probe and runs AppKit/WebKit/WebKit/AppKit
with fresh homes. Each process opens and closes two hidden windows. WebKit must
complete a local DOM input-value check before close; the `released-*` measurements
require the window and view to be deallocated. `rss_kib` is sampled at 2.0, 2.6 and
3.2 seconds after each marker. `setup_ms` is time to the hidden fixture, not native
input or a compositor frame. The control never drives the desktop or reads user
data and does not measure helper-process RSS.

For the hotkey-only resident control, with no launcher running or competing
Option+Space registration, run:

```sh
probe_dir=$(mktemp -d)
rustc --edition=2024 -O tests/native/macos/resident_hotkey_probe.rs -o "$probe_dir/resident"
swiftc -O tests/native/macos/launcher_probe.swift -o "$probe_dir/input"
"$probe_dir/resident" > "$probe_dir/events" &
pid=$!
# Verify `ready`, then use the same warm-up and cadence for each independent start.
cat "$probe_dir/events"
sleep 2
for n in 1 2 3 4; do ps -o rss= -p "$pid"; sleep .8; done
vmmap -summary "$pid" | grep '^Physical footprint:'
"$probe_dir/input" option-space
cat "$probe_dir/events"  # expect `ready` followed by `hotkey`
kill "$pid"
wait "$pid" 2>/dev/null || true
```

This intentionally excludes the index, Tauri, WebView, and any relay IPC.
Neither its RSS nor delivery of a hotkey callback is a product acceptance result.

To add the real catalog and matcher to the resident control, build the separate
release example. Use the same process sampling and Option+Space check as above:

```sh
cargo build --release -p aitools-desktop --features tauri/custom-protocol \
  --example resident_index_probe
target/release/examples/resident_index_probe plugins/builtin /path/to/trusted/plugin-root
```

It scans the installed app metadata, loads plugin manifests read-only, validates
one query, and retains the app catalog and search index. It does not run plugin
code, read icon pixel data, start Tauri, or show a window. The second argument
is a directory containing plugin directories; use the same roots in A/B runs.

To compare an indexed resident before, during and after spawning a temporary
native search panel:

```sh
cargo build --release -p aitools-desktop --features tauri/custom-protocol \
  --example native_indexed_panel
python3 -I tests/native/macos/indexed_panel_smoke.py \
  target/release/examples/native_indexed_panel plugins/builtin /path/to/trusted/plugin-root
```

The runner uses two isolated starts and two panel lifetimes per start by default.
It exercises the real `json-codec` result row over inherited pipes without showing
or focusing a window. `ready_ms` and `fixture_rows_ms` are parent-observed
control milestones, not hotkey or compositor timing. The summed active RSS counts
both owned processes; neither the example nor the panel is shipped in the app.

Add `--standby` to the same command to retain a render-only hidden AppKit
panel and register the fixture shortcut in the resident. Each disposable child
then obtains an actual field editor and programmatically supplies `json`.
The parent reports closure only after reaping the child. This mode samples
owned-group RSS three times at each idle checkpoint (after about 2 seconds,
then every 0.8 seconds) and once per active editor. It does not deliver the
shortcut, show either window, post keyboard events or test real IME. This is
an experiment, not a signed-app acceptance gate.

Use `--standby-loop` instead of `--standby` to keep `NSApplication.run` active
and process the pipe and queries on a worker. The main queue checks the resident
window stays hidden before the runner takes idle measurements. This mode also
checks that EOF exits cleanly and that a truncated command fails without opening
an editor. It still does not send a global hotkey or prove input readiness.

For the committed-input transfer experiment, pass `--standby-handoff`
instead. Before preparing a field editor, the runner sends committed fixture
text to the resident and explicitly seals or cancels it. The parent only
writes the sealed seed to the ready child, verifies exactly one matching
query, and reaps it. The fixtures cover split `json`, committed `格式化`,
and starting a fresh editor after cancellation. Neither the resident nor the
child becomes visible; this checks pipe transfer and does not test OS input,
focus transfer, marked text or CJK composition.

To run the full Tauri lifecycle rather than just the field editor:

```sh
cargo build --release -p aitools-desktop \
  --features tauri/custom-protocol,transient-host-experiment \
  --example transient_host_worker --example native_indexed_panel
python3 -I tests/native/macos/indexed_panel_smoke.py --standby-host \
  --host-worker target/release/examples/transient_host_worker \
  target/release/examples/native_indexed_panel plugins/builtin /path/to/trusted/plugin-root
```

This mode uses an isolated profile with a fixture marker, runs the real Tauri
runtime without external show events, and waits for it to exit before sampling.
The first worker writes an LMDB fixture; subsequent workers must verify it.
`ready_ms` measures the host, not a composited frame or input readiness. The
mode does not change the normal binary or test open-window teardown.

To execute an actual QuickJS v1 list across the split, using the same two release
examples:

```sh
python3 -I tests/native/macos/transient_list_smoke.py --compare-webview \
  target/release/examples/native_indexed_panel \
  target/release/examples/transient_host_worker plugins/builtin \
  --upstream /path/to/trusted/built/ocr-new/dist
```

The optionally indexed upstream plugin is not executed. The fixture validates the
original action, sub-input, returned row and selected index; it persists a change
through `ztools.db` and requires the next process to see it. The runner checks the
synthetic v1 plugin's files remain unchanged, observes the worker in the original
resident's group, and requires a clean exit before sampling the resident again.
`--compare-webview` runs hidden/absent/absent/hidden; without it the worker has its
configured (hidden) launcher WebView on both runs. No desktop input or window
presentation is involved. These measurements are not signed release gates.

Replace `--compare-webview` with `--native-editor` to drive an actual NSTextField
and app-local Return before starting each no-main worker. The fixture rejects an
unmatched query, then submits the first rendered exact result. The settled RSS
includes the resident that used AppKit text input. It is not a physical-key test.

Use `--rotate-native-editor` instead to retire that resident after each worker
exits. `settled_kib` is the used resident before turnover, `prewarm_kib` includes
both owners, and `successor_kib` samples only after the old owner has exited.
`transfer_with_observer_us` includes the test observer's sampling barrier, not
just unregister/register. The fixture registers a chord but does not drive it
or measure delivery during transfer.

To run the HTML lifecycle on a real, hidden WKWebView without a launcher WebView:

```sh
cargo build --release -p aitools-desktop \
  --features tauri/custom-protocol,transient-host-experiment --example transient_host_worker
python3 -I tests/native/macos/transient_html_smoke.py target/release/examples/transient_host_worker
```

The isolated v1 fixture checks navigation-time bridge availability, exact entry
history on reuse, fresh document state on reopen, caller-scoped storage, and
normal exit. `first_us`, `reuse_us`, and `reopen_us` end at storage observation,
not at a visible frame. No desktop input, signed app, or OCR is exercised.

To connect the native AppKit editor to a visible transient HTML companion,
build both release examples and run on an unlocked desktop:

```sh
cargo build --release -p aitools-desktop \
  --features tauri/custom-protocol,transient-host-experiment --examples
python3 -I tests/native/macos/visible_html_companion_smoke.py \
  target/release/examples/native_indexed_panel \
  target/release/examples/transient_host_worker plugins/builtin
```

The AppKit editor processes an unmatched Return and then the exact indexed
fixture Return locally; it does not post input to the desktop. The pipe carries
only the exact synthetic entry and shutdown. The real guest must be visible and
report both lifecycle actions in the same document before the active group is
sampled. Closing the guest removes its registration and the host must exit
cleanly. `settled_kib` still includes the native process that used the editor;
`overlap_kib` includes both native owners during prewarm, and `successor_kib` is
measured only after the old owner exits. Transfer timing includes the observer
barrier and is not a keyboard-delivery metric. Window visibility is not a
compositor frame, and RSS cannot attribute system-owned WebKit XPC helpers.

Add `--live-editor-source "$app"` to drive the same fixture from an owned,
verified signed source using the test shortcut and guarded OS-injected keys.
This mode verifies no companion launch for an unmatched Return, then the exact
native editor value and indexed row before submitting. No click or focus repair
is used. It checks the visible native-to-companion path, not physical typing,
IME, a continuous shortcut handoff, or the signed app's performance.

Add `--indexed-plugin` together with `--live-editor-source "$app"` to use
the unmodified bundled `todo-legacy` plugin instead of the synthetic HTML
fixture. In each of two isolated homes the driver uses both `todo` and
`todo list`: the first owner launches one alias and its committed successor
launches the other. For each it verifies the task field and empty counter in
the companion PID and presses the exact owned guest's macOS close control
through AX. It requires normal host exit after window destruction before the
replacement claims the shortcut; no shutdown request is sent to the real guest.
The held `claimed` stage measures overlap; the successor cannot present until
commit. Startup, active guest, just-reaped companion, and sole
successor RSS are separate. The route accepts exact HTML aliases only and
checks unchanged plugin sources. This does not test task persistence, HTML
document reuse, physical input, natural handoff races, or signed launch and
memory budgets.

Add `--navigate-indexed` to install an isolated manifest-only decoy above
ToDo. Both precise rows must be present. The driver verifies Up at the first
row and Down/Up return to the ineligible row without launching a child, then
uses Down and Return to open the actual ToDo window. This is an OS-injected
keyboard navigation regression; it does not test physical keys or IME.

Add `--crash-indexed-host` to this indexed test to terminate the first ToDo
companion in each isolated profile, after verifying its AX controls and
checking the exact parent, PID and process group again. It must report the
signal after reaping without reporting a clean retirement. The driver then
requires claim-first rotation, an actual shortcut/Return launch of the other
alias from the committed successor, and a normal close. The failed action is
not retried. This is a fault injection against the test child only; it does
not cover resident crashes, the signed product, or recovery before the guest's
visible acknowledgement.

To exercise actual installed preload lists in the separate native text control:

```sh
cargo build --release -p aitools-desktop --features transient-host-experiment --examples
cargo build --release -p aitools-core --example bookmark_settings_probe
python3 -I tests/native/macos/visible_native_text_smoke.py \
  target/release/examples/native_indexed_panel \
  target/release/examples/transient_host_worker plugins/builtin "$app" \
  /path/to/trusted/url-to-app /path/to/trusted/bookmark-history-search \
  target/release/examples/bookmark_settings_probe
```

The verified signed App is only the owned foreground source. An isolated,
unsigned native owner runs three injected-key sessions on the same profile:
`openurl` replaces and clears real rows without selecting URLs; `bsource`
filters and disables only Chrome, then an independent LMDB-copy probe checks
the persisted revision; a synthetic `none` export shows exact textual
feedback. AX checks the current editor and its selected range before
synthetic replacement. The no-main companion does not open HTML, and the
private framing accepts no raw row payload from the editor. All sources are
snapshotted byte-for-byte and by mode. No browser history or import runs.
Requires an unlocked desktop with existing permissions; this is not a
physical-key, IME, signed-budget or general async-list check.

Add `--unified` to open the built-in ToDo through the same launcher route
before the three preload scenarios. The witness captures the exact native
panel ID, requires it to disappear, checks actual guest controls, and uses the
guest's standard Close. Add `--unheld` to `--unified` to remove the observer
pauses around retirement and claim. This variant checks the next wake only
after commit; it does not sample overlap or imply continuity for a press made
during handoff. Neither mode changes the packaged entrypoint.

To verify the signed build's installed `todo-legacy` writes to durable storage:

```sh
cargo build --release -p aitools-core --example todo_persistence_probe
python3 -I tests/native/macos/signed_todo_persistence.py "$app" \
  target/release/examples/todo_persistence_probe
```

The driver uses an isolated home, the signed app's bundled plugin, and two
fresh processes. It enters one synthetic task with OS keys, closes the guest,
stops only the owned test group, verifies the exact revisioned document in a
copy of the LMDB file, and checks that the second process restores the task
through the other launcher alias. It does not touch an existing profile.

To verify real upstream legacy list selection and persistence on the signed build:

```sh
cargo build --release -p aitools-core --example bookmark_settings_probe
python3 -I tests/native/macos/signed_upstream_settings.py "$app" \
  /path/to/reviewed/bookmark-history-search target/release/examples/bookmark_settings_probe
```

Pass only the trusted, previously reviewed local upstream plugin. The driver
runs the exact `bsource` settings alias in a new home with system Node fallback
disabled. It verifies list sub-input and toggles only Chrome, then checks an
LMDB copy after the test process exits. It repeats the disk check after a new
process restores the same setting. Neither process enters browser-history
search or import; both are test-owned. This plugin's settings search returns
unchanged rows, so the AX input assertion does not separately witness the
search callback. Upstream source bytes and modes must remain unchanged.

To test legacy file-open, save, and folder picker cancellation on an unlocked
macOS desktop, quit any running aitools candidate, then use the same release worker:

```sh
python3 -I tests/native/macos/transient_dialog_smoke.py target/release/examples/transient_host_worker
```

The runner starts an isolated v1 HTML guest with no main launcher WebView. The
guest calls the regular synchronous `ztools` APIs. The observer identifies each
fixture AppKit panel by kind and message. It verifies `png` on Open and `txt` on
Save, then checks that both folder modes accept directories instead of files,
drop extension filters, and differ in their native multiple-selection flag.
A second main-thread callback cancels each matching panel while the guest waits.
The guest must write the exact `null` result via its usual storage bridge.
No global input is sent and no file is opened or saved. `visible_us` ends at AppKit observation (20 ms polling), and `cancel_us`
ends at the stored result; neither is a compositor or signed-application metric.

To verify successful single-folder selection in the signed app, use the local
candidate on an unlocked desktop with existing Accessibility, input-posting,
and Screen Recording permissions:

```sh
python3 -I tests/native/macos/signed_folder_picker_smoke.py \
  target/release/bundle/macos/aitools.app
```

The runner uses a fresh profile and an owned synthetic folder. It accepts only
the exact selected row in the expected picker and requires the original HTML
guest to receive the folder's exact one-element path array. With `--multi`, two
unique temporary directories must be selected together and the guest must
receive exactly those two paths; order is not checked. The runner restores the
input source if it changed it and does not test Finder drag.

Add `--save` to accept an owned native Save panel. The original HTML guest
must receive the exact full path string for `fixture-save.txt`; the driver
also checks that no file was written. This tests choosing a destination,
not write permissions or guest file creation.

To compare same-process native input reuse and whole-process retirement:

```sh
cargo build --release -p aitools-desktop --features tauri/custom-protocol \
  --example native_indexed_panel
python3 -I tests/native/macos/native_worker_rotation_smoke.py \
  target/release/examples/native_indexed_panel plugins/builtin /path/to/trusted/plugin-root
```

The runner builds a std-only Rust supervisor and compares reuse, rotation,
rotation, then reuse. The indexed worker holds `Control+Shift+F17` while
alive; do not press this probe chord. The worker never shows or makes its
panel key. It interprets process-local fixture events with the actual AppKit
field editor and checks the query and bound result without logging text.
Sampling includes both processes. In rotation mode the supervisor reaps the
old input process before starting a successor. `idle.elapsed_us` measures
dismissal through the next hidden readiness marker, not hotkey downtime or
first-frame latency. This experiment does not test real keyboard input, CJK
composition, clipboard interaction or the signed application.

Add `--compare-shortcut-owner` to compare rotating ownership against a persistent
Carbon supervisor. In the persistent mode only the supervisor registers the
fixture chord, and it stays alive across both worker replacements. The worker
is still driven by the same pipe; no keyboard event is posted or forwarded.
RSS includes both PIDs in both modes.

With the same release example, run `native_worker_handoff_smoke.py` (the same
worker and plugin-root arguments) to prewarm a successor before explicitly
releasing and reclaiming the fixture chord. The test driver is not a resident
product process. The runner counts both worker groups during overlap and the
remaining group after reaping the old worker. `handoff_envelope_ms` is the pipe
round trip enclosing unregister/register, not key delivery or first-frame time.

Run `native_autonomous_owner_smoke.py` with the same example and plugin roots
to let the incumbent spawn and commit its own replacement. The runner only
sends fixture use/dismiss/EOF and verifies the inherited process group. The
second run also injects a pre-commit failure and checks the incumbent can
reclaim the chord and continue. No system keystrokes are posted.

The same release example also has a native owner that creates a standard AppKit
field and result labels on the actual fixture shortcut. Compare startup RSS of
its unopened standby against the previous hidden owner, or exercise the field
editor and edit delegate on a window that never becomes visible:

```sh
worker=target/release/examples/native_indexed_panel
python3 -I tests/native/macos/native_visible_owner_smoke.py "$worker" \
  plugins/builtin /path/to/trusted/plugin-root
scratch=$(mktemp -d)
HOME="$scratch" CFFIXED_USER_HOME="$scratch" "$worker" \
  --visible-editor-fixture plugins/builtin /path/to/trusted/plugin-root
```

Keep `plugins/builtin` in the supplied roots; the editor fixture requires its
exact `JSON Formatter & Codec` label. The hidden fixture interprets only
process-local ASCII events and prints the three elapsed times in microseconds:
chrome/control construction, editor selection, and editing plus result binding.
`construction_us` further breaks that construction into window configuration,
field, result rows, Close button and content installation. `--visible-borderless-fixture`
uses a key-eligible borderless panel and also verifies the standard Close action
locally while the panel is hidden. It does not activate, post system input, read the live clipboard, or time a
compositor frame. The RSS driver uses hidden/visible/visible/hidden order and
reports raw settled process-group RSS; the word `visible` names the profile,
not a claim that a window was opened. Add `--borderless` to compare lazy titled
and borderless owners in the same order. Over-budget observations are printed, not
suppressed; this is a diagnostic rather than the signed RSS gate.

Add `--live` to the Python command only on an unlocked desktop; add `--borderless`
to exercise that profile instead of the titled one. Using a scratch
source with no selected text and no sensitive clipboard items, physically press
`Control+Shift+F17` (or `Control+Shift+J` with `--portable-key`) and type `json`
immediately. The observer requires the first editor notification to contain
exactly `j` and the index to bind the fixture
label; confirm that the result is visible, then dismiss as prompted. Follow the
prompts for two sessions in each of two fresh launches, with settled group RSS
measured after each successor. The runner does not post keys, modifies no system
settings, and cleans up only its own process group. It does not independently
time first paint, prove the physical timing of the first key, measure rapid
reopen during overlap, exercise CJK IME/dead keys, or run a real plugin. Those
are separate checks; keep the signed product gates unchanged.

`--borderless --drive` is a separate synthetic-OS-input diagnostic, not an
alternative way to pass the physical test. With existing Accessibility and input
permissions it opens its own blank source, refuses to inject unless the source
is frontmost, and posts only fixed fixture keycodes. It requires the exact
owner to become frontmost before typing, verifies the indexed result via AX,
then uses the native Close button or switches back to its own source. An
unexpected input layout, loss of focus or desktop lock stops the diagnostic.
It never changes the input source or writes the pasteboard.

To isolate the native key-window acknowledgement from activation of a bare source executable:

```sh
python3 -I tests/native/macos/native_signed_source_smoke.py "$app" \
  target/release/examples/native_indexed_panel plugins/builtin --verify-rotation
```

The signed launcher is an isolated foreground source, not the native candidate. The probe posts the fixture-only Control+Shift+J after checking that exact source PID and on-screen window. It requires the expected native owner to become frontmost and report a visible, key AppKit panel and a standard field editor. Rotation mode closes only that native panel, verifies clean retirement and a sole successor, and repeats the OS wake. RSS observations exclude the independent source fixture and do not measure overlap or key delivery during transfer. No text is sent, no keyboard setting or permissions are changed, and this is not a physical, IME or compositor acceptance run.

To check shortcut delivery during the transfer itself, use a strictly verified
signed source and the release example on an unlocked desktop:

```sh
python3 -I tests/native/macos/native_signed_source_smoke.py "$app" "$worker" \
  plugins/builtin --verify-handoff
python3 -I tests/native/macos/native_signed_source_smoke.py "$app" "$worker" \
  plugins/builtin --claim-first
```

`--verify-handoff` tests the release-first baseline with fresh profiles for
an incumbent-only positive control, the no-owner interval and the claimant's
pre-commit interval. `--claim-first` uses the visible prototype's default
ordering and verifies an incumbent veto during overlap, a successor-only
interval, restoration after an injected post-release acknowledgement failure,
and refusal of a stale retirement when the incumbent reopens and closes
before release. Stages are held via a private, bounded socket on the worker
thread; they are not natural handoff
latency samples. The probe posts no text and changes neither permissions nor
input source. The driver reports overlap separately from settled RSS and
returns nonzero for failed delivery. The signed source is not the process under
test. Neither mode validates the product shortcut, physical keys, IME or
compositor timing.

For a separate first-frame diagnostic, use the same release example and switch
from `--verify-rotation` to `--first-frame`:

```sh
python3 -I tests/native/macos/native_signed_source_smoke.py "$app" \
  target/release/examples/native_indexed_panel plugins/builtin --first-frame
```

This launches a never-shown, eagerly backed panel instead of the deferred
owner. It records owned-group standby RSS before opening the signed source,
then requires one exact offscreen native window before arming ScreenCaptureKit.
The capture contains only that window. The probe requires visible non-background
pixels with compositor `displayTime` and the same window ID on screen; native
foreground and field-editor readiness are checked independently. This is one
first wake per fresh process, not the signed 100-attempt gate, and its RSS does
not describe the deferred profile. `--owner-display` is an alternate macOS
14.2+ display filter admitting only the owned test process, with the menu bar
excluded. It rejects foreground pixels before the test chord and confirms the
same exact ID is the only visible owner window before accepting the sample.
Neither display flag captures the signed source window.

For the same eager control, prefix the command with
`AITOOLS_FIXTURE_DRAW_CLOCK=1` to timestamp the first ordinary AppKit
search-field draw after the accepted wake. Join `native field draw mach ticks`
with `native owner mach ticks` by their identical `queued=` value, and use the
probe's `scale=` to convert the differences. Leave the flag unset for a
bracket control. This marker is AppKit drawing, not a surface commit or
visible frame; the qualified ScreenCaptureKit frame is still required for a
wake-to-visible observation. No marker means no field-draw observation.

With the draw clock enabled, add `AITOOLS_FIXTURE_RUN_LOOP_CLOCK=1` to
observe the eager owner's main run loop in its common modes. The
`native run loop mach ticks` line uses the same `queued=` key. It stops
at the first ordinary field draw; reject a missing or `overflow=true`
trace as incomplete timing evidence. Compare `order_return`,
`editor_return`, `present_returning`, and `draw_enter` / `draw_return`
against the observed loop phases and the qualified frame. Keep the draw
clock enabled in both variants when bracketing the observer itself.
`before_waiting` and `after_waiting` delimit observer callbacks, not
proven CPU sleep, and nested or non-common modes limit attribution.

If the hidden-start display stream has only background even though the panel
is now on screen, the probe repeats capture against the same PID/window ID
after the window is visible. This control can verify pixel delivery, not wake
time. `--independent-window` instead compares the exact window's backing stream
across the same guarded wake, rejects any observed foreground before the chord,
and checks the editor readiness separately. It deliberately prints no
wake-to-visible time because backing pixels can precede display composition.
The `native application stages us` diagnostic reports only synchronous
context capture, controls, centering, activation, combined key/window ordering,
and editor selection. These intervals do not measure shortcut delivery, key
readiness or frame composition.

To measure native control creation and reclamation in the same process as the
indexed resident (without a child process or visible window):

```sh
cargo build --release -p aitools-desktop --features tauri/custom-protocol \
  --example hidden_appkit_panel
python3 -I tests/native/macos/hidden_appkit_smoke.py \
  target/release/examples/hidden_appkit_panel plugins/builtin /path/to/trusted/plugin-root
```

The runner measures two fresh processes and uses the same hidden `NSPanel`
across two control lifetimes per process. For each checkpoint it samples RSS
three times starting two seconds after the probe reports the state. `setup_ms`
ends after creating the empty panel and `bind_ms` ends after attaching the text
field and a real `json-codec` result label. Neither measures input, focus,
painting, or compositor presentation. Run on an otherwise idle machine.

To isolate hidden text rendering cost from the standard AppKit text controls:

```sh
python3 -I tests/native/macos/hidden_appkit_smoke.py --compare-layers \
  target/release/examples/hidden_appkit_panel plugins/builtin /path/to/trusted/plugin-root
```

This alternates controls/layers/layers/controls, each with a fresh home. Both
bind the same search query and indexed label twice; `layers` uses two
`CATextLayer`s inside the same hidden panel. Neither probe accepts input or
presents a window. In particular, `layers` is not an alternative input control,
and its memory and binding time do not pass the launcher gates.

To measure the cost of adding the AppKit field editor with a registered shortcut:

```sh
python3 -I tests/native/macos/hidden_appkit_smoke.py --compare-editor \
  target/release/examples/hidden_appkit_panel plugins/builtin /path/to/trusted/plugin-root
```

Both modes temporarily register the fixture chord Control+Shift+F17; a conflict
fails the run rather than changing an existing shortcut. Do not press the
fixture chord during this test. The editor variant programmatically edits the
actual `NSTextField` field editor and draws the real index hit in a text layer.
It measures post-edit and post-detach RSS without a visible window, injected
keys, or IME activity. Registration is not a hotkey delivery or latency check.

To reproduce standalone OCR compatibility with an offline local engine:

```sh
python3 -I tests/native/macos/ocr_preload_smoke.py /path/to/trusted/built/ocr-new/dist
```

This generates a synthetic image, runs the unmodified preload through the real
QuickJS session manager and a loopback Apple Vision adapter, then checks the
exact text and unchanged distribution files. It does not launch the signed GUI
or test the upstream bundled RapidOCR/PaddleOCR engines.

To check the actual upstream OCR result field without presenting a window, use
the release companion example built above:

```sh
python3 -I tests/native/macos/ocr_preload_smoke.py /path/to/trusted/built/ocr-new/dist \
  --hidden-worker target/release/examples/transient_host_worker
```

In separate isolated profiles the host uses the upstream settings controls to
select the local endpoint, then sends the generated PNG through `img` and
`files`. The loopback adapter must receive the exact bytes, and the upstream
WebKit textarea must contain the exact recognized text. This uses Apple Vision,
not the bundled engines, and does not exercise Finder, the system clipboard,
physical input, or the signed app.

To verify recognition through the signed app with operator input:

```sh
python3 -I tests/native/macos/ocr_preload_smoke.py /path/to/trusted/built/ocr-new/dist --app "$app"
```

Use Option+Space, search `ocr`, and open the result titled exactly `OCR`.
Confirm the `OCR 翻译` page, select the fixed local HTTP engine, and use the
printed loopback URL and generated PNG. Do not use priority mode or choose a
real user file.
The signed runner first requires standalone Apple Vision to read the exact
fixture, before it starts the candidate. It then requires the loopback adapter
to receive the exact generated bytes and run Vision again before returning the
phrase, and independently checks the exact `AXTextArea` value in the signed
app's process. The preflight and request use separate bounded deadlines; a
Vision timeout after receiving the exact bytes is reported separately from a
malformed request. Do not use these timings as a cold OCR benchmark. It checks
the upstream file hashes again on exit. No clipboard writes, window captures,
or accessibility dumps are used; this does not test bundled RapidOCR/PaddleOCR.

For diagnostic launcher compositor timing under an isolated home:

```sh
python3 -I tests/native/macos/wake_frame_smoke.py "$app" --samples 12
```

This creates an owned source window containing synthetic text and reopens the
signed app before each scenario to identify the launcher window. It then
confirms the AX selection state and an off-screen launcher before each timed
Option+Space, and reads the
WindowServer `displayTime` of the first frame with visible pixels from the exact launcher window.
It never saves pixels or writes the clipboard. Do not use the desktop during a
run. Missing frames are counted as invalid and make the command return nonzero;
reported ranges are descriptive, not acceptance percentiles. The selected-text
scenario establishes a real source selection, not that a clipboard-copy path ran.

Run the separate no-selection frame budget check after unlocking the desktop:

```sh
python3 -I tests/native/macos/wake_frame_smoke.py "$app" --gate-empty
```

This verifies the app signature and defaults to 100 attempts. It fails if any
attempt lacks a valid compositor frame or if nearest-rank P50 exceeds 8 ms or
P99 exceeds 15 ms. It does not compute percentiles for incomplete runs. This is
an OS-injected no-selection check, not a physical-key or selection-copy check.
Unit-test the parser and percentile decisions without a desktop using
`python3 -I tests/native/macos/wake_frame_gate_test.py`. Both signed runners also
run `--self-test-baseline` on their compiled Swift probe before launching the
fixture. That check uses synthetic buffers and no capture permissions, key
posting, or desktop. To reproduce it independently:

```sh
work=$(mktemp -d)
swiftc -warnings-as-errors -O tests/native/macos/wake_frame_probe.swift \
  tests/native/macos/wake_frame_capture.swift -o "$work/wake-frame"
"$work/wake-frame" --self-test-baseline
```

Pass `--stage-timing` on builds with `SPEC-016-R3a` to opt in to correlated
foreground, AX, and clipboard phase timings. It reports only aggregated durations,
not the captured values. This diagnostic mode cannot be combined with the gate.

To isolate native text-input setup from showing or activating a launcher:

```sh
python3 -I tests/native/macos/native_input_smoke.py
python3 -I tests/native/macos/native_input_smoke.py --modes activate handle
```

The first command compares direct binding, hidden first responder, reading
characters from app-local `NSEvent`s, context creation, and `interpretKeyEvents`.
The second separates activating the context from directly handling the same
fixture events. Each sequence is also run in reverse order, with fresh homes.
The probe verifies the same `json` text, releases the client, and samples raw
process RSS at all three checkpoints. No scene is shown and no key is posted to
the OS. Neither command exercises a physical keyboard, real IME or first-frame
latency; only the activation/handling allocation costs are comparable.

### Separate signed native preview (macOS)

Build the feature-gated helpers and sign a **new** local DMG from the verified
baseline bundle. This does not overwrite the normal bundle or install it:

```sh
cargo build --offline --release -p aitools-desktop \
  --features native-preview,tauri/custom-protocol --bins
mkdir -p target/local-candidates
python3 -I tests/native/macos/build_signed_native_preview.py \
  target/release/bundle/macos/aitools.app target/release target/local-candidates --refresh-html
```

Use the staging bundle printed by the packager, not the default `$app`:

```sh
preview_app=/path/to/candidate/staging/aitools.app
upstream=/path/to/reviewed/ZTools-plugins/plugins/url-to-app
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source "$preview_app" "$upstream"
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source --first-frame "$preview_app" "$upstream"
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source --applications "$preview_app" "$upstream"
```

For the unchanged upstream calculator, use the independently reviewed offline
`calculation-paper` 1.4.2 tree:

```sh
calculator=/path/to/reviewed/ZTools-plugins/plugins/calculation-paper
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source \
  --regex-parity "$calculator" "$preview_app" "$upstream"
```

This checks the literal row as an installation witness, then the `计算` regex
row, stale-edit refusal, and exact expression and result in the owned WebKit
window. It never invokes Copy or Save. The source tree is checked for mutation,
and active guest RSS is separate from the settled budget. This is not a
`mainPush`, physical keyboard or compositor latency test.

The application check creates one unique ad-hoc-signed `.app` under the isolated
profile, tests a removed target and a changed query, then verifies the exact
fixture executable wrote its private marker after Return. It never selects an
installed system app. The query-to-Accessibility time includes the test driver's
observation overhead and is not a hotkey first-frame sample.

For the signed physical first-key and system IME witness, run:

```sh
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source --operator-input "$preview_app" "$upstream"
```

Use the ABC input source for the first wake. On the isolated blank ToDo
window, physically press Option+Space and immediately press `j` once without
clicking. The driver verifies the first edit, then closes the exact native
panel and returns to the ToDo source. For the second wake, physically press
Option+Space, choose the macOS Simplified Chinese Pinyin input source, type
`jisuanqi`, choose `计算器`, and commit a literal `x` after it. The driver
checks the actual owner and exact `计算器x` under the expected input-source
family. It posts no keys, changes no input-source setting, and does not claim
compositor timing, real clipboard copy, or Finder drag. Restore your prior
input source when finished.

Run one probe at a time on the unlocked desktop, with no other aitools
processes. `--signed-source` starts a blank signed ToDo in a second isolated
profile, independent of the launcher under test. Without this flag the legacy
blank AppKit source is used. If the source is not verified as foreground with
an empty focused field, the driver stops before posting input. The interaction
probe measures startup and settled-successor RSS separately from active guest
RSS. It exercises Cancel, actual ToDo, and filtered upstream list rows without
opening a link. The source group is not included in RSS or capture. On a build
with literal completion, add `--literal-aliases` to exercise `tod` → ToDo,
`wpljsk` → the unchanged upstream link list, and verify that unrelated text
never renders the upstream `over` action as a selectable result.

`--selection --signed-source` uses the same owned ToDo window, fills only its
known blank fixture field, and verifies the exact non-empty AX selected range
before each selected wake. It checks no automatic query, explicit use and
clear, an already edited search, and the next no-selection wake. The only
pasteboard observation is its generation number (not data). This is a real
Accessibility selection, not a Clipboard Copy or compositor benchmark.

Add `--wake-stages --signed-source` to the signed interaction command to
measure three separate launcher wakes with the deferred panel. The probe still
exercises Cancel, ToDo, and the filtered upstream list. Match the application
and first field-draw markers by their `queued=` Mach tick key; convert tick
deltas using the host's `mach_timebase_info`. A missing draw marker is a
missing observation, not a zero-duration draw. This is an AppKit diagnostic:
it does not establish a compositor frame, delivery of the physical first key,
or selected-text-copy latency. Normal interaction and `--first-frame` clear
the diagnostic flag. For a deeper run of the same signed deferred build,
prefix `--wake-stages`'s Python command with
`AITOOLS_FIXTURE_RUN_LOOP_CLOCK=1` to add the bounded `native run loop mach ticks`
line. Match its `queued=` key, and reject missing, stale or `overflow=true`
records. The markers describe observer callbacks, not proven time asleep or
compositor work.

`--first-frame` attempts **one** owner-only compositor sample. For the default
preview it selects the primary display even on a multi-display desktop and
requires the final window to fit entirely within it. If ScreenCaptureKit does
not enumerate the deferred owner before wake, the probe stops without posting.
For a signed build containing the opt-in backing control, add `--backed` (with
`--signed-source`). It selects the display containing the exact offscreen panel,
includes only that window in the display stream, and requires the same
WindowServer ID to be the sole visible owner panel after wake. Use
`--isolated-frame-source` with `--signed-source --first-frame` to prepare a
separate signed donor with a distinct bundle identity. This works with both
deferred and backed panels; in the backed mode it selects the application
filter rather than the default exact-window filter. Both application-filter
checks still require an enumerated exact owner with a unique bundle identity.
Neither captures the whole display or desktop-independent backing.

`--observe-offscreen` is an exact-window diagnostic for streams that are silent
while the window is hidden. It rechecks the hidden ID and rejects unreadable or
non-background pre-wake images before arming. The diagnostic may report an
**observed-frame upper bound**, not a guaranteed first visible frame or a release
sample. All other modes still require a clean timestamped pre-wake background.
The backed and deferred results are separate. None of these modes is the
100-trial gate, a real selection-copy check, or physical input acceptance.

On a candidate containing the explicit empty snapshot fix, run the installed
native list interaction check using both the upstream settings plugin and a
synthetic list fixture:

```sh
cargo build --offline --release -p aitools-core --example bookmark_settings_probe
settings=/path/to/reviewed/ZTools-plugins/plugins/bookmark-history-search
python3 -I tests/native/macos/signed_native_preview_smoke.py --signed-source \
  --list-parity "$settings" target/release/examples/bookmark_settings_probe \
  "$preview_app" "$upstream"
```

Only the settings alias `bsource` is dispatched in the upstream plugin. The test
checks visible empty snapshots after selection and filtering, then verifies that
only the Chrome row changes and that a fresh worker restores it from a marked
isolated profile. The storage probe opens a copy of LMDB, and the source-tree
checks cover the synthetic and upstream roots. No links or history searches
are opened. Active settings RSS is reported separately from startup and the
sole successor. This is not compositor, physical input, or async push coverage.

Without desktop input or a foreground fixture, verify the worker's reviewed
list routes independently:

```sh
cargo build --offline --release -p aitools-core --example bookmark_settings_probe
settings=/path/to/reviewed/ZTools-plugins/plugins/bookmark-history-search
python3 -I tests/native/macos/signed_preview_worker_smoke.py \
  "$preview_app" "$upstream" "$settings" target/release/examples/bookmark_settings_probe
```

The runner uses the signed companion in the bundle and a private socket pair. It
verifies two unchanged upstream plugins, exact row revisions, clean retirement,
and Chrome-only persistence across a fresh worker via an independent copy of the
LMDB database. It does not post input, launch links or measure the owner.

The build command above uses `--refresh-html` to overlay the six first-party
HTML plugins from this checkout into the *new* staging bundle. Omit it only
for a control intentionally preserving the baseline assets: the historical
base bundle does not have the Chinese-default assets required by the signed
ToDo source guard. To verify the signed ToDo language preference across
worker launches:

```sh
python3 -I tests/native/macos/signed_preview_guest_lifetime.py --language "$preview_app"
```

This presses the actual owned ToDo language toggle and native Close, not a
launcher hotkey. Without `--language`, the same probe tests owner EOF and
keeps the second ToDo open for 66 seconds before closing it.
