const { text: t } = window.pluginLanguage;

const invoke = window.__TAURI_INTERNALS__?.invoke;
const LOCAL_KEY = "aitools:preview:dev-docs";

const BUILTIN_DOCS = [
  {
    id: "rust-result",
    category: "rust",
    tag: "Rust",
    title: "Result & Option Combinators",
    titleZh: "Result 与 Option 组合方法",
    description: "Idiomatic propagation without unwrap() in production paths.",
    descriptionZh: "用 Rust 惯用写法传播错误，避免在生产路径调用 unwrap()。",
    snippet: "let val = opt.ok_or_else(|| MyError::Missing)?;\nlet mapped = res.map_err(|e| MyError::Io(e.to_string()))?;",
  },
  {
    id: "rust-tokio-select",
    category: "rust",
    tag: "Rust",
    title: "Tokio Bounded Timeout",
    titleZh: "Tokio 超时控制",
    description: "Prevent hung async IPC or HTTP streams with explicit timeouts.",
    descriptionZh: "设置显式超时，避免异步 IPC 或 HTTP 流挂起。",
    snippet: "tokio::time::timeout(Duration::from_secs(10), fut).await\n  .map_err(|_| AiError::Provider(\"timeout\".into()))?",
  },
  {
    id: "tauri-cap",
    category: "tauri",
    tag: "Tauri v2",
    title: "Least-Privilege Capability Scope",
    titleZh: "最小权限能力范围",
    description: "Split main-shell vs plugin-* webview permissions.",
    descriptionZh: "隔离主界面与 plugin-* WebView 的权限。",
    snippet: "{\"identifier\": \"plugin-sandbox\", \"webviews\": [\"plugin-*\"], \"permissions\": [\"aitools:guest-sandbox\"]}",
  },
  {
    id: "tauri-channel",
    category: "tauri",
    tag: "Tauri v2",
    title: "Streaming IPC Channel",
    titleZh: "流式 IPC 通道",
    description: "Stream incremental tokens or list items from Rust to frontend.",
    descriptionZh: "将 Rust 产生的增量 token 或列表项流式传给前端。",
    snippet: "const ch = new Channel();\nch.onmessage = (ev) => handle(ev);\nawait invoke(\"plugin:aitools|submit_agent_prompt\", { prompt, onEvent: ch });",
  },
  {
    id: "http-codes",
    category: "http",
    tag: "HTTP",
    title: "Core Status Codes",
    titleZh: "常用状态码",
    description: "200 OK · 204 No Content · 400 Bad Request · 403 Forbidden · 404 Not Found · 409 Conflict · 429 Rate Limit",
    descriptionZh: "200 成功 · 204 无内容 · 400 请求错误 · 403 禁止访问 · 404 未找到 · 409 冲突 · 429 请求过多",
    snippet: "403 Forbidden: caller webview_label mismatch\n409 Conflict: optimistic _rev mismatch\n413 Payload Too Large: exceeds 256 KiB",
  },
  {
    id: "regex-basics",
    category: "regex",
    tag: "RegExp",
    title: "Common Validation Patterns",
    titleZh: "常用校验模式",
    description: "Anchored ASCII slug, semantic version, and ISO date.",
    descriptionZh: "完整匹配 ASCII 短标识、语义化版本号和 ISO 日期。",
    snippet: "^[a-z0-9][a-z0-9_-]{1,62}$\n^\\d+\\.\\d+\\.\\d+(?:-[0-9A-Za-z.-]+)?$\n^\\d{4}-\\d{2}-\\d{2}$",
  },
];

const searchEl = document.getElementById("search");
const cardsEl = document.getElementById("cards");
const emptyEl = document.getElementById("empty");
const statusEl = document.getElementById("status");
const formEl = document.getElementById("bookmark-form");
const bmTitleEl = document.getElementById("bm-title");
const bmSnippetEl = document.getElementById("bm-snippet");
const tabEls = Array.from(document.querySelectorAll(".tab"));

let activeCat = "all";
let bookmarks = [];

function unwrapBookmark(doc) {
  const payload = doc && typeof doc.data === "object" && doc.data !== null ? doc.data : doc;
  return {
    id: doc._id,
    _rev: doc._rev,
    category: "bookmarks",
    tag: "Bookmark",
    title: String(payload.title ?? doc.title ?? doc._id),
    description: String(payload.description ?? doc.description ?? "Saved personal snippet"),
    snippet: String(payload.snippet ?? payload.text ?? doc.snippet ?? ""),
    isBookmark: true,
  };
}

function showStatus(msg, kind = "info") {
  if (!msg) {
    statusEl.className = "status hidden";
    statusEl.textContent = "";
    return;
  }
  statusEl.className = `status ${kind}`;
  statusEl.textContent = msg;
}

function readLocal() {
  try {
    return JSON.parse(localStorage.getItem(LOCAL_KEY) || "[]");
  } catch {
    return [];
  }
}

