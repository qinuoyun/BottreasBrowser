import { expect, test } from "@playwright/test";
import { envRow, filters, open, simulate } from "./helpers";

test.beforeEach(async ({ page }) => open(page));

test("列表标明直连、出口和异常退出", async ({ page }) => {
  await expect(page.getByText("共 11 个，3 个运行中")).toBeVisible();
  await expect(envRow(page, "木里家居 独立站后台")).toContainText("直连");
  await expect(envRow(page, "木里家居 美国站")).toContainText("美国 · 203.0.113.24");
  await expect(envRow(page, "木里家居 日本站")).toContainText("异常退出");
});

test("搜索和筛选，可以一次清除", async ({ page }) => {
  const rows = page.getByTestId("env-row");
  await page.keyboard.press("ControlOrMeta+f");
  await expect(page.getByRole("searchbox", { name: "搜索环境" })).toBeFocused();
  await page.keyboard.type("团团");
  await expect(rows).toHaveCount(5);
  await (await filters(page)).getByLabel("按标签筛选").selectOption("美国");
  await expect(rows).toHaveCount(1);
  await page.getByLabel("按状态筛选").selectOption("running");
  await expect(page.getByText("没有符合条件的环境")).toBeVisible();
  await page.getByRole("button", { name: "清除筛选" }).click();
  await expect(rows).toHaveCount(11);
  await page.getByLabel("按网络筛选").selectOption("direct");
  await expect(rows).toHaveCount(2);
});

test("新建环境：校验、新分组、标签", async ({ page }) => {
  await page.getByRole("button", { name: "新建环境" }).click();
  const dialog = page.getByRole("dialog", { name: "新建环境" });
  await expect(dialog.getByLabel("名称", { exact: true })).toBeFocused();
  await dialog.getByRole("button", { name: "新建", exact: true }).click();
  await expect(dialog.getByText("环境名称应为 1 到 64 个字")).toBeVisible();
  await expect(dialog.getByLabel("名称", { exact: true })).toBeFocused();

  await dialog.getByLabel("名称", { exact: true }).fill("新店铺");
  await dialog.getByRole("radio", { name: "绿色" }).check();
  await dialog.getByLabel("代理").selectOption({ label: "德国（https://de.proxy.example:8443）" });
  await dialog.getByLabel("分组").selectOption("新建分组…");
  await dialog.getByLabel("新分组名称").fill("东南亚");
  await dialog.getByLabel("标签").fill("测试");
  await dialog.getByLabel("标签").press("Enter");
  await dialog.getByLabel("启动页").fill("shop.example");
  await dialog.getByRole("button", { name: "新建", exact: true }).click();
  await expect(dialog.getByText("启动页只支持 http 和 https 地址")).toBeVisible();
  await dialog.getByLabel("启动页").fill("https://shop.example");
  await dialog.getByRole("button", { name: "新建", exact: true }).click();
  await expect(dialog).toBeHidden();

  const row = envRow(page, "新店铺");
  await expect(row).toContainText("东南亚");
  await expect(row).toContainText("测试");
  await expect(row).toContainText("从未启动");
});

test("只用键盘新建、启动和停止", async ({ page }) => {
  await page.getByRole("button", { name: "新建环境" }).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.type("键盘店铺");
  await page.keyboard.press("Enter");
  const row = envRow(page, "键盘店铺");
  await expect(row).toBeVisible();
  await expect(page.getByRole("button", { name: "新建环境" })).toBeFocused();
  await page.getByRole("button", { name: "启动 键盘店铺" }).focus();
  await page.keyboard.press("Enter");
  await expect(row).toContainText("运行中");
  await page.getByRole("button", { name: "停止 键盘店铺" }).focus();
  await page.keyboard.press("Space");
  await expect(row).toContainText("已停止");
});

