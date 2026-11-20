//! 订阅原文 → mihomo 内核配置。纯函数，无 IO。
//!
//! 只取订阅里的 `proxies`（含密码/uuid/sni 的完整节点定义），
//! 其余 dns/rules/tun 一律不继承——内核是给 Tianting 自己用的，
//! 不接管系统流量，只开本地控制器。base64 链接列表暂不支持：
//! 需要把分享链接完整还原成 mihomo 的代理对象，留到后续单独做。

use serde_yaml::{Mapping, Value};
use std::collections::HashSet;

use super::parse::{unique_name, yaml_u16};

/// 节点展示/配置共用的 sanity 上限，与 parse::MAX_NODES 对齐。
const MAX_PROXIES: usize = 512;

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

/// 从订阅原文生成最小可用配置：
/// `proxies` 原样保留（只做重名顺延），控制器绑回环。
/// `mixed_port > 0`（槽位内核）：开本地代理入站供账号浏览器拨出，
/// rules 走 SLOT 选择组（per-slot 换节点只动控制器，不重载不重启）；
/// `mixed_port = 0`（全局巡测内核）：入站全关，全直连——只当控制器用。
/// `interface` 是物理出口网卡：宿主机开着 TUN（如 FlClash）时，内核的
/// 流量不绑网卡会被拦进宿主代理隧道，测出来的就不是节点延迟了。
/// mihomo 自己的 auto-detect-interface 会跟着 ip rule 检测到 TUN 虚拟
/// 网卡（等于没绕开），所以这里显式给主表默认路由的网卡。
/// `hosts` 是节点入口域名的手工解析（机场域名在公共 DNS 上挂掉时，
/// 由宿主代理的控制器兜底提供），mihomo 会优先用它拨节点。
/// 槽位模式的选择组名 `SLOT`——每个槽位内核各自独立，互不干扰。
pub const SLOT_GROUP: &str = "SLOT";

pub fn build_config(
    raw: &str,
    controller_port: u16,
    secret: &str,
    interface: Option<&str>,
    hosts: &[(String, String)],
    mixed_port: u16,
) -> Result<String, String> {
    let (nodes, node_names) = collect_nodes(raw)?;

    let mut tun = Mapping::new();
    tun.insert(key("enable"), Value::Bool(false));

    let mut dns = Mapping::new();
    dns.insert(key("enable"), Value::Bool(true));
    dns.insert(key("ipv6"), Value::Bool(false));
    dns.insert(key("enhanced-mode"), Value::String("normal".to_string()));
    dns.insert(
        key("nameserver"),
        Value::Sequence(vec![
            Value::String("https://doh.pub/dns-query".to_string()),
            Value::String("https://dns.alidns.com/dns-query".to_string()),
        ]),
    );
    dns.insert(
        key("default-nameserver"),
        Value::Sequence(vec![
            Value::String("223.5.5.5".to_string()),
            Value::String("119.29.29.29".to_string()),
        ]),
    );

    let mut config = Mapping::new();
    config.insert(key("mixed-port"), Value::from(mixed_port as u64));
    config.insert(key("allow-lan"), Value::Bool(false));
    config.insert(key("bind-address"), Value::String("127.0.0.1".to_string()));
    if !hosts.is_empty() {
        let mut mapping = Mapping::new();
        for (domain, ip) in hosts {
            mapping.insert(Value::String(domain.clone()), Value::String(ip.clone()));
        }
        config.insert(key("hosts"), Value::Mapping(mapping));
    }
    config.insert(key("mode"), Value::String("rule".to_string()));
    config.insert(key("log-level"), Value::String("warning".to_string()));
    config.insert(key("ipv6"), Value::Bool(false));
    config.insert(key("unified-delay"), Value::Bool(true));
    match interface {
        Some(name) => {
            config.insert(key("interface-name"), Value::String(name.to_string()));
        }
        // 检测不到物理网卡时退回内核自检：没有 TUN 的机器上无害
        None => {
            config.insert(key("auto-detect-interface"), Value::Bool(true));
        }
    }
    config.insert(
        key("external-controller"),
        Value::String(format!("127.0.0.1:{controller_port}")),
    );
    config.insert(key("secret"), Value::String(secret.to_string()));
    config.insert(key("tun"), Value::Mapping(tun));
    config.insert(key("dns"), Value::Mapping(dns));
    // select 组的选择结果持久化进工作目录 cache.db，内核重启自动回放——
    // 槽位固定钉节点（slot.rs）的持久化就靠它，不自己记状态。
    let mut profile = Mapping::new();
    profile.insert(key("store-selected"), Value::Bool(true));
    config.insert(key("profile"), Value::Mapping(profile));
    config.insert(key("proxies"), Value::Sequence(nodes));

    // 槽位内核：SLOT 选择组兜住全部节点，MATCH 全量走它——换节点 =
    // 控制器一次 select，配置与进程纹丝不动。巡测内核：全直连。
    if mixed_port > 0 {
        let mut group = Mapping::new();
        group.insert(key("name"), Value::String(SLOT_GROUP.to_string()));
        group.insert(key("type"), Value::String("select".to_string()));
        group.insert(
            key("proxies"),
            Value::Sequence(node_names.into_iter().map(Value::String).collect()),
        );
        config.insert(
            key("proxy-groups"),
            Value::Sequence(vec![Value::Mapping(group)]),
        );
        config.insert(
            key("rules"),
            Value::Sequence(vec![Value::String(format!("MATCH,{SLOT_GROUP}"))]),
        );
    } else {
        config.insert(
            key("rules"),
            Value::Sequence(vec![Value::String("MATCH,DIRECT".to_string())]),
        );
    }

    serde_yaml::to_string(&Value::Mapping(config))
        .map_err(|error| format!("内核配置序列化失败：{error}"))
}

