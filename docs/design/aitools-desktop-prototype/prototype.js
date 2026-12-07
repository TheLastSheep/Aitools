"use strict";

const byId = (id) => document.getElementById(id);
const query = byId("query");
const objective = byId("objective");
const sceneTitle = byId("scene-title");
const note = byId("scenario-note");
const fixtureNotes = "复验文本、文件和图片的拼音筛选。\n记录安装包指纹与回退位置。\n补齐 Windows 和 Linux 验收。";
const defaultContext = { name: "验收笔记.md", icon: "file-earmark-text", original: fixtureNotes };
const defaultObjective = objective.value;
const catalog = [
  { id: "format", name: "JSON 格式化", description: "内置工具 · 格式化结构化文本", keys: "json formatter format geshihua", type: "text", icon: "braces" },
  { id: "validate", name: "JSON 校验", description: "内置工具 · 查找语法错误", keys: "json validate jiaoyan", type: "text", icon: "check2", tint: "neutral" },
  { id: "ocr", name: "OCR 文字识别", description: "兼容插件 · 从图片提取文字", keys: "ocrwenzishibie ocrwzsb", type: "image", icon: "image" },
  { id: "clipboard", name: "剪贴板历史", description: "内置工具 · 查看本机片段", keys: "clipboard jiantieban jtb", type: "", icon: "clipboard", tint: "amber" },
  { id: "timestamp", name: "时间戳换算", description: "内置工具 · 转换日期与时间戳", keys: "timestamp shijianchuo sjc", type: "", icon: "clock", tint: "neutral" },
  { id: "translate", name: "文本翻译", description: "内置工具 · 翻译所选文字", keys: "translate wenbenfanyi wbfy", type: "text", icon: "translate" },
  { id: "archive", name: "文件打包", description: "兼容插件 · 打开所选文件", keys: "archive wenjiandabao wjdb", type: "file", icon: "folder2-open" },
];
const fixtures = {
  text: { kind: "text", name: "验收备注", icon: "file-earmark-text", meta: "已附加文本", original: "  {\"版本\":\"1.0\",\"验收状态\":\"待确认\"}\n", query: "json" },
  file: { kind: "file", name: "release-notes.md 等 2 项", icon: "folder2-open", meta: "2 项文件", original: "1. release-notes.md\n2. design-check.png", query: "wjdb" },
  image: { kind: "image", name: "release-check.png", icon: "image", meta: "1 张图片", original: "release-check.png\nPNG · 示例附件", query: "wzsb" },
};
const layouts = {
  search: ["启动器", "输入命令名，按方向键选择，再按 Enter 打开。"],
  attachment: ["附件筛选", "切换文本、文件、图片。试试用 wzsb 找到 OCR，清空筛选词可查看全部候选。"],
  agent: ["Agent 工作区", "查看示例计划，再分别决定是否保存、发送。拒绝发送时，可以查看已生成的摘要。"],
  plugins: ["插件管理", "按名称查找插件，查看来源和权限。停用只影响示例列表。"],
};
const originalPlugins = [
  { id: "json-codec", title: "JSON 工具", version: "1.0.0", source: "aitools 内置", runtime: "Rust / Wasm", permission: "读取当前输入", builtin: true, available: true, enabled: true, icon: "braces" },
  { id: "ocr-new", title: "OCR 文字识别", version: "2.3.0", source: "已索引的 ZTools 插件目录", runtime: "兼容 WebView / preload", permission: "读取所选图片、使用插件数据", builtin: false, available: true, enabled: true, icon: "image" },
  { id: "batch-rename", title: "批量重命名", version: "1.4.2", source: "上次索引的本地插件目录", runtime: "兼容 WebView / preload", permission: "所选路径、文件写入（声明）", builtin: false, available: false, enabled: true, icon: "folder2-open" },
];

let scene = "search";
let lastLauncherScene = scene;
let searchValue = query.value;
let attachmentValue = fixtures.image.query;
let attachment = null;
let selection = 0;
let composing = false;
let visibleCommands = [];
let plugins = originalPlugins.map((plugin) => ({ ...plugin }));
let currentPlugin = "ocr-new";
let taskInputAttached = true;
let taskContext = defaultContext;
let taskPhase = "draft";
let chosenSteps = { save: true, send: true };
let gateTimer = 0;
let deadline = 0;
let saved = false;
let sent = false;

