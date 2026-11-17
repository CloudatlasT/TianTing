//! 邮件能力测试工具：发一封"考题邮件"，直观演示 HTML 邮件的能力上限。
//! 用法：cargo run --bin mail-preview -- --to someone@example.com
//! 只发测试邮件，不写配置、不影响验证码模板。

use lettre::message::{Mailbox, MultiPart, SinglePart};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::time::Duration;
use tianting::domains::mail::{
    config_path, configured_template, smtp_identity, SMTP_HOST, SMTP_PORT,
};

const DEMO_CODE: &str = "654321";

const PLAIN_FALLBACK: &str = "如果你的客户端显示的是这行纯文本而不是深色卡片,\
说明它在读 multipart 的纯文本回退部分——这本身就是能力测试的第一题。";

const HTML_BODY: &str = r#"<!doctype html>
<html><body style="margin:0;padding:0;background:#16161f;">
<style>
  @keyframes tianting-glow { 0%,100% { opacity: 1; } 50% { opacity: 0.25; } }
</style>
<table width="100%" cellpadding="0" cellspacing="0" style="background:#16161f;padding:24px 12px;">
<tr><td align="center">
<table width="600" cellpadding="0" cellspacing="0" style="background:linear-gradient(110deg,#333 0.6%,#222);border-radius:16px;">
<tr><td style="padding:28px 32px 8px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="font-size:26px;color:#ffffff;">✦ 天庭 TianTing</div>
  <div style="font-size:13px;color:#8a8a9a;padding-top:4px;">HTML 邮件能力测试 · 每一块都是一道考题 · 收件环境决定答案</div>
</td></tr>
<tr><td align="center" style="padding:16px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="background:#0f0f18;border:1px solid #2c2c3c;border-radius:12px;padding:22px;">
    <div style="font-size:12px;color:#9a9ab0;letter-spacing:2px;">验证码示意（正式邮件里是真的验证码）</div>
    <div style="font-size:44px;letter-spacing:12px;color:#7dd6ff;font-weight:bold;padding-top:6px;">__CODE__</div>
  </div>
</td></tr>
<tr><td style="padding:14px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#9ef0c0;font-size:13px;">① 内联样式 + 表格排版</div>
  你看到的整张深色卡片就是它。显示正常 = 这是所有客户端的基础盘。品牌邮件的一切都建在它上面。
</td></tr>
<tr><td style="padding:14px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#ffd27d;font-size:13px;">② JavaScript 测试</div>
  <button onclick="document.getElementById('js-result').innerHTML='JS 在邮件里活着！'" style="padding:6px 14px;border-radius:6px;border:0;background:#3a3a52;color:#fff;">点我试试</button>
  <div id="js-result" style="padding-top:6px;color:#888;">预期：点了没任何反应——JS 被邮件客户端整体剥离，永远。</div>
</td></tr>
<tr><td style="padding:14px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#7dd6ff;font-size:13px;">③ CSS 动画测试</div>
  <span style="display:inline-block;animation:tianting-glow 2s infinite;">✦ ✦ ✦</span>
  <div style="color:#888;font-size:12px;padding-top:4px;">这三颗星如果在呼吸 = 客户端保留了动画；静止 = 动画被剥掉了（多数客户端如此）。</div>
</td></tr>
<tr><td style="padding:14px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#f0a0d0;font-size:13px;">④ 外部图片测试</div>
  <img src="https://images.unsplash.com/photo-1531306728370-e2ebd9d7bb99?w=560" alt="星空图" width="560" style="border-radius:8px;display:block;" />
  <div style="color:#888;font-size:12px;padding-top:4px;">预期：默认是一张折叠的裂图，要点"显示图片"才加载——外链图片默认不被信任。</div>
</td></tr>
<tr><td style="padding:14px 32px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#ffb0b0;font-size:13px;">⑤ 视频测试</div>
  <video width="300" controls><source src="https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.mp4" type="video/mp4"></video>
  <div style="color:#888;font-size:12px;padding-top:4px;">视频标签在邮件里几乎必然被剥掉；业内的"视频邮件"其实是 GIF 或点击跳转的假封面。</div>
