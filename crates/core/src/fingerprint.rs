//! 第二阶段：内核级指纹引擎、模板库、一致性校验与代理地域自动对齐。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Error, Result};

/// 默认基线大版本号，用于生成默认 User-Agent。
pub const DEFAULT_CHROME_MAJOR: u32 = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsProfile {
    Windows11,
    Windows10,
    MacosArm,
    MacosIntel,
    LinuxX64,
}

impl OsProfile {
    pub fn expected_platform(self) -> &'static str {
        match self {
            OsProfile::Windows11 | OsProfile::Windows10 => "Win32",
            OsProfile::MacosArm | OsProfile::MacosIntel => "MacIntel",
            OsProfile::LinuxX64 => "Linux x86_64",
        }
    }

    pub fn client_hints_platform(self) -> (&'static str, &'static str, &'static str) {
        match self {
            OsProfile::Windows11 => ("Windows", "15.0.0", "x86"),
            OsProfile::Windows10 => ("Windows", "10.0.0", "x86"),
            OsProfile::MacosArm => ("macOS", "15.3.0", "arm"),
            OsProfile::MacosIntel => ("macOS", "14.7.0", "x86"),
            OsProfile::LinuxX64 => ("Linux", "6.8.0", "x86"),
        }
    }

    pub fn ua_os_fragment(self) -> &'static str {
        match self {
            OsProfile::Windows11 | OsProfile::Windows10 => "Windows NT 10.0; Win64; x64",
            OsProfile::MacosArm | OsProfile::MacosIntel => "Macintosh; Intel Mac OS X 10_15_7",
            OsProfile::LinuxX64 => "X11; Linux x86_64",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WebRtcMode {
    /// 绑定代理时仅走代理链路（推荐默认）。
    #[default]
    ProxyOnly,
    /// 始终禁用非代理 UDP 与本机候选。
    Disabled,
    /// 直连时按系统默认，绑定代理时仍强制不泄露。
    Default,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FingerprintConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub os: OsProfile,
    pub seed: u32,
    pub user_agent: String,
    pub platform: String,
    #[serde(default = "default_vendor")]
    pub vendor: String,
    pub languages: Vec<String>,
    pub timezone: String,
    #[serde(default = "default_true")]
    pub follow_proxy_geo: bool,
    pub screen_width: u32,
    pub screen_height: u32,
    pub device_pixel_ratio: f64,
    pub hardware_concurrency: u32,
    pub device_memory: f64,
    pub webgl_vendor: String,
    pub webgl_renderer: String,
    #[serde(default = "default_true")]
    pub canvas_noise: bool,
    #[serde(default = "default_true")]
    pub audio_noise: bool,
    #[serde(default = "default_true")]
    pub rects_noise: bool,
    #[serde(default)]
    pub webgpu_allow: bool,
    #[serde(default)]
    pub webrtc_mode: WebRtcMode,
    #[serde(default)]
    pub fonts: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_vendor() -> String {
    "Google Inc.".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IssueSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsistencyIssue {
    pub severity: IssueSeverity,
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FingerprintTemplate {
    pub id: String,
    pub label: String,
    pub os: OsProfile,
    pub config: FingerprintConfig,
}

const VALID_DEVICE_MEMORIES: &[f64] = &[0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

impl FingerprintConfig {
    /// 基础格式校验（保存前拦截明显非法值）。
    pub fn validate(&self) -> Result<()> {
        if self.user_agent.trim().is_empty() || self.user_agent.len() > 512 {
            return Err(Error::Invalid("User-Agent 不能为空且不能超过 512 字符".into()));
        }
        if self.platform.trim().is_empty() {
            return Err(Error::Invalid("navigator.platform 不能为空".into()));
        }
        if self.languages.is_empty() || self.languages.iter().any(|l| l.trim().is_empty()) {
            return Err(Error::Invalid("语言列表至少需要一项且不能为空".into()));
        }
        if self.timezone.trim().is_empty() || !self.timezone.contains('/') && self.timezone != "UTC"
        {
            return Err(Error::Invalid("时区应使用 IANA 名称（如 America/New_York）".into()));
        }
        if !(800..=7680).contains(&self.screen_width) || !(600..=4320).contains(&self.screen_height)
        {
            return Err(Error::Invalid("屏幕分辨率应在 800x600 到 7680x4320 之间".into()));
        }
        if !(0.5..=4.0).contains(&self.device_pixel_ratio) || !self.device_pixel_ratio.is_finite() {
            return Err(Error::Invalid("缩放比例（DPR）应在 0.5 到 4.0 之间".into()));
        }
        if !(1..=64).contains(&self.hardware_concurrency) {
            return Err(Error::Invalid("CPU 核心数应在 1 到 64 之间".into()));
        }
        if !VALID_DEVICE_MEMORIES.iter().any(|&m| (m - self.device_memory).abs() < 1e-6) {
            return Err(Error::Invalid(
                "设备内存应为 Chromium 规范值（0.25、0.5、1、2、4 或 8 GB）".into(),
            ));
        }
        if self.webgl_vendor.trim().is_empty() || self.webgl_renderer.trim().is_empty() {
            return Err(Error::Invalid("WebGL Vendor 与 Renderer 不能为空".into()));
        }
        Ok(())
    }

    /// 跨字段自洽性检查：识别容易被风控发现的矛盾组合。
    pub fn check_consistency(&self) -> Vec<ConsistencyIssue> {
        let mut issues = Vec::new();
        let expected_platform = self.os.expected_platform();
        if self.platform != expected_platform {
            issues.push(ConsistencyIssue {
                severity: IssueSeverity::Error,
                field: "platform".into(),
                message: format!(
                    "系统模板与 platform 不一致：应为 {expected_platform}，当前为 {}",
                    self.platform
                ),
            });
        }
        let ua_frag = self.os.ua_os_fragment();
        if !self.user_agent.contains(ua_frag) {
            issues.push(ConsistencyIssue {
                severity: IssueSeverity::Error,
                field: "user_agent".into(),
                message: format!("User-Agent 与所选系统不匹配，应包含 “{ua_frag}”"),
            });
        }
        let renderer_lower = self.webgl_renderer.to_ascii_lowercase();
        match self.os {
            OsProfile::Windows11 | OsProfile::Windows10 => {
                if renderer_lower.contains("apple") || renderer_lower.contains("metal") {
                    issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Error,
                        field: "webgl_renderer".into(),
                        message: "Windows 系统不应使用 Apple / Metal WebGL 渲染器".into(),
                    });
                }
            }
            OsProfile::MacosArm => {
                if renderer_lower.contains("direct3d") || renderer_lower.contains("d3d11") {
                    issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Error,
                        field: "webgl_renderer".into(),
                        message: "macOS 系统不应使用 Direct3D / D3D11 渲染器".into(),
                    });
                }
                if (self.device_pixel_ratio - 2.0).abs() > 0.01 {
                    issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Warning,
                        field: "device_pixel_ratio".into(),
                        message: "Apple Silicon Mac 通常为 Retina（DPR = 2.0）".into(),
                    });
                }
            }
            OsProfile::MacosIntel => {
                if renderer_lower.contains("direct3d")
                    || renderer_lower.contains("d3d11")
                    || renderer_lower.contains("apple m")
                {
                    issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Error,
                        field: "webgl_renderer".into(),
                        message: "Intel Mac 的 WebGL 渲染器不应为 Direct3D 或 Apple M 系列".into(),
                    });
                }
            }
            OsProfile::LinuxX64 => {
                if renderer_lower.contains("direct3d")
                    || renderer_lower.contains("d3d11")
                    || renderer_lower.contains("apple")
                {
                    issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Error,
                        field: "webgl_renderer".into(),
                        message: "Linux 系统不应使用 Direct3D 或 Apple WebGL 渲染器".into(),
                    });
                }
            }
        }
        if !self.hardware_concurrency.is_multiple_of(2) && self.hardware_concurrency > 1 {
            issues.push(ConsistencyIssue {
                severity: IssueSeverity::Warning,
                field: "hardware_concurrency".into(),
                message: "真实桌面设备 CPU 逻辑核心数通常为偶数".into(),
            });
        }
        issues
    }

    /// 结合代理出口国家解析最终启动时生效的指纹配置。
    pub fn resolved_for_launch(&self, exit_country: Option<&str>) -> Self {
        let mut resolved = self.clone();
        if resolved.follow_proxy_geo
            && let Some(country) = exit_country
            && let Some((tz, langs)) = geo_defaults(country)
        {
            resolved.timezone = tz.into();
            resolved.languages = langs.into_iter().map(String::from).collect();
        }
        resolved
    }

    /// 构造与当前指纹自洽的 CDP `Emulation.setUserAgentOverride` Client Hints 元数据。
    pub fn client_hints_metadata(&self, chrome_major: u32) -> Value {
        let (platform, platform_version, arch) = self.os.client_hints_platform();
        let major_str = chrome_major.to_string();
        let full_version = format!("{chrome_major}.0.0.0");
        json!({
            "brands": [
                {"brand": "Chromium", "version": major_str},
                {"brand": "Not:A-Brand", "version": "24"},
                {"brand": "Google Chrome", "version": major_str}
            ],
            "fullVersionList": [
                {"brand": "Chromium", "version": full_version},
                {"brand": "Not:A-Brand", "version": "24.0.0.0"},
                {"brand": "Google Chrome", "version": full_version}
            ],
            "fullVersion": full_version,
            "platform": platform,
            "platformVersion": platform_version,
            "architecture": arch,
            "model": "",
            "mobile": false,
            "bitness": "64",
            "wow64": false
        })
    }

    /// 生成供 Bottreas Chromium 160 内核 C++ 补丁（0009–0014）消费的完整嵌套指纹档案 JSON。
    pub fn to_kernel_json(&self, exit_ip: Option<&str>, exit_country: Option<&str>) -> Value {
        let (ch_platform, ch_platform_version, ch_arch) = self.os.client_hints_platform();
        let taskbar = match self.os {
            OsProfile::Windows11 | OsProfile::Windows10 => 40,
            OsProfile::MacosArm | OsProfile::MacosIntel => 25,
            OsProfile::LinuxX64 => 32,
        };
        let avail_height = self.screen_height.saturating_sub(taskbar).max(400);
        let (webgl_params, webgl_exts1, webgl_exts2) =
            gpu_webgl_profile(&self.webgl_vendor, &self.webgl_renderer);

        let mut rng = u64::from(self.seed) ^ 0x51A9_2B7D_9C3E_F011;
        let audio_in = 1 + (next_u32(&mut rng) % 2);
        let video_in = next_u32(&mut rng) % 2;
        let audio_out = 1 + (next_u32(&mut rng) % 2);
        let rtt_choices = [50, 75, 100];
        let rtt = rtt_choices[(next_u32(&mut rng) as usize) % rtt_choices.len()];
        let dl_choices = [5.0, 10.0, 10.0, 8.5];
        let downlink = dl_choices[(next_u32(&mut rng) as usize) % dl_choices.len()];

        let webrtc_mode = match self.webrtc_mode {
            WebRtcMode::ProxyOnly => "proxy",
            WebRtcMode::Disabled => "disabled",
            WebRtcMode::Default => "default",
        };
        let mut webrtc = json!({ "mode": webrtc_mode });
        if let Some(ip) = exit_ip
            && !ip.trim().is_empty()
            && self.webrtc_mode != WebRtcMode::Disabled
        {
            webrtc["publicIp"] = json!(ip.trim());
        }

        let geolocation = if self.follow_proxy_geo
            && let Some(country) = exit_country
            && let Some((lat, lon)) = geo_coordinates(country)
        {
            // 按种子微调 ±0.03 度（约 3 km），避免所有同国环境报同一个坐标点。
            let dlat = ((next_u32(&mut rng) % 600) as f64 - 300.0) / 10_000.0;
            let dlon = ((next_u32(&mut rng) % 600) as f64 - 300.0) / 10_000.0;
            json!({
                "lat": ((lat + dlat) * 10_000.0).round() / 10_000.0,
                "lon": ((lon + dlon) * 10_000.0).round() / 10_000.0,
                "accuracy": 1500.0,
            })
        } else {
            Value::Null
        };

        let mut root = json!({
            "version": 1,
            "enabled": self.enabled,
            "seed": self.seed.to_string(),
            "browser": {
                "userAgent": self.user_agent,
                "platform": self.platform,
                "vendor": self.vendor,
                "languages": self.languages,
            },
            "clientHints": {
                "platform": ch_platform,
                "platformVersion": ch_platform_version,
                "architecture": ch_arch,
                "bitness": "64",
                "model": "",
                "mobile": false,
            },
            "screen": {
                "width": self.screen_width,
                "height": self.screen_height,
                "availWidth": self.screen_width,
                "availHeight": avail_height,
                "colorDepth": 24,
            },
            "devicePixelRatio": self.device_pixel_ratio,
            "hardware": {
                "cores": self.hardware_concurrency,
                "deviceMemory": self.device_memory,
            },
            "webgl": {
                "unmaskedVendor": self.webgl_vendor,
                "unmaskedRenderer": self.webgl_renderer,
                "params": webgl_params,
                "extensions": webgl_exts1,
                "extensions2": webgl_exts2,
            },
            "webgpu": {
                "mode": if self.webgpu_allow { "native" } else { "block" },
            },
            "fonts": {
                "list": self.fonts,
            },
            "timezone": self.timezone,
            "webrtc": webrtc,
            "noise": {
                "canvas": self.canvas_noise,
                "audio": self.audio_noise,
                "rects": self.rects_noise,
            },
            "touch": {
                "maxTouchPoints": 0,
            },
            "battery": {
                "charging": true,
                "chargingTime": 0.0,
                "level": 1.0,
            },
            "connection": {
                "rtt": rtt,
                "downlink": downlink,
                "saveData": false,
            },
            "mediaDevices": {
                "audioinput": audio_in,
                "videoinput": video_in,
                "audiooutput": audio_out,
            },
            "voices": os_voices(self.os),
        });
        if !geolocation.is_null() {
            root["geolocation"] = geolocation;
        }
        root
    }
}

