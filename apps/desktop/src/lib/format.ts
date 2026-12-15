import type { ProxyError, Scheme } from "../platform/types";

const DAY = 24 * 60 * 60 * 1000;
/** 回收站保留时间，与核心的 TRASH_KEEP_MS 一致。 */
const TRASH_KEEP = 30 * DAY;

const regions = new Intl.DisplayNames("zh-CN", { type: "region", fallback: "code" });

export function countryName(code: string | null): string {
  if (!code) return "未知地区";
  return /^[A-Z]{2}$/.test(code) ? (regions.of(code) ?? code) : code;
}

export function timeAgo(time: number, now = Date.now()): string {
  const minutes = Math.floor((now - time) / 60_000);
  if (minutes < 1) return "刚刚";
  if (minutes < 60) return `${minutes} 分钟前`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} 小时前`;
  const days = Math.floor(minutes / (24 * 60));
  if (days < 30) return `${days} 天前`;
  return new Date(time).toLocaleDateString("zh-CN");
}

export function trashDaysLeft(deletedAt: number, now = Date.now()): number {
  return Math.max(0, Math.ceil((deletedAt + TRASH_KEEP - now) / DAY));
}

export function proxyErrorText(error: ProxyError): string {
  switch (error.kind) {
    case "auth":
      return "代理用户名或密码不正确";
    case "connect":
      return `连接不上代理：${error.detail}`;
    case "timeout":
      return "连接代理超时";
    case "refused":
      return `代理拒绝了请求：${error.detail}`;
  }
}

export function proxyAddress(proxy: { scheme: Scheme; host: string; port: number }): string {
  const host = proxy.host.includes(":") ? `[${proxy.host}]` : proxy.host;
  return `${proxy.scheme}://${host}:${proxy.port}`;
}

export function megabytes(bytes: number): string {
  return `${Math.round(bytes / 1024 / 1024)} MB`;
}
