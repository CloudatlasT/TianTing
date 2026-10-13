# Linux 部署清单（第四刀）

> 目标形态：一台 Linux 云服务器（无画面、只有 SSH），天庭单进程 + systemd 常驻，
> 账号 profile 随数据目录走。开发机的 WSL 只是彩排场，上服务器后全部原生。

## 一、构建与产物

```bash
# 开发机交叉验证（可选）或服务器上直接编：
cargo build --release
# 产物：target/release/tianting（单文件，静态资产运行时读 ./public）
```

服务器依赖：`google-chrome-stable`（apt 装）、`curl`。无 WSL、无 socat、无 clash。

## 二、服务器目录布局

```
/opt/tianting/
├─ tianting                 ← target/release/tianting
├─ public/                  ← 整目录拷贝（静态资产实时读，改版面不用重启）
├─ data/                    ← 整目录拷贝（账号档案 = data/hosting/，profile 即账号）
├─ logs/
└─ secrets/                 ← hosting.json（proxy 留空走直连或填本机代理）
```

secrets 位置：环境变量 `AVUM_HOSTING_CONFIG` 指过去，或按 kernel::config 的
缺省 `~/.config/tianting/hosting.json`。`hosting.json` 最简形态：

```json
{ "browser": "/usr/bin/google-chrome" }
```

（browser 可省略——detect_browser 自动探测 /usr/bin/google-chrome 系。）

## 三、systemd 单元

`/etc/systemd/system/tianting.service`：

```ini
[Unit]
Description=TianTing (plove hosting + site)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=/opt/tianting
ExecStart=/opt/tianting/tianting --port 8189 --log-dir logs
Restart=always
RestartSec=3
# 无代理环境直连谷歌可通时留空；要走代理就填（如本机 mihomo）：
# Environment=HTTPS_PROXY=http://127.0.0.1:7890
# 管家停机令随服务退出触发（main.rs 收班逻辑）

[Install]
WantedBy=multi-user.target
```

```bash
systemctl daemon-reload && systemctl enable --now tianting
journalctl -u tianting -f        # 看管家排班/呼吸日志
```

## 四、迁移步骤（Windows 机 → 服务器）

1. 服务器装 chrome：`wget -qO- https://dl.google.com/linux/linux_signing_key.pub | apt-key add -` + 官方源 + `apt install google-chrome-stable`。
2. 拷 `public/`、`data/`（**重点 data/hosting/**：profile 即账号，Linux 加密
   在开发机 WSL 里生成、服务器原生 Linux，同族可解）。
3. release 构建 + hosting.json + systemd 单元 → 起服务。
4. 验证清单：
   - `curl -s http://127.0.0.1:8189/plove` → 200
   - 面板选中 muxue → 信息栏出现运行时 chip（或空台账）→ 协议层通
   - 管家日志出现「呼吸完成，收兵 account=muxue alive=true source=daemon」
   - 隔 6h 看第二班 → 呼吸窗口轮转正常

## 五、已知边界（部署后第一次真实验证的点）

- **跨机 profile 移植**：同机克隆已实证；WSL→真服务器是首次跨机，若
  Chrome 版本差异导致 keyring/加密不兼容，回退方案 = 服务器上用登录窗
  重新真登录一次（第二刀的器官就是为这一刻准备的）。
- **隧道**：生产用 DNS 直指服务器 IP 或 Cloudflare Tunnel（服务端 cloudflared）。
- **防火墙**：只放 443/22；8189 只听 127.0.0.1（nginx/caddy 反代或隧道）。
