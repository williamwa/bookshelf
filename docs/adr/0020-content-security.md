# ADR-0020 书内容安全：沙箱与 CSP

- 状态：**已定**（原则）；具体配置**暂定**，需 M1 实测
- 日期：2026-12-20（DESIGN §4.4）；2026-12-21 复核
- 相关：ADR-0003、ADR-0007、ADR-0008、需求 S-1..S-4、风险 R13

## 背景

电子书是不可信输入：EPUB 是 HTML，可以带脚本；PDF 和压缩包可能是畸形或恶意文件。旧稿原则：书中 JavaScript 默认禁用（沙箱 iframe + 严格 CSP），书内容不能访问网络；解压限制总大小、条目数，防路径穿越；PDFium 和自研解析器接入 fuzzing。

## M0 现状（M0 报告）

- spike 配置为 `csp: null`（关闭了 Tauri 的 CSP）；
- 书中脚本在 iframe 内**可以执行**。

这是 spike 可以接受的，但必须在 M1 修掉。M0 报告 §4 第 7 条写的修法是“设置 CSP 并给 iframe 加 sandbox”；根据下一节核实的上游说明，sandbox 在 WebKit 上不起作用，**CSP 才是必需的那一层**（M0 报告本身不在本 PR 中修改）。

## 上游明确说明的约束（已核实）

foliate-js README 的 Security 一节（[README](https://github.com/johnfactotum/foliate-js#security)，2026-12-21 访问）写明：
- 该库**不支持**书中脚本，因为书内容通过 `blob:` URL 与应用**同源**提供，无法安全地运行脚本；
- 由于 [WebKit Bug 218086](https://bugs.webkit.org/show_bug.cgi?id=218086)，iframe 上**必须**带 `allow-scripts`，这让 iframe 的 `sandbox` 属性**失去作用**；
- 因此“必须使用 CSP 阻止除 `'self'` 以外的所有脚本”，并警告不要在没有 CSP 的情况下使用。

这意味着旧稿的“沙箱 iframe + 严格 CSP”中，**沙箱这一层在 WebKit（macOS 的 WKWebView、Linux 的 WebKitGTK）上实际不存在**，安全完全依赖 CSP。M0 的 `csp: null` 因此等于没有任何防护。

## 由此推出的做法（需 M1 实测）

- 应用页面的 CSP：`script-src 'self'`（加上 Tauri 编译时自动追加的 hash/nonce，见 [Tauri CSP 文档](https://v2.tauri.app/security/csp/)），**不允许 `blob:`、`data:`、`'unsafe-inline'`、`'unsafe-eval'` 出现在 `script-src` 中**；`connect-src` 只允许 IPC 与自有协议；书内容的图片、样式、字体允许 `blob:`。
- `blob:` 文档继承创建它的文档的 CSP（这是浏览器规范行为；**三家 WebView 上是否一致尚未验证**）。
- 用 foliate-js 作者提供的测试书 [epub-test](https://github.com/johnfactotum/epub-test) 加我们自己的恶意样本集做回归。
- 前端自身不能依赖 `eval` 或内联脚本（否则会被迫放宽 CSP）。
- PDF 在 pdf.js 中渲染时同样关闭脚本（`isEvalSupported: false`，不执行 PDF 内嵌 JavaScript）。

## 决定

1. M1 退出门槛：`csp` 不为 null，且符合上节；在 macOS、Windows（M2 起）上，epub-test 与恶意样本 EPUB（脚本、事件属性、外链、表单、`<meta refresh>`、`javascript:` 链接）全部被阻止，书内容无法发出网络请求。
2. 解压：总大小、条目数、压缩比上限；拒绝 `..` 和绝对路径。
3. 核心中的解析器（EPUB/OPF、MOBI、TXT 编码检测）接入 `cargo-fuzz`，在 M2 之前跑通。

## 撤销成本

不适用（这是底线）。
