import type { EnvInput, ProxyInput } from "./types";

/** 与 crates/core/src/model.rs 的校验一致。返回出错的字段和说明，没有问题时返回 null。 */
export type Problem<Field> = { field: Field; message: string } | null;

export function checkEnvInput(input: EnvInput): Problem<"name" | "color" | "start_url"> {
  if (!input.name.trim() || [...input.name].length > 64) {
    return { field: "name", message: "环境名称应为 1 到 64 个字" };
  }
  if (!/^#[0-9a-f]{6}$/i.test(input.color)) {
    return { field: "color", message: "颜色应写成 #RRGGBB" };
  }
  if (input.start_url !== null && !/^https?:\/\//.test(input.start_url)) {
    return { field: "start_url", message: "启动页只支持 http 和 https 地址" };
  }
  return null;
}

export function checkProxyInput(
  input: ProxyInput,
): Problem<"name" | "host" | "port" | "username" | "password"> {
  if (!input.name.trim()) return { field: "name", message: "代理名称不能为空" };
  // eslint-disable-next-line no-control-regex
  if (!input.host || /[\s\u0000-\u001f\u007f/@?#]/.test(input.host)) {
    return { field: "host", message: "代理地址不正确" };
  }
  if (!Number.isInteger(input.port) || input.port < 1 || input.port > 65535) {
    return { field: "port", message: "端口应为 1 到 65535" };
  }
  for (const field of ["username", "password"] as const) {
    if (new TextEncoder().encode(input[field] ?? "").length > 255) {
      return { field, message: "代理用户名和密码不能超过 255 字节" };
    }
  }
  return null;
}

export function isHttpUrl(value: string): boolean {
  return /^https?:\/\//.test(value) && URL.canParse(value);
}
