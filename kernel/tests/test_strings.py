import tempfile
import unittest
from pathlib import Path

from bottreas_kernel import strings

# 正文和 id 取自 160.0.8195.20 的 components_chromium_strings.grd 与对应 xtb。
REAL_BODY = """
          Chromium is made possible by the <ph name="BEGIN_LINK_CHROMIUM">&lt;a target="_blank" href="$1"&gt;</ph>Chromium<ph name="END_LINK_CHROMIUM">&lt;/a&gt;</ph> open source project.
        """
REAL_ID = "7681937895330411637"

GRD = """<?xml version="1.0"?>
<grit>
  <translations>
    <file path="t/x_zh-CN.xtb" lang="zh-CN" />
  </translations>
  <messages>
    <!-- <message name="IDS_NO">Chromium</message> -->
    <message name="IDS_A" desc="About Chromium, not > shown">
      About Chromium
    </message>
    <message name="IDS_LINK" desc="">{link}</message>
    <message name="IDS_M" desc="" meaning="menu">Quit Chromium</message>
    <message name="IDS_OS" desc="">Restart ChromiumOS</message>
    <message name="IDS_C" desc="">The Chromium Authors</message>
    <message name="IDS_FIXED" desc="" translateable="false">Chromium</message>
    <message name="IDS_NEW" desc="">New in Chromium</message>
    {part}
  </messages>
</grit>
"""


