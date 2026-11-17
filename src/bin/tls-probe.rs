//! TLS 路径探针：定位发信通道问题在哪一层（TCP、隐式 TLS、STARTTLS）。
//! 用法：cargo run --bin tls-probe
//! 只做连接与 EHLO，不认证、不发信、不写配置。

use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let host = "smtp.gmail.com";

    print!("A) 纯 TCP 连接 {host}:465 ... ");
    std::io::Write::flush(&mut std::io::stdout()).ok();
    match tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpStream::connect((host, 465)),
    )
    .await
    {
        Ok(Ok(stream)) => println!(
            "成功（本地端口 {}）",
            stream.local_addr().map(|a| a.port()).unwrap_or(0)
        ),
        Ok(Err(error)) => println!("失败：{error}"),
        Err(_) => println!("超时"),
    }

    print!("B) 隐式 TLS 465（当前主站用的路径）... ");
    std::io::Write::flush(&mut std::io::stdout()).ok();
    match transport_implicit(host).await {
        Ok(()) => println!("成功"),
        Err(error) => println!("失败：{error}"),
    }

    print!("C) STARTTLS 587（备选路径）... ");
    std::io::Write::flush(&mut std::io::stdout()).ok();
    match transport_starttls(host).await {
        Ok(()) => println!("成功"),
        Err(error) => println!("失败：{error}"),
    }
}

async fn transport_implicit(host: &str) -> Result<(), String> {
    let transport: AsyncSmtpTransport<Tokio1Executor> =
        AsyncSmtpTransport::<Tokio1Executor>::relay(host)
            .map_err(|e| e.to_string())?
            .port(465)
            .timeout(Some(Duration::from_secs(10)))
            .build();
    transport
        .test_connection()
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn transport_starttls(host: &str) -> Result<(), String> {
    let transport: AsyncSmtpTransport<Tokio1Executor> =
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)
            .map_err(|e| e.to_string())?
            .port(587)
            .timeout(Some(Duration::from_secs(10)))
            .build();
    transport
        .test_connection()
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}
