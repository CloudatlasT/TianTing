# mail 域：发信端口

无路由、无库——身份域的发信机械臂。`Mailer` trait 是端口，身份域经它发验证码，
永远不知道后面是 Gmail。

## 组成

- `mod.rs`：Mailer trait、MailTemplate（昼夜两版 HTML + 纯文本 + preheader）、
  展示名解析、`configured_mailer()`（未配置时返回 UnavailableMailer，验证码端点
  503 如实上报）。
- `gmail.rs`：Gmail SMTP 587 STARTTLS 适配器，连接阶段最多重试 3 次。
- `dpapi.rs`：Windows DPAPI 最小 FFI（crypt32）——应用专用密码默认密文存盘
  （`app_password_protected`），明文 `app_password` 兜底。
- `template_defaults.rs`：内置品牌邮件模板。

配置走 kernel::config 统一血统：`AVUM_GMAIL_CONFIG` →
`%LOCALAPPDATA%\TianTing\secrets\gmail.json` → `~/.config/tianting/gmail.json`。
配置工具：`cargo run --bin tianting-setup`（保存/加密/验发）；
TLS 排查探针：`cargo run --bin tls-probe`；邮件能力演示：`cargo run --bin mail-preview`。
