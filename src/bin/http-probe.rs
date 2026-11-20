//! 最小 HTTP 探针：对比 reqwest 经代理请求 RPC 端点时的行为。
use std::time::Duration;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut proxy: Option<String> = None;
    let mut url: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--proxy" => proxy = args.next(),
            "--url" => url = args.next(),
            _ => {}
        }
    }
    let (Some(proxy), Some(url)) = (proxy, url) else {
        eprintln!("用法: http-probe --proxy host:port --url https://...");
        return;
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("http://{proxy}")).unwrap())
        .http1_only()
        .build()
        .unwrap();
    let response = client
        .post(&url)
        .header("Content-Type", "application/json+protobuf")
        .header("User-Agent", "Mozilla/5.0 Chrome/157.0.0.0")
        .body("[]")
        .send()
        .await;
    match response {
        Ok(r) => {
            let status = r.status();
            let text = r.text().await.unwrap_or_default();
            println!("status={status}");
            println!("body={}", &text[..text.len().min(300)]);
        }
        Err(e) => println!("error={e}"),
    }
}
