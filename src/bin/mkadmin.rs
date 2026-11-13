//! 管理员手动指定入口：直接在用户库里建一个 role=admin 的账号。
//! 注册流程依赖邮件验证码（发信配置缺失时 503），全新部署没有管理员时
//! 无从走注册——这个工具就是那扇门（内核 config 里的 ADMIN_USER_ID 常量
//! 只做老账号的自动回填提权，不建账号）。
//! 用法：cargo run --bin mkadmin -- --db data/avum.sqlite3 \
//!        --username 某人 --password ... [--email a@b.c]

use std::path::PathBuf;

use tianting::domains::identity::validation::{validate_password, Username};
use tianting::domains::identity::IdentityStore;
use tianting::kernel::crypto::{password_hash, random_bytes, SCRYPT_SALT_BYTES};

#[tokio::main]
async fn main() {
    let mut db: Option<PathBuf> = None;
    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut email: Option<String> = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--db" => db = arguments.next().map(PathBuf::from),
            "--username" => username = arguments.next(),
            "--password" => password = arguments.next(),
            "--email" => email = arguments.next(),
            other => {
                eprintln!("未知参数：{other}（支持 --db、--username、--password、--email）");
                std::process::exit(2);
            }
        }
    }
    let Some(db) = db else {
        eprintln!("缺少 --db <路径>（用户库文件，不存在则新建并跑迁移）");
        std::process::exit(2);
    };
    let Some(username) = username else {
        eprintln!("缺少 --username");
        std::process::exit(2);
    };
    let Some(password) = password else {
        eprintln!("缺少 --password");
        std::process::exit(2);
    };

    let username = Username::parse(&serde_json::Value::String(username)).unwrap_or_else(|error| {
        eprintln!("用户名不合法：{error:?}");
        std::process::exit(1);
    });
    let password_bytes =
        validate_password(&serde_json::Value::String(password)).unwrap_or_else(|error| {
            eprintln!("密码不合法：{error:?}");
            std::process::exit(1);
        });
    let email = email.unwrap_or_else(|| format!("{}@avum.local", username.display()));

    let store = IdentityStore::new(&db).unwrap_or_else(|error| {
        eprintln!("用户库初始化失败：{error:?}");
        std::process::exit(1);
    });
    if let Err(error) =
        store.register_raw_admin(username.display(), username.key(), &password_bytes, &email)
    {
        eprintln!("建管理员失败：{error:?}");
        std::process::exit(1);
    }
    println!(
        "管理员 {name} 已就位（{db}）",
        name = username.display(),
        db = db.display()
    );
}
