//! 订阅内容解析：Clash YAML 与 base64/URI 节点列表两种形状 → 节点 + 分组。
//! 纯函数，无 IO；只提取展示所需字段（名字/协议/服务器/端口/倍率），
//! 密码、uuid、sni 等敏感字段留在服务端不出口。

use serde::Serialize;
use std::collections::HashSet;

/// 展示端点需要的最少节点字段。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NodeOut {
    pub name: String,
    /// 归一显示名：AnyTLS / VLESS / Trojan / Shadowsocks / VMess / Hysteria2 …
    pub protocol: String,
    pub server: String,
    pub port: u16,
    /// 从节点名提取的倍率（如 `HK-TEST-02-1.0倍率` → 1.0）；缺失为 None。
    pub rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GroupOut {
    pub name: String,
    /// 分组类型原词（select / url-test / fallback …），前端只做展示。
    pub gtype: String,
    /// 成员名原样保留（可能引用别的分组或 DIRECT，前端按需匹配）。
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Payload {
    pub nodes: Vec<NodeOut>,
    pub groups: Vec<GroupOut>,
}

/// 展示够用即可的 sanity 上限，防极端输入撑爆响应。
const MAX_NODES: usize = 512;
const MAX_GROUPS: usize = 128;
const MAX_MEMBERS: usize = 512;

/// 解析订阅正文。顺序：先试 Clash YAML（含 `proxies` 的映射），
/// 不成形再试 base64 → 节点分享链接列表。两路都空手而归即报错。
pub fn parse_subscription(body: &[u8]) -> Result<Payload, String> {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("订阅内容为空".to_string());
    }
    if let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(trimmed) {
        if value.is_mapping() && value.get("proxies").is_some() {
            return parse_clash(&value);
        }
    }
    let decoded = decode_transport(trimmed)?;
    parse_uri_list(&decoded)
}

/// Clash YAML → 节点与分组。缺节点或全为不可解析项即报错；
/// groups 顺带取，缺了不拦（有的订阅不带分组）。
fn parse_clash(value: &serde_yaml::Value) -> Result<Payload, String> {
    let mut names_seen: HashSet<String> = HashSet::new();
    let Some(proxies) = value.get("proxies").and_then(|v| v.as_sequence()) else {
        return Err("Clash 配置缺少 proxies 列表".to_string());
    };
    let mut nodes = Vec::new();
    for proxy in proxies.iter().take(MAX_NODES) {
        let Some(node) = clash_node(proxy) else {
            continue;
        };
        let name = unique_name(node.name, &mut names_seen);
        nodes.push(NodeOut { name, ..node });
    }
    if nodes.is_empty() {
        return Err("Clash 配置里没有可识别的节点".to_string());
    }
    let mut groups = Vec::new();
    if let Some(sequence) = value.get("proxy-groups").and_then(|v| v.as_sequence()) {
        for group in sequence.iter().take(MAX_GROUPS) {
            if let Some(group) = clash_group(group) {
                groups.push(group);
            }
        }
    }
    Ok(Payload { nodes, groups })
}

fn clash_node(proxy: &serde_yaml::Value) -> Option<NodeOut> {
    let mapping = proxy.as_mapping()?;
    let name = mapping.get(yaml_str("name"))?.as_str()?.trim().to_string();
    let protocol_raw = mapping.get(yaml_str("type"))?.as_str()?.trim().to_string();
    let server = mapping
        .get(yaml_str("server"))?
        .as_str()?
        .trim()
        .to_string();
    let port = yaml_u16(mapping.get(yaml_str("port"))?)?;
    // port=0 与内核配置生成（config::usable_proxy）同口径剔除：
    // 展示集必须和内核节点集一致，否则重名顺延会错位
    if name.is_empty() || server.is_empty() || port == 0 {
        return None;
    }
    let rate = extract_rate(&name);
    Some(NodeOut {
        name,
        protocol: protocol_label(&protocol_raw),
        server,
        port,
        rate,
    })
}