</td></tr>
<tr><td style="padding:14px 32px 28px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;color:#d6d6e0;font-size:14px;line-height:1.8;">
  <div style="color:#c0b0ff;font-size:13px;">⑥ 特殊字体测试</div>
  <div style="font-family:'Great Vibes',cursive;font-size:22px;">TianTing 花体字</div>
  <div style="color:#888;font-size:12px;padding-top:4px;">客户端没装这个字体就退化成默认字体；所以品牌字体要么转图片，要么接受退化。</div>
</td></tr>
<tr><td align="center" style="padding:0 32px 28px;font-family:'Segoe UI','Microsoft YaHei',sans-serif;">
  <div style="color:#666678;font-size:12px;">天庭 TianTing · avum.cc · 本邮件由 tianting mail-preview 生成</div>
</td></tr>
</table>
</td></tr></table>
</body></html>
"#;

#[tokio::main]
async fn main() {
    let mut to = String::new();
    let mut template_kind = String::from("demo");
    let mut display_name = String::from("陌路人");
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--to" => to = arguments.next().unwrap_or_default(),
            "--template" => template_kind = arguments.next().unwrap_or_default(),
            "--name" => display_name = arguments.next().unwrap_or_default(),
            other => {
                eprintln!("未知参数：{other}（支持 --to、--template demo|dark|light、--name）");
                std::process::exit(2);
            }
        }
    }
    if to.is_empty() {
        eprintln!("用法：tianting mail-preview --to 收件邮箱 [--template demo|dark|light]");
        std::process::exit(2);
    }
    let identity = match smtp_identity() {
        Ok(identity) => identity,
        Err(reason) => {
            eprintln!("发信配置未生效：{reason}；无法发送。");
            std::process::exit(1);
        }
    };
    let from: Mailbox = Mailbox::new(
        Some(identity.name.clone()),
        identity
            .address
            .parse()
            .unwrap_or_else(|error| panic!("配置的发件地址无效：{error}")),
    );
    let to_mailbox: Mailbox = to
        .parse()
        .unwrap_or_else(|error| panic!("收件地址无效：{error}"));
    let (subject, html) = match template_kind.as_str() {
        "demo" => (
            "【天庭】HTML 邮件能力测试 · 请用你最挑剔的眼睛看它".to_string(),
            HTML_BODY.replace("__CODE__", DEMO_CODE),
        ),
        "dark" | "light" => {
            let template = configured_template();
            let daytime = template_kind == "light";
            let html = template
                .render_html(DEMO_CODE, &display_name, daytime)
                .unwrap_or_else(|| panic!("该模式没有可用的 HTML 模板"));
            (template.render(DEMO_CODE, &display_name).0, html)
        }
        other => {
            eprintln!("未知模板：{other}（可选 demo|dark|light）");
            std::process::exit(2);
        }
    };
    let built = lettre::Message::builder()
        .from(from)
        .to(to_mailbox)
        .subject(subject)
        .multipart(MultiPart::alternative_plain_html(
            PLAIN_FALLBACK.to_string(),
            html,
        ))
        .unwrap_or_else(|error| panic!("构建邮件失败：{error}"));
    let message = built;
    let transport: AsyncSmtpTransport<Tokio1Executor> =
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(SMTP_HOST)
            .expect("smtp host")
            .port(SMTP_PORT)
            .credentials(lettre::transport::smtp::authentication::Credentials::new(
                identity.address.clone(),
                identity.password.clone(),
            ))
            .timeout(Some(Duration::from_secs(15)))
            .build();
    for attempt in 1..=3 {
        match transport.send(message.clone()).await {
            Ok(_) => {
                println!("测试邮件已发送到 {to}。打开它，逐块看结果。");
                return;
            }
            Err(error) => {
                eprintln!("第 {attempt} 次尝试失败：{error}");
                std::thread::sleep(Duration::from_millis(500 * attempt as u64));
            }
        }
    }
    eprintln!("三次尝试均失败；多半是代理节点又在抽风，换个节点再试。");
    std::process::exit(1);
}
