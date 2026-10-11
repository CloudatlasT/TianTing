# checkin 域：签到/经济（卡页背后）

一域一库 `data/checkin.db`（profiles/checkins/ledger/market，无外键——跨库引不了
users，孤儿行无害且用户从不删除）。规则是纯函数（`rules.rs`），数值语义逐条移植自
原身 Cloudatlas（Koishi）的 signin/fortune.js、bank/market.ts。

## 端点（API 契约，测试锁定）

- **GET /api/card/snapshot**：一次聚合——档案（钱包/银行/经验/称号）+ 今日签到
  （运势/事件/时间）。未登录 401。字段名与前端 `CardSnapshot` 逐一对齐；取数失败
  按契约空着放行：**占位即是答案**（"陌路人"、"—"、未签待机），不是降级而是协议
  的一等公民。
- **POST /api/card/checkin**（体为空对象）：幂等——同日重复请求返回 `alreadySigned`
  而非报错，前端照常揭幕。结算规则：运势按 **(用户, 北京日) 确定性种子**（同日同
  运）；奖励 = 基础区间 × 当前等级倍率 → 高斯随机；连签跨断即重置、≥3 天有奖金。
  失败返回错误，前端保持磨砂待机可再点，**不假装成功**。

限流：签到是写接口（发奖励），独立小预算 `card_limiter` 10 次/分/IP，防连点/脚本。

## 每日结算

北京时间 0 点（原身 0 点 setTimeout 语义）：市场日更新 + 全员银行计息（活期按当日
利率、定期按开户利率，利息全进活期，明细进未读利息计数器）。调度住域内
（`scheduler.rs`），启动时先**补跑错过的天**（桌面部署会关机，`catch_up_if_needed`）——
跨天后第一次启动日志应出现"启动补偿结算完成"。

## 静态数据单一数据源

`public/card/card-data/*.json`（语料/事件/设置）：前端 fetch 与后端启动读取同一份
文件。等级表/事件库随包发布。

## 历史包袱的化解（一域一库迁移）

签到四表曾由身份域 v4 迁移代建在 avum.sqlite3（跨域建表事故）。2026-10 拆库：
checkin 域 v1 自建四表，首启自动 ATTACH 老库整体搬迁 + `VACUUM INTO` 快照留底
（`data/avum.sqlite3.bak-pre-split`），身份域 v5 迁移 DROP 清场。init 顺序由 main
保证：checkin 先于 identity（搬完才许清场）。

## 已知缺口（见 路线图.md P1）

银行只有余额没有操作（存/取/转账）；连签奖金在算但无展示位；商店/抽奖（花销去向）
未建；称号只有展示位没有授予逻辑。
