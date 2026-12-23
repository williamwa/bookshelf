# Shelfmere · 书屿官网

线上地址：https://www.shelfmere.com （英文 `/`，中文 `/zh/`）。`shelfmere.com` 会跳转到 `www`，https://shelfmere.vercel.app 是 Vercel 自带的备用地址。纯静态网页，没有 JavaScript、cookies、统计或表单。

- `src/content.json`：中英文全部文案。
- `src/build.py`：生成两种语言的页面、404、robots 和 sitemap，只用 Python 标准库。
- `src/check.py`：检查双语结构、锚点、资源、元数据和部署文件白名单。
- `src/brand_assets.py`：重新生成分享图、favicon 和 Apple 图标，需要 Pillow 和 macOS 系统字体；平时改文案不用运行。
- `site/`：部署目录。其中 HTML、robots 和 sitemap 由 `build.py` 生成，不要手改；`styles.css`、`vercel.json` 和 `assets/*.svg` 直接编辑。

## 修改和预览

在仓库根目录运行：

```sh
python3 website/src/build.py
python3 website/src/check.py
python3 -m http.server 8766 --bind 127.0.0.1 --directory website/site
```

生成的文件要和源码一起提交。规范网址、分享图和 sitemap 默认使用 https://www.shelfmere.com ；要临时换成别的地址，用 `SITE_URL=https://其他地址 python3 website/src/build.py`。

## 部署

合并到 main 不会自动更新线上，需要手动部署。只部署 `website/site`，不要从仓库根目录部署：

```sh
vercel deploy website/site --dry --json --project shelfmere --scope dev0-projects
vercel deploy website/site --prod --yes --project shelfmere --scope dev0-projects
```

网站文案只写已经实现的功能；有经过验证的安装包之后，再加下载链接。
