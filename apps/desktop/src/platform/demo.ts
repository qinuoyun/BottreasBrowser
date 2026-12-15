import type { MemoryData } from "./memory";
import { sampleOverview } from "./sample";

/** 演示数据。域名和地址都取自文档专用范围，不指向真实服务。 */
export function demoData(now = Date.now()): MemoryData {
  const hour = 60 * 60 * 1000;
  const day = 24 * hour;

  const proxy = (
    id: string,
    name: string,
    host: string,
    port: number,
    scheme: "http" | "https" | "socks5",
    exit: [string, string] | null,
  ) => ({
    id,
    name,
    scheme,
    host,
    port,
    username: "bottreas",
    updated_at: now - 20 * day,
    last_check_at: exit ? now - 3 * hour : null,
    last_exit_ip: exit?.[0] ?? null,
    last_exit_country: exit?.[1] ?? null,
  });

  const env = (
    index: number,
    name: string,
    color: string,
    group_id: string | null,
    proxy_id: string | null,
    tags: string[],
    more: { note?: string; started?: number | null; deleted?: number } = {},
  ) => ({
    id: `env-${index}`,
    name,
    color,
    group_id,
    note: more.note ?? "",
    proxy_id,
    start_url: null,
    tags,
    kernel_major: 160,
    created_at: now - (60 - index) * day,
    last_started_at: more.started === null ? null : now - (more.started ?? index * 5) * hour,
    deleted_at: more.deleted === undefined ? null : now - more.deleted * day,
  });

  return {
    groups: [
      { id: "g-home", name: "家居品牌", sort: 1 },
      { id: "g-pet", name: "宠物品牌", sort: 2 },
      { id: "g-social", name: "社交媒体", sort: 3 },
    ],
    proxies: [
      proxy("p-us", "美国 1", "us-1.proxy.example", 1080, "socks5", ["203.0.113.24", "US"]),
      proxy("p-us2", "美国 2", "us-2.proxy.example", 1080, "socks5", ["203.0.113.87", "US"]),
      proxy("p-de", "德国", "de.proxy.example", 8443, "https", ["198.51.100.16", "DE"]),
      proxy("p-jp", "日本", "jp.proxy.example", 3128, "http", ["198.51.100.142", "JP"]),
      proxy("p-sg", "新加坡备用", "sg.proxy.example", 3128, "http", null),
    ],
    environments: [
      env(1, "木里家居 美国站", "#4F7CFF", "g-home", "p-us", ["店铺", "美国"], { started: 2 }),
      env(2, "木里家居 德国站", "#E5484D", "g-home", "p-de", ["店铺", "欧洲"], { started: 2 }),
      env(3, "木里家居 日本站", "#12A594", "g-home", "p-jp", ["店铺", "日本"], { started: 3 }),
      env(4, "木里家居 独立站后台", "#8E4EC6", "g-home", null, ["后台"], { note: "只在办公室用" }),
      env(5, "团团宠物 美国站", "#F76B15", "g-pet", "p-us2", ["店铺", "美国"]),
      env(6, "团团宠物 德国站", "#E5484D", "g-pet", "p-de", ["店铺", "欧洲"]),
      env(7, "团团宠物 客服", "#FFB224", "g-pet", "p-us2", ["客服"]),
      env(8, "团团宠物 新加坡站", "#30A46C", "g-pet", "p-sg", ["店铺"], { started: null }),
      env(9, "木里家居 短视频", "#D6409F", "g-social", "p-us", ["内容"]),
      env(10, "团团宠物 图文", "#0090FF", "g-social", "p-us2", ["内容"]),
      env(11, "品牌总部邮箱", "#6E6E73", null, null, [], { started: 30 }),
      env(12, "旧店铺（已关闭）", "#6E6E73", "g-home", "p-us", ["店铺"], { deleted: 4 }),
      env(13, "活动页测试", "#4F7CFF", null, null, [], { deleted: 27 }),
    ],
    states: { "env-1": "running", "env-2": "running", "env-3": "crashed", "env-4": "running" },
    overviews: {
      "env-1": sampleOverview(true, now - 2 * hour),
      "env-2": sampleOverview(true, now - 2 * day, true),
      "env-4": sampleOverview(false, now - 20 * hour),
    },
  };
}
