# hosting 域：Colab 多账号算力托管

> 前身 colab-pilot（Node/TS 控制器）的 Rust 化归位，原仓库退役留 `归档/colab-pilot/`。
> **最新现状与交接见 [账号托管-交接.md](../账号托管-交接.md)**（2026-10-12 定稿：机房模型/活卡机制/开通工具/调度层/待办）。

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
| RuntimeService/ListAssignments | `[null, null, null, 1]`；空会话回 `[]` |
| RuntimeService/GetAssignment | `[长名, null, null, null, 1, 0, null, 1, null, ["CLIENT_AGENT_WEB"]]`（第 5 位必须是 0，1 会 404） |
| RuntimeService/DeleteAssignment（杀会话） | `["<短名>"]`——**第 0 位短名**，长名会 404 |
| RuntimeService/CreateAssignment | 浏览器层专属（见上），本域不实现 |

### 会话元素布局（2026-10-11 全生命周期实捕获，CreateAssignment/GetAssignment/ListAssignments 响应同构）

```
[0]  短名 "m-s-kkb-usw1c1-101j4vndp3km1"     ← DeleteAssignment 钥匙；
                                                机型+区域编码在名字里（gpu-t4-s-kkb-euw4c0 = T4@eu-west4）
[4]  [JWT, ["3600"], 运行时URL]               ← JWT 即内核 WS 的 colab-runtime-proxy-token，
                                                内嵌端口 8080 与过期时间；TTL 3600 秒
[7]  null / "UNSUBSCRIBED"                    ← 订阅状态
[10] 长名 "evTed2E6...."                      ← GetAssignment 钥匙
```

运行时基地址（`https://8080-<短名>-c.<区域>.prod.colab.dev`）上住着 Jupyter 标准面：
`/api/kernelspecs`、`POST /api/sessions`（拿 kernel id）→ 内核 WS
`/api/kernels/<kernel-id>/channels?session_id=…&colab-runtime-proxy-token=…`。
CreateAssignment 请求 `[预分配名, …, null, reCAPTCHA令牌]`——令牌在末位（第 9 位），
预分配名的来源（页面加载早期 RPC）还没捕获到。

### 尚未捕获/已知盲区

- **资源面板 metrics 通道**：RAM/GPU/磁盘用量的数据源不在 GetAssignment 响应里，
  面板元素藏在关闭的 shadow root，CDP 点不开——待下一轮（人在场开面板抓）。
- **内核 WS 帧**：页面级钩子听得见通道打开、听不见帧（疑似 worker 内交换）；
  `execute_request` 形状以 2026-10-10 旧捕获为准（`归档/colab-probe/captures`）。
- **同账号多浏览器会互相踩轮换**：罐子快照的死不只来自时间，也来自你主浏览器
  的每次刷新——种子灌进 profile 后想长活，得靠该 profile 自己的浏览器参与轮换
  （即 daemon 常驻），或主浏览器停用该账号。

邮箱不在 GetUserInfo 响应里——从 colab 首页 HTML 挑裸邮箱：取最短候选，且其余
候选都必须包含它（同地址前缀变体的特征）。**多账号浏览器会把账号切换器里别人家
的邮箱也嵌进页面**（2026-10-11 实锤：suqiann/sumuxue 等长平局认错人），此时返回
None——显示名走名称牌，不依赖它。

## 端点（全部 Admin 门槛；罐子是他人 Google 会话本体，绝不裸奔）

| 端点 | 语义 |
|---|---|
| `POST /api/hosting/accounts/{名}/jar` | 录入：粘贴的罐 → 验活 → 建档/刷新。响应是 **NDJSON 事件流**（每行一个 JSON：validating/saving/spawning-browser/injecting/harvesting-identity/...，终局 `done` 带完整契约含 `daemon_alive`），面板条目逐行吃进当实时日志。同邮箱合并（见下） |
| `GET /api/hosting/accounts` | 台账：六条槽位的状态灯数据（state: none/ready/cooldown/unknown） |
| `POST /api/hosting/accounts/{名}/refresh` | 续杯：守护进程活着收新鲜罐，否则退回快照验活 |
| `POST /api/hosting/accounts/{名}/daemon` | 拉起常驻浏览器（幂等，返回端口） |
| `POST /api/hosting/accounts/{名}/profile-import` | **导入账号包**：body = base64(tgz)（开通工具剪贴板交付物），解包为该账号 profile 并建档。NDJSON：unpacking/done |
| `PATCH /api/hosting/accounts/{名}` | 改名（名称牌）：`{"display_name": "…"}`，1~32 字，只动显示名不动目录名 |
| `DELETE /api/hosting/accounts/{名}` | 整套删除：先优雅关浏览器再连根拔目录 |

