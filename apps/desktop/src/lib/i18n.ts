import { useSyncExternalStore } from "react";

export type LocaleCode = "zh-CN" | "zh-TW" | "en" | "ja" | "ko" | "ru" | "vi";

export const LOCALES: { code: LocaleCode; label: string }[] = [
  { code: "zh-CN", label: "简体中文" },
  { code: "zh-TW", label: "繁體中文" },
  { code: "en", label: "English" },
  { code: "ja", label: "日本語" },
  { code: "ko", label: "한국어" },
  { code: "ru", label: "Русский" },
  { code: "vi", label: "Tiếng Việt" },
];

const MESSAGES: Record<LocaleCode, Record<string, string>> = {
  "zh-CN": {
    "nav.environments": "环境",
    "nav.proxies": "代理",
    "nav.groups": "分组",
    "nav.extensions": "扩展",
    "nav.automation": "自动化",
    "nav.trash": "回收站",
    "nav.settings": "设置",
    "app.title": "BottreasBrowser",
  },
  "zh-TW": {
    "nav.environments": "環境",
    "nav.proxies": "代理",
    "nav.groups": "分組",
    "nav.extensions": "擴充功能",
    "nav.automation": "自動化",
    "nav.trash": "資源回收筒",
    "nav.settings": "設定",
    "app.title": "BottreasBrowser",
  },
  en: {
    "nav.environments": "Environments",
    "nav.proxies": "Proxies",
    "nav.groups": "Groups",
    "nav.extensions": "Extensions",
    "nav.automation": "Automation",
    "nav.trash": "Trash",
    "nav.settings": "Settings",
    "app.title": "BottreasBrowser",
  },
  ja: {
    "nav.environments": "環境",
    "nav.proxies": "プロキシ",
    "nav.groups": "グループ",
    "nav.extensions": "拡張機能",
    "nav.automation": "自動化",
    "nav.trash": "ゴミ箱",
    "nav.settings": "設定",
    "app.title": "BottreasBrowser",
  },
  ko: {
    "nav.environments": "환경",
    "nav.proxies": "프록시",
    "nav.groups": "그룹",
    "nav.extensions": "확장 프로그램",
    "nav.automation": "자동화",
    "nav.trash": "휴지통",
    "nav.settings": "설정",
    "app.title": "BottreasBrowser",
  },
  ru: {
    "nav.environments": "Профили",
    "nav.proxies": "Прокси",
    "nav.groups": "Группы",
    "nav.extensions": "Расширения",
    "nav.automation": "Автоматизация",
    "nav.trash": "Корзина",
    "nav.settings": "Настройки",
    "app.title": "BottreasBrowser",
  },
  vi: {
    "nav.environments": "Môi trường",
    "nav.proxies": "Proxy",
    "nav.groups": "Nhóm",
    "nav.extensions": "Tiện ích",
    "nav.automation": "Tự động hóa",
    "nav.trash": "Thùng rác",
    "nav.settings": "Cài đặt",
    "app.title": "BottreasBrowser",
  },
};

const STORAGE_KEY = "bottreas-locale";
const listeners = new Set<() => void>();
let currentLocale: LocaleCode = readInitialLocale();

function readInitialLocale(): LocaleCode {
  try {
    const saved = localStorage.getItem(STORAGE_KEY) as LocaleCode | null;
    if (saved && saved in MESSAGES) return saved;
  } catch {
    // ignore storage errors in restricted environments
  }
  return "zh-CN";
}

export function setLocale(code: LocaleCode) {
  if (!(code in MESSAGES) || code === currentLocale) return;
  currentLocale = code;
  try {
    localStorage.setItem(STORAGE_KEY, code);
  } catch {
    // ignore
  }
  document.documentElement.lang = code;
  listeners.forEach((l) => l());
}

export function useLocale(): LocaleCode {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => currentLocale,
  );
}

export function t(key: string, locale: LocaleCode = currentLocale): string {
  return MESSAGES[locale]?.[key] ?? MESSAGES["zh-CN"][key] ?? key;
}
