import { expect, test } from "@playwright/test";
import { envRow, open } from "./helpers";

test("分组：同名不重复建，删除后环境变为未分组", async ({ page }) => {
  await open(page, "#/groups");
  const rows = page.getByTestId("group-row");
  await expect(rows).toHaveCount(3);
  await page.getByRole("button", { name: "新建分组" }).click();
  const dialog = page.getByRole("dialog", { name: "新建分组" });
  await dialog.getByLabel("分组名称").fill("家居品牌");
  await page.keyboard.press("Enter");
  await expect(dialog.getByText("已经有同名分组")).toBeVisible();
  await dialog.getByLabel("分组名称").fill("东南亚");
  await page.keyboard.press("Enter");
  await expect(rows).toHaveCount(4);

  await page.getByRole("button", { name: "删除分组 社交媒体" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "删除", exact: true }).click();
  await expect(rows).toHaveCount(3);
  await page.getByRole("link", { name: "环境" }).click();
  await expect(envRow(page, "团团宠物 图文")).toContainText("未分组");
});

test("收起侧栏后刷新仍保持，导航名称不丢", async ({ page }) => {
  await open(page);
  await page.getByRole("button", { name: "收起侧栏" }).click();
  await page.reload();
  await expect(page.getByRole("button", { name: "展开侧栏" })).toBeVisible();
  await page.getByRole("link", { name: "代理" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "代理" })).toBeVisible();
});

test("顶栏切换浅色和深色", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await open(page);
  await page.getByRole("button", { name: "切换浅色或深色" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});
