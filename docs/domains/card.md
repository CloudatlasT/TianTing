# card：卡页前端（/login 与 /card 共壳）

Avum Hub 卡面的移植与再工程。源码 `frontend/src/`（React 19 + motion，esbuild +
tailwindcss v4），`cd frontend && node build.mjs` 产物只写 `public/card/`
（comet-card.js/css）。`login.html` 一张壳服务 `/login` 与 `/card` 两个路由——
登录/卡页切换由 bundle 内部 `history.pushState` 完成，`/card` 有会话守卫（未登录
302 回登录页）。

## 运动体系：弹簧动力学（替代 CSS 过渡档位）

归一指针位 `mx/my ∈ [-0.5, 0.5]` 各挂一根**临界阻尼弹簧**；倾斜与视差由同一信号
派生：倾斜 `rotateY(mx·30deg) rotateX(my·-30deg)`（±15°）；视差
`translate(round(mx·-160)px, round(my·-100)px)` 逐帧取整到 1px（分数像素落点会整层
重采样）。积分用**临界阻尼闭式解**逐步推进（`d(t) = (d0 + (v0 + ω·d0)·t)·e^(−ωt)`）
——数值积分在临界阻尼上有 ~3% 过冲，闭式解精确无过冲且切屏大 dt 一步收敛。手感只由
`SPRING_STIFFNESS = 180` 一个常数决定。rAF 循环只在有运动时存在，静止零成本。

## 模式机（modeRef，命令式侧唯一状态源）

`boot → veiled ⇄ active ⇄ dormant`：boot 数据加载；veiled 磨砂盖卡（未签待机 /
转场 / 休眠幕布，整面卡是点击区）；active 跟随中；dormant 盖严定格（动画全斩，
保活成本趋零）。休眠双触发：切屏当场 `immediate` 写死正位再盖幕（后台 rAF 冻结，
弹簧滑不动必须立写）；前台空闲 5 分钟先归位盖严才 dormant。

## 磨砂：自绘取景窗（弃 backdrop-filter）

backdrop-filter 的采样在窗口级重组时以不同分数原点重栅格化——平放闪烁的根源。
替代：每块磨砂面板一扇窗 `.frost-pane`，窗内是卡面背景的完整复制品（同源
`--card-bg-image`、同视差），按面板圆角开窗 + `filter: blur(25/10/6px)`。

## 坑清单（防回归）

1. 圆角缓存以 null 起步：`??=` 对 0 不生效，0 起步会让窗停在 0 圆角方角外凸。
2. 窗体自身 `translateZ(0)` 提升合成层：非合成层圆角裁切走无抗锯齿 scissor（毛刺）。
3. 对位只走 offset 布局链（不受 transform 影响）；rect 在倾斜中是投影包围盒，量不得。
4. `.card` 任何非零 translateZ：800px 透视下整卡投影成分数像素盒，整层重采样发糊。
   静止态 `will-change: transform` 保温但不挂变换。
5. 舞台 blur-in 残留 `filter: blur(0px)`：fixed 舞台每帧背渲染表面走——转场结束清成 none。
6. 全窗指针跟踪（卡外也跟随）是真设计：rest 只在窗 mouseleave 或 1s 空闲。
7. **axum Body 是 Send 非 Sync**：页面 handler 里 `&Request` 跨 await 即 future 非
   Send（Handler 绑定不满足）——先抠 If-None-Match 传值（pages.rs 有示例）。
8. **盖卡在场不捕获指针**：`cardWrap.setPointerCapture` 会把后续 pointerup/click
   重定向到 wrap——磨砂盖层（签到/唤醒）是卡的子元素，它的点击永远收不到
   （"点击无效遮盖不掀"的老毛病真凶，2026-10 实证修复：pointerdown 落在盖层、
   click 派发到 wrap 的 trace 铁证）。非 active 模式一律不捕获；
   合成 dispatchEvent 绕过命中测试测不出此 bug，验收必须真实输入。

## 数据接线

快照/签到走 checkin 域端点（`fortune-logic.ts`，10s/15s 超时，失败保持待机）；
语料/事件/设置三份 JSON 前后端同源（`/assets/card/card-data/`）；壁纸图源
api.yppp.net（6s 超时回退直链）；待机蒙版 `bakeFrost` 现场烘焙（按显示分辨率 ×DPR）。
