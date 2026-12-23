# 自动更新与崩溃报告的配置

> F-211 的配置说明。实现见 `app/src-tauri/src/updates.rs`；进度见 [M2-PROGRESS.md](M2-PROGRESS.md) Slice 7。

## 1. 自动更新（D16）

状态：脚手架已就绪，**尚未启用**。代码已接好 `tauri-plugin-updater`，没有配置时完全不启用（插件不注册，设置页显示“未配置”，自动检查开关不可用）。启用步骤：

1. **生成 minisign 密钥对**（只做一次，在维护者自己的机器上）：
   `cd app && pnpm tauri signer generate -w ~/.tauri/shelfmere.key`
   会得到私钥 `~/.tauri/shelfmere.key`（带密码）和公钥 `~/.tauri/shelfmere.key.pub`。**私钥丢了就再也不能给已安装的用户推更新**，必须离线备份。
2. **私钥放进 CI secret**（GitHub Actions → Settings → Secrets）：
   - `TAURI_SIGNING_PRIVATE_KEY`：私钥文件内容（或路径）；
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`：生成时设的密码。
3. **公钥和地址交给构建**（二选一）：
   - 构建环境变量（推荐，不改仓库）：`BS_UPDATER_PUBKEY`＝`.key.pub` 文件的内容；`BS_UPDATER_ENDPOINT`＝更新清单地址，可含 `{{channel}}`（运行时替换为 `stable` 或 `beta`），插件还会替换 `{{target}}`、`{{arch}}`、`{{current_version}}`；
   - 或在 `app/src-tauri/tauri.conf.json` 写 `"plugins": { "updater": { "pubkey": "…", "endpoints": ["https://…/{{channel}}/latest.json"] } }`。
4. **打开更新包产物**：发布构建时在 `tauri.conf.json` 的 `bundle` 里加 `"createUpdaterArtifacts": true`（没有私钥时打开会让构建失败，所以现在没开）。构建会额外产出 `.app.tar.gz`（macOS）、`.nsis.zip` 或 `-setup.exe`（Windows）、`.AppImage`（Linux）以及对应的 `.sig`。
5. **托管更新清单**（推荐 GitHub Releases，免费）：每个通道一个固定 tag 的 release（例如 `updater-stable`、`updater-beta`），里面放 `latest.json`，地址形如
   `https://github.com/<owner>/shelfmere/releases/download/updater-{{channel}}/latest.json`。
   `latest.json` 格式（静态 JSON；`signature` 是对应 `.sig` 文件的**内容**）：
   ```json
   {
     "version": "0.3.0",
     "notes": "更新说明（可选）",
     "pub_date": "2027-01-15T12:00:00Z",
     "platforms": {
       "darwin-aarch64": { "signature": "<.app.tar.gz.sig 的内容>", "url": "https://github.com/<owner>/shelfmere/releases/download/v0.3.0/Shelfmere_aarch64.app.tar.gz" },
       "darwin-x86_64":  { "signature": "…", "url": "…/Shelfmere_x64.app.tar.gz" },
       "windows-x86_64": { "signature": "…", "url": "…/Shelfmere_0.3.0_x64-setup.exe" },
       "linux-x86_64":   { "signature": "…", "url": "…/Shelfmere_0.3.0_amd64.AppImage" }
     }
   }
   ```
   `tauri-action`（GitHub Action）能自动生成并上传这个文件。其他托管方式：任意静态主机或 S3/R2（同样放 `latest.json`），或自建动态接口（无更新时返回 204）。

未定：更新清单放 GitHub Releases（推荐）还是自己的静态主机或 CDN；beta 通道何时开放。

macOS 上自动更新还要求 app 已经过 Developer ID 签名和公证，否则替换后的 app 会被 Gatekeeper 拦下。Windows 签名见 [real-world-setup §2.1](real-world-setup.md#21-windows-代码签名更正)。

## 2. 崩溃报告（D17）

- 现在：崩溃报告**默认关闭**，用户在 设置 › 高级 打开后，Rust panic 和界面 JS 错误会写到 `<数据目录>/crash-reports/`。默认去掉书名、文件名和路径；用户可以对单份报告选择“包含书名与路径”再复制。**没有任何上传**。
- 以后如果要自动收集，选项：
  - a) **自托管 GlitchTip**（兼容 Sentry SDK 协议，单机 Docker，资源占用小）；
  - b) **自托管 Sentry**（功能最全，但部署重，需要 16GB 内存级别的机器）；
  - c) Sentry SaaS（不用运维，但数据交给第三方，与“隐私优先”的原则有冲突）；
  - d) 不做自动上传，只让用户在 issue 里粘贴报告（当前做法）。
- 建议：M2 Beta 维持 d，以后有需要再考虑 a。上传必须是单独的明确同意（不能沿用“记录崩溃报告”这个开关），并且只发送去敏版本。