function writeLocal(docs) {
  localStorage.setItem(LOCAL_KEY, JSON.stringify(docs));
}

async function dbAllDocs(prefix) {
  if (invoke) {
    return await invoke("plugin:aitools|db_all_docs", { prefix });
  }
  return readLocal().filter((d) => String(d._id || "").startsWith(prefix));
}

async function dbPut(doc) {
  if (invoke) {
    return await invoke("plugin:aitools|db_put", { doc });
  }
  const docs = readLocal();
  const next = { ...doc, _rev: `preview-${Date.now()}` };
  const idx = docs.findIndex((d) => d._id === doc._id);
  if (idx >= 0) docs[idx] = next;
  else docs.unshift(next);
  writeLocal(docs);
  return { id: doc._id, rev: next._rev, ok: true };
}

async function dbRemove(id, rev) {
  if (invoke) {
    return await invoke("plugin:aitools|db_remove", { id, rev });
  }
  writeLocal(readLocal().filter((d) => d._id !== id));
  return { id, ok: true };
}

function render() {
  const q = searchEl.value.trim().toLowerCase();
  const combined = [...bookmarks, ...BUILTIN_DOCS].filter((item) => {
    if (activeCat !== "all" && item.category !== activeCat) return false;
    if (!q) return true;
    return (
      item.title.toLowerCase().includes(q) ||
      item.titleZh?.toLowerCase().includes(q) ||
      item.descriptionZh?.toLowerCase().includes(q) ||
      item.description.toLowerCase().includes(q) ||
      item.snippet.toLowerCase().includes(q) ||
      item.tag.toLowerCase().includes(q)
    );
  });

  cardsEl.innerHTML = "";
  emptyEl.classList.toggle("hidden", combined.length > 0);

  for (const item of combined) {
    const card = document.createElement("article");
    card.className = "ref-card";

    const head = document.createElement("div");
    head.className = "ref-head";

    const title = document.createElement("div");
    title.className = "ref-title";
    title.textContent = t(item.titleZh ?? item.title, item.title);

    const tag = document.createElement("span");
    tag.className = "ref-tag";
    tag.textContent = item.tag;
    head.append(title, tag);

    const desc = document.createElement("p");
    desc.className = "ref-desc";
    desc.textContent = t(item.descriptionZh ?? item.description, item.description);

    const code = document.createElement("pre");
    code.className = "ref-code";
    code.textContent = item.snippet;

    const actions = document.createElement("div");
    actions.className = "ref-actions";

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-ghost";
    copyBtn.textContent = t("复制代码片段", "Copy Snippet");
    copyBtn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(item.snippet);
        showStatus(t(`已复制「${item.title}」的代码片段。`, `Copied "${item.title}" snippet.`), "success");
      } catch {
        showStatus(t("此处无法写入剪贴板。", "Clipboard copy unavailable in this context."), "error");
      }
    });
    actions.append(copyBtn);

    if (item.isBookmark) {
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-ghost btn-danger";
      delBtn.textContent = t("删除", "Delete");
      delBtn.addEventListener("click", async () => {
        try {
          await dbRemove(item.id, item._rev);
          await refresh();
        } catch (err) {
          showStatus(t(`删除收藏失败：${err}`, `Failed to delete bookmark: ${err}`), "error");
        }
      });
      actions.append(delBtn);
    }

    card.append(head, desc, code, actions);
    cardsEl.appendChild(card);
  }
}

async function refresh() {
  try {
    const raw = await dbAllDocs("doc:");
    bookmarks = (raw || []).map(unwrapBookmark);
    render();
  } catch (err) {
    showStatus(t(`加载收藏失败：${err}`, `Failed to load saved bookmarks: ${err}`), "error");
    render();
  }
}

formEl.addEventListener("submit", async (e) => {
  e.preventDefault();
  const title = bmTitleEl.value.trim();
  const snippet = bmSnippetEl.value.trim();
  if (!title || !snippet) return;
  try {
    await dbPut({
      _id: `doc:${Date.now()}`,
      data: { title, snippet, description: "Custom developer bookmark" },
    });
    bmTitleEl.value = "";
    bmSnippetEl.value = "";
    showStatus(t(`已保存收藏「${title}」。`, `Saved bookmark "${title}".`), "success");
    await refresh();
  } catch (err) {
    showStatus(t(`保存收藏失败：${err}`, `Failed to save bookmark: ${err}`), "error");
  }
});

searchEl.addEventListener("input", render);

for (const tab of tabEls) {
  tab.addEventListener("click", () => {
    activeCat = tab.dataset.cat || "all";
    for (const el of tabEls) {
      const isActive = el === tab;
      el.classList.toggle("active", isActive);
      el.setAttribute("aria-selected", String(isActive));
    }
    render();
  });
}

void refresh();

window.pluginLanguage.onChange(render);
