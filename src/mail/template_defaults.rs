//! 内置品牌卡片模板（深 / 浅两版）。占位符：`{code}` → 六位验证码，
//! `__PREHEADER__` → 收件箱预览文本（渲染时替换为 preheader + 隐形垫字符）。
//! 深浅选择规则与登录页一致：北京时间 07:30–18:00 用浅色，其余用深色。
//! 结构：外层背景是一张 600px 宽的大圆角卡，悬浮在邮件客户端的白色页面上；
//! 卡内纵向铺排（页眉 / 验证码 / 告示 / 页脚），总高约 600px。

pub const DEFAULT_SUBJECT: &str = "『天庭』注册验证码";
pub const DEFAULT_BODY_TEMPLATE: &str =
    "你的天庭验证码：{code}

15 分钟内有效
如果你没有请求这个验证码，请忽略这封邮件。

For {name} | TianTing © {year}";
/// 收件箱列表里主题后那行灰字（preheader）。
/// 注意隐藏手法不能用 `display:none`：QQ 邮箱的预览抓取器会整段剔除
/// display:none 的节点，然后回退去抓正文，预览行反而变成正文拼接。
pub const DEFAULT_PREHEADER: &str = "你的验证码是：{code}，此验证码将在15分钟后失效。";

pub const DEFAULT_HTML_DARK: &str = r#"<!doctype html>
<html><body style="margin:0;padding:28px 12px;">
<div style="font-size:1px;line-height:1px;max-height:0;max-width:0;opacity:0;overflow:hidden;color:transparent;mso-hide:all;">__PREHEADER__</div>
<table width="100%" cellpadding="0" cellspacing="0"><tr><td align="center">
<table width="600" cellpadding="0" cellspacing="0" style="width:600px;background:#16161f;border-radius:24px;">
<tr><td style="height:52px;"></td></tr>
<tr><td style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="font-size:22px;color:#f0f0f5;">云端来件，请予查收：</div>
</td></tr>
<tr><td style="height:44px;"></td></tr>
<tr><td align="center" style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="background:#0c0c14;border:1px solid #262638;border-radius:14px;padding:34px 20px;">
    <div style="font-size:11px;color:#8a8aa0;letter-spacing:6px;">· 验证码 ·</div>
    <div style="font-size:46px;letter-spacing:12px;color:#8ecbff;font-weight:bold;padding-top:14px;">{code}</div>
  </div>
</td></tr>
<tr><td style="height:44px;"></td></tr>
<tr><td style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#b9b9c8;font-size:14px;line-height:2.1;">
  15 分钟内有效<br>如果你没有请求这个验证码，请忽略这封邮件。
</td></tr>
<tr><td style="height:40px;"></td></tr>
<tr><td align="center" style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#6a6a80;font-size:14px;letter-spacing:8px;">
  ✦ ✧ ✦
</td></tr>
<tr><td style="height:16px;"></td></tr>
<tr><td align="center" style="padding:0 44px 40px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#5c5c70;font-size:12px;">
  For {name} | TianTing © {year}
</td></tr>
</table></td></tr></table></body></html>
"#;

pub const DEFAULT_HTML_LIGHT: &str = r#"<!doctype html>
<html><body style="margin:0;padding:28px 12px;">
<div style="font-size:1px;line-height:1px;max-height:0;max-width:0;opacity:0;overflow:hidden;color:transparent;mso-hide:all;">__PREHEADER__</div>
<table width="100%" cellpadding="0" cellspacing="0"><tr><td align="center">
<table width="600" cellpadding="0" cellspacing="0" style="width:600px;background:#f8f4ed;border-radius:24px;">
<tr><td style="height:52px;"></td></tr>
<tr><td style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="font-size:22px;color:#33333a;">云端来件，请予查收：</div>
</td></tr>
<tr><td style="height:44px;"></td></tr>
<tr><td align="center" style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="background:#fffdf8;border:1px solid #e7e0d0;border-radius:14px;padding:34px 20px;">
    <div style="font-size:11px;color:#a39a86;letter-spacing:6px;">· 验证码 ·</div>
    <div style="font-size:46px;letter-spacing:12px;color:#2b62a8;font-weight:bold;padding-top:14px;">{code}</div>
  </div>
</td></tr>
<tr><td style="height:44px;"></td></tr>
<tr><td style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#5a574e;font-size:14px;line-height:2.1;">
  15 分钟内有效<br>如果你没有请求这个验证码，请忽略这封邮件。
</td></tr>
<tr><td style="height:40px;"></td></tr>
<tr><td align="center" style="padding:0 44px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#b8ae98;font-size:14px;letter-spacing:8px;">
  ✦ ✧ ✦
</td></tr>
<tr><td style="height:16px;"></td></tr>
<tr><td align="center" style="padding:0 44px 40px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#a39a86;font-size:12px;">
  For {name} | TianTing © {year}
</td></tr>
</table></td></tr></table></body></html>
"#;
