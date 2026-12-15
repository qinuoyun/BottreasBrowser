import { describe, expect, it } from "vitest";
import type { Proxy } from "../platform/types";
import { parseProxies } from "./importProxies";

const parse = (text: string, existing: Proxy[] = []) => parseProxies(text, "http", existing);
const only = (text: string) => {
  const [line] = parse(text);
  if (!line || !("input" in line)) throw new Error(`没有解析成功：${JSON.stringify(line)}`);
  return line.input;
};

describe("代理导入", () => {
  it.each([
    ["1.2.3.4:8080", { scheme: "http", host: "1.2.3.4", port: 8080, username: null }],
    ["h.example:80:u:p:w", { host: "h.example", username: "u", password: "p:w" }],
    ["u:p@h.example:80", { host: "h.example", username: "u", password: "p" }],
    ["u:p@x@h.example:80", { username: "u", password: "p@x" }],
    ["h.example:80:u:p@x", { host: "h.example", username: "u", password: "p@x" }],
    ["socks5://u:p%40%3A@h.example:1080", { scheme: "socks5", password: "p@:" }],
    ["SOCKS5://h.example:1080#美国 1", { scheme: "socks5", name: "美国 1" }],
    ["https://h.example:443/", { scheme: "https", host: "h.example", port: 443 }],
    ["socks5://[2001:db8::1]:1080", { host: "2001:db8::1", port: 1080 }],
  ])("%s", (text, expected) => {
    expect(only(text)).toMatchObject(expected);
  });

  it("没写名称时用地址和端口", () => {
    expect(only("h.example:80").name).toBe("h.example:80");
  });

  it("跳过空行和注释，保留原来的行号", () => {
    expect(parse("\n# 美国\n\nh.example:80\r\n").map((l) => l.line)).toEqual([4]);
  });

  it("说明每一行的问题，不带出密码", () => {
    const lines = parse(
      ["h.example", "h.example:99999:u:hunter2", "ftp://u:hunter2@h.example:21", "随便写的"].join("\n"),
    );
    expect(lines.map((l) => ("problem" in l ? l.problem : "解析成功"))).toEqual([
      "缺少端口",
      "端口应为 1 到 65535",
      "不支持 ftp 协议，只支持 http、https 和 socks5",
      "缺少端口",
    ]);
    expect(JSON.stringify(lines)).not.toContain("hunter2");
  });

  it("标出与已有代理或前面的行重复的", () => {
    const existing = { scheme: "http", host: "a.example", port: 80, username: null } as Proxy;
    const lines = parse("a.example:80\nb.example:80\nB.example:80\nb.example:80:u:p", [existing]);
    expect(lines.map((l) => ("problem" in l ? [l.problem, l.skip] : "ok"))).toEqual([
      ["已经有这个代理", true],
      "ok",
      ["与第 2 行重复", true],
      "ok",
    ]);
  });
});