/// 根据两位 ISO 国家代码给出代表城市经纬度，用于地理定位跟随代理出口。
pub fn geo_coordinates(country_code: &str) -> Option<(f64, f64)> {
    match country_code.trim().to_ascii_uppercase().as_str() {
        "US" => Some((40.7128, -74.0060)),
        "CA" => Some((43.6532, -79.3832)),
        "GB" | "UK" => Some((51.5074, -0.1278)),
        "DE" => Some((52.5200, 13.4050)),
        "FR" => Some((48.8566, 2.3522)),
        "NL" => Some((52.3676, 4.9041)),
        "ES" => Some((40.4168, -3.7038)),
        "IT" => Some((41.9028, 12.4964)),
        "CH" => Some((47.3769, 8.5417)),
        "SE" => Some((59.3293, 18.0686)),
        "JP" => Some((35.6762, 139.6503)),
        "KR" => Some((37.5665, 126.9780)),
        "SG" => Some((1.3521, 103.8198)),
        "HK" => Some((22.3193, 114.1694)),
        "TW" => Some((25.0330, 121.5654)),
        "CN" => Some((31.2304, 121.4737)),
        "AU" => Some((-33.8688, 151.2093)),
        "IN" => Some((19.0760, 72.8777)),
        "BR" => Some((-23.5505, -46.6333)),
        "MX" => Some((19.4326, -99.1332)),
        "AE" => Some((25.2048, 55.2708)),
        "TH" => Some((13.7563, 100.5018)),
        "VN" => Some((10.8231, 106.6297)),
        "ID" => Some((-6.2088, 106.8456)),
        "MY" => Some((3.1390, 101.6869)),
        "PH" => Some((14.5995, 120.9842)),
        _ => None,
    }
}

