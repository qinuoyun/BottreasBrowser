import { expect, it } from "vitest";
import { countryName, timeAgo, trashDaysLeft } from "./format";

const HOUR = 60 * 60 * 1000;

it("显示国家、相对时间和回收站剩余天数", () => {
  expect(countryName("US")).toBe("美国");
  expect(countryName("??")).toBe("??");
  expect(countryName(null)).toBe("未知地区");
  expect(timeAgo(0, 30_000)).toBe("刚刚");
  expect(timeAgo(0, 5 * HOUR)).toBe("5 小时前");
  expect(timeAgo(0, 49 * HOUR)).toBe("2 天前");
  expect(trashDaysLeft(0, 1)).toBe(30);
  expect(trashDaysLeft(0, 31 * 24 * HOUR)).toBe(0);
});
