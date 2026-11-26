// An isolated architecture control: Rust owns the search index while a short-lived
// native view process renders actual query results. Never packaged with the app.

#[cfg(target_os = "macos")]
#[path = "support/autonomous_replacement.rs"]
mod autonomous_replacement;
#[cfg(target_os = "macos")]
#[path = "support/indexed_panel.rs"]
mod indexed_panel;
#[cfg(target_os = "macos")]
#[path = "support/native_ime_worker.rs"]
mod native_ime_worker;
#[cfg(target_os = "macos")]
#[path = "support/native_panel_loop.rs"]
mod native_panel_loop;
#[cfg(target_os = "macos")]
#[path = "support/native_standby.rs"]
mod native_standby;
#[cfg(target_os = "macos")]
#[path = "support/native_text_protocol.rs"]
mod native_text_protocol;
#[cfg(target_os = "macos")]
#[path = "support/panel_handoff.rs"]
mod panel_handoff;
#[cfg(target_os = "macos")]
#[path = "support/panel_text_layers.rs"]
mod panel_text_layers;
#[cfg(target_os = "macos")]
#[path = "support/resident_catalog.rs"]
mod resident_catalog;
#[cfg(target_os = "macos")]
#[path = "support/transient_html_protocol.rs"]
mod transient_html_protocol;
#[cfg(target_os = "macos")]
#[path = "support/transient_list_protocol.rs"]
mod transient_list_protocol;
#[cfg(target_os = "macos")]
#[path = "support/transient_list_resident.rs"]
mod transient_list_resident;
#[cfg(target_os = "macos")]
#[path = "support/visible_owner.rs"]
mod visible_owner;
#[cfg(target_os = "macos")]
#[path = "support/visible_owner_state.rs"]
mod visible_owner_state;
#[cfg(target_os = "macos")]
#[path = "support/visible_owner_timing.rs"]
mod visible_owner_timing;
#[cfg(target_os = "macos")]
#[path = "support/visible_panel.rs"]
mod visible_panel;

#[cfg(all(target_os = "macos", feature = "native-preview"))]
#[path = "../src/native_preview_entry.rs"]
mod native_preview_entry;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use visible_owner::IndexedRoute;
    use visible_panel::Chrome;

    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
        #[cfg(feature = "native-preview")]
        Some(
            mode @ ("--packaged-native-owner"
            | "--packaged-native-successor"
            | "--user-native-owner"
            | "--user-native-successor"),
        ) => packaged_native(mode, args),
        Some("--ime-rotation-worker") => {
            native_ime_worker::run(args.map(Into::into).collect(), true)
        }
        Some("--externally-registered-worker") => {
            native_ime_worker::run(args.map(Into::into).collect(), false)
        }
        Some("--autonomous-owner") => {
            native_ime_worker::run_autonomous(args.map(Into::into).collect(), 0, None)
        }
        mode @ Some("--transient-list" | "--transient-list-no-webview") => {
            use anyhow::Context;
            let worker = args.next().context("missing transient host worker")?;
            let host_mode = if mode == Some("--transient-list") {
                "--exercise-list"
            } else {
                "--exercise-list-no-webview"
            };
            transient_list_resident::run(worker.into(), args.map(Into::into).collect(), host_mode)
        }
        mode @ Some("--transient-list-native-editor" | "--transient-list-rotate") => {
            use anyhow::Context;
            let worker = args.next().context("missing transient host worker")?;
            let rotate =
                (mode == Some("--transient-list-rotate")).then_some(visible_owner::Rotation {
                    generation: 0,
                    socket: None,
                });
            visible_owner::run_list_fixture(worker.into(), args.map(Into::into).collect(), rotate)
        }
        Some(
            mode @ ("--transient-visible-html"
            | "--transient-live-html"
            | "--transient-indexed-html"
            | "--transient-indexed-text"
            | "--transient-indexed-plugin"),
        ) => {
            use anyhow::Context;
            let worker = args.next().context("missing transient host worker")?;
            visible_owner::run_html_fixture(
                worker.into(),
                args.map(Into::into).collect(),
                match mode {
                    _ if IndexedRoute::from_flag(mode).is_some() => {
                        visible_owner::HtmlControl::Indexed {
                            generation: 0,
                            socket: None,
                            route: IndexedRoute::from_flag(mode).context("unknown indexed mode")?,
                        }
                    }
                    "--transient-live-html" => visible_owner::HtmlControl::LiveFixture,
                    _ => visible_owner::HtmlControl::HiddenFixture,
                },
            )
        }
        Some("--visible-editor-fixture") => {
            visible_owner::exercise_hidden_editor(args.map(Into::into).collect(), Chrome::Titled)
        }
        Some("--visible-borderless-fixture") => visible_owner::exercise_hidden_editor(
            args.map(Into::into).collect(),
            Chrome::Borderless,
        ),
        Some("--visible-owner") => {
            visible_owner::run(args.map(Into::into).collect(), 0, None, Chrome::Titled)
        }
        Some("--frame-borderless-owner") => visible_owner::run(
            args.map(Into::into).collect(),
            0,
            None,
            Chrome::FrameControl,
        ),
        Some("--visible-borderless-owner") => {
            visible_owner::run(args.map(Into::into).collect(), 0, None, Chrome::Borderless)
        }
        mode @ Some(
            "--autonomous-successor"
            | "--visible-successor"
            | "--visible-borderless-successor"
            | "--transient-list-successor"
            | "--transient-html-successor"
            | "--transient-indexed-html-successor"
            | "--transient-indexed-text-successor"
            | "--transient-indexed-plugin-successor",
        ) => {
            use anyhow::Context;
            let socket = args.next().context("missing parent socket")?;
            let generation = args
                .next()
                .and_then(|arg| arg.to_str()?.parse().ok())
                .context("invalid generation")?;
            let fail = match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
                Some("ok") => false,
                Some("fail") => true,
                _ => anyhow::bail!("invalid fixture fault mode"),
            };
            if let Some(route) = mode.and_then(IndexedRoute::from_flag) {
                anyhow::ensure!(!fail && generation > 0, "invalid indexed replacement");
                let worker = args.next().context("missing transient host worker")?;
                return visible_owner::run_html_fixture(
                    worker.into(),
                    args.map(Into::into).collect(),
                    visible_owner::HtmlControl::Indexed {
                        generation,
                        socket: Some(socket.into()),
                        route,
                    },
                );
            }
            if mode == Some("--transient-html-successor") {
                anyhow::ensure!(!fail && generation == 1, "invalid HTML fixture replacement");
                return visible_owner::run_html_successor(
                    socket.into(),
                    args.map(Into::into).collect(),
                );
            }
            if mode == Some("--transient-list-successor") {
                anyhow::ensure!(
                    !fail,
                    "fault injection is only supported by the hidden owner"
                );
                let worker = args.next().context("missing transient host worker")?;
                return visible_owner::run_list_fixture(
                    worker.into(),
                    args.map(Into::into).collect(),
                    Some(visible_owner::Rotation {
                        generation,
                        socket: Some(socket.into()),
                    }),
                );
            }
            let roots = args.map(Into::into).collect();
            if mode == Some("--autonomous-successor") {
                native_ime_worker::run_autonomous(roots, generation, Some((socket.into(), fail)))
            } else {
                anyhow::ensure!(
                    !fail,
                    "fault injection is only supported by the hidden owner"
                );
                let chrome = if mode == Some("--visible-successor") {
                    Chrome::Titled
                } else {
                    Chrome::Borderless
                };
                visible_owner::run(roots, generation, Some(socket.into()), chrome)
            }
        }
        _ => indexed_panel::run(),
    }
}