fn os_voices(os: OsProfile) -> Value {
    match os {
        OsProfile::Windows11 | OsProfile::Windows10 => json!([
            {"voiceURI": "Microsoft David - English (United States)", "name": "Microsoft David - English (United States)", "lang": "en-US", "localService": true, "default": true},
            {"voiceURI": "Microsoft Zira - English (United States)", "name": "Microsoft Zira - English (United States)", "lang": "en-US", "localService": true, "default": false},
            {"voiceURI": "Microsoft Mark - English (United States)", "name": "Microsoft Mark - English (United States)", "lang": "en-US", "localService": true, "default": false}
        ]),
        OsProfile::MacosArm | OsProfile::MacosIntel => json!([
            {"voiceURI": "Samantha", "name": "Samantha", "lang": "en-US", "localService": true, "default": true},
            {"voiceURI": "Alex", "name": "Alex", "lang": "en-US", "localService": true, "default": false},
            {"voiceURI": "Daniel", "name": "Daniel", "lang": "en-GB", "localService": true, "default": false}
        ]),
        OsProfile::LinuxX64 => json!([]),
    }
}

/// 基于真机采样（NVIDIA / Intel / AMD）匹配 49 项 WebGL 参数与 WebGL1/2 扩展白名单。
fn gpu_webgl_profile(
    vendor: &str,
    renderer: &str,
) -> (Value, Vec<&'static str>, Vec<&'static str>) {
    let lower = format!("{vendor} {renderer}").to_ascii_lowercase();
    let is_nvidia = lower.contains("nvidia");
    let is_intel = lower.contains("intel");

    // 来自 NVIDIA GT 710 / RTX 5070、Intel Iris Xe、AMD Radeon 780M 真机采样。
    let max_vertex_uniform_vectors = if is_nvidia { 4095 } else { 4096 };
    let max_vertex_uniform_components = if is_nvidia { 16380 } else { 16384 };
    let max_combined_vertex_uniform_components = if is_nvidia { 212_988 } else { 212_992 };
    let max_samples = if is_intel { 16 } else { 8 };

    let mut params_map = serde_json::Map::new();
    params_map.insert("ALIASED_POINT_SIZE_RANGE".into(), json!([1, 1024]));
    params_map.insert("ALIASED_LINE_WIDTH_RANGE".into(), json!([1, 1]));
    params_map.insert("MAX_VIEWPORT_DIMS".into(), json!([32767, 32767]));
    for (k, v) in [
        ("MAX_TEXTURE_SIZE", 16384_u64),
        ("SUBPIXEL_BITS", 4),
        ("RED_BITS", 8),
        ("GREEN_BITS", 8),
        ("BLUE_BITS", 8),
        ("ALPHA_BITS", 8),
        ("DEPTH_BITS", 24),
        ("STENCIL_BITS", 0),
        ("SAMPLE_BUFFERS", 1),
        ("SAMPLES", 4),
        ("MAX_VERTEX_ATTRIBS", 16),
        ("MAX_VERTEX_UNIFORM_VECTORS", max_vertex_uniform_vectors),
        ("MAX_VARYING_VECTORS", 30),
        ("MAX_COMBINED_TEXTURE_IMAGE_UNITS", 32),
        ("MAX_VERTEX_TEXTURE_IMAGE_UNITS", 16),
        ("MAX_TEXTURE_IMAGE_UNITS", 16),
        ("MAX_FRAGMENT_UNIFORM_VECTORS", 1024),
        ("MAX_CUBE_MAP_TEXTURE_SIZE", 16384),
        ("MAX_RENDERBUFFER_SIZE", 16384),
        ("MAX_TEXTURE_MAX_ANISOTROPY_EXT", 16),
        ("MAX_3D_TEXTURE_SIZE", 2048),
        ("MAX_ELEMENTS_VERTICES", 2_147_483_647),
        ("MAX_ELEMENTS_INDICES", 2_147_483_647),
        ("MAX_TEXTURE_LOD_BIAS", 2),
        ("MAX_DRAW_BUFFERS", 8),
        ("MAX_FRAGMENT_UNIFORM_COMPONENTS", 4096),
        ("MAX_VERTEX_UNIFORM_COMPONENTS", max_vertex_uniform_components),
        ("MAX_ARRAY_TEXTURE_LAYERS", 2048),
        ("MAX_PROGRAM_TEXEL_OFFSET", 7),
        ("MAX_VARYING_COMPONENTS", 120),
        ("MAX_TRANSFORM_FEEDBACK_SEPARATE_COMPONENTS", 4),
        ("MAX_TRANSFORM_FEEDBACK_INTERLEAVED_COMPONENTS", 120),
        ("MAX_TRANSFORM_FEEDBACK_SEPARATE_ATTRIBS", 4),
        ("MAX_COLOR_ATTACHMENTS", 8),
        ("MAX_SAMPLES", max_samples),
        ("MAX_VERTEX_UNIFORM_BLOCKS", 12),
        ("MAX_FRAGMENT_UNIFORM_BLOCKS", 12),
        ("MAX_COMBINED_UNIFORM_BLOCKS", 24),
        ("MAX_UNIFORM_BUFFER_BINDINGS", 24),
        ("MAX_UNIFORM_BLOCK_SIZE", 65536),
        ("MAX_COMBINED_VERTEX_UNIFORM_COMPONENTS", max_combined_vertex_uniform_components),
        ("MAX_COMBINED_FRAGMENT_UNIFORM_COMPONENTS", 200_704),
        ("MAX_VERTEX_OUTPUT_COMPONENTS", 120),
        ("MAX_FRAGMENT_INPUT_COMPONENTS", 120),
        ("MAX_ELEMENT_INDEX", 4_294_967_294),
    ] {
        params_map.insert(k.into(), Value::from(v));
    }
    let params = Value::Object(params_map);

    let exts1 = vec![
        "ANGLE_instanced_arrays",
        "EXT_blend_minmax",
        "EXT_clip_control",
        "EXT_color_buffer_half_float",
        "EXT_depth_clamp",
        "EXT_disjoint_timer_query",
        "EXT_float_blend",
        "EXT_frag_depth",
        "EXT_polygon_offset_clamp",
        "EXT_shader_texture_lod",
        "EXT_texture_compression_bptc",
        "EXT_texture_compression_rgtc",
        "EXT_texture_filter_anisotropic",
        "EXT_texture_mirror_clamp_to_edge",
        "EXT_sRGB",
        "KHR_parallel_shader_compile",
        "OES_element_index_uint",
        "OES_fbo_render_mipmap",
        "OES_standard_derivatives",
        "OES_texture_float",
        "OES_texture_float_linear",
        "OES_texture_half_float",
        "OES_texture_half_float_linear",
        "OES_vertex_array_object",
        "WEBGL_blend_func_extended",
        "WEBGL_color_buffer_float",
        "WEBGL_compressed_texture_s3tc",
        "WEBGL_compressed_texture_s3tc_srgb",
        "WEBGL_debug_renderer_info",
        "WEBGL_debug_shaders",
        "WEBGL_depth_texture",
        "WEBGL_draw_buffers",
        "WEBGL_lose_context",
        "WEBGL_multi_draw",
        "WEBGL_polygon_mode",
    ];

    let exts2 = vec![
        "EXT_clip_control",
        "EXT_color_buffer_float",
        "EXT_color_buffer_half_float",
        "EXT_conservative_depth",
        "EXT_depth_clamp",
        "EXT_disjoint_timer_query_webgl2",
        "EXT_float_blend",
        "EXT_polygon_offset_clamp",
        "EXT_render_snorm",
        "EXT_texture_compression_bptc",
        "EXT_texture_compression_rgtc",
        "EXT_texture_filter_anisotropic",
        "EXT_texture_mirror_clamp_to_edge",
        "EXT_texture_norm16",
        "KHR_parallel_shader_compile",
        "NV_shader_noperspective_interpolation",
        "OES_draw_buffers_indexed",
        "OES_sample_variables",
        "OES_shader_multisample_interpolation",
        "OES_texture_float_linear",
        "OVR_multiview2",
        "WEBGL_blend_func_extended",
        "WEBGL_clip_cull_distance",
        "WEBGL_compressed_texture_s3tc",
        "WEBGL_compressed_texture_s3tc_srgb",
        "WEBGL_debug_renderer_info",
        "WEBGL_debug_shaders",
        "WEBGL_lose_context",
        "WEBGL_multi_draw",
        "WEBGL_polygon_mode",
        "WEBGL_provoking_vertex",
        "WEBGL_stencil_texturing",
    ];

    (params, exts1, exts2)
}

