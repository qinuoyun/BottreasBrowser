import { expect, test } from "@playwright/test";
import { envRow, open, proxyRow, simulate } from "./helpers";

test.beforeEach(async ({ page }) => open(page, "#/proxies"));

test("添加、编辑和删除代理，密码不回显", async ({ page }) => {
  await page.getByRole("button", { name: "添加代理" }).click();
  let dialog = page.getByRole("dialog", { name: "添加代理" });
  await dialog.getByRole("button", { name: "添加", exact: true }).click();
  await expect(dialog.getByText("代理地址不正确")).toBeVisible();
  await expect(dialog.getByLabel("地址")).toBeFocused();
  await dialog.getByLabel("地址").fill("uk.proxy.example");
  await dialog.getByLabel("端口").fill("70000");
  await dialog.getByRole("button", { name: "添加", exact: true }).click();
  await expect(dialog.getByText("端口应为 1 到 65535")).toBeVisible();
  await dialog.getByLabel("端口").fill("1080");
  await dialog.getByLabel("用户名").fill("ops");
  await dialog.getByLabel("密码").fill("hunter2-secret");
  await dialog.getByRole("button", { name: "添加", exact: true }).click();
  await expect(dialog).toBeHidden();

  const row = proxyRow(page, "uk.proxy.example:1080");
  await expect(row).toContainText("未检测");
  await row.getByRole("button", { name: /^编辑/ }).click();
  dialog = page.getByRole("dialog", { name: "编辑代理" });
  await expect(dialog.getByLabel("新密码")).toHaveValue("");
  await expect(dialog).toContainText("留空表示不修改");
  expect(await page.content()).not.toContain("hunter2");
  await dialog.getByLabel("名称").fill("英国");
  await dialog.getByRole("button", { name: "保存" }).click();

  await page.getByRole("button", { name: "删除 英国" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "删除", exact: true }).click();
  await expect(proxyRow(page, "英国")).toHaveCount(0);
});

test("批量导入：预览不显示密码，标出错误行，只导入正确的", async ({ page }) => {
  await page.getByRole("button", { name: "批量导入" }).click();
  const dialog = page.getByRole("dialog", { name: "批量导入代理" });
  await dialog
    .getByLabel("代理列表")
    .fill(
      [
        "198.51.100.1:1080:user:pa55-one",
        "http://user:pa55-two@198.51.100.2:3128#法国",
        "198.51.100.3",
        "socks5://bottreas:pa55-three@us-1.proxy.example:1080",
      ].join("\n"),
    );
  await expect(dialog.getByText("可导入 2 个，1 行有错，1 行重复")).toBeVisible();
  const preview = dialog.getByRole("list", { name: "导入预览" });
  await expect(preview).toContainText("缺少端口");
  await expect(preview).toContainText("已经有这个代理");
  await expect(preview).not.toContainText("pa55");
  await dialog.getByRole("button", { name: "导入 2 个" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByTestId("proxy-row")).toHaveCount(7);
  await expect(proxyRow(page, "法国")).toContainText("http://198.51.100.2:3128");
});

test("钥匙串拒绝访问时留在导入弹窗并说明原因", async ({ page }) => {
  await simulate(page, (panel) => panel.getByLabel("钥匙串拒绝访问").check());
  await page.getByRole("button", { name: "批量导入" }).click();
  const dialog = page.getByRole("dialog", { name: "批量导入代理" });
  await dialog.getByLabel("代理列表").fill("198.51.100.1:1080\n198.51.100.2:1080:user:pa55");
  await dialog.getByRole("button", { name: "导入 2 个" }).click();
  await expect(dialog.getByText("第 2 行：无法访问系统钥匙串")).toBeVisible();
  await expect(dialog.getByText("可导入 1 个，1 行重复")).toBeVisible();
  await expect(page.getByTestId("proxy-row")).toHaveCount(6);
});

test("批量检测区分失败原因", async ({ page }) => {
  await simulate(page, async (panel) => {
    await panel.getByLabel("代理 德国").selectOption("auth");
    await panel.getByLabel("代理 日本").selectOption("connect");
    await panel.getByLabel("代理 新加坡备用").selectOption("timeout");
  });
  await page.getByRole("button", { name: "检测全部" }).click();
  await expect(proxyRow(page, "德国")).toContainText("代理用户名或密码不正确");
  await expect(proxyRow(page, "日本")).toContainText("连接不上代理");
  await expect(proxyRow(page, "新加坡备用")).toContainText("连接代理超时");
  await expect(proxyRow(page, "美国 1")).toContainText("毫秒");
  await expect(page.getByText("检测完成：2 个可用，3 个失败")).toBeVisible();
});

test("单个检测和检测所选", async ({ page }) => {
  await page.getByRole("button", { name: "检测 新加坡备用" }).click();
  await expect(proxyRow(page, "新加坡备用")).toContainText("可用");
  await page.getByRole("checkbox", { name: "选择 美国 1" }).check();
  await page.getByRole("button", { name: "检测所选 1 个" }).click();
  await expect(proxyRow(page, "美国 1")).toContainText("毫秒");
  await expect(proxyRow(page, "美国 2")).not.toContainText("毫秒");
});

test("仍被使用的代理不能删除，说明原因", async ({ page }) => {
  await expect(proxyRow(page, "美国 1")).toContainText("2 个环境，回收站 1 个");
  await page.getByRole("button", { name: "删除 美国 1" }).click();
  const dialog = page.getByRole("dialog", { name: "删除代理" });
  await dialog.getByRole("button", { name: "删除", exact: true }).click();
  await expect(dialog.getByText("还有 3 个环境在使用这个代理（含回收站）")).toBeVisible();
  await dialog.getByRole("button", { name: "取消" }).click();
  await expect(proxyRow(page, "美国 1")).toBeVisible();
});

test("修改正在使用的代理后，运行中的环境提示重启", async ({ page }) => {
  await page.getByRole("button", { name: "编辑 德国" }).click();
  await page.getByRole("dialog").getByLabel("端口").fill("8444");
  await page.getByRole("dialog").getByRole("button", { name: "保存" }).click();
  await page.getByRole("link", { name: "环境" }).click();
  await expect(envRow(page, "木里家居 德国站")).toContainText("需重启生效");
  await expect(envRow(page, "团团宠物 德国站")).not.toContainText("需重启生效");
});

test("保存前检测：结果只针对当前填写内容，不写入列表", async ({ page }) => {
  await simulate(page, (panel) => panel.getByLabel("代理 德国").selectOption("auth"));
  await page.getByRole("button", { name: "添加代理" }).click();
  const dialog = page.getByRole("dialog", { name: "添加代理" });
  const run = dialog.getByRole("button", { name: "代理检测" });
  await run.click();
  await expect(dialog.getByText("代理地址不正确")).toBeVisible();
  await dialog.getByLabel("地址").fill("uk.proxy.example");
  await dialog.getByLabel("端口").fill("1080");
  await run.click();
  await expect(dialog.getByRole("status")).toContainText("可用：");
  await dialog.getByLabel("地址").fill("de.proxy.example");
  await expect(dialog.getByRole("status")).toBeEmpty();
  await dialog.getByLabel("端口").fill("8443");
  await run.click();
  await expect(dialog.getByRole("status")).toContainText("代理用户名或密码不正确");
  await dialog.getByRole("button", { name: "取消" }).click();
  await expect(page.getByTestId("proxy-row")).toHaveCount(5);
});
