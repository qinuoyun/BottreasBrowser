import assert from "node:assert/strict"
import { after, before, test } from "node:test"
import { chromium } from "playwright-core"
import { startApi, startProxy, startWeb } from "./harness.mjs"

let api, web, proxy

before(async () => {
  web = await startWeb()
  proxy = await startProxy(web)
  api = await startApi("http://exit-check.invalid/")
})

after(async () => {
  await api?.stop()
  proxy?.kill()
  web?.close()
  web?.closeAllConnections()
})

async function createEnvironment(name) {
  const input = { name: `${name} 代理`, scheme: "http", host: "127.0.0.1", port: proxy.port }
  const created = await api.call("POST", "/v1/proxies", input)
  const env = await api.call("POST", "/v1/environments", { name, proxy_id: created.body.id })
  return `/v1/environments/${env.body.id}`
}

async function open(url) {
  const browser = await chromium.connectOverCDP(url)
  const context = browser.contexts()[0]
  return { browser, context, page: context.pages()[0] ?? (await context.newPage()) }
}

test("Playwright 能操作环境，断开后能重连，拦截不会残留", async () => {
  const env = await createEnvironment("自动化")
  const started = await api.call("POST", `${env}/start`)
  assert.equal(started.status, 200, JSON.stringify(started.body))
  const url = started.body.cdp_url

  const first = await open(url)
  await first.page.goto("http://shop.test/")
  assert.equal(await first.page.title(), "shop.test")
  await assert.rejects(chromium.connectOverCDP(url), /409/)

  // 故意留下一个永远不放行的拦截，然后断开。
  await first.page.route("**/*", () => {})
  first.page.goto("http://shop.test/stuck").catch(() => {})
  await first.page.waitForTimeout(300)
  await first.browser.close()

  const second = await retry(() => open(url))
  await second.page.goto("http://shop.test/again", { timeout: 10_000 })
  assert.equal(await second.page.title(), "shop.test")
  await second.browser.close()

  const stopped = await api.call("POST", `${env}/stop`)
  assert.equal(stopped.body.state, "stopped")
  await assert.rejects(chromium.connectOverCDP(url), /401/)
})

test("绑定代理的环境不会通过 WebRTC 暴露本机地址", async () => {
  const direct = await api.call("POST", "/v1/environments", { name: "直连" })
  const proxied = await createEnvironment("WebRTC")
  // 直连环境作对照：它应该有 UDP 候选地址，否则说明这个测试什么也没测到。
  assert.ok((await udpCandidates(`/v1/environments/${direct.body.id}`)).length > 0)
  assert.deepEqual(await udpCandidates(proxied), [])
})

test("只在脚本连接期间标明受自动化控制", async () => {
  const env = await createEnvironment("标记")
  const patched = await api.call("PATCH", env, { start_url: "http://manual.test/webdriver" })
  assert.equal(patched.status, 200, JSON.stringify(patched.body))
  const started = await api.call("POST", `${env}/start`)
  assert.equal(started.status, 200, JSON.stringify(started.body))

  // 没有脚本连接时，是人在使用。
  assert.equal(await reported("manual.test"), "false")

  const { browser, context } = await open(started.body.cdp_url)
  assert.equal(await reported("manual.test"), "true")
  // 新开的页面、其中其他网站的 iframe，以及弹出的窗口，从第一行脚本起就是 true。
  const page = await context.newPage()
  await page.goto("http://first.test/webdriver")
  await page.goto("http://second.test/webdriver")
  await page.evaluate(() => {
    const frame = document.createElement("iframe")
    frame.src = "http://frame.test/webdriver"
    document.body.append(frame)
  })
  assert.equal(await reported("frame.test"), "true")
  // 分两次打开：一次操作只能弹出一个窗口，多的会被浏览器拦下。
  await page.evaluate(() => {
    window.open("http://popup.test/webdriver", "_blank", "popup,width=400,height=300")
  })
  assert.equal(await reported("popup.test"), "true")
  await page.evaluate(() => {
    window.open("http://noopener.test/webdriver", "_blank", "noopener")
  })
  assert.equal(await reported("noopener.test"), "true")
  const opened = ["first.test", "second.test", "frame.test", "popup.test", "noopener.test"]
  for (const host of opened) {
    const values = web.reports.filter((report) => report.host === host).map(({ value }) => value)
    assert.deepEqual([...new Set(values)], ["true"], host)
  }

  await browser.close()
  // 脚本开的页面留给人继续用，也恢复为 false。
  for (const host of ["manual.test", "popup.test"]) {
    await retry(async () => assert.equal(await reported(host), "false", host))
  }
  await api.call("POST", `${env}/stop`)
})

/** 下一次报告的值。 */
async function reported(host) {
  const start = web.reports.length
  for (let attempt = 0; attempt < 100; attempt++) {
    const report = web.reports.slice(start).find((report) => report.host === host)
    if (report) return report.value
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
  throw new Error(`${host} 没有报告`)
}

async function udpCandidates(env) {
  const { body } = await api.call("POST", `${env}/start`)
  const { browser, page } = await open(body.cdp_url)
  const candidates = await page.evaluate(async () => {
    const peer = new RTCPeerConnection()
    const found = []
    peer.onicecandidate = (event) => event.candidate && found.push(event.candidate.candidate)
    peer.createDataChannel("x")
    await peer.setLocalDescription(await peer.createOffer())
    await new Promise((resolve) => setTimeout(resolve, 2000))
    peer.close()
    return found
  })
  await browser.close()
  await api.call("POST", `${env}/stop`)
  return candidates.filter((candidate) => / udp /i.test(candidate))
}

test("代理断开后网页报错，不会直连", async () => {
  const env = await createEnvironment("断线")
  const { body } = await api.call("POST", `${env}/start`)
  const { browser, page } = await open(body.cdp_url)
  await page.goto("http://shop.test/")
  assert.ok(proxy.seen.includes("shop.test:80"), "代理收到的应是域名")
  assert.ok(!proxy.seen.some((target) => /^[\d.]+:/.test(target)), "不应在本机解析域名")

  proxy.kill()
  await assert.rejects(page.goto("http://shop.test/offline"), /ERR_/)
  // 公网地址也不行：有直连的话这里会成功。
  // 用 https：http 会先被浏览器升级再失败，报的是拦截页的错误码。
  await assert.rejects(page.goto("https://1.1.1.1/", { timeout: 15_000 }), /ERR_SOCKS|ERR_PROXY/)
  const view = await api.call("GET", env)
  assert.equal(view.body.proxy_error.kind, "connect")
  await browser.close()
  await api.call("POST", `${env}/stop`)
})

/** 上一个客户端的会话是异步释放的，稍等再连。 */
async function retry(action) {
  for (let attempt = 0; ; attempt++) {
    try {
      return await action()
    } catch (error) {
      if (attempt >= 20) throw error
      await new Promise((resolve) => setTimeout(resolve, 100))
    }
  }
}