function icon(name) {
  const element = document.createElement("i");
  element.className = `icon i-${name}`;
  element.setAttribute("aria-hidden", "true");
  return element;
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

function chooseScene(next, focus = true) {
  if (scene === "search") searchValue = query.value;
  if (scene === "attachment") attachmentValue = query.value;
  scene = next;
  if (next === "attachment" && !attachment) attachment = { ...fixtures.image };
  document.querySelectorAll("[data-scene]").forEach((button) => {
    if (button.dataset.scene === next) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  });
  [sceneTitle.textContent, note.textContent] = layouts[next];
  const launcherVisible = next === "search" || next === "attachment";
  byId("launcher").hidden = !launcherVisible;
  byId("attachment-area").hidden = next !== "attachment";
  byId("work-area").hidden = next !== "agent";
  byId("plugin-area").hidden = next !== "plugins";
  if (launcherVisible) {
    lastLauncherScene = next;
    query.value = next === "attachment" ? attachmentValue : searchValue;
    query.placeholder = next === "attachment" ? "筛选匹配的命令" : "搜索应用、插件或指令";
    if (next === "attachment") updateAttachment();
    selection = 0;
    byId("command-output").hidden = true;
    renderCommands();
    if (focus) query.focus();
  }
  if (next === "agent") {
    renderTask();
    if (focus) (taskPhase === "save" || taskPhase === "send" ? byId("approval-title") : objective).focus();
  }
  if (next === "plugins") {
    renderPlugins();
    if (focus) byId("plugin-query").focus();
  }
}

function updateAttachment() {
  byId("attachment-title").textContent = attachment.name;
  byId("attachment-meta").textContent = attachment.meta;
  byId("attachment-icon").className = `icon i-${attachment.icon}`;
  document.querySelectorAll("[data-fixture]").forEach((button) => {
    button.setAttribute("aria-pressed", String(button.dataset.fixture === attachment.kind));
  });
}

function setAttachment(next, filter = "") {
  attachment = next;
  if (scene === "attachment") query.value = filter;
  attachmentValue = filter;
  chooseScene("attachment");
}

function openAgentFromLauncher() {
  if (taskPhase === "draft") {
    if (scene === "attachment" && attachment) {
      taskContext = attachment;
      taskInputAttached = true;
      objective.value = `根据附件「${attachment.name}」整理摘要。`;
    } else if (query.value.trim()) {
      taskInputAttached = false;
      objective.value = query.value;
    }
    resetTask();
  }
  chooseScene("agent");
}

function renderCommands() {
  const needle = query.value.trim().toLowerCase();
  const compact = needle.replace(/\s+/gu, "");
  const scoped = scene === "attachment" ? catalog.filter((command) => command.type === attachment.kind) : catalog;
  visibleCommands = scoped.filter((command) => command.name.toLowerCase().includes(needle) || command.keys.includes(compact));
  selection = Math.min(selection, Math.max(0, visibleCommands.length - 1));
  const list = byId("commands");
  list.replaceChildren(...visibleCommands.map((command, index) => {
    const row = element("button", "command-row");
    row.type = "button";
    row.id = `command-${command.id}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", String(selection === index));
    row.tabIndex = -1;
    const glyph = element("span", "row-icon");
    glyph.dataset.tint = command.tint ?? "green";
    glyph.append(icon(command.icon));
    const copy = element("span");
    copy.append(element("strong", "", command.name), element("small", "", command.description));
    row.append(glyph, copy, element("span", "shortcut", `⌘${index + 1}`));
    row.addEventListener("click", () => activateCommand(command));
    return row;
  }));
  if (visibleCommands.length) query.setAttribute("aria-activedescendant", `command-${visibleCommands[selection].id}`);
  else query.removeAttribute("aria-activedescendant");
  query.setAttribute("aria-expanded", String(visibleCommands.length > 0));
  byId("command-title").textContent = scene === "attachment" ? "匹配命令" : needle ? "搜索结果" : "常用命令";
  byId("command-count").textContent = `${visibleCommands.length} 个结果`;
  byId("no-results").hidden = visibleCommands.length > 0;
  byId("empty-hint").textContent = scene === "attachment" ? "附件已保留。可以换个筛选词。" : "换个命令名，或者在 Agent 里发起任务。";
}

function activateCommand(command) {
  byId("command-output").hidden = false;
  byId("command-output-title").textContent = `已选择 ${command.name}`;
  const original = scene === "attachment" ? attachment.original : "从命令列表打开。";
  byId("command-output-body").textContent = scene === "attachment" ? `附件交接示例\n${original}` : original;
}

query.addEventListener("compositionstart", () => { composing = true; });
query.addEventListener("compositionend", () => { composing = false; selection = 0; renderCommands(); });
query.addEventListener("input", () => {
  if (composing) return;
  selection = 0;
  byId("command-output").hidden = true;
  renderCommands();
});
query.addEventListener("keydown", (event) => {
  if (composing || event.isComposing || event.keyCode === 229) return;
  const count = visibleCommands.length;
  if ((event.key === "ArrowDown" || event.key === "ArrowUp") && count) {
    event.preventDefault();
    selection = (selection + (event.key === "ArrowDown" ? 1 : count - 1)) % count;
    renderCommands();
    byId(`command-${visibleCommands[selection].id}`).scrollIntoView({ block: "nearest" });
  } else if (event.key === "Enter" && count) {
    event.preventDefault();
    activateCommand(visibleCommands[selection]);
  } else if (event.key === "Tab" && !event.shiftKey) {
    event.preventDefault();
    openAgentFromLauncher();
  } else if ((event.metaKey || event.ctrlKey) && /^[1-9]$/.test(event.key)) {
    const chosen = visibleCommands[Number(event.key) - 1];
    if (chosen) { event.preventDefault(); activateCommand(chosen); }
  }
});

function attachFiles(files) {
  const kind = files.length === 1 && files[0].type.startsWith("image/") ? "image" : "file";
  const meta = kind === "image" ? "1 张图片" : `${files.length} 项文件`;
  const name = files.length === 1 ? files[0].name : `${files[0].name} 等 ${files.length} 项`;
  setAttachment({ ...fixtures[kind], name, meta, original: files.map((file) => file.name).join("\n") });
}

query.addEventListener("paste", (event) => {
  const files = Array.from(event.clipboardData?.files ?? []);
  const text = event.clipboardData?.getData("text/plain");
  if (composing) return;
  if (files.length) {
    event.preventDefault();
    attachFiles(files);
  } else if (!query.value.trim() && text?.trim()) {
    event.preventDefault();
    setAttachment({ ...fixtures.text, name: "剪贴板文本", original: text });
  }
});
byId("launcher").addEventListener("dragover", (event) => { if (event.dataTransfer.types.includes("Files")) event.preventDefault(); });
byId("launcher").addEventListener("drop", (event) => {
  const files = Array.from(event.dataTransfer?.files ?? []);
  if (files.length) { event.preventDefault(); attachFiles(files); }
});

function step(id, text, state = "") {
  byId(id).textContent = text;
  byId(id).dataset.state = state;
}

function renderTask() {
  const gate = taskPhase === "save" || taskPhase === "send";
  const finished = taskPhase === "result";
  byId("task-file").hidden = !taskInputAttached;
  byId("task-source-name").textContent = taskContext.name;
  byId("task-source-icon").className = `icon i-${taskContext.icon}`;
  byId("step-source").textContent = taskInputAttached ? `读取 ${taskContext.name}` : "使用当前输入";
  byId("restore-task-file").hidden = taskInputAttached;
  objective.readOnly = gate || finished;
  byId("task-plan").hidden = taskPhase === "draft";
  byId("start-plan").hidden = taskPhase !== "plan";
  byId("generate-plan").hidden = taskPhase !== "draft";
  byId("generate-plan").disabled = !objective.value.trim();
  byId("step-save").closest("li").hidden = !chosenSteps.save;
  byId("step-send").closest("li").hidden = !chosenSteps.send;
  byId("approval").hidden = !gate;
  byId("task-result").hidden = !finished;
  byId("remove-task-file").disabled = gate || finished;
  byId("restore-task-file").disabled = gate || finished;
}

function clearGateTimer() { clearInterval(gateTimer); }

function taskSummary() {
  return taskInputAttached ? taskContext.original : `当前任务\n${objective.value}`;
}

function resetTask() {
  clearGateTimer();
  saved = false;
  sent = false;
  taskPhase = "draft";
  byId("summary-content").hidden = true;
  byId("show-summary").textContent = "查看摘要";
  byId("task-feedback").textContent = "可先检查任务、输入和执行计划。";
  renderTask();
}

function gateFor(kind) {
  taskPhase = kind;
  const send = kind === "send";
  byId("approval").dataset.gate = kind;
  byId("approval-title").textContent = send ? "确认本次发送" : "确认保存文件";
  byId("approval-target").textContent = send ? "发送至 设计评审群 · 本次消息" : "新建 桌面 / 发布验收摘要.md · 本会话";
  byId("approval-preview").textContent = taskSummary();
  byId("approve").textContent = send ? "允许本次发送" : "允许保存";
  step(send ? "step-send" : "step-save", "等待确认", "pending");
  byId("task-feedback").textContent = "等待你的确认。";
  deadline = Date.now() + 120000;
  clearGateTimer();
  const refresh = () => {
    const remaining = Math.max(0, Math.ceil((deadline - Date.now()) / 1000));
    byId("approval-clock").textContent = `${remaining} 秒`;
    if (!remaining && (taskPhase === "save" || taskPhase === "send")) denyGate("expired");
  };
  refresh();
  gateTimer = setInterval(refresh, 1000);
  renderTask();
  byId("approval-title").focus();
}

function taskDone(reason) {
  clearGateTimer();
  taskPhase = "result";
  byId("result-title").textContent = reason === "done" ? "任务完成" : "已保留当前结果";
  const message = saved ? "摘要已保存到桌面。" : "摘要已生成，可在此查看。";
  const delivery = sent ? "消息已发送。" : chosenSteps.send ? "消息未发送。" : "";
  const timeout = reason === "expired" ? "确认已到期。" : "";
  byId("result-detail").textContent = timeout + message + delivery;
  byId("task-feedback").textContent = "本次演示已结束。";
  renderTask();
  if (scene === "agent") byId("result-title").focus();
}

function denyGate(reason) {
  const send = taskPhase === "send";
  if (taskPhase !== "save" && !send) return;
  step(send ? "step-send" : "step-save", reason === "expired" ? "已超时" : "已拒绝");
  if (!send && chosenSteps.send) step("step-send", "依赖未完成");
  taskDone(reason);
}

function approveGate(event) {
  // A double-click on Save must not also confirm the resulting Send step.
  if (event.detail > 1) return;
  if (Date.now() >= deadline) { denyGate("expired"); return; }
  if (taskPhase === "save") {
    saved = true;
    step("step-save", "已保存", "done");
    if (chosenSteps.send) gateFor("send");
    else taskDone("done");
  } else if (taskPhase === "send") {
    sent = true;
    step("step-send", "已发送", "done");
    taskDone("done");
  }
}

function renderPlugins(focusId) {
  const needle = byId("plugin-query").value.trim().toLowerCase();
  const visible = plugins.filter((plugin) => `${plugin.title} ${plugin.id}`.toLowerCase().includes(needle));
  if (!visible.some((plugin) => plugin.id === currentPlugin)) currentPlugin = visible[0]?.id ?? "";
  byId("plugin-list").replaceChildren(...visible.map((plugin) => {
    const button = element("button", "plugin-row");
    button.dataset.plugin = plugin.id;
    button.setAttribute("aria-pressed", String(plugin.id === currentPlugin));
    const glyph = element("span", "row-icon");
    glyph.append(icon(plugin.icon));
    const label = element("span");
    label.append(element("strong", "", plugin.title), element("small", "", plugin.builtin ? "内置工具" : plugin.available ? "兼容插件" : "来源不可用"));
    button.append(glyph, label);
    button.addEventListener("click", () => { currentPlugin = plugin.id; renderPlugins(plugin.id); });
    return button;
  }));
  const detail = byId("plugin-detail");
  detail.replaceChildren();
  const plugin = visible.find((item) => item.id === currentPlugin);
  if (!plugin) { detail.append(element("p", "muted", "没有找到插件。试试其他名称。")); return; }
  const title = element("div", "detail-title");
  const status = element("span", "plugin-status", !plugin.available ? "来源不可用" : plugin.enabled ? "已启用" : "已停用");
  if (!plugin.available) status.dataset.status = "warning";
  title.append(element("h4", "", plugin.title), status);
  const facts = element("dl");
  for (const [key, value] of [["版本", plugin.version], ["来源", plugin.source], ["运行方式", plugin.runtime], ["声明能力", plugin.permission]]) {
    facts.append(element("dt", "", key), element("dd", "", value));
  }
  const action = element("button", "button", plugin.builtin ? "内置插件" : plugin.enabled ? "停用" : "启用");
  action.disabled = plugin.builtin || (!plugin.available && !plugin.enabled);
  action.addEventListener("click", () => {
    plugin.enabled = !plugin.enabled;
    byId("plugin-feedback").textContent = `${plugin.title}${plugin.enabled ? "已启用" : "已停用"}。`;
    renderPlugins();
    const nextFocus = detail.querySelector("button:not(:disabled)") ?? byId("plugin-list").querySelector('[aria-pressed="true"]');
    nextFocus?.focus();
  });
  detail.append(title, facts, action);
  if (!plugin.available) detail.append(element("p", "plugin-note", "来源恢复并重新扫描后可启用。"));
  if (focusId) Array.from(byId("plugin-list").children).find((row) => row.dataset.plugin === focusId)?.focus();
}

document.querySelectorAll("[data-scene]").forEach((button) => button.addEventListener("click", () => chooseScene(button.dataset.scene)));
document.querySelectorAll("[data-fixture]").forEach((button) => button.addEventListener("click", () => setAttachment({ ...fixtures[button.dataset.fixture] }, fixtures[button.dataset.fixture].query)));
document.querySelectorAll(".back-to-launcher").forEach((button) => button.addEventListener("click", () => chooseScene(lastLauncherScene)));
byId("open-agent").addEventListener("click", openAgentFromLauncher);
byId("open-settings").addEventListener("click", () => chooseScene("plugins"));
byId("remove-attachment").addEventListener("click", () => { attachment = null; chooseScene("search"); });
byId("clear-query").addEventListener("click", () => { query.value = ""; renderCommands(); query.focus(); });
byId("close-preview").addEventListener("click", () => { byId("command-output").hidden = true; query.focus(); });
byId("theme").addEventListener("click", (event) => {
  const dark = document.documentElement.dataset.theme !== "dark";
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  event.currentTarget.setAttribute("aria-pressed", String(dark));
  event.currentTarget.setAttribute("aria-label", dark ? "切换浅色主题" : "切换深色主题");
  event.currentTarget.replaceChildren(icon(dark ? "sun" : "moon-stars"));
});
byId("reset").addEventListener("click", () => {
  if (scene === "agent") { objective.value = defaultObjective; taskInputAttached = true; taskContext = defaultContext; resetTask(); }
  else if (scene === "plugins") { plugins = originalPlugins.map((plugin) => ({ ...plugin })); currentPlugin = "ocr-new"; byId("plugin-query").value = ""; byId("plugin-feedback").textContent = "已索引 3 个示例插件。"; renderPlugins(); }
  else if (scene === "attachment") setAttachment({ ...fixtures.image }, fixtures.image.query);
  else { query.value = "json"; selection = 0; byId("command-output").hidden = true; renderCommands(); query.focus(); }
});
byId("remove-task-file").addEventListener("click", () => { taskInputAttached = false; resetTask(); });
byId("restore-task-file").addEventListener("click", () => { taskInputAttached = true; taskContext = defaultContext; resetTask(); });
objective.addEventListener("input", resetTask);
byId("generate-plan").addEventListener("click", () => {
  chosenSteps = { save: objective.value.includes("保存"), send: objective.value.includes("发送") };
  taskPhase = "plan";
  step("step-read", "待读取");
  step("step-save", "需确认");
  step("step-send", "需确认");
  renderTask();
  byId("start-plan").focus();
});
byId("start-plan").addEventListener("click", () => {
  step("step-read", "已读取", "done");
  if (chosenSteps.save) gateFor("save");
  else if (chosenSteps.send) gateFor("send");
  else taskDone("done");
});
byId("approve").addEventListener("click", approveGate);
byId("decline").addEventListener("click", () => denyGate("declined"));
byId("show-summary").addEventListener("click", (event) => {
  const summary = byId("summary-content");
  summary.hidden = !summary.hidden;
  summary.textContent = taskSummary();
  event.currentTarget.textContent = summary.hidden ? "查看摘要" : "收起摘要";
});
byId("plugin-query").addEventListener("input", () => renderPlugins());
byId("rescan").addEventListener("click", () => { byId("plugin-feedback").textContent = "扫描完成。批量重命名的来源仍不可用。"; });
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || composing || event.isComposing || event.keyCode === 229) return;
  if (scene === "agent" || scene === "plugins") { chooseScene(lastLauncherScene); return; }
  if (!byId("command-output").hidden) byId("command-output").hidden = true;
  else if (query.value) { query.value = ""; selection = 0; renderCommands(); }
  else if (scene === "attachment") { attachment = null; chooseScene("search"); }
});
renderCommands();
