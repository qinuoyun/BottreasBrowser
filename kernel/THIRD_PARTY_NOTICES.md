# 第三方声明

`kernel/scripts/build.sh` 和 `.github/workflows/kernel-platform.yml` 的分段接力流程改自
bottreas-cef，后者又改自 [OpenArch](https://github.com/dpfaffenbauer/OpenArch)。两者都使用 MIT 许可证：

```
MIT License

Copyright (c) 2026 Bottreas contributors
Copyright (c) 2026 Dominik Pfaffenbauer

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

`kernel/patches/` 修改的是 Chromium 源码，Chromium 使用 BSD 3-Clause 许可证，版权归
The Chromium Authors 所有。内核自带的 `chrome://credits` 页面列出全部开源组件的许可证。