fn clash_group(group: &serde_yaml::Value) -> Option<GroupOut> {
    let mapping = group.as_mapping()?;
    let name = mapping.get(yaml_str("name"))?.as_str()?.trim().to_string();
    let gtype = mapping.get(yaml_str("type"))?.as_str()?.trim().to_string();
    let members = mapping
        .get(yaml_str("proxies"))?
        .as_sequence()?
        .iter()
        .take(MAX_MEMBERS)
        .filter_map(|value| value.as_str().map(|s| s.trim().to_string()))
        .filter(|member| !member.is_empty())
        .collect::<Vec<_>>();
    if name.is_empty() || members.is_empty() {
        return None;
    }
    Some(GroupOut {
        name,
        gtype,
        members,
    })
}

fn yaml_str(key: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(key.to_string())
}

/// YAML 端口宽容读取：数字或数字字符串都收，越界即弃。
pub(crate) fn yaml_u16(value: &serde_yaml::Value) -> Option<u16> {
    let raw = match value {
        serde_yaml::Value::Number(number) => number.to_string(),
        serde_yaml::Value::String(text) => text.trim().to_string(),
        _ => return None,
    };
    raw.parse::<u16>().ok()
}

/// base64 全文（标准/URL 安全、带或不带 padding、可带换行）→ 明文；
/// 已是明文链接列表则原样返回。
fn decode_transport(text: &str) -> Result<String, String> {
    let squashed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(decoded) = base64_decode_utf8(&squashed) {
        if decoded.contains("://") {
            return Ok(decoded);
        }
    }
    if text.contains("://") {
        return Ok(text.to_string());
    }
    Err("无法识别的订阅格式（既非 Clash YAML 也非节点链接）".to_string())
}

/// 节点分享链接列表 → 节点。认不得的行跳过；一行都收不了即报错。
fn parse_uri_list(text: &str) -> Result<Payload, String> {
    let mut names_seen: HashSet<String> = HashSet::new();
    let mut nodes = Vec::new();
    for line in text.lines() {
        if nodes.len() >= MAX_NODES {
            break;
        }
        let Some(node) = parse_uri(line.trim()) else {
            continue;
        };
        let name = unique_name(node.name, &mut names_seen);
        nodes.push(NodeOut { name, ..node });
    }
    if nodes.is_empty() {
        return Err("订阅里没有可识别的节点链接".to_string());
    }
    Ok(Payload {
        nodes,
        groups: Vec::new(),
    })
}

/// 单条链接：vmess 是纯 base64 JSON，单独走一档；其余是
/// `scheme://[userinfo@]host:port[?参数]#名字` 形状。
fn parse_uri(line: &str) -> Option<NodeOut> {
    let (scheme, rest) = line.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "vmess" => parse_vmess(rest),
        "ss" | "vless" | "trojan" | "hysteria" | "hysteria2" | "hy2" | "anytls" | "tuic" => {
            parse_share_link(&scheme, rest)
        }
        _ => None,
    }
}

/// `ss://BASE64(method:pass)@host:port#名`（SIP002）与
/// `ss://BASE64(method:pass@host:port)#名`（老式整段）两种都收；
/// 其余 scheme 只认明文 `userinfo@host:port`。
fn parse_share_link(scheme: &str, rest: &str) -> Option<NodeOut> {
    let (body, fragment) = match rest.split_once('#') {
        Some((body, fragment)) => (body, Some(percent_decode(fragment))),
        None => (rest, None),
    };
    let mut candidates = vec![body.split('/').next().unwrap_or(body).to_string()];
    if !candidates[0].contains('@') {
        if let Some(decoded) = base64_decode_utf8(&candidates[0]) {
            if decoded.contains('@') {
                candidates.push(decoded);
            }
        }
    }
    for candidate in &candidates {
        let Some((host, port)) = host_port_of(candidate) else {
            continue;
        };
        let name = fragment
            .clone()
            .filter(|name| !name.trim().is_empty())
            .map(|name| name.trim().to_string())
            .unwrap_or_else(|| format!("{host}:{port}"));
        let rate = extract_rate(&name);
        return Some(NodeOut {
            name,
            protocol: protocol_label(scheme),
            server: host,
            port,
            rate,
        });
    }
    None
}