/// 根据两位 ISO 国家代码给出默认时区与首选语言，用于代理地域自动对齐。
pub fn geo_defaults(country_code: &str) -> Option<(&'static str, Vec<&'static str>)> {
    match country_code.trim().to_ascii_uppercase().as_str() {
        "US" => Some(("America/New_York", vec!["en-US", "en"])),
        "CA" => Some(("America/Toronto", vec!["en-CA", "en"])),
        "GB" | "UK" => Some(("Europe/London", vec!["en-GB", "en"])),
        "DE" => Some(("Europe/Berlin", vec!["de-DE", "de", "en"])),
        "FR" => Some(("Europe/Paris", vec!["fr-FR", "fr", "en"])),
        "NL" => Some(("Europe/Amsterdam", vec!["nl-NL", "nl", "en"])),
        "ES" => Some(("Europe/Madrid", vec!["es-ES", "es", "en"])),
        "IT" => Some(("Europe/Rome", vec!["it-IT", "it", "en"])),
        "CH" => Some(("Europe/Zurich", vec!["de-CH", "de", "en"])),
        "SE" => Some(("Europe/Stockholm", vec!["sv-SE", "sv", "en"])),
        "JP" => Some(("Asia/Tokyo", vec!["ja-JP", "ja", "en"])),
        "KR" => Some(("Asia/Seoul", vec!["ko-KR", "ko", "en"])),
        "SG" => Some(("Asia/Singapore", vec!["en-SG", "en", "zh-CN"])),
        "HK" => Some(("Asia/Hong_Kong", vec!["zh-HK", "zh", "en"])),
        "TW" => Some(("Asia/Taipei", vec!["zh-TW", "zh", "en"])),
        "CN" => Some(("Asia/Shanghai", vec!["zh-CN", "zh", "en"])),
        "AU" => Some(("Australia/Sydney", vec!["en-AU", "en"])),
        "IN" => Some(("Asia/Kolkata", vec!["en-IN", "en"])),
        "BR" => Some(("America/Sao_Paulo", vec!["pt-BR", "pt", "en"])),
        "MX" => Some(("America/Mexico_City", vec!["es-MX", "es", "en"])),
        "AE" => Some(("Asia/Dubai", vec!["en-US", "ar-AE", "en"])),
        "TH" => Some(("Asia/Bangkok", vec!["th-TH", "th", "en"])),
        "VN" => Some(("Asia/Ho_Chi_Minh", vec!["vi-VN", "vi", "en"])),
        "ID" => Some(("Asia/Jakarta", vec!["id-ID", "id", "en"])),
        "MY" => Some(("Asia/Kuala_Lumpur", vec!["ms-MY", "en-MY", "en"])),
        "PH" => Some(("Asia/Manila", vec!["en-PH", "en"])),
        _ => None,
    }
}

