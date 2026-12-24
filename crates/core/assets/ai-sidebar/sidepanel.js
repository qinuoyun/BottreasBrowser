const messagesEl = document.getElementById("messages");
const statusBar = document.getElementById("statusBar");
const envNameEl = document.getElementById("envName");
const promptInput = document.getElementById("promptInput");
const sendBtn = document.getElementById("sendBtn");
const stopBtn = document.getElementById("stopBtn");
const includePageEl = document.getElementById("includePage");
const agentModeEl = document.getElementById("agentMode");

let bridgeUrl = "";
let history = [];
let abortController = null;

function appendMessage(role, text) {
  const div = document.createElement("div");
  div.className = `msg ${role}`;
  div.textContent = text;
  messagesEl.appendChild(div);
  messagesEl.scrollTop = messagesEl.scrollHeight;
  return div;
}

function setBusy(busy, label = "") {
  sendBtn.disabled = busy;
  stopBtn.hidden = !busy;
  statusBar.textContent = label;
}

async function init() {
  try {
    const resp = await fetch(chrome.runtime.getURL("config.json"));
    const cfg = await resp.json();
    bridgeUrl = cfg.bridge_url;
    envNameEl.textContent = cfg.env_name || "Bottreas 环境";
    const st = await fetch(`${bridgeUrl}/ai/status`);
    if (st.ok) {
      const info = await st.json();
      envNameEl.textContent = `${cfg.env_name} · ${info.model}`;
      if (!info.has_api_key && !info.base_url.includes("127.0.0.1") && !info.base_url.includes("localhost")) {
        appendMessage("system", "尚未在主控「设置 → AI 侧栏」配置 API Key，配置后即可对话。");
      }
      const mcpResp = await fetch(`${bridgeUrl}/ai/mcp-tools`).catch(() => null);
      if (mcpResp?.ok) {
        const { tools } = await mcpResp.json();
        if (Array.isArray(tools) && tools.length > 0) {
          appendMessage("system", `已挂载通用 MCP 工具 ${tools.length} 项：${tools.map((t) => `${t.server_name}/${t.name}`).slice(0, 6).join("、")}`);
        }
      }
    }
  } catch (err) {
    appendMessage("error", `无法连接 Bottreas 主控 AI 桥接：${err.message}`);
  }
}

async function getActiveTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

async function capturePageContext(withElements = false) {
  const tab = await getActiveTab();
  if (!tab || !tab.id || !tab.url || /^(chrome|edge|about):/i.test(tab.url)) {
    return null;
  }
  const [{ result }] = await chrome.scripting.executeScript({
    target: { tabId: tab.id },
    args: [withElements],
    func: (collectElements) => {
      const title = document.title || "";
      const url = location.href;
      const bodyText = (document.body?.innerText || "").replace(/\s+/g, " ").trim().slice(0, 8000);
      let elements = [];
      if (collectElements) {
        const nodes = Array.from(
          document.querySelectorAll("a[href], button, input, textarea, select, [role='button']"),
        );
        let idx = 1;
        for (const el of nodes) {
          const rect = el.getBoundingClientRect();
          if (rect.width < 4 || rect.height < 4) continue;
          const id = `b${idx++}`;
          el.setAttribute("data-bottreas-ai-id", id);
          const label = (
            el.innerText ||
            el.getAttribute("aria-label") ||
            el.getAttribute("placeholder") ||
            el.getAttribute("name") ||
            el.tagName
          )
            .replace(/\s+/g, " ")
            .trim()
            .slice(0, 60);
          elements.push({ id, tag: el.tagName.toLowerCase(), type: el.type || "", label });
          if (elements.length >= 60) break;
        }
      }
      return { title, url, text: bodyText, elements };
    },
  });
  return { tabId: tab.id, ...result };
}

async function executePageAction(tabId, action) {
  if (action.type === "navigate" && typeof action.url === "string" && /^https?:\/\//.test(action.url)) {
    await chrome.tabs.update(tabId, { url: action.url });
    await new Promise((r) => setTimeout(r, 1500));
    return `已跳转到 ${action.url}`;
  }
  const [{ result }] = await chrome.scripting.executeScript({
    target: { tabId },
    args: [action],
    func: (act) => {
      if (act.type === "scroll") {
        window.scrollBy({ top: Number(act.delta_y) || 500, behavior: "smooth" });
        return "已滚动页面";
      }
      const el = document.querySelector(`[data-bottreas-ai-id="${CSS.escape(String(act.target || ""))}"]`);
      if (!el) return `未找到目标元素 ${act.target}`;
      el.scrollIntoView({ block: "center" });
      if (act.type === "click") {
        el.click();
        return `已点击 ${act.target}`;
      }
      if (act.type === "type") {
        el.focus();
        el.value = String(act.text ?? "");
        el.dispatchEvent(new Event("input", { bubbles: true }));
        el.dispatchEvent(new Event("change", { bubbles: true }));
        return `已在 ${act.target} 输入内容`;
      }
      return `不支持的操作：${act.type}`;
    },
  });
  await new Promise((r) => setTimeout(r, 700));
  return result;
}

