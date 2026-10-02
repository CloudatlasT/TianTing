pub mod dpapi;
pub mod template_defaults;
mod gmail;

pub use gmail::GmailMailer;
pub use template_defaults::{
    DEFAULT_BODY_TEMPLATE, DEFAULT_HTML_DARK, DEFAULT_HTML_LIGHT, DEFAULT_PREHEADER,
    DEFAULT_SUBJECT,
};

use chrono::{Datelike, FixedOffset, Utc};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// 发件人显示名：写进 From 头，收件箱列表显示“名字 <地址>”。
/// gmail.json 可用 `sender_name` 字段覆盖。
pub const DEFAULT_SENDER_NAME: &str = "浮生殿街道办事处";

pub const SMTP_HOST: &str = "smtp.gmail.com";
// Gmail 的标准提交端口是 587（STARTTLS）；465 隐式 TLS 在部分代理/防火墙路径上会被干扰。
pub const SMTP_PORT: u16 = 587;

/// 深浅切换规则，与登录页昼夜规则一致：北京时间 07:30–18:00 为白天（浅色）。
pub fn is_daytime_for(now_utc: chrono::DateTime<Utc>) -> bool {
    let beijing = now_utc.with_timezone(&FixedOffset::east_opt(8 * 3600).expect("fixed +8"));
    let time = beijing.time();
    let morning = chrono::NaiveTime::from_hms_opt(7, 30, 0).expect("07:30");
    let evening = chrono::NaiveTime::from_hms_opt(18, 0, 0).expect("18:00");
    time >= morning && time < evening
}

/// 以当前时刻判定昼夜（发送侧决定深浅模板）。
pub fn is_daytime_now() -> bool {
    is_daytime_for(Utc::now())
}

/// 发件展示名解析：用户名优先；否则取邮箱本地段（含字母才算名字，
/// 纯数字的 QQ 默认邮箱不算）；都没有就是陌路人。截断到 32 字符并去掉控制字符。
pub fn resolve_display_name(username: Option<&str>, email: &str) -> String {
    let sanitize = |value: &str| -> String {
        value
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect()
    };
    if let Some(name) = username.map(sanitize).filter(|name| !name.is_empty()) {
        return name;
    }
    let local = email.split('@').next().unwrap_or_default();
    if local.chars().any(char::is_alphabetic) {
        return sanitize(local);
    }
    "陌路人".to_string()
}

/// HTML 转义：展示名来自用户输入，进入 HTML 模板前必须过这道闸。
pub fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn current_year() -> String {
    chrono::Utc::now().year().to_string()
}

/// 预览文本后垫的隐形字符串：&#847;/&zwnj; 零宽不显示，&nbsp; 撑住窗口，
/// 整段重复后能把正文文字彻底挤出客户端的预览行。
const PREHIDE_PAD: &str = "&#847;&zwnj;&nbsp;";

/// 主题与正文模板。`{code}` 占位符在发送时替换为六位验证码。
/// HTML 卡片可选提供深浅两版；发送时按昼夜规则选择，纯文本始终作为回退层。
/// `preheader` 是收件箱预览行专用文字，不进卡片正文。
#[derive(Debug, Clone)]
pub struct MailTemplate {
    pub subject: String,
    pub body_template: String,
    pub preheader: String,
    pub html_dark: Option<String>,
    pub html_light: Option<String>,
}

impl Default for MailTemplate {
    fn default() -> Self {
        Self {
            subject: DEFAULT_SUBJECT.to_string(),
            body_template: DEFAULT_BODY_TEMPLATE.to_string(),
            preheader: DEFAULT_PREHEADER.to_string(),
            html_dark: Some(DEFAULT_HTML_DARK.to_string()),
            html_light: Some(DEFAULT_HTML_LIGHT.to_string()),
        }
    }
}

impl MailTemplate {
    /// 从配置解析：六个字段全部可选；被覆盖的正文/HTML 必须包含 `{code}`。
    /// 键名：`subject`、`body_template`、`preheader`、`html_template`（深）、
    /// `html_template_light`（浅）。
    pub fn from_config(data: &Value) -> Result<Option<Self>, String> {
        let read = |key: &str| data.get(key).and_then(Value::as_str);
        if read("subject").is_none()
            && read("body_template").is_none()
            && read("preheader").is_none()
            && read("html_template").is_none()
            && read("html_template_light").is_none()
        {
            return Ok(None);
        }
        let check = |key: &str, value: Option<&str>| -> Result<(), String> {
            if let Some(value) = value {
                if !value.contains("{code}") {
                    return Err(format!("{key} 必须包含 {{code}} 占位符"));
                }
            }
            Ok(())
        };
        check("body_template", read("body_template"))?;
        check("html_template", read("html_template"))?;
        check("html_template_light", read("html_template_light"))?;
        Ok(Some(Self {
            subject: read("subject").unwrap_or(DEFAULT_SUBJECT).to_string(),
            body_template: read("body_template")
                .unwrap_or(DEFAULT_BODY_TEMPLATE)
                .to_string(),
            preheader: read("preheader")
                .unwrap_or(DEFAULT_PREHEADER)
                .to_string(),
            html_dark: read("html_template")
                .map(str::to_string)
                .or_else(|| Some(DEFAULT_HTML_DARK.to_string())),
            html_light: read("html_template_light")
                .map(str::to_string)
                .or_else(|| Some(DEFAULT_HTML_LIGHT.to_string())),
        }))
    }

