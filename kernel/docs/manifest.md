# 内核版本清单

主控用这份清单决定下载哪个内核，并确认下载的文件没有被改过。本文是主控实现下载、校验和安装时的依据；
参考实现是 [`manifest.py`](../scripts/bottreas_kernel/manifest.py)。

## 信封

清单文件是 JSON：

```json
{
  "payload": "<载荷原始字节的 base64>",
  "signatures": [
    { "key_id": "<16 位十六进制>", "signature": "<base64>" }
  ]
}
```

- 签名算法是 Ed25519。被签名的内容是 ASCII 文本 `bottreas-kernel-manifest-v1`、一个换行符（`\n`）和载荷原始字节，依次相接。
- `key_id` 是 32 字节原始公钥的 SHA-256 的前 16 位小写十六进制，只用来挑选公钥，本身不作为信任依据。
- base64 使用标准字母表，带填充，不含换行。
- 主控内置一把或多把公钥，任何一个签名用其中一把验过即可。

载荷放在 base64 里，是为了让签名对应确定的字节，不必约定 JSON 的规范写法。

## 载荷

```json
{
  "schema": 1,
  "sequence": 7,
  "generated_at": "2026-12-14T00:00:00Z",
  "kernels": [
    {
      "version": "160.0.8195.20",
      "build": 1,
      "platform": "macos-arm64",
      "url": "https://example.com/bottreas-kernel-160.0.8195.20-1-macos-arm64.zip",
      "size": 123456789,
      "sha256": "<64 位小写十六进制>",
      "executable": "Bottreas.app/Contents/MacOS/Bottreas"
    }
  ]
}
```

| 字段 | 含义 |
|---|---|
| `schema` | 格式版本，现在是 1。不认识的值要拒绝 |
| `sequence` | 正整数，每次发布加一 |
| `generated_at` | 生成时间，UTC，仅供显示 |
| `version` | Chromium 版本，四段数字，按数字逐段比较 |
| `build` | 同一 Chromium 版本的包序号，从 1 开始 |
| `platform` | `macos-arm64` 或 `windows-x64` |
| `url` | 下载地址，必须是 https，不含用户名和密码 |
| `size`、`sha256` | zip 文件的字节数和摘要 |
| `executable` | 解压后主程序的相对路径，用 `/` 分隔 |

所有字段都必填，未知字段和重复字段都要拒绝。同一平台可以有多条，取 `(version, build)` 最大的一条。

## 主控的处理顺序

1. 下载信封并限制大小（建议 1 MB 以内），验签。**验签通过之前不解析载荷。**
2. 检查 `schema` 和全部字段。
3. 拒绝 `sequence` 小于本机已接受过的最大值的清单，防止有人用旧清单让用户停在有漏洞的版本。相等时正常处理。验证通过后保存这个最大值。
4. 选出本平台最新的内核。已安装就结束；不自动降级。
5. 下载到临时文件，超过 `size` 立即中止，再核对大小和 SHA-256。重定向后的地址也必须是 https。
6. 解压到同一磁盘上的临时目录。拒绝绝对路径、`..` 和指向目录外的软链接。
7. 确认 `executable` 存在，然后改名为最终目录 `<version>-<build>`。改名是原子操作，不会留下装了一半的内核。

平台差异：

- **macOS**：应用里有软链接和可执行权限，必须用 `ditto -x -k` 或能保留它们的库解压，否则签名失效。安装后用 `codesign --verify --deep --strict` 确认。
- **Windows**：包里的顶层目录是 `bottreas-kernel/`，`chrome.exe` 旁边的版本目录不能移动或改名。

## 生成与签名

签名私钥决定用户会安装什么程序，**不能放进 CI，也不能放进仓库**。在离线或受控的机器上操作：

```bash
python3 -m pip install -r kernel/requirements.txt
```

只做一次，生成密钥。私钥文件没有加密，请存到加密的介质并另做备份；输出的公钥内置到主控：

```bash
python3 kernel/scripts/kernel.py keygen /Volumes/<加密盘>/manifest.pem
```

每次发布，先把两个平台的正式包下载到同一个目录：

```bash
python3 kernel/scripts/kernel.py manifest-create --packages dist --build 1 --sequence 1 --base-url https://example.com/kernel --key /Volumes/<加密盘>/manifest.pem --output manifest.json
```

发布前再校验一遍清单和文件：

```bash
python3 kernel/scripts/kernel.py manifest-verify manifest.json --public-key <公钥> --packages dist
```

只发布一个平台时加 `--platform`。注意新清单会整个替换旧清单：只写一个平台，另一个平台就查不到内核了。

**更换密钥**：先发布内置新旧两把公钥的主控；过渡期内用两个 `--key` 同时签名；旧主控基本淘汰后再停用旧密钥。
旧私钥丢失又没有提前换过密钥的话，已安装的主控将无法再收到内核更新，只能让用户重装主控。