fn default_ua(os: OsProfile) -> String {
    format!(
        "Mozilla/5.0 ({}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{DEFAULT_CHROME_MAJOR}.0.0.0 Safari/537.36",
        os.ua_os_fragment()
    )
}

fn win_fonts() -> Vec<String> {
    [
        "Arial",
        "Calibri",
        "Cambria",
        "Consolas",
        "Courier New",
        "Georgia",
        "Microsoft YaHei",
        "Segoe UI",
        "Tahoma",
        "Times New Roman",
        "Trebuchet MS",
        "Verdana",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn mac_fonts() -> Vec<String> {
    [
        "Arial",
        "Avenir",
        "Courier New",
        "Geneva",
        "Georgia",
        "Helvetica",
        "Helvetica Neue",
        "Menlo",
        "PingFang SC",
        "San Francisco",
        "Times New Roman",
        "Verdana",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn linux_fonts() -> Vec<String> {
    [
        "Cantarell",
        "DejaVu Sans",
        "DejaVu Sans Mono",
        "DejaVu Serif",
        "Liberation Mono",
        "Liberation Sans",
        "Liberation Serif",
        "Noto Sans",
        "Noto Sans CJK SC",
        "Ubuntu",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// 预置指纹模板库：每份模板均经过跨字段自洽校验。
pub fn templates() -> Vec<FingerprintTemplate> {
    vec![
        FingerprintTemplate {
            id: "win11-rtx3060".into(),
            label: "Windows 11 · RTX 3060 (1920×1080)".into(),
            os: OsProfile::Windows11,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::Windows11,
                seed: 100_001,
                user_agent: default_ua(OsProfile::Windows11),
                platform: "Win32".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "America/New_York".into(),
                follow_proxy_geo: true,
                screen_width: 1920,
                screen_height: 1080,
                device_pixel_ratio: 1.0,
                hardware_concurrency: 12,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (NVIDIA)".into(),
                webgl_renderer: "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 (0x00002504) Direct3D11 vs_5_0 ps_5_0, D3D11)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: win_fonts(),
            },
        },
        FingerprintTemplate {
            id: "win11-iris-xe".into(),
            label: "Windows 11 笔记本 · Intel Iris Xe (1920×1080 125%)".into(),
            os: OsProfile::Windows11,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::Windows11,
                seed: 100_002,
                user_agent: default_ua(OsProfile::Windows11),
                platform: "Win32".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "America/Los_Angeles".into(),
                follow_proxy_geo: true,
                screen_width: 1920,
                screen_height: 1080,
                device_pixel_ratio: 1.25,
                hardware_concurrency: 8,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (Intel)".into(),
                webgl_renderer: "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics (0x00009A49) Direct3D11 vs_5_0 ps_5_0, D3D11)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: win_fonts(),
            },
        },
        FingerprintTemplate {
            id: "win10-gtx1660".into(),
            label: "Windows 10 · GTX 1660 (2560×1440)".into(),
            os: OsProfile::Windows10,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::Windows10,
                seed: 100_003,
                user_agent: default_ua(OsProfile::Windows10),
                platform: "Win32".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "America/Chicago".into(),
                follow_proxy_geo: true,
                screen_width: 2560,
                screen_height: 1440,
                device_pixel_ratio: 1.0,
                hardware_concurrency: 8,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (NVIDIA)".into(),
                webgl_renderer: "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 SUPER Direct3D11 vs_5_0 ps_5_0, D3D11)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: win_fonts(),
            },
        },
        FingerprintTemplate {
            id: "macos-m2".into(),
            label: "macOS Apple Silicon · M2 (1512×982 Retina)".into(),
            os: OsProfile::MacosArm,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::MacosArm,
                seed: 100_004,
                user_agent: default_ua(OsProfile::MacosArm),
                platform: "MacIntel".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "America/Los_Angeles".into(),
                follow_proxy_geo: true,
                screen_width: 1512,
                screen_height: 982,
                device_pixel_ratio: 2.0,
                hardware_concurrency: 8,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (Apple)".into(),
                webgl_renderer: "ANGLE (Apple, ANGLE Metal Renderer: Apple M2, Unspecified Version)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: mac_fonts(),
            },
        },
        FingerprintTemplate {
            id: "macos-intel".into(),
            label: "macOS Intel · Radeon Pro (1440×900 Retina)".into(),
            os: OsProfile::MacosIntel,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::MacosIntel,
                seed: 100_005,
                user_agent: default_ua(OsProfile::MacosIntel),
                platform: "MacIntel".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "America/New_York".into(),
                follow_proxy_geo: true,
                screen_width: 1440,
                screen_height: 900,
                device_pixel_ratio: 2.0,
                hardware_concurrency: 8,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (AMD)".into(),
                webgl_renderer: "ANGLE (AMD, AMD Radeon Pro 5300M OpenGL Engine, OpenGL 4.1)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: mac_fonts(),
            },
        },
        FingerprintTemplate {
            id: "linux-x64-mesa".into(),
            label: "Linux x64 · Mesa Intel (1920×1080)".into(),
            os: OsProfile::LinuxX64,
            config: FingerprintConfig {
                enabled: true,
                os: OsProfile::LinuxX64,
                seed: 100_006,
                user_agent: default_ua(OsProfile::LinuxX64),
                platform: "Linux x86_64".into(),
                vendor: default_vendor(),
                languages: vec!["en-US".into(), "en".into()],
                timezone: "Europe/Berlin".into(),
                follow_proxy_geo: true,
                screen_width: 1920,
                screen_height: 1080,
                device_pixel_ratio: 1.0,
                hardware_concurrency: 8,
                device_memory: 8.0,
                webgl_vendor: "Google Inc. (Intel)".into(),
                webgl_renderer: "ANGLE (Intel, Mesa Intel(R) UHD Graphics 770 (ADL-S GT1), OpenGL 4.6)".into(),
                canvas_noise: true,
                audio_noise: true,
                rects_noise: true,
                webgpu_allow: false,
                webrtc_mode: WebRtcMode::ProxyOnly,
                fonts: linux_fonts(),
            },
        },
    ]
}

fn next_u32(state: &mut u64) -> u32 {
    // SplitMix64 步进，确保同种子确定性生成。
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) as u32
}

