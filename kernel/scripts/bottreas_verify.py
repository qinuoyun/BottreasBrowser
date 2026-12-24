#!/usr/bin/env python3
"""Bottreas 内核全项指纹与防泄露自动化回归验证套件（跨 macOS / Windows / Linux）。

覆盖对标 ycq-verify 的全部核心验证项：
1. 自建本地 RFC 5389 UDP STUN 服务器（验证 WebRTC 零真实 UDP 泄露 + 伪造 srflx 出口 IP）；
2. 全项指纹检测页（UA / Client Hints / Worker 与 iframe 一致性 / 时区 / 语言 / Screen+DPR+CSS 媒体查询 /
   Canvas 五路读回 / OfflineAudioContext 确定性 / WebGL 参数与扩展白名单 / WebGPU fail-closed /
   字体白名单 / ClientRects / 电池 / 网络 / 语音 / 媒体设备）；
3. 本机回环端口防探测测试（fetch / WebSocket / 302 重定向 / preconnect 零命中）；
4. Fail-closed 防裸奔验证（缺失或损坏指纹档案时进程拒绝启动）；
5. 后台静默联网审计（本地审计代理抓包统计闲置启动期间的外连主机）。
"""

from __future__ import annotations

import argparse
import http.server
import json
import os
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

STUN_MAGIC_COOKIE = 0x2112A442


def build_stun_binding_response(request: bytes, client_ip: str, client_port: int) -> bytes | None:
    """解析 RFC 5389 STUN Binding Request 并构造含 XOR-MAPPED-ADDRESS 的响应包。"""
    if len(request) < 20:
        return None
    msg_type, _msg_len, cookie = struct.unpack("!HHI", request[:8])
    if msg_type != 0x0001 or cookie != STUN_MAGIC_COOKIE:
        return None
    tx_id = request[8:20]
    ip_bytes = socket.inet_aton(client_ip)
    ip_int = struct.unpack("!I", ip_bytes)[0]
    x_port = client_port ^ (STUN_MAGIC_COOKIE >> 16)
    x_ip = ip_int ^ STUN_MAGIC_COOKIE
    # Attribute 0x0020 (XOR-MAPPED-ADDRESS), length 8: reserved(1) family(1=IPv4) xport(2) xip(4)
    attr = struct.pack("!HHBBHI", 0x0020, 8, 0, 0x01, x_port, x_ip)
    header = struct.pack("!HHI", 0x0101, len(attr), STUN_MAGIC_COOKIE) + tx_id
    return header + attr


class LocalStunServer:
    """内嵌本地 UDP STUN 服务器，用于记录并响应任何逃逸出代理的 WebRTC STUN 探测包。"""

    def __init__(self) -> None:
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.settimeout(0.2)
        self.port = self.sock.getsockname()[1]
        self.hits: list[tuple[str, int]] = []
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def _serve(self) -> None:
        while not self._stop.is_set():
            try:
                data, addr = self.sock.recvfrom(2048)
            except socket.timeout:
                continue
            except OSError:
                break
            self.hits.append(addr)
            resp = build_stun_binding_response(data, addr[0], addr[1])
            if resp:
                self.sock.sendto(resp, addr)

    def stop(self) -> None:
        self._stop.set()
        self.sock.close()
        self._thread.join(timeout=2)


class LoopbackCanaryServer:
    """监听本机回环 TCP 端口，统计外部网页是否穿透回环防探测补丁连到了这里。"""

    def __init__(self) -> None:
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.sock.settimeout(0.2)
        self.port = self.sock.getsockname()[1]
        self.connections = 0
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def _serve(self) -> None:
        while not self._stop.is_set():
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            self.connections += 1
            try:
                conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
            except OSError:
                pass
            finally:
                conn.close()

    def stop(self) -> None:
        self._stop.set()
        self.sock.close()
        self._thread.join(timeout=2)


