# hosting 域：Colab 多账号算力托管

> 前身 colab-pilot（Node/TS 控制器）的 Rust 化归位，原仓库退役留 `归档/colab-pilot/`。

## 定位与架构分工（用户钦定）

一个账号 ≈ 每天 5 小时 T4。把工作按「要不要人」分层：

- **浏览器 + 人层**（低频、高难度）：登录 = cookie 搬家（plove 面板粘贴，本域
  `upload_jar` 落地）；分配机器 = CreateAssignment（body 末位是一次性 reCAPTCHA
  令牌，页面上现产，**永远走浏览器层**，本域不实现）。
- **协议层**（高频、机械）：验活、会话列表、杀会话、续杯保鲜——纯 HTTP，
  `protocol.rs`，浏览器无需在场。

`daemon.rs` 是两层之间的桥：每账号一个**常驻 Chrome**（detached 独立进程，控制器
死了它也活着），最小 CDP（tokio-tungstenite 单发一收）只做三件事：收割 cookie
（`Storage.getCookies`，含 httpOnly）、优雅关闭（`Browser.close`）、拉起等待。

## 协议形状（2026-10 三轮捕获校准，改前看 colab-probe captures）

端点：`POST https://colab.clients6.google.com/$rpc/google.internal.colab.v1.<Service>/<Method>`
，`Content-Type: application/json+protobuf`，认证三件套：
`Authorization: SAPISIDHASH <ts>_<h> SAPISID1PHASH ... SAPISID3PHASH ...`（h =
SHA1(`"<ts> <cookie值> https://colab.research.google.com"`，纯本地推导）+
`X-Goog-Api-Key`（前端内置公共 key）+ `X-Goog-AuthUser`。

| 调用 | body |
|---|---|
| UserInfoService/GetUserInfo（验活） | `[]`；200 活 / 401,403 确证死 |
| RuntimeService/ListAssignments | `[null, null, null, 1]`；会话名在响应数组各元素第 0 位 |
| RuntimeService/DeleteAssignment（杀会话） | `["<会话名>"]` |
| RuntimeService/CreateAssignment | 浏览器层专属（见上），本域不实现 |

邮箱不在 GetUserInfo 响应里——从 colab 首页 HTML 正则取**最短**的裸地址。

## 端点（全部 Admin 门槛；罐子是他人 Google 会话本体，绝不裸奔）

| 端点 | 语义 |
|---|---|
| `POST /api/hosting/accounts/{名}/jar` | 录入：粘贴的罐 → 验活 → 建档/刷新。同邮箱合并（见下） |
| `GET /api/hosting/accounts` | 台账：六条槽位的状态灯数据（state: none/ready/cooldown/unknown） |
| `POST /api/hosting/accounts/{名}/refresh` | 续杯：守护进程活着收新鲜罐，否则退回快照验活 |
| `POST /api/hosting/accounts/{名}/daemon` | 拉起常驻浏览器（幂等，返回端口） |
| `DELETE /api/hosting/accounts/{名}` | 整套删除：先优雅关浏览器再连根拔目录 |

同邮箱合并语义：库里已有**活着**的同邮箱账号 → 指认既有账号（响应带 `existing`），
面板把绿灯闪在那个条目上；已失效 → 新鲜 incoming 顶上刷新（`refreshed: true`）。

## 存储

`data/hosting/<名>/` 三件套：`profile/`（浏览器持久资料，**登录态本体**）、
`jar.json`（cookie 罐快照）、`meta.json`（台账：debugPort/email/时间戳/最近验活）。
文件即台账，无 sqlite——体量就一个数字。

## 面板接线（plove）

面板全貌与使用视角的介绍见 [plove.md](plove.md)。`plove-blank.js` 同源调
`/api/hosting/*`；三色灯契约：格式不对红×2、不活/过期白×2、成功绿×2
（状态转 ready）、验活往返琥珀常亮。电脑 Ctrl+V（paste 事件）、手机点钮
即读剪贴板，按输入类型分流。

## 踩坑清单（血泪，勿重蹈）

1. **直连谷歌必死**（国内 DNS 污染 + 假证书）：协议出口一律显式代理
   （hosting.json 的 `proxy`，兜底 `HTTPS_PROXY`）。假证书警告页永远别点「继续访问」。
2. **`.google.com.sg` 寄生 cookie 副本**（同名不同值）：收割/解析只认 `.google.com`
   正主与 colab 本域，混入必 401。面板侧滤一道，`build_jar`/`jar_from_cookies` 再滤一道。
3. **谷歌轮换很快**：罐子快照几十分钟就陈（浏览器开着轮换持续）。一切生死判断前先
   续杯（daemon 活着收新鲜的）。静默续杯循环在 `scheduler.rs`：每 20 分钟只对
   **daemon 活着**的账号收割+验活——轮换源是常驻 Chrome，没跑的不 ping
   （ping 不出新罐，还白造自动化流量）。
4. **CDP 连接用完必须关**：Node 时代 connectOverCDP 不关则进程挂着；Rust 侧
   `cdp_call` 每次连-收-断，天然无此坑，但新增长连接时要记得。
5. **真实输入 ≠ 合成事件**：合成 dispatchEvent 绕过命中测试，测不出 pointercancel、
   出界丢事件、手抖判死。面板交互验收必须真实坐标输入。
6. **浏览器路径**：`detect_browser` 按序探测 Chrome → Edge；都没有时在 hosting.json
   写 `browser` 绝对路径。
7. Rust 移植期新坑：`std::process::Child` 没有 `.forget()`——用 `std::mem::forget`；
   Windows detached 用 `creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)`。

## 下一步（见 路线图.md H 节）

面板三色灯真刀验收（需人在场）、ListAssignments 状态灯、会话列表/终止 UI、
内核 WS 命令执行（纯协议，端点形状在 colab-probe/captures 有实录）、
机器分配（浏览器层）。
