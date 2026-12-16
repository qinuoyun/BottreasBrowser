import { spawn } from "node:child_process"
import { once } from "node:events"
import { mkdtemp, rm } from "node:fs/promises"
import http from "node:http"
import net from "node:net"
import os from "node:os"
import path from "node:path"
import { createInterface } from "node:readline"

const root = path.resolve(import.meta.dirname, "..")

/** 启动 API 示例程序，返回带令牌的调用函数。 */
export async function startApi(checkUrl) {
  const dir = await mkdtemp(path.join(os.tmpdir(), "bottreas-e2e-"))
  const bin = path.join(root, "target/debug/examples/serve")
  const child = spawn(bin, [dir], {
    env: { ...process.env, BOTTREAS_CHECK_URL: checkUrl },
    stdio: ["ignore", "pipe", "inherit"],
  })
  // 程序不存在时在这里报出 ENOENT；不等的话会成为未捕获异常，Node 24 可能直接崩溃。
  await once(child, "spawn")
  const [line] = await once(createInterface(child.stdout), "line")
  const { port, token } = JSON.parse(line)
  const call = async (method, route, body) => {
    const response = await fetch(`http://127.0.0.1:${port}${route}`, {
      method,
      headers: { Authorization: `Bearer ${token}` },
      body: body && JSON.stringify(body),
    })
    const text = await response.text()
    return { status: response.status, body: text ? JSON.parse(text) : undefined }
  }
  const stop = async () => {
    child.kill("SIGINT")
    if (child.exitCode === null) await once(child, "exit")
    await rm(dir, { recursive: true, force: true, maxRetries: 5 })
  }
  return { call, stop, child }
}

/**
 * 网页服务：标题是访问时用的域名；也回答出口检测。
 * `/webdriver` 的页面一打开就报告 navigator.webdriver，之后不断重报，记在 `server.reports`。
 */
export async function startWeb() {
  const reports = []
  const server = http.createServer((request, response) => {
    if (request.headers.host === "exit-check.invalid") {
      response.setHeader("content-type", "application/json")
      return response.end(JSON.stringify({ ip: "203.0.113.9", country: "HK" }))
    }
    const url = new URL(request.url, "http://web")
    if (url.pathname === "/report") {
      reports.push({ host: request.headers.host, value: url.searchParams.get("value") })
      return response.end()
    }
    response.setHeader("content-type", "text/html")
    if (url.pathname === "/webdriver") {
      return response.end(`<script>
        const report = () => fetch("/report?value=" + navigator.webdriver)
        report()
        setInterval(report, 100)
      </script>`)
    }
    response.end(`<title>${request.headers.host}</title>`)
  })
  server.listen(0, "127.0.0.1")
  await once(server, "listening")
  server.reports = reports
  return server
}

/** HTTP CONNECT 代理：记录收到的目标；`*.test` 和检测域名转到网页服务，其余拒绝。 */
export async function startProxy(web) {
  const seen = []
  const sockets = new Set()
  const server = http.createServer()
  server.on("connection", (socket) => {
    sockets.add(socket)
    socket.on("close", () => sockets.delete(socket))
  })
  server.on("connect", (request, socket) => {
    seen.push(request.url)
    socket.on("error", () => {})
    const host = request.url.split(":")[0]
    if (!host.endsWith(".test") && host !== "exit-check.invalid") {
      return socket.end("HTTP/1.1 502 Blocked\r\n\r\n")
    }
    const remote = net.connect(web.address().port, "127.0.0.1", () => {
      socket.write("HTTP/1.1 200 OK\r\n\r\n")
      socket.pipe(remote).pipe(socket)
    })
    remote.on("error", () => socket.destroy())
    socket.on("close", () => remote.destroy())
  })
  server.listen(0, "127.0.0.1")
  await once(server, "listening")
  const kill = () => {
    server.close()
    for (const socket of sockets) socket.destroy()
  }
  return { port: server.address().port, seen, kill }
}