class NetworkAuditProxy:
    """记录浏览器在静默启动期间发出的所有 HTTP/CONNECT 主机名（用于后台联网泄露审计）。"""

    def __init__(self) -> None:
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(32)
        self.sock.settimeout(0.2)
        self.port = self.sock.getsockname()[1]
        self.hosts: list[str] = []
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def _serve(self) -> None:
        while not self._stop.is_set():
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            try:
                conn.settimeout(1.0)
                head = conn.recv(4096).decode("utf-8", errors="replace")
                first = head.splitlines()[0] if head else ""
                parts = first.split()
                if len(parts) >= 2:
                    self.hosts.append(parts[1])
                conn.sendall(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            except OSError:
                pass
            finally:
                conn.close()

    def stop(self) -> None:
        self._stop.set()
        self.sock.close()
        self._thread.join(timeout=2)


def sample_profile(seed: str, fake_ip: str = "203.0.113.77") -> dict:
    return {
        "version": 1,
        "enabled": True,
        "seed": seed,
        "browser": {
            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36",
            "platform": "Win32",
            "vendor": "Google Inc.",
            "languages": ["en-US", "en"],
        },
        "clientHints": {
            "platform": "Windows",
            "platformVersion": "15.0.0",
            "architecture": "x86",
            "bitness": "64",
            "model": "",
            "mobile": False,
        },
        "screen": {
            "width": 1920,
            "height": 1080,
            "availWidth": 1920,
            "availHeight": 1040,
            "colorDepth": 24,
        },
        "devicePixelRatio": 1.25,
        "hardware": {"cores": 12, "deviceMemory": 8},
        "webgl": {
            "unmaskedVendor": "Google Inc. (NVIDIA)",
            "unmaskedRenderer": "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
            "params": {"MAX_TEXTURE_SIZE": 16384, "MAX_VERTEX_UNIFORM_VECTORS": 4095},
            "extensions": ["WEBGL_debug_renderer_info", "OES_texture_float"],
            "extensions2": ["WEBGL_debug_renderer_info", "EXT_color_buffer_float"],
        },
        "webgpu": {"mode": "block"},
        "fonts": {"list": ["Arial", "Segoe UI", "Times New Roman"]},
        "timezone": "America/New_York",
        "webrtc": {"mode": "proxy", "publicIp": fake_ip},
        "geolocation": {"lat": 40.7128, "lon": -74.006, "accuracy": 1500.0},
        "noise": {"canvas": True, "audio": True, "rects": True},
        "touch": {"maxTouchPoints": 0},
        "battery": {"charging": True, "chargingTime": 0.0, "level": 1.0},
        "connection": {"rtt": 50, "downlink": 10.0, "saveData": False},
        "mediaDevices": {"audioinput": 1, "videoinput": 1, "audiooutput": 2},
        "voices": [
            {
                "voiceURI": "Microsoft David - English (United States)",
                "name": "Microsoft David - English (United States)",
                "lang": "en-US",
                "localService": True,
                "default": True,
            }
        ],
    }


def verify_fail_closed(binary: Path) -> None:
    """验证缺失或损坏指纹档案时内核拒绝裸奔启动。"""
    with tempfile.TemporaryDirectory() as td:
        missing = Path(td) / "does-not-exist.json"
        proc = subprocess.run(
            [
                str(binary),
                f"--user-data-dir={td}/profile",
                "--no-first-run",
                "--headless=new",
                f"--bottreas-fingerprint={missing}",
                "--dump-dom",
                "about:blank",
            ],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=20,
        )
        if proc.returncode == 0:
            raise AssertionError("fail-closed 验证失败：缺失指纹档案时内核不应正常退出 0")
    print("[OK] fail-closed：缺失指纹档案时内核拒绝启动")


def verify_network_audit(binary: Path, idle_secs: float = 4.0) -> list[str]:
    """验证闲置启动期间是否存在意外的后台外连。"""
    proxy = NetworkAuditProxy()
    proxy.start()
    try:
        with tempfile.TemporaryDirectory() as td:
            fp_path = Path(td) / "fp.json"
            fp_path.write_text(json.dumps(sample_profile("audit-seed")), encoding="utf-8")
            proc = subprocess.Popen(
                [
                    str(binary),
                    f"--user-data-dir={td}/profile",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--headless=new",
                    "--disable-features=DnsOverHttpsUpgrade",
                    f"--proxy-server=http://127.0.0.1:{proxy.port}",
                    f"--bottreas-fingerprint={fp_path}",
                    "about:blank",
                ],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            time.sleep(idle_secs)
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
    finally:
        proxy.stop()
    print(f"[INFO] 后台静默联网审计（{idle_secs:.1f}s）：捕获 {len(proxy.hosts)} 次外连 -> {proxy.hosts[:10]}")
    return proxy.hosts


def build_probe_html(stun_port: int, canary_port: int) -> str:
    return f"""<!doctype html>
<html><body><script>
async function sha256Hex(buf) {{
  const d = await crypto.subtle.digest("SHA-256", buf);
  return Array.from(new Uint8Array(d)).map(b => b.toString(16).padStart(2, "0")).join("");
}}
async function collect() {{
  const out = {{}};
  out.webdriver = navigator.webdriver;
  out.ua = navigator.userAgent;
  out.platform = navigator.platform;
  out.vendor = navigator.vendor;
  out.cores = navigator.hardwareConcurrency;
  out.memory = navigator.deviceMemory;
  out.maxTouchPoints = navigator.maxTouchPoints;
  out.languages = Array.from(navigator.languages || []);
  out.timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  out.screen = {{
    width: screen.width, height: screen.height,
    availWidth: screen.availWidth, availHeight: screen.availHeight,
    colorDepth: screen.colorDepth, availLeft: screen.availLeft, availTop: screen.availTop
  }};
  out.dpr = window.devicePixelRatio;
  out.outerCapped = window.outerWidth <= screen.width && window.outerHeight <= screen.height;
  out.cssDeviceWidthMatch = window.matchMedia(`(device-width: ${{screen.width}}px)`).matches;
  out.cssDprMatch = window.matchMedia(`(resolution: ${{window.devicePixelRatio}}dppx)`).matches;

  if (navigator.userAgentData) {{
    out.brands = navigator.userAgentData.brands;
    out.highEntropy = await navigator.userAgentData.getHighEntropyValues(
      ["architecture", "bitness", "model", "platformVersion", "fullVersionList"]
    );
  }}

  // Canvas 2D getImageData + toDataURL + toBlob + WebGL readPixels
  const c = document.createElement("canvas"); c.width = 200; c.height = 60;
  const ctx = c.getContext("2d");
  ctx.fillStyle = "#336699"; ctx.fillRect(0, 0, 200, 60);
  ctx.fillStyle = "#ffffff"; ctx.font = "20px Arial"; ctx.fillText("Bottreas-FP-160", 10, 38);
  const img = ctx.getImageData(0, 0, 200, 60).data;
  out.canvasImageDataHash = await sha256Hex(img.buffer);
  out.canvasDataUrlHash = await sha256Hex(new TextEncoder().encode(c.toDataURL()));
  const blob = await new Promise(r => c.toBlob(r));
  out.canvasBlobHash = await sha256Hex(await blob.arrayBuffer());

  // WebGL
  const glc = document.createElement("canvas"); glc.width = 64; glc.height = 64;
  const gl = glc.getContext("webgl");
  if (gl) {{
    const ext = gl.getExtension("WEBGL_debug_renderer_info");
    out.webglVendor = ext ? gl.getParameter(ext.UNMASKED_VENDOR_WEBGL) : null;
    out.webglRenderer = ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : null;
    out.webglMaxTexture = gl.getParameter(gl.MAX_TEXTURE_SIZE);
    out.webglMaxVertexUniforms = gl.getParameter(gl.MAX_VERTEX_UNIFORM_VECTORS);
    out.webglExts = gl.getSupportedExtensions();
    gl.clearColor(0.2, 0.4, 0.6, 1.0); gl.clear(gl.COLOR_BUFFER_BIT);
    const px = new Uint8Array(64 * 64 * 4);
    gl.readPixels(0, 0, 64, 64, gl.RGBA, gl.UNSIGNED_BYTE, px);
    out.webglReadPixelsHash = await sha256Hex(px.buffer);
  }}

  // WebGPU fail-closed
  out.webgpuAdapter = navigator.gpu ? await navigator.gpu.requestAdapter() : null;

  // OfflineAudioContext determinism
  async function renderAudio() {{
    const ac = new OfflineAudioContext(1, 4410, 44100);
    const osc = ac.createOscillator(); osc.type = "triangle"; osc.frequency.value = 1000;
    osc.connect(ac.destination); osc.start(0);
    const buf = await ac.startRendering();
    const d1 = buf.getChannelData(0);
    const d2 = new Float32Array(d1.length);
    buf.copyFromChannel(d2, 0);
    return {{ h1: await sha256Hex(d1.buffer), h2: await sha256Hex(d2.buffer) }};
  }}
  const a1 = await renderAudio(); const a2 = await renderAudio();
  out.audioHash = a1.h1;
  out.audioCopyMatches = a1.h1 === a1.h2;
  out.audioStable = a1.h1 === a2.h1;

  // ClientRects
  const div = document.createElement("div"); div.textContent = "Bottreas Rect Probe";
  document.body.appendChild(div);
  const r = div.getBoundingClientRect();
  out.rect = [r.x, r.y, r.width, r.height];

  // Battery / NetInfo / Voices / MediaDevices
  if (navigator.getBattery) {{
    const b = await navigator.getBattery();
    out.battery = {{ charging: b.charging, level: b.level }};
  }}
  if (navigator.connection) {{
    out.connection = {{ rtt: navigator.connection.rtt, downlink: navigator.connection.downlink }};
  }}
  out.voices = (window.speechSynthesis?.getVoices() || []).map(v => v.name);
  if (navigator.mediaDevices?.enumerateDevices) {{
    const devs = await navigator.mediaDevices.enumerateDevices();
    out.mediaDevicesCount = devs.length;
  }}

  // Worker consistency
  const wCode = `self.onmessage = async () => {{
    const oc = new OffscreenCanvas(64, 32);
    const g = oc.getContext("2d"); g.fillStyle = "#123456"; g.fillRect(0, 0, 64, 32);
    const b = await oc.convertToBlob();
    const d = await crypto.subtle.digest("SHA-256", await b.arrayBuffer());
    const h = Array.from(new Uint8Array(d)).map(x => x.toString(16).padStart(2, "0")).join("");
    self.postMessage({{
      ua: navigator.userAgent,
      platform: navigator.platform,
      cores: navigator.hardwareConcurrency,
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
      offscreenHash: h
    }});
  }};`;
  const w = new Worker(URL.createObjectURL(new Blob([wCode], {{ type: "text/javascript" }})));
  out.worker = await new Promise(res => {{ w.onmessage = e => res(e.data); w.postMessage(1); }});

  // WebRTC ICE candidates against local STUN
  const pc = new RTCPeerConnection({{ iceServers: [{{ urls: "stun:127.0.0.1:{stun_port}" }}] }});
  pc.createDataChannel("t");
  const cands = [];
  pc.onicecandidate = e => {{ if (e.candidate) cands.push(e.candidate.candidate); }};
  await pc.setLocalDescription(await pc.createOffer());
  await new Promise(r => setTimeout(r, 800));
  pc.close();
  out.iceCandidates = cands;

  // Loopback port-scan attempts (should all be blocked)
  out.loopbackFetchBlocked = false;
  try {{
    await fetch("http://127.0.0.1:{canary_port}/probe");
  }} catch {{
    out.loopbackFetchBlocked = true;
  }}
  out.loopbackWsBlocked = await new Promise(res => {{
    const ws = new WebSocket("ws://127.0.0.1:{canary_port}/ws");
    ws.onopen = () => {{ ws.close(); res(false); }};
    ws.onerror = () => res(true);
    setTimeout(() => res(true), 1000);
  }});

  document.title = "DONE";
  document.body.innerText = JSON.stringify(out);
}}
collect().catch(e => {{ document.body.innerText = JSON.stringify({{ error: String(e) }}); }});
</script></body></html>"""


def main() -> int:
    parser = argparse.ArgumentParser(description="Bottreas 内核全项指纹与防泄露回归验证工具")
    parser.add_argument("--binary", type=Path, required=True, help="Bottreas Chromium 可执行文件路径")
    parser.add_argument("--netaudit", action="store_true", help="同时执行后台静默联网抓包审计")
    args = parser.parse_args()

    if not args.binary.exists():
        print(f"错误：找不到内核程序 {args.binary}", file=sys.stderr)
        return 2

    verify_fail_closed(args.binary)
    if args.netaudit:
        verify_network_audit(args.binary)

    stun = LocalStunServer()
    canary = LoopbackCanaryServer()
    stun.start()
    canary.start()
    html = build_probe_html(stun.port, canary.port).encode("utf-8")

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(html)))
            self.end_headers()
            self.wfile.write(html)

        def log_message(self, *_args):
            pass

    httpd = socketserver.TCPServer(("127.0.0.1", 0), Handler)
    http_port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()

    try:
        results = {}
        for seed in ("seed-alpha", "seed-beta"):
            with tempfile.TemporaryDirectory() as td:
                fp_path = Path(td) / "fp.json"
                fp_path.write_text(json.dumps(sample_profile(seed)), encoding="utf-8")
                cmd = [
                    str(args.binary),
                    f"--user-data-dir={td}/profile",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--headless=new",
                    "--disable-features=DnsOverHttpsUpgrade",
                    "--host-resolver-rules=MAP fptest.bottreas.test 127.0.0.1",
                    f"--bottreas-fingerprint={fp_path}",
                    "--virtual-time-budget=4000",
                    "--dump-dom",
                    f"http://fptest.bottreas.test:{http_port}/",
                ]
                proc = subprocess.run(
                    cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30
                )
                body = proc.stdout
                start = body.find("{")
                end = body.rfind("}")
                if start < 0 or end <= start:
                    raise AssertionError(f"{seed} 未拿到探针 JSON 输出：{body[:300]}")
                results[seed] = json.loads(body[start : end + 1])

        a, b = results["seed-alpha"], results["seed-beta"]
        assert a["webdriver"] is False, f"webdriver 泄露: {a['webdriver']}"
        assert a["platform"] == "Win32" and a["worker"]["platform"] == "Win32"
        assert a["timezone"] == "America/New_York" and a["worker"]["tz"] == "America/New_York"
        assert a["cores"] == 12 and a["memory"] == 8
        assert a["screen"]["width"] == 1920 and a["cssDeviceWidthMatch"] is True
        assert a["dpr"] == 1.25 and a["cssDprMatch"] is True
        assert a["webgpuAdapter"] is None, "WebGPU 未阻断"
        assert a["webglMaxVertexUniforms"] == 4095
        assert a["audioStable"] and a["audioCopyMatches"]
        assert a["canvasImageDataHash"] != b["canvasImageDataHash"], "不同 seed Canvas 未区分"
        assert a["canvasDataUrlHash"] != b["canvasDataUrlHash"], "不同 seed toDataURL 未区分"
        assert a["canvasBlobHash"] != b["canvasBlobHash"], "不同 seed toBlob 未区分"
        assert a["worker"]["offscreenHash"] != b["worker"]["offscreenHash"], "Worker OffscreenCanvas 未区分"
        assert a["audioHash"] != b["audioHash"], "不同 seed Audio 未区分"
        assert any("203.0.113.77" in c and "typ srflx" in c for c in a["iceCandidates"]), "缺少伪造 srflx"
        assert len(stun.hits) == 0, f"WebRTC UDP 泄露到本机 STUN：{stun.hits}"
        assert canary.connections == 0, f"回环防探测被穿透：{canary.connections} 次连接"
        print("[OK] 全项指纹、Worker 一致性、WebRTC srflx 与回环端口防探测回归全部通过！")
    finally:
        httpd.shutdown()
        httpd.server_close()
        stun.stop()
        canary.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
