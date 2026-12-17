//! 环境概述：网站在这个环境里实际读到的值。只读，不代表能修改。
//! 数据库里存原始值，名称和写法在这里统一生成，首页和应用只负责显示。

use serde::{Deserialize, Serialize};

/// 各项原始值。`None` 表示没有读到；文字项的空字符串表示浏览器没有这个功能。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    pub browser: Option<String>,
    pub ua: Option<String>,
    pub os: Option<String>,
    pub timezone: Option<String>,
    pub geolocation: Option<String>,
    pub screen: Option<Screen>,
    pub fonts: Option<Fonts>,
    pub canvas: Option<String>,
    pub webgl_image: Option<String>,
    pub webgl_vendor: Option<String>,
    pub webgl_renderer: Option<String>,
    pub webgpu: Option<String>,
    pub audio: Option<String>,
    pub media: Option<Media>,
    pub rects: Option<String>,
    pub voices: Option<u32>,
    pub cpu: Option<u32>,
    pub memory: Option<f64>,
    pub do_not_track: Option<bool>,
    pub bluetooth: Option<bool>,
    pub battery: Option<Battery>,
    // 下面三项不由页面提供，核心收到后填写。
    pub language: Option<String>,
    pub proxied: bool,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fonts {
    pub tested: u32,
    pub found: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub microphones: u32,
    pub cameras: u32,
    pub speakers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub level: f64,
    pub charging: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Overview {
    /// 读取时间。
    pub at: i64,
    /// 最近一次启动没有读到，这里是更早的值。
    pub stale: bool,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub label: &'static str,
    pub value: String,
    pub hint: Option<&'static str>,
}

const DIGEST: &str = "结果的摘要。两个环境相同，说明网站读到的结果相同";

impl Values {
    pub fn rows(&self) -> Vec<Row> {
        let row = |label, value: Option<String>, hint| Row {
            label,
            value: value.unwrap_or_else(|| "读不到".into()),
            hint,
        };
        let text = |value: &Option<String>| match value.as_deref() {
            Some("") => Some("不可用".into()),
            value => value.map(String::from),
        };
        let number = |value: Option<u32>| value.map(|n| n.to_string());
        let available = |value: bool| if value { "可用" } else { "不可用" }.to_string();
        let webgl = match (text(&self.webgl_vendor), text(&self.webgl_renderer)) {
            (Some(vendor), Some(renderer)) if vendor != renderer => {
                Some(format!("{vendor}，{renderer}"))
            }
            (vendor, renderer) => renderer.or(vendor),
        };
        let acceleration = match self.webgl_renderer.as_deref() {
            None | Some("") => "无法判断",
            Some(name) if name.contains("SwiftShader") => "软件渲染",
            Some(_) => "开启",
        };
        let webrtc =
            if self.proxied { "不经代理的 UDP 已禁用" } else { "使用本机网络" };
        let geolocation = self.geolocation.as_deref().map(|state| match state {
            "granted" => "已允许".into(),
            "denied" => "已禁止".into(),
            _ => "网站请求时询问".into(),
        });
        let screen = self.screen.as_ref().map(|s| {
            format!("{} × {}，像素比 {}", s.width, s.height, (s.ratio * 100.0).round() / 100.0)
        });
        let fonts = self.fonts.as_ref().map(|f| {
            let count = format!("检测了 {} 种常见字体，有 {} 种", f.tested, f.found.len());
            if f.found.is_empty() { count } else { format!("{count}：{}", f.found.join("、")) }
        });
        let media = self.media.as_ref().map(|m| {
            let Media { microphones, cameras, speakers } = m;
            format!("麦克风 {microphones}，摄像头 {cameras}，扬声器 {speakers}")
        });
        let track = self.do_not_track.map(|on| if on { "开启" } else { "未开启" }.into());
        let battery = self.battery.as_ref().map(|b| {
            let state = if b.charging { "充电中" } else { "未充电" };
            format!("{}%，{state}", (b.level * 100.0).round())
        });
        vec![
            row("浏览器", text(&self.browser), None),
            row("指纹算法 ID", Some("暂未提供".into()), None),
            row("UA", text(&self.ua), None),
            row("操作系统", text(&self.os), Some("UA 里的系统版本是固定写法，和这里不同")),
            row("时区", text(&self.timezone), None),
            row("WebRTC", Some(webrtc.into()), None),
            row("地理位置", geolocation, None),
            row("语言", text(&self.language), None),
            row("分辨率", screen, None),
            row("字体", fonts, None),
            row("Canvas", text(&self.canvas), Some(DIGEST)),
            row("WebGL 图像", text(&self.webgl_image), Some(DIGEST)),
            row("WebGL 元数据", webgl, None),
            row("WebGPU", text(&self.webgpu), None),
            row("硬件加速", Some(acceleration.into()), Some("根据 WebGL 的显卡型号判断")),
            row("AudioContext", text(&self.audio), Some(DIGEST)),
            row("媒体设备", media, Some("用户授权之前，网站每类最多看到一个")),
            row("ClientRects", text(&self.rects), Some(DIGEST)),
            row("SpeechVoices", self.voices.map(|n| format!("{n} 种")), None),
            row("硬件并发数", number(self.cpu), None),
            row("设备内存", self.memory.map(|n| format!("{n} GB")), Some("浏览器给出的约数")),
            row("设备名称", text(&self.device_name), Some("网站读不到")),
            row("Do Not Track", track, None),
            row("蓝牙", self.bluetooth.map(available), None),
            row("电池", battery, Some("读取时的状态")),
            row(
                "端口扫描保护",
                Some("公网网站访问本机和局域网前要先获得允许".into()),
                Some("浏览器自带的限制"),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(values: &Values, label: &str) -> String {
        values.rows().into_iter().find(|row| row.label == label).unwrap().value
    }

    #[test]
    fn missing_values_are_shown_as_unreadable() {
        let empty = Values::default();
        assert_eq!(empty.rows().len(), 26);
        assert_eq!(value(&empty, "Canvas"), "读不到");
        assert_eq!(value(&empty, "电池"), "读不到");
        assert_eq!(value(&empty, "硬件加速"), "无法判断");
    }

    #[test]
    fn values_are_written_for_people() {
        let values = Values {
            webgl_vendor: Some("Google Inc.".into()),
            webgl_renderer: Some("ANGLE (Google, Vulkan (SwiftShader Device))".into()),
            webgpu: Some(String::new()),
            screen: Some(Screen { width: 1728, height: 1117, ratio: 2.0 }),
            fonts: Some(Fonts { tested: 40, found: vec!["Arial".into(), "Menlo".into()] }),
            battery: Some(Battery { level: 0.456, charging: false }),
            memory: Some(8.0),
            proxied: true,
            ..Default::default()
        };
        assert_eq!(value(&values, "硬件加速"), "软件渲染");
        assert_eq!(value(&values, "WebGPU"), "不可用");
        assert_eq!(value(&values, "分辨率"), "1728 × 1117，像素比 2");
        assert_eq!(value(&values, "字体"), "检测了 40 种常见字体，有 2 种：Arial、Menlo");
        assert_eq!(value(&values, "电池"), "46%，未充电");
        assert_eq!(value(&values, "设备内存"), "8 GB");
        assert_eq!(value(&values, "WebRTC"), "不经代理的 UDP 已禁用");
    }
}