#[cfg(all(target_os = "macos", feature = "native-preview"))]
fn packaged_native(
    mode: &str,
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> anyhow::Result<()> {
    use anyhow::{ensure, Context};
    // SPEC-016-R7: user mode serves the ordinary profile instead of a fixture.
    let user = mode.starts_with("--user-");
    if user {
        native_preview_entry::use_user_profile();
    }
    let home = native_preview_entry::profile()?;
    let macos = native_preview_entry::macos_dir()?;
    let worker = native_preview_entry::sibling(&macos, "aitools-native-worker")?;
    let builtin = macos
        .parent()
        .context("missing app Contents")?
        .join("Resources/_up_/plugins/builtin");
    ensure!(builtin.is_dir(), "missing packaged plugin resources");
    let mut roots = vec![builtin];
    let installed = home.join(".aitools/plugins/ztools");
    if installed.is_dir() {
        roots.push(installed);
    }
    let (socket, generation) = if mode.ends_with("-successor") {
        let socket = args.next().context("missing owner commit socket")?.into();
        let generation = args
            .next()
            .and_then(|v| v.to_str()?.parse::<u32>().ok())
            .context("invalid generation")?;
        ensure!(
            generation > 0 && args.next().as_deref() == Some(std::ffi::OsStr::new("ok")),
            "invalid packaged successor"
        );
        (Some(socket), generation)
    } else {
        (None, 0)
    };
    ensure!(args.next().is_none(), "unexpected packaged native argument");
    if user {
        if !native_preview_entry::hold_owner_lock(&home, generation == 0)? {
            return Ok(()); // Another resident already owns the wake chord.
        }
        if generation == 0 {
            // Successors record after commit (visible_html_fixture).
            native_preview_entry::record_owner_pid(&home)?;
        }
    }
    visible_owner::run_html_fixture(
        worker,
        roots,
        visible_owner::HtmlControl::Indexed {
            generation,
            socket,
            route: visible_owner::IndexedRoute::Packaged,
        },
    )
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the indexed panel experiment requires macOS");
    std::process::exit(2);
}
