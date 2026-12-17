import type { Overview } from "./types";

const DIGEST = "结果的摘要。两个环境相同，说明网站读到的结果相同";

/** 内存后端用的环境概述。真实的名称和写法由 crates/core 的 overview.rs 生成。 */
export function sampleOverview(proxied: boolean, at: number, stale = false): Overview {
  const rows: [string, string, string?][] = [
    ["浏览器", "Chromium 160.0.8195.20"],
    ["指纹算法 ID", "暂未提供"],
    [
      "UA",
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
    ],
    ["操作系统", "macOS 27.0.0 · arm", "UA 里的系统版本是固定写法，和这里不同"],
    ["时区", "Asia/Shanghai"],
    ["WebRTC", proxied ? "不经代理的 UDP 已禁用" : "使用本机网络"],
    ["地理位置", "网站请求时询问"],
    ["语言", "zh-CN,zh;q=0.9"],
    ["分辨率", "1728 × 1117，像素比 2"],
    ["字体", "检测了 40 种常见字体，有 5 种：Arial、Helvetica、Menlo、PingFang SC、Songti SC"],
    ["Canvas", "028e480d", DIGEST],
    ["WebGL 图像", "81410b1f", DIGEST],
    ["WebGL 元数据", "Google Inc. (Apple)，ANGLE (Apple, ANGLE Metal Renderer: Apple M4)"],
    ["WebGPU", "apple metal-3"],
    ["硬件加速", "开启", "根据 WebGL 的显卡型号判断"],
    ["AudioContext", "fddb926c", DIGEST],
    ["媒体设备", "麦克风 1，摄像头 1，扬声器 1", "用户授权之前，网站每类最多看到一个"],
    ["ClientRects", "d51e9094", DIGEST],
    ["SpeechVoices", "180 种"],
    ["硬件并发数", "10"],
    ["设备内存", "16 GB", "浏览器给出的约数"],
    ["设备名称", "演示电脑", "网站读不到"],
    ["Do Not Track", "未开启"],
    ["蓝牙", "可用"],
    ["电池", "86%，未充电", "读取时的状态"],
    ["端口扫描保护", "公网网站访问本机和局域网前要先获得允许", "浏览器自带的限制"],
  ];
  return { at, stale, rows: rows.map(([label, value, hint = null]) => ({ label, value, hint })) };
}

/** 机器忙时，要等系统服务的几项会晚一些读到。 */
export function withoutSlowRows(overview: Overview): Overview {
  const slow = ["媒体设备", "SpeechVoices"];
  const rows = overview.rows.map((row) =>
    slow.includes(row.label) ? { ...row, value: "读不到", hint: null } : row,
  );
  return { ...overview, rows };
}
