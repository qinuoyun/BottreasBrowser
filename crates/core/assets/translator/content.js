// Bottreas 内置网页翻译内容脚本（优先走本地主控 AI 桥接，否则保留原文节点以便一键还原）。
(() => {
  const ORIGINALS = new WeakMap();
  const BRIDGE_URL = "__BOTTREAS_BRIDGE_URL__";

  function collectTextNodes() {
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        const parent = node.parentElement;
        if (!parent) return NodeFilter.FILTER_REJECT;
        const tag = parent.tagName;
        if (["SCRIPT", "STYLE", "NOSCRIPT", "CODE", "PRE", "TEXTAREA", "INPUT"].includes(tag)) {
          return NodeFilter.FILTER_REJECT;
        }
        const text = node.nodeValue?.trim() || "";
        return text.length >= 2 ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
      },
    });
    const nodes = [];
    let cur;
    while ((cur = walker.nextNode()) && nodes.length < 80) {
      nodes.push(cur);
    }
    return nodes;
  }

  async function translateBatch(texts, targetLang) {
    if (BRIDGE_URL && BRIDGE_URL.startsWith("http")) {
      const resp = await fetch(`${BRIDGE_URL}/ai/chat`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          messages: [
            {
              role: "user",
              content: `将以下 JSON 字符串数组逐条翻译为 ${targetLang}，严格只返回等长 JSON 字符串数组，不要解释：\n${JSON.stringify(texts)}`,
            },
          ],
        }),
      });
      if (resp.ok) {
        const data = await resp.json();
        const raw = (data.reply || "").trim();
        const start = raw.indexOf("[");
        const end = raw.lastIndexOf("]");
        if (start >= 0 && end > start) {
          const arr = JSON.parse(raw.slice(start, end + 1));
          if (Array.isArray(arr) && arr.length === texts.length) {
            return arr.map((x, i) => (typeof x === "string" ? x : texts[i]));
          }
        }
      }
    }
    throw new Error("请先在主控「AI 侧栏」设置中启用翻译模型");
  }

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.type !== "BOTTREAS_TRANSLATE") return;
    if (msg.action === "restore") {
      const nodes = collectTextNodes();
      let restored = 0;
      for (const n of nodes) {
        if (ORIGINALS.has(n)) {
          n.nodeValue = ORIGINALS.get(n);
          restored += 1;
        }
      }
      sendResponse({ ok: true, message: `已恢复 ${restored} 处原文` });
      return true;
    }
    if (msg.action === "translate") {
      (async () => {
        try {
          const nodes = collectTextNodes();
          if (nodes.length === 0) {
            sendResponse({ ok: true, message: "页面没有可翻译文本" });
            return;
          }
          const texts = nodes.map((n) => {
            if (!ORIGINALS.has(n)) ORIGINALS.set(n, n.nodeValue || "");
            return ORIGINALS.get(n);
          });
          const translated = await translateBatch(texts, msg.targetLang || "zh-CN");
          nodes.forEach((n, i) => {
            n.nodeValue = translated[i];
          });
          sendResponse({ ok: true, message: `已翻译 ${nodes.length} 处文本` });
        } catch (err) {
          sendResponse({ ok: false, message: String(err?.message || err) });
        }
      })();
      return true;
    }
  });
})();
