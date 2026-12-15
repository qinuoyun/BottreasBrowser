import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { envRow, open } from "./helpers";

test.beforeEach(({ page }) => open(page));

async function edit(page: Page, name: string) {
  await page.getByRole("button", { name: `编辑 ${name}` }).click();
  return page.getByRole("region", { name: "环境概述" });
}

test("新建环境时没有概述", async ({ page }) => {
  await page.getByRole("button", { name: "新建环境" }).click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await expect(page.getByRole("region", { name: "环境概述" })).toHaveCount(0);
});

test("从未启动过的环境，启动后才有概述，停止后仍能看到", async ({ page }) => {
  const name = "团团宠物 图文";
  await page.getByRole("button", { name: "新建环境" }).click();
  await page.getByLabel("名称").fill("全新环境");
  await page.getByRole("dialog").getByRole("button", { name: "新建" }).click();
  await expect(await edit(page, "全新环境")).toContainText("启动环境后可见");
  await page.keyboard.press("Escape");

  // 升级前启动过，但还没有读取过。
  await expect(await edit(page, name)).toContainText("还没有读到");
  await page.keyboard.press("Escape");
  const row = envRow(page, name);
  await row.getByRole("button", { name: `启动 ${name}` }).click();
  await expect(row).toContainText("运行中");
  const panel = await edit(page, name);
  await expect(panel).toContainText("启动时读取");
  await expect(panel.getByRole("term")).toHaveCount(26);
  await expect(panel).toContainText("不经代理的 UDP 已禁用");
  await page.keyboard.press("Escape");
  await row.getByRole("button", { name: `停止 ${name}` }).click();
  await expect(row).toContainText("已停止");
  await expect(await edit(page, name)).toContainText("Asia/Shanghai");
});

test("最近一次没有读到时，说明显示的是之前的值", async ({ page }) => {
  const panel = await edit(page, "木里家居 德国站");
  await expect(panel).toContainText("最近一次启动没有读到，这里是之前的值");
  await expect(panel).toContainText("Canvas");
});

for (const colorScheme of ["light", "dark"] as const) {
  for (const width of [1180, 420]) {
    test(`概述 ${colorScheme} ${width}px：位置正确，不横向溢出，符合无障碍规则`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width, height: 780 });
      const panel = await edit(page, "木里家居 美国站");
      await expect(panel).toContainText("Do Not Track");
      const dialog = page.getByRole("dialog");
      const place = await panel.boundingBox();
      const note = await dialog.getByLabel("备注").boundingBox();
      if (!place || !note) throw new Error("没有显示");
      if (width === 1180) expect(place.x).toBeGreaterThan(note.x + note.width);
      else expect(place.y).toBeGreaterThan(note.y + note.height);
      const overflow = await page.evaluate(() =>
        [...document.querySelectorAll("dialog, dialog *")]
          .filter((element) => element instanceof HTMLElement && element.matches(".dialog, .dialog__body, .dialog__columns, .overview, .overview dd"))
          .filter((element) => element.scrollWidth > element.clientWidth + 1)
          .map((element) => element.className),
      );
      expect(overflow).toEqual([]);
      await expect(dialog.getByRole("button", { name: "保存" })).toBeInViewport({ ratio: 1 });
      const { violations } = await new AxeBuilder({ page }).include("dialog").analyze();
      expect(violations.map((v) => [v.id, v.nodes.map((node) => node.html)])).toEqual([]);
    });
  }
}
