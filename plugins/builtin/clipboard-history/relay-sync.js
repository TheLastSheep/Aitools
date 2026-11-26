// SPEC-018-R11: opt-in clipboard-history sync with a paired TBox phone. Off by default.
// Only stores the setting document read by the desktop relay receiver (aitools-ai clip_sync);
// relayed entries appear as ordinary clips and are never written to the system clipboard.
const { text: t } = window.pluginLanguage;
const invoke = window.__TAURI_INTERNALS__?.invoke;
const SETTING_ID = "settings:relay-sync";

const label = document.createElement("label");
label.className = "relay-sync";
const box = document.createElement("input");
box.type = "checkbox";
box.id = "relay-sync";
const caption = document.createElement("span");
label.append(box, caption);
document.querySelector(".toolbar")?.append(label);

function renderCaption() {
  caption.textContent = t("与已配对手机同步", "Sync with paired phone");
  label.title = t(
    "开启后与 TBox 交换剪贴片段；疑似密码或令牌的片段不会发送。",
    "Exchanges snippets with TBox; snippets that look like passwords or tokens are never sent.",
  );
}

async function readSetting() {
  const docs = await invoke("plugin:aitools|db_all_docs", { prefix: SETTING_ID });
  return (docs || []).find((doc) => doc._id === SETTING_ID);
}

async function load() {
  if (!invoke) {
    box.disabled = true;
    return;
  }
  const doc = await readSetting();
  box.checked = Boolean((doc?.data ?? doc)?.enabled);
}

box.addEventListener("change", async () => {
  const wanted = box.checked;
  box.disabled = true;
  try {
    const doc = await readSetting();
    await invoke("plugin:aitools|db_put", { doc: { _id: SETTING_ID, _rev: doc?._rev, data: { enabled: wanted } } });
  } catch {
    box.checked = !wanted;
  } finally {
    box.disabled = false;
  }
});

renderCaption();
window.pluginLanguage.onChange(renderCaption);
load().catch(() => { box.disabled = true; });