同邮箱合并语义：库里已有**活着**的同邮箱账号 → 指认既有账号（响应带 `existing`），
面板把绿灯闪在那个条目上；已失效 → 新鲜 incoming 顶上刷新（`refreshed: true`）。
首次导入自动设**默认名**（`display_name`）= **谷歌账号上用户自己起的名字（去姓）**
——灌种时趁 headless 浏览器还开着，顺路读 `accounts.google.com/SignOutOptions`
的账号列表（真实浏览器才给真页，纯协议请求被反爬壳打发），「沐雪 苏」/「苏沐雪」
都去姓成「沐雪」；读不到退回槽位名。面板大窗左上的名称牌显示它，双击可改
（PATCH），改完左列同步。

## 账号开通（独立小工具 + 面板粘贴）

`tools/onboard_account.py`（双击 `tools/开通账号.bat`）：纯净 **Linux** 浏览器
（WSL，`--password-store=basic`）里真登录一次 → 自动检测登录完成 → 打包 profile
为 `data/hosting/packages/<名>.tgz`（排除缓存，几 MB）= 账号的全部，**并自动复制
到剪贴板**。交付：打开天庭面板（本地或服务器的 /plove）→ 拖出条目 → 点登录钮 →
Ctrl+V → 条目显示「上传中…→解包中…→成功」，profile 落进
`.browser/<名SHA1前16位>/`。用 Linux 浏览器是因为 cookie 加密跟操作系统走——
生在 Linux 才能在 Linux 服务器上解开；Windows Edge 用不了它。

## 存储

`data/hosting/<名>/` 两件：`jar.json`（cookie 罐快照）、`meta.json`（台账：
debugPort/email/时间戳/最近验活）；**浏览器持久资料（登录态本体）住在与账号名
解耦的 ASCII 路径** `data/hosting/.browser/<名SHA1前16位>/profile`——原因见坑 9。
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
3. **谷歌会话是活卡，复件是死卡**：谷歌每次交互的响应里都下发新令牌（TS），旧令牌
   约半小时到一小时出宽限窗即作废；长期主卡（SID/1PSID）才长命——这就是用户浏览器
   关机几天仍登着的原因。静态复件（贴下来的罐/灌进 profile 的种子）是死卡：没人替它
   收新票，宽限一过必 401（SESSION_COOKIE_INVALID），与"登录"本身无关。解法 =
   **续杯 2.0**：协议请求接住响应 Set-Cookie 回写罐子（`merge_set_cookies` + `jar_alive`
   回写持久化）——随验活顺手续命，无独立循环。**持久化的正道是真登录**：守护浏览器
   （每账号独立 profile）里人登录一次，该 profile 即活卡本体；收割只在 daemon 活着
   时按需进行。
4. **CDP 连接用完必须关**：Node 时代 connectOverCDP 不关则进程挂着；Rust 侧
   `cdp_call` 每次连-收-断，天然无此坑，但新增长连接时要记得。
5. **真实输入 ≠ 合成事件**：合成 dispatchEvent 绕过命中测试，测不出 pointercancel、
   出界丢事件、手抖判死。面板交互验收必须真实坐标输入。
6. **浏览器路径**：`detect_browser` 按序探测 Chrome → Edge；都没有时在 hosting.json
   写 `browser` 绝对路径。
7. Rust 移植期新坑：`std::process::Child` 没有 `.forget()`——用 `std::mem::forget`；
   Windows detached 用 `creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)`。
