import { expect, test } from "@playwright/test";
import { envRow, open, simulate } from "./helpers";

test("恢复环境；彻底删除需要确认，取消不删除", async ({ page }) => {
  await open(page, "#/trash");
  const rows = page.getByTestId("trash-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.filter({ hasText: "活动页测试" })).toContainText("3 天后删除");

  await page.getByRole("button", { name: "彻底删除 活动页测试" }).click();
  const dialog = page.getByRole("dialog", { name: "彻底删除环境" });
  await expect(dialog).toContainText("不能恢复");
  await dialog.getByRole("button", { name: "取消" }).click();
  await expect(rows).toHaveCount(2);
  await page.getByRole("button", { name: "彻底删除 活动页测试" }).click();
  await dialog.getByRole("button", { name: "彻底删除" }).click();
  await expect(rows).toHaveCount(1);

  await page.getByRole("button", { name: "恢复 旧店铺（已关闭）" }).click();
  await expect(page.getByText("回收站是空的")).toBeVisible();
  await page.getByRole("link", { name: "环境" }).click();
  await expect(envRow(page, "旧店铺（已关闭）")).toBeVisible();
});

test("本机 API：开启后才有令牌，重新生成后令牌改变", async ({ page }) => {
  await open(page, "#/settings");
  const toggle = page.getByRole("switch", { name: "开启本机 API" });
  await expect(toggle).toBeEnabled();
  await expect(toggle).not.toBeChecked();
  await expect(page.getByTestId("api-token")).toHaveCount(0);
  await toggle.click();
  await expect(toggle).toBeChecked();

  const token = page.getByTestId("api-token");
  await expect(token).toHaveText(/^•+$/);
  await page.getByRole("button", { name: "显示" }).click();
  await expect(token).toHaveText(/^[0-9a-f]{64}$/);
  const old = await token.textContent();
  await page.getByRole("button", { name: "重新生成" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "重新生成" }).click();
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(token).toHaveText(/^[0-9a-f]{64}$/);
  expect(await token.textContent()).not.toBe(old);
});

test("本机 API：端口校验和占用提示", async ({ page }) => {
  await open(page, "#/settings");
  await simulate(page, (panel) => panel.getByLabel("API 端口被占用").check());
  const toggle = page.getByRole("switch", { name: "开启本机 API" });
  await toggle.click();
  await expect(page.getByText("端口 17890 已被其他程序占用")).toBeVisible();
  await expect(toggle).not.toBeChecked();
  await page.getByLabel("端口", { exact: true }).fill("80");
  await page.getByRole("button", { name: "保存端口" }).click();
  await expect(page.getByText("端口应为 1024 到 65535")).toBeVisible();
});

test("内核缺失时各处都有提示，下载后可以启动", async ({ page }) => {
  await open(page);
  await simulate(page, (panel) => panel.getByLabel("浏览器内核").selectOption("missing"));
  await page.getByRole("button", { name: "启动 品牌总部邮箱" }).click();
  await expect(envRow(page, "品牌总部邮箱")).toContainText("浏览器内核还没有安装");
  await page.getByRole("link", { name: "去设置" }).click();

  await simulate(page, (panel) => panel.getByLabel("磁盘空间不足").check());
  await page.getByRole("button", { name: "下载内核" }).click();
  await expect(page.getByText("磁盘空间不足，安装内核需要 1.2 GB")).toBeVisible();
  await simulate(page, (panel) => panel.getByLabel("磁盘空间不足").uncheck());
  await page.getByRole("button", { name: "下载内核" }).click();
  await expect(page.getByRole("progressbar", { name: "内核下载进度" })).toBeVisible();
  await expect(page.getByText("当前版本 160.0.8195.20")).toBeVisible();

  await page.getByRole("link", { name: "环境" }).click();
  await page.getByRole("button", { name: "启动 品牌总部邮箱" }).click();
  await expect(envRow(page, "品牌总部邮箱")).toContainText("运行中");
});

test("检查并安装内核更新", async ({ page }) => {
  await open(page, "#/settings");
  await page.getByRole("button", { name: "检查更新" }).click();
  await page.getByRole("button", { name: "安装更新" }).click();
  await expect(page.getByText("当前版本 160.0.8195.34")).toBeVisible();
  await page.getByRole("button", { name: "检查更新" }).click();
  await expect(page.getByText("已是最新")).toBeVisible();
});

test("修改检测服务并恢复默认", async ({ page }) => {
  await open(page, "#/settings");
  const input = page.getByLabel("服务地址");
  await input.fill("ftp://check.example");
  await page.getByRole("button", { name: "保存地址" }).click();
  await expect(page.getByText("请输入 http 或 https 地址")).toBeVisible();
  await input.fill("https://check.example/json");
  await page.getByRole("button", { name: "保存地址" }).click();
  await page.getByRole("button", { name: "恢复默认" }).click();
  await expect(input).toHaveValue("https://ipinfo.io/json");
});

test("主题选择在刷新后保留", async ({ page }) => {
  await open(page, "#/settings");
  await page.getByText("深色", { exact: true }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("跟随系统时，系统主题改变后立即切换", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await open(page);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.emulateMedia({ colorScheme: "dark" });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});
