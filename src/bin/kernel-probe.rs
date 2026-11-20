//! 内核执行探针：验证 KernelClient 能真的在 Colab 运行时里跑代码。
//! 运维/联调用，也当集成测试的入口。
//!
//! 用法：
//!   cargo run --release --bin kernel-probe -- \
//!     --runtime https://8080-xxx.prod.r.colab.dev --jwt <JWT> \
//!     --proxy 127.0.0.1:292xx --code 'print("hi")'

use tianting::domains::hosting::kernel::KernelClient;

#[tokio::main]
async fn main() {
    let mut runtime: Option<String> = None;
    let mut jwt: Option<String> = None;
    let mut proxy: Option<String> = None;
    let mut code: Option<String> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runtime" => runtime = args.next(),
            "--jwt" => jwt = args.next(),
            "--proxy" => proxy = args.next(),
            "--code" => code = args.next(),
            other => {
                eprintln!("未知参数：{other}");
                std::process::exit(2);
            }
        }
    }
    let (Some(runtime), Some(jwt)) = (runtime, jwt) else {
        eprintln!("缺少 --runtime / --jwt");
        std::process::exit(2);
    };
    let code = code.unwrap_or_else(|| "print('HELLO-FROM-KERNEL')".to_string());

    let client = match KernelClient::new(proxy.as_deref()) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("客户端构建失败：{error}");
            std::process::exit(1);
        }
    };
    let (kernel_id, session_id) = match client.create_kernel(&runtime, &jwt).await {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("建内核失败：{error}");
            std::process::exit(1);
        }
    };
    eprintln!("kernel={kernel_id} session={session_id}");
    match client
        .exec(&runtime, &jwt, &kernel_id, &session_id, &code)
        .await
    {
        Ok(output) => {
            println!("STDOUT: {}", output.stdout.trim_end());
            if let Some(error) = output.error {
                println!("ERROR: {error}");
                std::process::exit(1);
            }
        }
        Err(error) => {
            eprintln!("执行失败：{error}");
            std::process::exit(1);
        }
    }
}