8. **注入工具链**（2026-10-11 建成，归档在 `归档/colab-probe/tools/`）：干净临时
   profile + CDP `Storage.setCookies` 可直写 httpOnly（`__Host-` 前缀必须走 url 形态、
   无 Domain）；网页里 `document.cookie` 覆盖不了已有的 httpOnly cookie（新设备挑战
   页 401 的假凶之一）；纯协议判决脚本 `proto-probe.py` 不经浏览器即可验罐子死活。
   新指纹浏览器灌新罐过 Colab 首屏**没有**触发人机挑战（陈罐才会被重定向到挑战页）。
9. **有头 × 中文 user-data-dir = Edge 单例转交**（2026-10-11 事故）：有头模式启动
   msedge 且 profile 路径含中文时，Edge 把启动请求塞进用户已开着的浏览器
   （"正在现有浏览器会话中打开"），独立实例起不来、调试端口永不就绪。headless
   无此坑。对策：浏览器 profile 一律住 ASCII 哈希路径（`browser_profile_dir`），
   灌种（seed_browser）一律 headless 零可见窗口，有头守护用 ASCII 路径。
10. **API key 会被退役**（2026-10-14 实证）：协议层带的 colab 前端公共 key
    （AIzaSyA2Bvnt…，捕获时代记的"人人相同"）被谷歌下线，带它一律 401
    "missing authentication credential"——**与票的死活毫无关系**，极易误判成
    会话死亡。从 colab 活体流量重新捕获新 key（`?key=` 或 `X-Goog-Api-Key`
    两形态均 200）。判死之前先怀疑 key。
11. **Cookie 头混域 = 哈希对不上**（2026-10-14 实证）：SAPISIDHASH 的服务端
    验证会拿请求 Cookie 里它解析到的那份值重算——罐头里若混入 `.youtube.com`
    的同名票（值不同），服务器取错一份即 401。`good_domain` 的域过滤不是洁癖，
    是生死线；自制探针复现 401 时先查自己的 Cookie 头有没有混域。
12. **socat 桥 bind 0.0.0.0 = 静默失败**（2026-10-14 实证）：Chrome 调试口只绑
    WSL 回环；socat 用 0.0.0.0 通配绑同端口与之互斥（Linux 通配/具体互斥），
    bind 失败还被后台重定向吞掉——桥形同虚设。改绑 `$(hostname -I)` 具体 IP。
    另：Windows→WSL 的 localhostForwarding 实测可达（daemon 用 127.0.0.1 寻址
    成立），桥只是双保险。
13. **活卡 40 小时实证**（2026-10-14）：muxue 开通工具真登录后 profile 闲置
    ~40h，Gmail 前门直进收件箱（账号层活着）、GetUserInfo/ListAssignments 200
    带全量算力清单（colab 授权层跟着账号活，无需单独"再登录一次"）；Cookies 库
    里 `__Secure-1PSIDCC` 建于闲置中途（DBSC 轮换事件）——设备凭证在无头闲置期
    也续过命。教条"真登录=活卡"账号层与 colab 层双双成立。
14. **wsl.exe 会话瞬时退出 = 婴孩 chrome 遭殃**（2026-10-14，第〇刀实测）：
    dev 通道里 bash 发完 setsid 立即退出的话，wsl.exe 拆会话的竞态会带走刚
    fork、尚未完成 detach 的 chrome——老 profile 就绪快赢得过比赛，新 profile
    初始化慢就输。修法：脚本内自己 curl 轮询等端口再退，会话不提前死，竞态
    不存在。另：/mnt/c（9p）上的全新 profile 首建不可靠，首建先前台初始化；
    生产 ext4 无此坑。dev 通道入口：hosting.json 的 browser 写
    `"wsl:<发行版>"`（服务器写本机 chrome 路径或省略走探测）。

## 下一步（见 路线图.md H 节）

面板三色灯真刀验收（需人在场）、ListAssignments 状态灯、会话列表/终止 UI、
内核 WS 命令执行（纯协议，端点形状在 colab-probe/captures 有实录）、
机器分配（浏览器层）。
