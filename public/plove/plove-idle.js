// plove 待机内容：「无限」由星格的灯排成（用户钦定：背景原本的灯组成图案）。
// 本脚本只做编舞，零绘制——∞ 路径的屏幕坐标 + 笔头推进，逐帧调用布景的程序化
// 点灯 LoginBackground.paintAt（与手指涂抹同一渲染路径；离散生命周期：点亮即
// 各自熄灭、头部经过期间续期、头走灯衰；外层随机层、漂移跟随全是布景既有系统）。
// 布局（用户钦定）：竖屏=斜 45°、左右顶边留缝 10px；横屏=舞台内居中、尺寸随
// 浏览器连续缩放，但永不小于竖屏同源下限。符号区设净空：内部与边缘外扩 13px 内
// 不亮任何 ambient 零散灯（漂进来的也灭掉），笔自己的灯豁免。
console.info('[plove-idle] 资产版本 20261013a（public 分组 + 去 ?v=）');
(() => {
  'use strict';

  const paint = (x, y) => globalThis.LoginBackground?.paintAt(x, y);
  const narrow = matchMedia('(max-width: 600px)');
  const TAU = Math.PI * 2;
  const SPEED = 1.6;        // rad/s：笔头角速度
  const SUBSTEP = 7;        // px：子步进间距（PAINT_RADIUS 27 下连续覆盖无断点）
  const MARGIN = 10;        // 竖屏左右缝（用户钦定）
  const EXTENT = 0.79;      // 旋转 45° 后横向半幅系数（每单位 A）
  const FLOOR_A = () => (Math.min(innerWidth, innerHeight) - 2 * MARGIN) / (2 * EXTENT);

  // ∞（Lissajous 等价形）：x=A·sin t，y=kA·sin t·cos t。竖屏斜 45° 装进窄屏
  const point = (t) => {
    if (narrow.matches) {
      const A = FLOOR_A();
      let x = A * Math.sin(t);
      let y = A * 0.55 * Math.sin(t) * Math.cos(t);
      const c = Math.SQRT1_2;
      [x, y] = [x * c - y * c, x * c + y * c];
      return { x: innerWidth / 2 + x, y: innerHeight / 2 + y };
    }
    const rect = document.getElementById('plove-window')?.getBoundingClientRect();
    const cw = rect?.width ?? innerWidth;
    const ch = rect?.height ?? innerHeight;
    const ox = rect?.left ?? 0;
    const oy = rect?.top ?? 0;
    // 横屏连续缩放（用户钦定：随浏览器尺寸变大，不止两档），下限=竖屏同源尺寸
    const A = Math.max(FLOOR_A(), Math.min(ch * 0.6, cw * 0.45));
    return {
      x: ox + cw / 2 + A * Math.sin(t),
      y: oy + ch / 2 + A * 0.55 * Math.sin(t) * Math.cos(t),
    };
  };

  const stroke = (from, to) => {
    const dist = Math.hypot(to.x - from.x, to.y - from.y);
    const steps = Math.max(1, Math.ceil(dist / SUBSTEP));
    for (let s = 1; s <= steps; s++) {
      paint(from.x + ((to.x - from.x) * s) / steps, from.y + ((to.y - from.y) * s) / steps);
    }
  };

  // ---- 图案净空：∞ 多边形（曲线+内部）外扩 13px 内禁止 ambient 零散灯 ----
  let poly = null;
  let bbox = null;

  const rebuild = () => {
    poly = [];
    for (let k = 0; k <= 240; k++) poly.push(point((k / 240) * TAU));
    const xs = poly.map((p) => p.x);
    const ys = poly.map((p) => p.y);
    const pad = 13 + 2; // 13px 外扩（用户钦定）+ 采样步长余量
    bbox = {
      minX: Math.min(...xs) - pad,
      maxX: Math.max(...xs) + pad,
      minY: Math.min(...ys) - pad,
      maxY: Math.max(...ys) + pad,
    };
    globalThis.LoginBackground?.setExclusion(inZone);
  };

  const inZone = (vx, vy) => {
    if (!poly) return false;
    if (vx < bbox.minX || vx > bbox.maxX || vy < bbox.minY || vy > bbox.maxY) return false;
    let inside = false;
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
      const a = poly[i];
      const b = poly[j];
      // 射线法判内部（偶奇规则：∞ 交叉点两瓣都算内部）
      if ((a.y > vy) !== (b.y > vy) && vx < ((b.x - a.x) * (vy - a.y)) / (b.y - a.y) + a.x) {
        inside = !inside;
      }
      // 距曲线段 ≤13px 也算净空（符号边外扩，用户钦定）
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const len2 = dx * dx + dy * dy;
      let t = len2 ? ((vx - a.x) * dx + (vy - a.y) * dy) / len2 : 0;
      t = Math.max(0, Math.min(1, t));
      const px = a.x + t * dx - vx;
      const py = a.y + t * dy - vy;
      if (px * px + py * py <= 169) return true;
    }
    return inside;
  };

  // ∞ 只画在「没在用」的舞台（用户钦定）：选中账号运行中（data-state=running）
  // 时停笔，已亮的灯自然消散；无选中（无账号）或就绪/冷却态照常画
  const stageBusy = () => {
    const sel = document.querySelector('.plove-rail-item.is-selected');
    return sel?.dataset.state === 'running';
  };

  const staticMode = new URLSearchParams(location.search).get('diagnostic') === 'static'
    || matchMedia('(prefers-reduced-motion: reduce)').matches;

  if (staticMode) {
    // 静态：整条 ∞ 常亮（沿全路径周期性续灯；点亮/消散仍走布景系统）
    const full = () => {
      if (stageBusy()) return;
      let prev = point(0);
      for (let k = 1; k <= 220; k++) {
        const p = point((k / 220) * TAU);
        stroke(prev, p);
        prev = p;
      }
    };
    rebuild();
    full();
    setInterval(() => {
      rebuild();
      full();
    }, 400);
    return;
  }

  rebuild();
  window.addEventListener('resize', rebuild, { passive: true });
  narrow.addEventListener?.('change', rebuild);

  let t = 0;
  let prev = point(0);
  let last = performance.now();

  const frame = (now) => {
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    t = (t + SPEED * dt) % TAU;
    if (stageBusy()) {
      // 运行中：不画（余灯自然散尽），参数照走——恢复可用即无缝续画
      requestAnimationFrame(frame);
      return;
    }
    const head = point(t);
    stroke(prev, head);
    prev = head;
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
})();