class StringsTest(unittest.TestCase):
    def test_id_matches_grit(self):
        self.assertEqual(strings.message_id(REAL_BODY), REAL_ID)
        self.assertNotEqual(strings.message_id("x", "menu"), strings.message_id("x"))

    def test_rebrand(self):
        ident = strings.message_id
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            main, other = (src / name for name in strings.GRDS)
            for path in (main, other):
                (path.parent / "t").mkdir(parents=True)
            main.write_text(GRD.format(link=REAL_BODY, part='<part file="p.grdp" />'), "utf-8")
            (main.parent / "p.grdp").write_text(
                '<grit-part><message name="IDS_P" desc="">Use Chromium</message></grit-part>', "utf-8")
            other.write_text("<grit></grit>", "utf-8")
            for name in strings.SHARED_GRDS:
                (src / name).parent.mkdir(parents=True, exist_ok=True)
                (src / name).write_text("<grit></grit>", "utf-8")
            xtb = main.parent / "t/x_zh-CN.xtb"
            xtb.write_text(
                f'<translation id="{ident("About Chromium")}">关于Chromium浏览器</translation>\n'
                f'<translation id="{REAL_ID}">Chromium 离不开<ph name="BEGIN_LINK_CHROMIUM" />Chromium<ph name="END_LINK_CHROMIUM" />项目</translation>\n'
                f'<translation id="{ident("Quit Chromium", "menu")}">退出 Chromium</translation>\n'
                f'<translation id="{ident("Use Chromium")}">使用 Chromium</translation>\n'
                f'<translation id="{ident("Restart ChromiumOS")}">重启 Chromium 操作系统</translation>\n'
                f'<translation id="{ident("The Chromium Authors")}">Chromium 作者</translation>\n', "utf-8")

            report = strings.rebrand(src)
            self.assertEqual(report, (6, {"zh-CN": 4}, {"zh-CN": 1}))
            text = main.read_text("utf-8")
            self.assertIn("About Bottreas\n", text)
            self.assertIn('desc="About Chromium, not > shown"', text)
            self.assertIn('<!-- <message name="IDS_NO">Chromium</message> -->', text)
            self.assertIn("Restart ChromiumOS", text)
            self.assertIn("The Chromium Authors", text)
            self.assertIn("</ph>Chromium<ph", text)
            translated = xtb.read_text("utf-8")
            self.assertIn(f'id="{ident("About Bottreas")}">关于Bottreas浏览器<', translated)
            self.assertIn(f'id="{ident("Quit Bottreas", "menu")}">退出 Bottreas<', translated)
            self.assertIn('>Bottreas 离不开<ph name="BEGIN_LINK_CHROMIUM" />Chromium<', translated)
            self.assertIn("重启 Chromium 操作系统", translated)
            self.assertIn("Chromium 作者", translated)

            self.assertEqual(strings.rebrand(src).messages, 0)
            self.assertEqual(xtb.read_text("utf-8"), translated)

    def test_shared_chromium(self):
        rule = strings.CHROME_RULE
        self.assertEqual(rule.old.sub(strings.NAME, "Relaunch Chromium"), "Relaunch Bottreas")
        for text in ("The Chromium Authors", "The Chromium Projects", "Chromium Certificate Transparency Policy"):
            self.assertTrue(rule.keep.search(text), text)
        self.assertEqual(rule.old.sub(strings.NAME, "ChromiumOS"), "ChromiumOS")

    def test_merged_translations_kept_once(self):
        ident = strings.message_id
        chrome, chromium, same = ident("Open Chrome"), ident("Open Chromium"), ident("Open Bottreas")
        xtb = (f'<translation id="{chrome}">打开 Chrome</translation>\n'
               f'<translation id="{chromium}">打开 Chromium</translation>\n'
               f'<translation id="{same}">打开 Bottreas</translation>\n')
        text, found = strings._rewrite_translations(xtb, {chrome: same, chromium: same}, strings.CHROME_RULE)
        self.assertEqual(text.count(f'id="{same}"'), 1)
        self.assertEqual(found, {chrome, chromium})

    def test_shared_chrome(self):
        ident = strings.message_id
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            for name in strings.GRDS:
                (src / name).parent.mkdir(parents=True, exist_ok=True)
                (src / name).write_text("<grit></grit>", "utf-8")
            main, other = (src / name for name in strings.SHARED_GRDS)
            other.parent.mkdir(parents=True, exist_ok=True)
            other.write_text("<grit></grit>", "utf-8")
            (main.parent / "t").mkdir(parents=True)
            main.write_text("""<grit><translations><file path="t/g_zh-CN.xtb" lang="zh-CN" /></translations>
<messages>
<message name="IDS_SET" desc="">Open Chrome settings</message>
<message name="IDS_GC" desc="">Google Chrome is trying to help</message>
<message name="IDS_STORE" desc="">Get it from the Chrome Web Store for Chrome</message>
<message name="IDS_CAST" desc="">Use Chromecast with ChromeOS</message>
<message name="IDS_URL" desc="">Open chrome://settings</message>
<part file="a.grdp" />
</messages></grit>""", "utf-8")
            (main.parent / "a.grdp").write_text('<grit-part><part file="b.grdp" /></grit-part>', "utf-8")
            (main.parent / "b.grdp").write_text(
                '<grit-part><message name="IDS_NESTED" desc="">Relaunch Chrome</message></grit-part>', "utf-8")
            xtb = main.parent / "t/g_zh-CN.xtb"
            xtb.write_text(
                f'<translation id="{ident("Open Chrome settings")}">打开Chrome设置</translation>\n'
                f'<translation id="{ident("Google Chrome is trying to help")}">Google Chrome 正在尝试帮忙</translation>\n'
                f'<translation id="{ident("Get it from the Chrome Web Store for Chrome")}">从 Chrome 应用商店获取</translation>\n'
                f'<translation id="{ident("Relaunch Chrome")}">重新启动 Chrome</translation>\n', "utf-8")

            report = strings.rebrand(src)
            self.assertEqual(report, (3, {"zh-CN": 3}, {"zh-CN": 0}))
            text = main.read_text("utf-8")
            self.assertIn(">Open Bottreas settings<", text)
            self.assertIn(">Bottreas is trying to help<", text)
            self.assertIn("Chrome Web Store for Chrome", text)
            self.assertIn("Use Chromecast with ChromeOS", text)
            self.assertIn("chrome://settings", text)
            self.assertIn(">Relaunch Bottreas<", (main.parent / "b.grdp").read_text("utf-8"))
            translated = xtb.read_text("utf-8")
            self.assertIn(f'id="{ident("Open Bottreas settings")}">打开Bottreas设置<', translated)
            self.assertIn(f'id="{ident("Bottreas is trying to help")}">Bottreas 正在尝试帮忙<', translated)
            self.assertIn("从 Chrome 应用商店获取", translated)
            self.assertIn(f'id="{ident("Relaunch Bottreas")}">重新启动 Bottreas<', translated)