/// `vmess://BASE64(JSON)`：ps=名字、add=服务器、port（数字或字符串）。
fn parse_vmess(rest: &str) -> Option<NodeOut> {
    let body = rest.split('#').next().unwrap_or(rest);
    let body = body.split('/').next().unwrap_or(body).trim();
    let json_text = base64_decode_utf8(body)?;
    let value: serde_json::Value = serde_json::from_str(&json_text).ok()?;
    let name = value.get("ps")?.as_str()?.trim().to_string();
    let server = value.get("add")?.as_str()?.trim().to_string();
    let port = match value.get("port") {
        Some(serde_json::Value::Number(number)) => number.as_u64()? as u16,
        Some(serde_json::Value::String(text)) => text.trim().parse::<u16>().ok()?,
        _ => return None,
    };
    if name.is_empty() || server.is_empty() {
        return None;
    }
    let rate = extract_rate(&name);
    Some(NodeOut {
        name,
        protocol: protocol_label("vmess"),
        server,
        port,
        rate,
    })
}

/// `userinfo@host:port`（剥 `?ed=2048` 一类参数，认 IPv6 字面量）。
fn host_port_of(body: &str) -> Option<(String, u16)> {
    let core = body.split('?').next().unwrap_or(body);
    let hostport = core
        .rsplit_once('@')
        .map(|(_, tail)| tail)
        .unwrap_or(core)
        .trim();
    if hostport.is_empty() {
        return None;
    }
    if let Some(close) = hostport.rfind(']') {
        let host = hostport[..=close]
            .trim_matches(|c| c == '[' || c == ']')
            .to_string();
        let port = hostport[close + 1..]
            .trim_start_matches(':')
            .parse::<u16>()
            .ok()?;
        return Some((host, port));
    }
    let (host, port_text) = hostport.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port_text.parse::<u16>().ok()?))
}

fn base64_decode_utf8(text: &str) -> Option<String> {
    use base64::Engine;
    for engine in [
        &base64::engine::general_purpose::STANDARD,
        &base64::engine::general_purpose::STANDARD_NO_PAD,
        &base64::engine::general_purpose::URL_SAFE,
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        if let Ok(bytes) = engine.decode(text) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                return Some(decoded);
            }
        }
    }
    None
}

/// 协议显示名归一；认不得的取首字母大写兜底。
fn protocol_label(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "anytls" => "AnyTLS".to_string(),
        "vless" => "VLESS".to_string(),
        "trojan" => "Trojan".to_string(),
        "ss" | "shadowsocks" => "Shadowsocks".to_string(),
        "vmess" => "VMess".to_string(),
        "hysteria2" | "hy2" => "Hysteria2".to_string(),
        "hysteria" | "hy" => "Hysteria".to_string(),
        "tuic" => "TUIC".to_string(),
        "wireguard" => "WireGuard".to_string(),
        "socks5" => "Socks5".to_string(),
        "http" => "HTTP".to_string(),
        "snell" => "Snell".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => other.to_string(),
            }
        }
    }
}

/// 从名字尾部提取倍率：`HK-TEST-02-1.0倍率` → 1.0；`US-A-ANYTLS-0倍率` → 0.0。
fn extract_rate(name: &str) -> Option<f64> {
    let position = name.find("倍率")?;
    let digits: String = name[..position]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if digits.is_empty() || digits.ends_with('.') {
        return None;
    }
    digits
        .parse::<f64>()
        .ok()
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
}

