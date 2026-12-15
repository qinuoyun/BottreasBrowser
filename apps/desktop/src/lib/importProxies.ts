import type { ProxyInput, Scheme } from "../platform/types";
import { checkProxyInput } from "../platform/validate";

export type ImportLine =
  | { line: number; input: ProxyInput }
  /** skip 表示重复，不算错误。problem 不能带出原文，里面可能有密码。 */
  | { line: number; problem: string; skip: boolean };

type Target = Pick<ProxyInput, "scheme" | "host" | "port" | "username">;

const SCHEMES: readonly string[] = ["http", "https", "socks5"];

/**
 * 每行一个代理。支持：
 * 主机:端口、主机:端口:用户名:密码、用户名:密码@主机:端口，
 * 前面可加 协议://，后面可加 #名称。
 */
export function parseProxies(
  text: string,
  defaultScheme: Scheme,
  existing: readonly Target[],
): ImportLine[] {
  const known = new Set(existing.map(keyOf));
  const seen = new Map<string, number>();
  const result: ImportLine[] = [];

  text.split(/\r?\n/).forEach((raw, index) => {
    const content = raw.trim();
    if (!content || content.startsWith("#")) return;
    const line = index + 1;
    const parsed = parseLine(content, defaultScheme);
    if (typeof parsed === "string") {
      result.push({ line, problem: parsed, skip: false });
      return;
    }
    const key = keyOf(parsed);
    const earlier = seen.get(key);
    if (known.has(key)) result.push({ line, problem: "已经有这个代理", skip: true });
    else if (earlier) result.push({ line, problem: `与第 ${earlier} 行重复`, skip: true });
    else {
      seen.set(key, line);
      result.push({ line, input: parsed });
    }
  });
  return result;
}

function keyOf({ scheme, host, port, username }: Target): string {
  return JSON.stringify([scheme, host.toLowerCase(), port, username ?? ""]);
}

/** 返回代理，或者问题说明。 */
function parseLine(content: string, defaultScheme: Scheme): ProxyInput | string {
  const url = /^([a-z][a-z0-9+.-]*):\/\/(.*)$/i.exec(content);
  const scheme = url?.[1]?.toLowerCase() ?? defaultScheme;
  if (!SCHEMES.includes(scheme)) return `不支持 ${scheme} 协议，只支持 http、https 和 socks5`;

  let rest = url?.[2] ?? content;
  let name = "";
  // 密码里可能有 #，所以名称从主机之后找：只有最后一段前面是端口时才算。
  const named = /^(.*:\d+\/?)\s*#(.*)$/.exec(rest);
  if (named) {
    rest = named[1] ?? "";
    name = named[2]?.trim() ?? "";
  }
  rest = rest.replace(/\/$/, "");

  const parts = splitAuthFirst(rest, url !== null) ?? splitHostFirst(rest);
  if (typeof parts === "string") return parts;
  const input: ProxyInput = {
    name: name || `${parts.host}:${parts.port}`,
    scheme: scheme as Scheme,
    host: parts.host,
    port: parts.port,
    username: parts.username || null,
    ...(parts.password ? { password: parts.password } : {}),
  };
  return checkProxyInput(input)?.message ?? input;
}

interface Parts {
  host: string;
  port: number;
  username: string;
  password: string;
}

/** 用户名:密码@主机:端口。@ 后面不是“主机:端口”时返回 null，交给另一种写法。 */
function splitAuthFirst(rest: string, encoded: boolean): Parts | null {
  const at = rest.lastIndexOf("@");
  if (at < 0) return null;
  const target = splitHostFirst(rest.slice(at + 1));
  if (typeof target === "string" || target.username) return null;
  const auth = rest.slice(0, at);
  const colon = auth.indexOf(":");
  const decode = encoded ? decodePart : (value: string) => value;
  return {
    ...target,
    username: decode(colon < 0 ? auth : auth.slice(0, colon)),
    password: decode(colon < 0 ? "" : auth.slice(colon + 1)),
  };
}

/** 主机:端口[:用户名:密码]，IPv6 地址要写在方括号里。 */
function splitHostFirst(rest: string): Parts | string {
  const match = /^(?:\[([^\]]+)\]|([^:]*)):([^:]*)(?::([^:]*)(?::(.*))?)?$/.exec(rest);
  if (!match) return "缺少端口";
  const [, ipv6, plain, portText = "", username = "", password = ""] = match;
  const host = ipv6 ?? plain ?? "";
  if (!portText) return "缺少端口";
  if (!/^\d{1,5}$/.test(portText)) return "端口应为 1 到 65535";
  return { host, port: Number(portText), username, password };
}

/** 密码里可能有没编码的 %，解不开就按原样用。 */
function decodePart(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}
