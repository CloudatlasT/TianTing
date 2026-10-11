# identity 域：身份/会话（全站权威）

一域一库 `data/avum.sqlite3`（users/sessions/email_codes/email_send_events +
验证密钥 sidecar `avum.sqlite3.verification-key`）。**全站会话的唯一权威**：
别的域经 `SessionAuthority` trait 端口问询，永远摸不到本域 store。

## 端点（契约由测试锁定，文案与错误码是 API 的一部分）

`POST /api/auth/email-code`（QQ 邮箱验证码，五条额度规则：同邮箱 60s 间隔/24h 5 封、
同 IP 10min 10 次/24h 30 次、全站 24h 100 次）、`POST /api/auth/username-check`
（注册表单静默查重，形状不合法一律"未占用"——半截输入不亮红叉）、
`POST /api/auth/register`、`POST /api/auth/login`（用户名或邮箱 + 密码；用户不存在
时哑盐照常运算，响应时间不泄露账号存在性）、`GET /api/auth/me`、`POST /api/auth/logout`
（旧会话撤销）。

会话有效期 7 天（`SESSION_TTL` 单一事实：存储过期与 Cookie Max-Age 同源）。
Cookie 名按站点边界二分：公网（avum.cc 及子域）`__Host-avum_session` + Secure，
本机回环 `avum_dev_session`。

## 鉴权样板收口（2026-10 重构）

`app.rs` 实现 axum 提取器：`CurrentUser`（401 拒绝）、`Admin`（登录 + 用户名命中
`kernel::config::ADMIN_USERNAME`，403 拒绝）、`Site`（boundary 中间件解析塞
extensions）、`Option<CurrentUser>`（读接口的 can_edit 指示；存储错误仍 500——
静默吞错是老代码的坏味道）。域 handler 签名里直接声明，不再手写九连样板。

## 发信额度编排

发码全流程（额度 → 生成 → 发信 → 回执）住本域 handlers，邮件域经 `Mailer` trait
端口参与——mail 域不知道身份域的存在。
