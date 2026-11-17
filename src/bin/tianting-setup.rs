//! TianTing 发信配置工具：保存 Gmail 应用专用密码（Windows 上默认 DPAPI 加密）。
//! 发信凭证配置写入：
//!   tianting-setup --sender you@gmail.com --app-password "xxxxxxxxxxxxxxxx" [--plain] [--verify]

use tianting::domains::mail::{config_path, SMTP_HOST, SMTP_PORT};

#[tokio::main]
async fn main() {
    let mut sender = String::new();
    let mut app_password = String::new();
    let mut plain = false;
    let mut verify = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--sender" => sender = arguments.next().unwrap_or_default(),
            "--app-password" => app_password = arguments.next().unwrap_or_default(),
            "--plain" => plain = true,
            "--verify" => verify = true,
            other => {
                eprintln!("未知参数：{other}（支持 --sender、--app-password、--plain、--verify）");
                std::process::exit(2);
            }
        }
    }
    let sender = sender.trim().to_lowercase();
    let password: String = app_password.split_whitespace().collect();
    let domain = sender.rsplit('@').next().unwrap_or_default().to_string();
    if domain != "gmail.com" && domain != "googlemail.com" {
        eprintln!("发件人必须是 Gmail 地址。");
        std::process::exit(1);
    }
    if password.len() != 16 {
        eprintln!("Gmail 应用专用密码应为 16 个字符；当前长度不符。");
        std::process::exit(1);
    }
    let mut record = serde_json::json!({ "sender": sender });
    if plain || !cfg!(windows) {
        record["app_password"] = serde_json::Value::String(password.clone());
    } else {
        match tianting::domains::mail::dpapi::protect(password.as_bytes()) {
            Ok(protected) => {
                record["app_password_protected"] = serde_json::Value::String(protected);
            }
            Err(error) => {
                eprintln!("DPAPI 加密失败：{error}；可改用 --plain 保存明文。");
                std::process::exit(1);
            }
        }
    }
    let path = config_path();
    if let Some(parent) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            eprintln!("无法创建配置目录 {}: {error}", parent.display());
            std::process::exit(1);
        }
    }
    let temporary = path.with_extension("tmp");
    if let Err(error) = std::fs::write(
        &temporary,
        serde_json::to_string_pretty(&record).expect("json") + "\n",
    ) {
        eprintln!("写入配置失败：{error}");
        std::process::exit(1);
    }
    if let Err(error) = std::fs::rename(&temporary, &path) {
        eprintln!("保存配置失败：{error}");
        std::process::exit(1);
    }
    if verify {
        let mut last_error = String::new();
        for attempt in 1..=3 {
            let transport: lettre::AsyncSmtpTransport<lettre::Tokio1Executor> =
                match lettre::AsyncSmtpTransport::<lettre::Tokio1Executor>::starttls_relay(
                    SMTP_HOST,
                ) {
                    Ok(transport) => transport
                        .port(SMTP_PORT)
                        .credentials(lettre::transport::smtp::authentication::Credentials::new(
                            sender.clone(),
                            password.clone(),
                        ))
                        .build(),
                    Err(error) => {
                        eprintln!("配置已保存，但登录检查失败：{error}");
                        std::process::exit(1);
                    }
                };
            match transport.test_connection().await {
                Ok(_) => {
                    println!("配置已保存，登录检查通过。未发送任何邮件。");
                    return;
                }
                Err(error) => {
                    last_error = error.to_string();
                    eprintln!("第 {attempt} 次尝试失败：{last_error}");
                    std::thread::sleep(std::time::Duration::from_millis(500 * attempt as u64));
                }
            }
        }
        eprintln!("配置已保存，但登录检查在 3 次尝试后仍未通过：{last_error}");
        std::process::exit(1);
    }
    println!("Gmail 发信配置已保存。未发送任何邮件。");
}
