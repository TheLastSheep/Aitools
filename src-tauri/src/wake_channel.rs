//! Single-subscriber wake delivery for the main launcher webview (SPEC-006-R4a).

use std::sync::Mutex;

use tauri::{ipc::Channel, Runtime, State, Webview};

use crate::WakePayload;

struct WakeDelivery<C, P> {
    channel: Option<C>,
    pending: Option<P>,
}

impl<C, P> WakeDelivery<C, P> {
    fn subscribe<E>(
        &mut self,
        channel: C,
        send: impl FnOnce(&C, &P) -> Result<(), E>,
    ) -> Result<(), E> {
        self.channel = None;
        if let Some(payload) = self.pending.as_ref() {
            send(&channel, payload)?;
            self.pending = None;
        }
        self.channel = Some(channel);
        Ok(())
    }

    fn publish<E>(&mut self, payload: P, send: impl FnOnce(&C, &P) -> Result<(), E>) {
        if let Some(channel) = self.channel.as_ref() {
            if send(channel, &payload).is_ok() {
                return;
            }
            self.channel = None;
        }
        self.pending = Some(payload);
    }
}

pub(crate) struct WakeChannel(Mutex<WakeDelivery<Channel<WakePayload>, WakePayload>>);

impl Default for WakeChannel {
    fn default() -> Self {
        Self(Mutex::new(WakeDelivery {
            channel: None,
            pending: None,
        }))
    }
}

impl WakeChannel {
    pub(crate) fn publish(&self, payload: WakePayload) {
        if let Ok(mut delivery) = self.0.lock() {
            delivery.publish(payload, send_wake);
        }
    }
}

fn send_wake(channel: &Channel<WakePayload>, payload: &WakePayload) -> tauri::Result<()> {
    channel.send(payload.clone())
}

fn can_subscribe(label: &str) -> bool {
    label == "main"
}

#[tauri::command]
pub(crate) fn register_wake_channel<R: Runtime>(
    channel: Channel<WakePayload>,
    webview: Webview<R>,
    holder: State<'_, WakeChannel>,
) -> Result<(), String> {
    if !can_subscribe(webview.label()) {
        return Err("wake channel is restricted to the main launcher".into());
    }
    holder
        .0
        .lock()
        .map_err(|_| "wake channel lock poisoned".to_string())?
        .subscribe(channel, send_wake)
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_006_r4a_replays_only_latest_pending_wake() {
        let mut delivery: WakeDelivery<u8, &str> = WakeDelivery {
            channel: None,
            pending: None,
        };
        delivery.publish("old", |_, _| -> Result<(), ()> { panic!("no subscriber") });
        delivery.publish("latest", |_, _| -> Result<(), ()> {
            panic!("no subscriber")
        });
        let mut sent = Vec::new();
        let mut send = |channel: &u8, payload: &&'static str| {
            sent.push((*channel, *payload));
            Ok::<_, ()>(())
        };
        delivery.subscribe(1, &mut send).unwrap();
        delivery.subscribe(2, &mut send).unwrap();
        delivery.publish("live", &mut send);
        assert_eq!(sent, [(1, "latest"), (2, "live")]);
    }

    #[test]
    fn spec_006_r4a_failed_channel_is_detached() {
        let mut delivery = WakeDelivery {
            channel: Some(1),
            pending: None,
        };
        delivery.publish(2, |_, _| Err(()));
        assert!(delivery.channel.is_none());
        assert_eq!(delivery.subscribe(3, |_, _| Err(())), Err(()));
        assert!(delivery.channel.is_none());
        delivery
            .subscribe(4, |channel, payload| {
                assert_eq!((*channel, *payload), (4, 2));
                Ok::<_, ()>(())
            })
            .unwrap();
        assert!(delivery.pending.is_none());
    }

    #[test]
    fn spec_006_r4a_only_main_registers_before_hydration() {
        assert!(can_subscribe("main"));
        for denied in ["dsh", "plugin-main", "", "other"] {
            assert!(!can_subscribe(denied));
        }
        let host = include_str!("lib.rs");
        assert!(!host.contains("aitools://wake"), "do not broadcast context");
        let renderer = include_str!("../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
        let mount = renderer.split_once("async function mountBridge").unwrap().1;
        let registration = mount
            .find("await invoke(\"register_wake_channel\"")
            .unwrap();
        let theme = mount.find("await getCurrentWindow().theme()").unwrap();
        let hydration = mount.rfind("await hydrateLauncher()").unwrap();
        assert!(registration < theme && registration < hydration);
    }
}
