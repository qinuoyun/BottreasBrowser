import { expect, type Locator, type Page } from "@playwright/test";

export const envRow = (page: Page, name: string): Locator =>
  page.getByTestId("env-row").filter({ has: page.getByRole("rowheader", { name }) });

export const proxyRow = (page: Page, name: string): Locator =>
  page.getByTestId("proxy-row").filter({ has: page.getByText(name, { exact: true }) });

export async function open(page: Page, hash = "#/") {
  await page.goto(`/${hash}`);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
}

/** 打开演示面板切换故障，再关上。 */
export async function simulate(page: Page, action: (panel: Locator) => Promise<unknown>) {
  await page.getByRole("button", { name: "演示数据" }).click();
  const panel = page.getByRole("dialog", { name: "演示数据" });
  await action(panel);
  await panel.getByRole("button", { name: "关闭" }).click();
  await expect(panel).toBeHidden();
}

/** 展开筛选条件。已经展开时直接返回。 */
export async function filters(page: Page): Promise<Locator> {
  const button = page.getByRole("button", { name: /^筛选/ });
  if ((await button.getAttribute("aria-expanded")) === "false") await button.click();
  return page.getByRole("group", { name: "筛选条件" });
}