/// 订阅原文 → (去重后的节点映射列表, 节点名列表)。build_config 与
/// 槽位节点校验共用一份口径（重名顺延后的唯一名）。
fn collect_nodes(raw: &str) -> Result<(Vec<Value>, Vec<String>), String> {
    let value: Value =
        serde_yaml::from_str(raw).map_err(|error| format!("订阅不是合法 YAML：{error}"))?;
    let Some(proxies) = value.get("proxies").and_then(Value::as_sequence) else {
        return Err("订阅里没有 proxies（base64 链接列表暂不支持作为内核配置）".to_string());
    };
    let mut seen = HashSet::new();
    let mut node_names = Vec::new();
    let mut nodes = Vec::new();
    for proxy in proxies.iter().take(MAX_PROXIES) {
        let Some(mapping) = usable_proxy(proxy) else {
            continue;
        };
        let mut mapping = mapping;
        let name = mapping
            .get(key("name"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let unique = unique_name(name, &mut seen);
        mapping.insert(key("name"), Value::String(unique.clone()));
        node_names.push(unique);
        nodes.push(Value::Mapping(mapping));
    }
    if nodes.is_empty() {
        return Err("订阅里没有可用的 proxies".to_string());
    }
    Ok((nodes, node_names))
}

/// 收集订阅里所有节点的入口域名（去重、跳过已写死 IP 的）。
/// 供宿主控制器兜底解析用。
pub fn server_domains(raw: &str) -> Vec<String> {
    let Ok(value) = serde_yaml::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(proxies) = value.get("proxies").and_then(Value::as_sequence) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut domains = Vec::new();
    for proxy in proxies.iter().take(MAX_PROXIES) {
        let Some(mapping) = proxy.as_mapping() else {
            continue;
        };
        let Some(server) = mapping.get(key("server")).and_then(Value::as_str) else {
            continue;
        };
        let server = server.trim();
        if server.is_empty() || server.parse::<std::net::IpAddr>().is_ok() {
            continue;
        }
        if seen.insert(server.to_string()) {
            domains.push(server.to_string());
        }
    }
    domains
}

/// 与展示解析同口径：name/type/server/port 缺一不喂内核。
fn usable_proxy(proxy: &Value) -> Option<Mapping> {
    let mapping = proxy.as_mapping()?;
    let name = mapping.get(key("name"))?.as_str()?.trim();
    let kind = mapping.get(key("type"))?.as_str()?.trim();
    let server = mapping.get(key("server"))?.as_str()?.trim();
    let port = yaml_u16(mapping.get(key("port"))?)?;
    if name.is_empty() || kind.is_empty() || server.is_empty() || port == 0 {
        return None;
    }
    Some(mapping.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"mode: Rule
proxies:
  - { name: HK-TEST-02-1.0倍率, type: anytls, server: hk02.example.com, port: 25001, password: secret, sni: d1.example.com }
  - { name: UK-A-BGP-0.8倍率, type: vless, server: uka.example.com, port: 10017, uuid: abc, flow: xtls-rprx-vision }
proxy-groups:
  - { name: '🚀 节点选择', type: select, proxies: [HK-TEST-02-1.0倍率, UK-A-BGP-0.8倍率] }"#;

    #[test]
    fn keeps_full_proxy_fields() {
        let text = build_config(BODY, 19090, "s3cret", None, &[], 0).expect("builds");
        assert!(text.contains("password: secret"));
        assert!(text.contains("sni: d1.example.com"));
        assert!(text.contains("uuid: abc"));
    }

    #[test]
    fn writes_minimal_controller_and_disables_inbound() {
        let text = build_config(BODY, 19090, "s3cret", None, &[], 0).expect("builds");
        let value: Value = serde_yaml::from_str(&text).expect("yaml");
        assert_eq!(
            value.get("external-controller").and_then(Value::as_str),
            Some("127.0.0.1:19090")
        );
        assert_eq!(value.get("secret").and_then(Value::as_str), Some("s3cret"));
        assert_eq!(
            value.get("unified-delay").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(value.get("mixed-port").and_then(Value::as_u64), Some(0));
        assert_eq!(
            value
                .get("tun")
                .and_then(|tun| tun.get("enable"))
                .and_then(Value::as_bool),
            Some(false)
        );
        assert_eq!(
            value
                .get("proxies")
                .and_then(Value::as_sequence)
                .map(Vec::len),
            Some(2)
        );
        // 巡测内核：全直连、无选择组
        assert_eq!(
            value.get("rules").and_then(Value::as_sequence).map(|r| r
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()),
            Some(vec!["MATCH,DIRECT".to_string()])
        );
        assert!(value.get("proxy-groups").is_none());
    }

    #[test]
    fn slot_mode_opens_inbound_and_routes_through_group() {
        let text = build_config(BODY, 19091, "s3cret", None, &[], 29211).expect("builds");
        let value: Value = serde_yaml::from_str(&text).expect("yaml");
        assert_eq!(value.get("mixed-port").and_then(Value::as_u64), Some(29211));
        assert_eq!(
            value.get("rules").and_then(Value::as_sequence).map(|r| r
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()),
            Some(vec!["MATCH,SLOT".to_string()])
        );
        let groups = value
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .expect("SLOT group");
        assert_eq!(groups.len(), 1);
        let group = groups[0].as_mapping().unwrap();
        assert_eq!(group.get(key("name")).and_then(Value::as_str), Some("SLOT"));
        assert_eq!(
            group.get(key("type")).and_then(Value::as_str),
            Some("select")
        );
        let members = group
            .get(key("proxies"))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(members.len(), 2, "SLOT 组兜住全部节点");
        assert_eq!(members[0].as_str(), Some("HK-TEST-02-1.0倍率"));
    }

    #[test]
    fn dedupes_names_like_display_parser() {
        let body = r#"proxies:
  - { name: Same, type: trojan, server: a.example.com, port: 1 }
  - { name: Same, type: trojan, server: b.example.com, port: 2 }
  - { name: Same, type: trojan, server: c.example.com, port: 3 }"#;
        let text = build_config(body, 19090, "x", None, &[], 0).expect("builds");
        let value: Value = serde_yaml::from_str(&text).expect("yaml");
        let names: Vec<_> = value
            .get("proxies")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|proxy| {
                proxy
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(names, vec!["Same", "Same 2", "Same 3"]);
    }

    #[test]
    fn rejects_non_clash_bodies() {
        assert!(build_config("aGVsbG8=", 19090, "x", None, &[], 0).is_err());
        assert!(build_config("proxies: []", 19090, "x", None, &[], 0).is_err());
        assert!(build_config("", 19090, "x", None, &[], 0).is_err());
        let incomplete = "proxies:\n  - { name: A, type: trojan }\n";
        assert!(build_config(incomplete, 19090, "x", None, &[], 0).is_err());
    }

    #[test]
    fn seeds_hosts_and_omits_when_empty() {
        let text = build_config(
            BODY,
            19090,
            "s3cret",
            None,
            &[(
                "hk02.speedtest.ctcxianyu.com".to_string(),
                "82.163.168.254".to_string(),
            )],
            0,
        )
        .expect("builds");
        let value: Value = serde_yaml::from_str(&text).expect("yaml");
        let hosts = value
            .get("hosts")
            .and_then(Value::as_mapping)
            .expect("hosts");
        assert_eq!(
            hosts
                .get(Value::String("hk02.speedtest.ctcxianyu.com".into()))
                .and_then(Value::as_str),
            Some("82.163.168.254")
        );
        let text = build_config(BODY, 19090, "s3cret", None, &[], 0).expect("builds");
        assert!(!text.contains("hosts:"));
    }

    #[test]
    fn collects_unique_server_domains() {
        assert_eq!(
            server_domains(BODY),
            vec!["hk02.example.com", "uka.example.com"]
        );
        let ip_only = "proxies:\n  - { name: A, type: trojan, server: 1.2.3.4, port: 1 }";
        assert!(server_domains(ip_only).is_empty());
    }

    #[test]
    fn pins_explicit_interface_when_detected() {
        let text =
            build_config(BODY, 19090, "s3cret", Some("enp0s20f0u7"), &[], 0).expect("builds");
        assert!(text.contains("interface-name: enp0s20f0u7"));
        assert!(!text.contains("auto-detect-interface"));
        let text = build_config(BODY, 19090, "s3cret", None, &[], 0).expect("builds");
        assert!(text.contains("auto-detect-interface: true"));
        assert!(!text.contains("interface-name"));
    }
}