    pub fn render(&self, code: &str, name: &str) -> (String, String) {
        let plain = self
            .body_template
            .replace("{code}", code)
            .replace("{name}", name)
            .replace("{year}", &current_year());
        (self.subject.clone(), plain)
    }

    /// 按昼夜规则选择 HTML 卡片；两版都没有时返回 None（只发纯文本）。
    /// 展示名在 HTML 层做转义后注入；`__PREHEADER__` 先行替换，
    /// 因此 preheader 里写 `{code}`/`{name}`/`{year}` 都会被随后的统一替换填上。
    pub fn render_html(&self, code: &str, name: &str, daytime: bool) -> Option<String> {
        let chosen = if daytime {
            self.html_light.as_ref().or(self.html_dark.as_ref())
        } else {
            self.html_dark.as_ref().or(self.html_light.as_ref())
        };
        chosen.map(|template| {
            template
                .replace("__PREHEADER__", &self.preheader_line())
                .replace("{code}", code)
                .replace("{name}", &html_escape(name))
                .replace("{year}", &current_year())
        })
    }

    /// 预览行完整内容：preheader 文字 + 隐形垫字符。
    /// preheader 里的 `{code}` 占位符原样注入，由随后的统一替换填成真实验证码。
    fn preheader_line(&self) -> String {
        format!("{}{}", self.preheader, PREHIDE_PAD.repeat(40))
    }
}

#[derive(Debug)]
pub struct MailDeliveryError {
    pub retry_after: u64,
}

impl Default for MailDeliveryError {
    fn default() -> Self {
        Self { retry_after: 60 }
    }
}

impl std::fmt::Display for MailDeliveryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(formatter, "验证码服务暂时不可用，请稍后再试。")
    }
}

/// 发信端口（端口与适配器模式中的 Port）：HTTP 层与存储层只认识这个接口。
pub trait Mailer: Send + Sync {
    fn ready(&self) -> bool;
    fn send_code(&self, email: &str, code: &str, display_name: &str) -> Result<(), MailDeliveryError>;
}

pub struct UnavailableMailer;

impl Mailer for UnavailableMailer {
    fn ready(&self) -> bool {
        false
    }

    fn send_code(
        &self,
        _email: &str,
        _code: &str,
        _display_name: &str,
    ) -> Result<(), MailDeliveryError> {
        Err(MailDeliveryError::default())
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("AVUM_MAIL_CONFIG") {
        return PathBuf::from(override_path);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("TianTing")
            .join("secrets")
            .join("gmail.json");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join(".config")
        .join("tianting")
        .join("gmail.json")
}

/// 从配置解析出应用密码：优先 `app_password_protected`（DPAPI 密文），
/// 其次明文 `app_password`。
fn resolve_password(data: &Value) -> Option<String> {
    if let Some(protected) = data.get("app_password_protected").and_then(Value::as_str) {
        if !protected.is_empty() {
            let plain = dpapi::unprotect(protected).ok()?;
            return String::from_utf8(plain).ok();
        }
    }
    let plain = data.get("app_password").and_then(Value::as_str)?;
    (!plain.is_empty()).then(|| plain.to_string())
}

/// 发件身份：显示名、地址、应用密码。
#[derive(Debug, Clone)]
pub struct MailIdentity {
    pub name: String,
    pub address: String,
    pub password: String,
}

/// 读取发件身份；供主配置与 mail-preview 工具共用。
pub fn smtp_identity() -> Result<MailIdentity, String> {
    let text = std::fs::read_to_string(config_path()).map_err(|_| "配置文件不存在".to_string())?;
    let data: Value = serde_json::from_str(&text).map_err(|_| "配置文件不是有效 JSON".to_string())?;
    let address = data
        .get("sender")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let password = resolve_password(&data).unwrap_or_default();
    if address.is_empty() || password.is_empty() {
        return Err("缺少 sender 或应用密码".to_string());
    }
    let name = data
        .get("sender_name")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_SENDER_NAME)
        .to_string();
    Ok(MailIdentity {
        name,
        address,
        password,
    })
}

pub fn configured_template() -> MailTemplate {
    let data: Value = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    match MailTemplate::from_config(&data) {
        Ok(Some(template)) => template,
        Ok(None) => MailTemplate::default(),
        Err(reason) => {
            eprintln!("邮件模板无效：{reason}；使用内置默认模板。");
            MailTemplate::default()
        }
    }
}

pub fn configured_mailer() -> Arc<dyn Mailer> {
    let identity = match smtp_identity() {
        Ok(identity) => identity,
        Err(reason) => {
            eprintln!("发信配置未生效：{reason}；验证码接口将返回 503。");
            return Arc::new(UnavailableMailer);
        }
    };
    Arc::new(GmailMailer::new(
        &identity.name,
        &identity.address,
        &identity.password,
        configured_template(),
    ))
}