async function callAi(messages, signal) {
  const resp = await fetch(`${bridgeUrl}/ai/chat`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ messages }),
    signal,
  });
  const data = await resp.json().catch(() => ({}));
  if (!resp.ok) {
    throw new Error(data.message || data.error?.message || `HTTP ${resp.status}`);
  }
  if (Array.isArray(data.tool_traces) && data.tool_traces.length > 0) {
    const summary = data.tool_traces
      .map((t) => `${t.server_name}/${t.tool_name}${t.is_error ? "(失败)" : ""}`)
      .join(" → ");
    appendMessage("system", `已调用 MCP 工具：${summary}`);
  }
  return data.content;
}

async function runAgent(userGoal) {
  appendMessage("user", userGoal);
  abortController = new AbortController();
  setBusy(true, "正在读取页面元素并规划操作…");
  const steps = [];
  try {
    for (let step = 1; step <= 6; step++) {
      if (abortController.signal.aborted) break;
      const ctx = await capturePageContext(true);
      if (!ctx) {
        appendMessage("error", "当前标签页为浏览器内部页，无法执行网页操作。");
        return;
      }
      const prompt = [
        `用户目标：${userGoal}`,
        `当前页面：${ctx.title} (${ctx.url})`,
        `已完成步骤：${steps.length ? steps.join(" -> ") : "无"}`,
        `可交互元素（JSON）：${JSON.stringify(ctx.elements)}`,
        `页面正文节选：${ctx.text.slice(0, 2500)}`,
        '请只返回一个 JSON 对象（不要加代码块标记），格式为：{"type":"click"|"type"|"scroll"|"navigate"|"done","target":"b1","text":"","url":"","delta_y":500,"reason":"简短中文说明","answer":"当 type=done 时给用户的最终答复"}',
      ].join("\n");
      setBusy(true, `第 ${step} 步：思考下一步操作…`);
      const raw = await callAi([{ role: "user", content: prompt }], abortController.signal);
      const match = raw.match(/\{[\s\S]*\}/);
      if (!match) {
        appendMessage("assistant", raw);
        return;
      }
      const act = JSON.parse(match[0]);
      if (act.type === "done") {
        appendMessage("assistant", act.answer || act.reason || "操作已完成。");
        return;
      }
      const outcome = await executePageAction(ctx.tabId, act);
      const note = `步骤 ${step}：${act.reason || act.type}（${outcome}）`;
      steps.push(note);
      appendMessage("system", note);
    }
    appendMessage("system", "已达到单轮最大操作步数（6 步），如需继续请再次发送指令。");
  } catch (err) {
    if (err.name === "AbortError") appendMessage("system", "已手动停止操作。");
    else appendMessage("error", `操作失败：${err.message}`);
  } finally {
    abortController = null;
    setBusy(false, "");
  }
}

async function sendChat(text) {
  if (!text.trim()) return;
  if (agentModeEl.checked) {
    await runAgent(text.trim());
    return;
  }
  appendMessage("user", text.trim());
  abortController = new AbortController();
  setBusy(true, "思考中…");
  try {
    let enriched = text.trim();
    if (includePageEl.checked) {
      const ctx = await capturePageContext(false);
      if (ctx) {
        enriched = `【当前网页】标题：${ctx.title}\n地址：${ctx.url}\n正文节选：\n${ctx.text}\n\n【用户问题】\n${text.trim()}`;
      }
    }
    const payload = [...history, { role: "user", content: enriched }];
    const reply = await callAi(payload, abortController.signal);
    history.push({ role: "user", content: text.trim() }, { role: "assistant", content: reply });
    if (history.length > 20) history = history.slice(-20);
    appendMessage("assistant", reply);
  } catch (err) {
    if (err.name === "AbortError") appendMessage("system", "已停止生成。");
    else appendMessage("error", `请求失败：${err.message}`);
  } finally {
    abortController = null;
    setBusy(false, "");
  }
}

document.getElementById("chatForm").addEventListener("submit", (event) => {
  event.preventDefault();
  const text = promptInput.value;
  promptInput.value = "";
  void sendChat(text);
});

promptInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    document.getElementById("chatForm").requestSubmit();
  }
});

stopBtn.addEventListener("click", () => abortController?.abort());
document.getElementById("clearBtn").addEventListener("click", () => {
  history = [];
  messagesEl.innerHTML = "";
});
document.getElementById("summarizeBtn").addEventListener("click", () => {
  includePageEl.checked = true;
  agentModeEl.checked = false;
  void sendChat("请用简洁的中文总结当前网页的核心内容，分 3-5 条列出。");
});
document.getElementById("extractBtn").addEventListener("click", () => {
  includePageEl.checked = true;
  agentModeEl.checked = false;
  void sendChat("请提取当前网页中的关键数据、重要结论和待关注信息。");
});

void init();
