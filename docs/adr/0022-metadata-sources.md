# ADR-0022 元数据来源

- 状态：**暂定**
- 日期：2026-12-20（DESIGN §4.6、Q13）；2026-12-21 复核
- 相关：需求 F-2xx；风险 R8

## 背景

M2 需要“抓取元数据”。旧稿：Open Library、Google Books 先做；豆瓣需评估合规（Q13）；ISBN 商业服务后期；不抓取 Amazon/Goodreads 页面。

## 证据

- Open Library：开放数据，有 API 与月度数据转储（[openlibrary.org/developers](https://openlibrary.org/developers)）；要求礼貌限流与标识 User-Agent。具体限额**未核实**。
- Google Books API：需 API key，有每日配额，服务条款对缓存和展示有要求（[developers.google.com/books](https://developers.google.com/books)）。具体配额数字和缓存条款**未核实**；桌面应用内嵌一个共享 key 会让所有用户共享配额。
- 豆瓣：目前**没有面向公众的开放 API**（旧的 v2 API 已不对外开放，具体时间**未核实**）。抓取页面有条款和封禁风险。
- 中文书的元数据质量是 P2 用户（中文读者）的关键需求，但没有干净的来源。

## 当前方向

1. v1：Open Library + Google Books（每个用户可选填自己的 Google API key；默认使用共享 key 时需要缓存与退避）。
2. 中文来源：不内置豆瓣抓取。v1 之后考虑“用户配置的来源”（类似 Calibre 的元数据插件，但以声明式配置实现），由用户自己承担条款风险。
3. 所有来源都经过统一的限流、缓存、来源标注。

## 需要的工作

M2 开始前：核实 Google Books 配额与条款原文；确认是否需要为共享 key 准备后端代理（会引入一个服务端，与“v1 无自有后端”冲突）。

## 撤销成本

低。