/// 百分号解码（节点名走 fragment）：%XX 还原；'+' 保留原义。
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let hex = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    let mut output: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex);
            let low = bytes.get(index + 2).copied().and_then(hex);
            if let (Some(h), Some(l)) = (high, low) {
                output.push(h * 16 + l);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// mihomo 要求节点名唯一：重名按 `原名 2`、`原名 3` 顺延。
pub(crate) fn unique_name(name: String, seen: &mut HashSet<String>) -> String {
    if seen.insert(name.clone()) {
        return name;
    }
    for index in 2.. {
        let candidate = format!("{name} {index}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("unique_name: loop always returns")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn parses_flow_style_clash_yaml() {
        let body = r#"mode: Rule
proxies:
    - { name: HK-TEST-02-1.0倍率, type: anytls, server: hk02.example.com, port: 25001, password: secret }
    - { name: UK-A-BGP-0.8倍率, type: vless, server: uka.example.com, port: 10017, uuid: x }
proxy-groups:
    - { name: '🚀 节点选择', type: select, proxies: [HK-TEST-02-1.0倍率, UK-A-BGP-0.8倍率, DIRECT] }
rules:
    - 'DOMAIN-SUFFIX,example.com,DIRECT'"#;
        let payload = parse_subscription(body.as_bytes()).expect("parses");
        assert_eq!(payload.nodes.len(), 2);
        assert_eq!(payload.nodes[0].protocol, "AnyTLS");
        assert_eq!(payload.nodes[0].rate, Some(1.0));
        assert_eq!(payload.nodes[1].port, 10017);
        assert_eq!(payload.groups.len(), 1);
        assert_eq!(payload.groups[0].members.len(), 3);
    }

    #[test]
    fn parses_base64_uri_list() {
        let list = "trojan://pass@hk.example.com:443?sni=x#HK%20 Tro-0.5倍率\nvless://uuid@jp.example.com:8443?type=ws#JP\nss://YWVzLTI1Ni1nY206cGFzc3dvcmQ@sg.example.com:8388#SG\n";
        let encoded = base64::engine::general_purpose::STANDARD.encode(list);
        let payload = parse_subscription(encoded.as_bytes()).expect("parses base64 list");
        assert_eq!(payload.nodes.len(), 3);
        assert_eq!(payload.nodes[0].protocol, "Trojan");
        assert_eq!(payload.nodes[0].port, 443);
        assert_eq!(payload.nodes[2].protocol, "Shadowsocks");
        assert!(payload.groups.is_empty());
    }

    #[test]
    fn parses_legacy_full_base64_ss() {
        // ss://BASE64(aes-256-gcm:password@1.2.3.4:8388)#名字
        let inner =
            base64::engine::general_purpose::STANDARD.encode("aes-256-gcm:password@1.2.3.4:8388");
        let line = format!("ss://{inner}#Legacy");
        let payload = parse_subscription(line.as_bytes()).expect("parses legacy ss");
        assert_eq!(payload.nodes[0].server, "1.2.3.4");
        assert_eq!(payload.nodes[0].port, 8388);
        assert_eq!(payload.nodes[0].name, "Legacy");
    }

    #[test]
    fn parses_vmess_base64_json() {
        let json = r#"{"ps":"JP-VM-2.0倍率","add":"jp.example.com","port":"10015","id":"x"}"#;
        let encoded = base64::engine::general_purpose::URL_SAFE.encode(json);
        let payload =
            parse_subscription(format!("vmess://{encoded}").as_bytes()).expect("parses vmess");
        assert_eq!(payload.nodes[0].protocol, "VMess");
        assert_eq!(payload.nodes[0].port, 10015);
        assert_eq!(payload.nodes[0].rate, Some(2.0));
    }

    #[test]
    fn dedupes_duplicate_names() {
        let body = r#"proxies:
    - { name: Same, type: trojan, server: a.example.com, port: 1 }
    - { name: Same, type: trojan, server: b.example.com, port: 2 }
    - { name: Same, type: trojan, server: c.example.com, port: 3 }"#;
        let payload = parse_subscription(body.as_bytes()).expect("parses");
        let names: Vec<_> = payload
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(names, vec!["Same", "Same 2", "Same 3"]);
    }

    #[test]
    fn rejects_unrecognizable_body() {
        assert!(parse_subscription(b"").is_err());
        assert!(parse_subscription(b"just some random text").is_err());
        assert!(parse_subscription(b"proxies: []").is_err());
    }

    #[test]
    fn rate_extraction_edges() {
        assert_eq!(extract_rate("US-A-ANYTLS-0倍率"), Some(0.0));
        assert_eq!(extract_rate("JP 3.5x"), None);
        assert_eq!(extract_rate("裸名"), None);
        assert_eq!(extract_rate("坏值-.倍率"), None);
    }
}
