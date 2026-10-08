//! 图床（picgo.net / Chevereto）转传配置与上传客户端。
//! API key 只在服务端持有——浏览器永远不直连图床（CORS 不存在，
//! 上行走家宽上行，服务器公网带宽 3Mbps 全程不参与图片传输）。

use serde_json::Value;
use std::path::PathBuf;

pub struct PicgoConfig {
    pub api_key: String,
    /// 完整上传端点 URL；默认 picgo.net，测试指向本地 mock
    pub endpoint: String,
    pub client: reqwest::Client,
}

impl PicgoConfig {
    pub fn new(api_key: String, endpoint: String) -> Self {
        Self {
            api_key,
            endpoint,
            client: reqwest::Client::new(),
        }
    }
}

/// picgo.json 路径：环境变量覆盖 → AppData secrets → HOME .config，
/// 与 gmail.json 同一血统。格式 {"apiKey": "..."}
pub fn config_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("AVUM_PICGO_CONFIG") {
        return PathBuf::from(override_path);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("TianTing")
            .join("secrets")
            .join("picgo.json");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join(".config")
        .join("tianting")
        .join("picgo.json")
}

pub fn load_config() -> Option<PicgoConfig> {
    let text = std::fs::read_to_string(config_path()).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    let api_key = data.get("apiKey")?.as_str()?.to_string();
    if api_key.is_empty() {
        return None;
    }
    Some(PicgoConfig::new(
        api_key,
        "https://www.picgo.net/api/1/upload".to_string(),
    ))
}

/// 转传一张图到图床，成功返回直链。multipart 的 source 字段即图片本体。
pub async fn upload_to_picgo(
    config: &PicgoConfig,
    bytes: Vec<u8>,
    mime: &str,
    filename: &str,
) -> Result<String, String> {
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(filename.to_string())
        .mime_str(mime)
        .map_err(|e| format!("构造 multipart 失败: {e}"))?;
    let form = reqwest::multipart::Form::new().part("source", part);
    let response = config
        .client
        .post(&config.endpoint)
        .header("X-API-Key", &config.api_key)
        .multipart(form)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("图床请求失败: {e}"))?;

    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("图床响应非 JSON: {e}"))?;

    // Chevereto 契约：HTTP 200 且体内 status_code==200；直链取 image.url
    if !status.is_success() || body["status_code"].as_i64() != Some(200) {
        let message = body["error"]["message"]
            .as_str()
            .unwrap_or("图床返回未知错误");
        return Err(format!("图床拒绝（HTTP {status}）: {message}"));
    }
    body["image"]["url"]
        .as_str()
        .map(|url| url.to_string())
        .ok_or_else(|| "图床响应缺少 image.url".to_string())
}
