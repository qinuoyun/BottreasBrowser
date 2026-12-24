const langEl = document.getElementById("lang");
const statusEl = document.getElementById("status");

chrome.storage?.local?.get(["targetLang"], (res) => {
  if (res?.targetLang) langEl.value = res.targetLang;
});

langEl.addEventListener("change", () => {
  chrome.storage?.local?.set({ targetLang: langEl.value });
});

async function sendToActive(action) {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab?.id) return;
  statusEl.textContent = action === "translate" ? "正在翻译…" : "正在恢复…";
  chrome.tabs.sendMessage(
    tab.id,
    { type: "BOTTREAS_TRANSLATE", action, targetLang: langEl.value },
    (resp) => {
      if (chrome.runtime.lastError) {
        statusEl.textContent = "当前页面不支持翻译";
        return;
      }
      statusEl.textContent = resp?.message || "完成";
    },
  );
}

document.getElementById("translate").addEventListener("click", () => sendToActive("translate"));
document.getElementById("restore").addEventListener("click", () => sendToActive("restore"));