struct OsPool {
    screens: &'static [(u32, u32, f64)],
    gpus: &'static [(&'static str, &'static str)],
    cores: &'static [u32],
    memories: &'static [f64],
    fonts: Vec<String>,
}

/// 按目标系统生成一份随机但完全自洽的指纹配置。传入 `seed` 可确定性复现。
pub fn generate(os: OsProfile, seed: Option<u32>) -> FingerprintConfig {
    let seed = seed.unwrap_or_else(|| {
        let bytes = Uuid::new_v4().into_bytes();
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).max(1)
    });
    let mut rng = u64::from(seed);

    let OsPool { screens, gpus, cores, memories, fonts } = match os {
        OsProfile::Windows11 | OsProfile::Windows10 => OsPool {
            screens: &[(1920, 1080, 1.0), (1920, 1080, 1.25), (2560, 1440, 1.0), (1536, 864, 1.25)],
            gpus: &[
                (
                    "Google Inc. (NVIDIA)",
                    "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 (0x00002504) Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
                (
                    "Google Inc. (NVIDIA)",
                    "ANGLE (NVIDIA, NVIDIA GeForce RTX 4060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
                (
                    "Google Inc. (Intel)",
                    "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics (0x00009A49) Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
                (
                    "Google Inc. (AMD)",
                    "ANGLE (AMD, AMD Radeon RX 6600 Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
            ],
            cores: &[4, 6, 8, 12, 16],
            memories: &[4.0, 8.0],
            fonts: win_fonts(),
        },
        OsProfile::MacosArm => OsPool {
            screens: &[(1440, 900, 2.0), (1512, 982, 2.0), (1728, 1117, 2.0), (1680, 1050, 2.0)],
            gpus: &[
                (
                    "Google Inc. (Apple)",
                    "ANGLE (Apple, ANGLE Metal Renderer: Apple M1, Unspecified Version)",
                ),
                (
                    "Google Inc. (Apple)",
                    "ANGLE (Apple, ANGLE Metal Renderer: Apple M2, Unspecified Version)",
                ),
                (
                    "Google Inc. (Apple)",
                    "ANGLE (Apple, ANGLE Metal Renderer: Apple M3, Unspecified Version)",
                ),
                (
                    "Google Inc. (Apple)",
                    "ANGLE (Apple, ANGLE Metal Renderer: Apple M4, Unspecified Version)",
                ),
            ],
            cores: &[8, 10, 12],
            memories: &[8.0],
            fonts: mac_fonts(),
        },
        OsProfile::MacosIntel => OsPool {
            screens: &[(1440, 900, 2.0), (1680, 1050, 2.0)],
            gpus: &[
                (
                    "Google Inc. (Intel)",
                    "ANGLE (Intel Inc., Intel(R) Iris(TM) Plus Graphics 645, OpenGL 4.1)",
                ),
                (
                    "Google Inc. (AMD)",
                    "ANGLE (AMD, AMD Radeon Pro 5300M OpenGL Engine, OpenGL 4.1)",
                ),
            ],
            cores: &[4, 8, 12],
            memories: &[8.0],
            fonts: mac_fonts(),
        },
        OsProfile::LinuxX64 => OsPool {
            screens: &[(1920, 1080, 1.0), (2560, 1440, 1.0)],
            gpus: &[
                (
                    "Google Inc. (Intel)",
                    "ANGLE (Intel, Mesa Intel(R) UHD Graphics 770 (ADL-S GT1), OpenGL 4.6)",
                ),
                (
                    "Google Inc. (AMD)",
                    "ANGLE (AMD, AMD Radeon Graphics (radeonsi, renoir, LLVM 18.1.3), OpenGL 4.6)",
                ),
            ],
            cores: &[4, 8, 12, 16],
            memories: &[4.0, 8.0],
            fonts: linux_fonts(),
        },
    };

    let (w, h, dpr) = screens[(next_u32(&mut rng) as usize) % screens.len()];
    let (webgl_vendor, webgl_renderer) = gpus[(next_u32(&mut rng) as usize) % gpus.len()];
    let hardware_concurrency = cores[(next_u32(&mut rng) as usize) % cores.len()];
    let device_memory = memories[(next_u32(&mut rng) as usize) % memories.len()];

    FingerprintConfig {
        enabled: true,
        os,
        seed,
        user_agent: default_ua(os),
        platform: os.expected_platform().into(),
        vendor: default_vendor(),
        languages: vec!["en-US".into(), "en".into()],
        timezone: "America/New_York".into(),
        follow_proxy_geo: true,
        screen_width: w,
        screen_height: h,
        device_pixel_ratio: dpr,
        hardware_concurrency,
        device_memory,
        webgl_vendor: webgl_vendor.into(),
        webgl_renderer: webgl_renderer.into(),
        canvas_noise: true,
        audio_noise: true,
        rects_noise: true,
        webgpu_allow: false,
        webrtc_mode: WebRtcMode::ProxyOnly,
        fonts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_templates_are_valid_and_consistent() {
        for tpl in templates() {
            tpl.config.validate().expect(&tpl.id);
            let issues = tpl.config.check_consistency();
            assert!(issues.is_empty(), "模板 {} 不自洽: {:?}", tpl.id, issues);
        }
    }

    #[test]
    fn generate_is_deterministic_and_consistent_for_every_os() {
        for os in [
            OsProfile::Windows11,
            OsProfile::Windows10,
            OsProfile::MacosArm,
            OsProfile::MacosIntel,
            OsProfile::LinuxX64,
        ] {
            let a = generate(os, Some(42));
            let b = generate(os, Some(42));
            assert_eq!(a, b);
            a.validate().unwrap();
            assert!(a.check_consistency().is_empty());
        }
    }

    #[test]
    fn consistency_catches_os_gpu_and_platform_contradictions() {
        let mut fp = generate(OsProfile::Windows11, Some(7));
        fp.platform = "MacIntel".into();
        fp.webgl_renderer = "ANGLE (Apple, Apple M2)".into();
        let issues = fp.check_consistency();
        assert!(issues.iter().any(|i| i.field == "platform" && i.severity == IssueSeverity::Error));
        assert!(
            issues
                .iter()
                .any(|i| i.field == "webgl_renderer" && i.severity == IssueSeverity::Error)
        );
    }

    #[test]
    fn proxy_geo_alignment_updates_timezone_and_language() {
        let fp = generate(OsProfile::Windows11, Some(9));
        let jp = fp.resolved_for_launch(Some("JP"));
        assert_eq!(jp.timezone, "Asia/Tokyo");
        assert_eq!(jp.languages, vec!["ja-JP", "ja", "en"]);

        let mut fixed = fp.clone();
        fixed.follow_proxy_geo = false;
        let unchanged = fixed.resolved_for_launch(Some("JP"));
        assert_eq!(unchanged.timezone, fp.timezone);
    }

    #[test]
    fn client_hints_match_os_profile() {
        let fp = generate(OsProfile::MacosArm, Some(11));
        let meta = fp.client_hints_metadata(160);
        assert_eq!(meta["platform"], "macOS");
        assert_eq!(meta["architecture"], "arm");
        assert_eq!(meta["fullVersion"], "160.0.0.0");
    }

    #[test]
    fn kernel_json_includes_full_pillar1_surfaces() {
        let fp = generate(OsProfile::Windows11, Some(12345));
        let json = fp.to_kernel_json(Some("203.0.113.42"), Some("US"));
        assert_eq!(json["version"], 1);
        assert_eq!(json["seed"], "12345");
        assert_eq!(json["webgpu"]["mode"], "block");
        assert_eq!(json["webrtc"]["mode"], "proxy");
        assert_eq!(json["webrtc"]["publicIp"], "203.0.113.42");
        assert!(json["webgl"]["params"]["MAX_TEXTURE_SIZE"].as_i64().unwrap() > 0);
        assert!(!json["webgl"]["extensions"].as_array().unwrap().is_empty());
        assert!(!json["webgl"]["extensions2"].as_array().unwrap().is_empty());
        assert!(!json["fonts"]["list"].as_array().unwrap().is_empty());
        assert!(json["geolocation"]["lat"].is_number());
        assert_eq!(json["noise"]["rects"], true);
    }
}