test("Esc 关闭弹窗，焦点回到打开它的按钮", async ({ page }) => {
  const edit = page.getByRole("button", { name: "编辑 团团宠物 美国站" });
  // 用键盘打开：WebKit 里鼠标点击按钮不会让它获得焦点。
  await edit.press("Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(edit).toBeFocused();
});

test("运行中换代理后提示重启，重启后提示消失", async ({ page }) => {
  await page.getByRole("button", { name: "编辑 木里家居 美国站" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("重启后生效")).toBeVisible();
  await dialog.getByLabel("代理").selectOption("p-us2");
  await dialog.getByRole("button", { name: "保存" }).click();
  const row = envRow(page, "木里家居 美国站");
  await expect(row).toContainText("需重启生效");
  await row.getByRole("button", { name: "重启 木里家居 美国站" }).click();
  await expect(row).toContainText("启动中");
  await expect(row).toContainText("运行中");
  await expect(row).not.toContainText("需重启生效");
});

test("批量启动：最多 3 个同时启动，失败的汇总原因并可重试", async ({ page }) => {
  await simulate(page, (panel) => panel.getByLabel("代理 新加坡备用").selectOption("auth"));
  await (await filters(page)).getByLabel("按分组筛选").selectOption({ label: "宠物品牌" });
  await page.getByRole("checkbox", { name: "选择本页全部环境" }).check();

  // 用页面里的观察器记录峰值，轮询会漏掉短暂的状态。
  await page.evaluate(() => {
    const state = window as unknown as { peak: number };
    state.peak = 0;
    new MutationObserver(() => {
      const badges = [...document.querySelectorAll(".table .badge")];
      const starting = badges.filter((badge) => badge.textContent === "启动中").length;
      state.peak = Math.max(state.peak, starting);
    }).observe(document.body, { subtree: true, childList: true, characterData: true });
  });
  await page.getByRole("button", { name: "批量启动 4 个" }).click();
  await expect(envRow(page, "团团宠物 新加坡站")).toContainText("排队中");

  const panel = page.getByRole("region", { name: "批量启动" });
  await expect(panel).toContainText("批量启动完成：3 个成功，1 个失败", { timeout: 15_000 });
  await expect(panel.getByRole("listitem")).toHaveText("团团宠物 新加坡站代理用户名或密码不正确");
  expect(await page.evaluate(() => (window as unknown as { peak: number }).peak)).toBe(3);
  await expect(envRow(page, "团团宠物 新加坡站")).toContainText("启动失败：代理用户名或密码不正确");

  await simulate(page, (demo) => demo.getByLabel("代理 新加坡备用").selectOption(""));
  await panel.getByRole("button", { name: "重试失败的" }).click();
  await expect(panel).toContainText("批量启动完成：1 个成功", { timeout: 15_000 });

  await page.getByRole("button", { name: "批量停止 4 个" }).click();
  await expect(page.getByRole("region", { name: "批量停止" })).toContainText("4 个成功");
});

test("被筛掉的已选环境不参与批量操作", async ({ page }) => {
  await page.getByRole("checkbox", { name: "选择 品牌总部邮箱" }).check();
  await page.getByRole("checkbox", { name: "选择 团团宠物 客服" }).check();
  await expect(page.getByText("已选 2 个")).toBeVisible();
  await page.getByRole("searchbox", { name: "搜索环境" }).fill("客服");
  await expect(page.getByText("已选 1 个")).toBeVisible();
  await expect(page.getByRole("button", { name: "批量启动 1 个" })).toBeEnabled();
});

test("异常退出后重新打开", async ({ page }) => {
  await page.getByRole("button", { name: "重新打开 木里家居 日本站" }).click();
  await expect(envRow(page, "木里家居 日本站")).toContainText("运行中");
});

test("代理中途断开时显示异常，环境不停止，也不提示直连", async ({ page }) => {
  await simulate(page, (panel) => panel.getByLabel("代理 德国").selectOption("connect"));
  const row = envRow(page, "木里家居 德国站");
  await expect(row).toContainText("代理异常");
  await expect(row).toContainText("连接不上代理：连接被拒绝");
  await expect(row).toContainText("运行中");
  await (await filters(page)).getByLabel("按状态筛选").selectOption("attention");
  await expect(page.getByTestId("env-row")).toHaveCount(2);
});

test("移入回收站可以撤销；运行中不能删除", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "先停止才能删除 木里家居 美国站" }),
  ).toBeDisabled();
  await page.getByRole("button", { name: "移入回收站 品牌总部邮箱" }).click();
  await expect(envRow(page, "品牌总部邮箱")).toHaveCount(0);
  await page.getByRole("button", { name: "撤销" }).click();
  await expect(envRow(page, "品牌总部邮箱")).toBeVisible();
});

test("按表头排序，再点两次回到创建顺序", async ({ page }) => {
  const first = page.getByTestId("env-row").first();
  const header = page.getByRole("columnheader", { name: "最近启动" });
  await header.getByRole("button").click();
  await expect(header).toHaveAttribute("aria-sort", "descending");
  await expect(first).toContainText("木里家居 美国站");
  await expect(page.getByTestId("env-row").last()).toContainText("团团宠物 新加坡站");
  await header.getByRole("button").click();
  await expect(first).toContainText("团团宠物 图文");
  await header.getByRole("button").click();
  await expect(header).toHaveAttribute("aria-sort", "none");
  await page.getByRole("columnheader", { name: "环境" }).getByRole("button").click();
  await expect(first).toContainText("木里家居 德国站");
});

test("分页：翻页保留已选，全选只选本页", async ({ page }) => {
  for (let index = 1; index <= 10; index++) {
    await page.getByRole("button", { name: "新建环境" }).click();
    await page.getByRole("dialog").getByLabel("名称", { exact: true }).fill(`分页 ${index}`);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog")).toBeHidden();
  }
  const rows = page.getByTestId("env-row");
  await expect(rows).toHaveCount(20);
  await page.getByRole("checkbox", { name: "选择本页全部环境" }).check();
  await expect(page.getByText("已选 20 个")).toBeVisible();
  await page.getByRole("button", { name: "下一页" }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("21");
  await expect(page.getByRole("checkbox", { name: "选择本页全部环境" })).not.toBeChecked();
  await expect(page.getByText("已选 20 个")).toBeVisible();
  await page.getByLabel("每页条数").selectOption("50");
  await expect(rows).toHaveCount(21);
});

test("备注在宽窄列表里都看得到，且只显示一处", async ({ page }) => {
  const row = envRow(page, "木里家居 独立站后台");
  for (const width of [1500, 1180, 760]) {
    await page.setViewportSize({ width, height: 760 });
    await expect(row.getByText("只在办公室用").filter({ visible: true })).toHaveCount(1);
  }
});

test("状态说明完整显示，不被截断", async ({ page }) => {
  await simulate(page, (panel) => panel.getByLabel("代理 新加坡备用").selectOption("auth"));
  await page.getByRole("button", { name: "启动 团团宠物 新加坡站" }).click();
  const reason = envRow(page, "团团宠物 新加坡站").getByText("启动失败：代理用户名或密码不正确");
  await expect(reason).toBeVisible();
  for (const width of [1180, 760, 420]) {
    await page.setViewportSize({ width, height: 760 });
    expect(await reason.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  }
});
