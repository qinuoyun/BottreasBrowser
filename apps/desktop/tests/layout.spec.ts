import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { open } from "./helpers";

const PAGES = ["#/", "#/proxies", "#/groups", "#/trash", "#/settings"];

for (const colorScheme of ["light", "dark"] as const) {
  for (const width of [1180, 760, 420]) {
    test(`${colorScheme === "light" ? "浅色" : "深色"} ${width}px：不横向溢出，符合无障碍规则`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width, height: 780 });
      for (const hash of PAGES) {
        await open(page, hash);
        await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
        const overflow = await page.evaluate(() =>
          [...document.querySelectorAll("body, .main, .card, .table-scroll, .table__row, .filters, .tablefoot, .sidebar nav, .summary, .topbar")]
            .filter((element) => element.scrollWidth > element.clientWidth + 1)
            .map((element) => element.className),
        );
        expect(overflow, hash).toEqual([]);
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.map((v) => [v.id, v.nodes.map((node) => node.html)]), hash).toEqual([]);
      }
    });
  }

  test(`弹窗符合无障碍规则（${colorScheme === "light" ? "浅色" : "深色"}）`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 420, height: 700 });
    for (const [hash, button] of [
      ["#/", "新建环境"],
      ["#/groups", "新建分组"],
      ["#/proxies", "添加代理"],
      ["#/proxies", "批量导入"],
    ] as const) {
      await open(page, hash);
      await page.getByRole("button", { name: button }).click();
      const { violations } = await new AxeBuilder({ page }).include("dialog").analyze();
      expect(violations.map((v) => [v.id, v.nodes.map((node) => node.html)]), button).toEqual([]);
      await page.keyboard.press("Escape");
    }
  });
}

test("界面不宣称防关联，也不请求外部地址", async ({ page }) => {
  const external: string[] = [];
  page.on("request", (request) => {
    const { hostname } = new URL(request.url());
    if (hostname !== "127.0.0.1" && !request.url().startsWith("data:")) external.push(request.url());
  });
  for (const hash of PAGES) {
    await open(page, hash);
    await expect(page.locator("body")).not.toContainText(/关联|指纹|防检测|封禁|MoreLogin/i);
  }
  expect(external).toEqual([]);
});
