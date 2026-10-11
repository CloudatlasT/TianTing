// plove 空白工作台：开演遮罩收场 + 面板镂空几何同步 + 左列悬停弹簧。
// 身份角标行为在 identity-badge.js（全站共享）；几何事实源在 plove.css 变量。
console.info('[plove] 资产版本 20261011k');

(() => {
  'use strict';

  // 1. 开演遮罩消散：与全站节奏对齐，load 完成且驻留 900ms 后平滑消散；
  //    diagnostic=static 时不演也不散（与 loading-overlay 的跳过条件对齐）
  if (new URLSearchParams(location.search).get('diagnostic') !== 'static') {
    const boot = () => {
      const overlay = window.LoadingOverlay?.play(); // 幂等：返回存活中的遮罩
      if (!overlay) return;
      const release = () => setTimeout(() => overlay.dissolve(), 900);
      if (document.readyState === 'complete') release();
      else window.addEventListener('load', release, { once: true });
    };
    boot();
  }

  // 2. 镂空几何同步：读 plove.css 的 --plove-rail/--plove-frame/--plove-radius，
  //    翻译成 mask 的像素矩形。脚本 defer，首帧前即位；此后只在 resize 时重算
  const maskEl = document.getElementById('plove-mask');
  const cutout = document.getElementById('plove-cutout-rect');

  const cssPx = (name) =>
    parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 0;

  const syncCutout = () => {
    if (!maskEl || !cutout) return;
    const rail = cssPx('--plove-rail');
    const frame = cssPx('--plove-frame');
    const radius = cssPx('--plove-radius');
    cutout.setAttribute('x', rail);
    cutout.setAttribute('y', frame);
    cutout.setAttribute('width', Math.max(0, window.innerWidth - rail - frame));
    cutout.setAttribute('height', Math.max(0, window.innerHeight - frame * 2));
    cutout.setAttribute('rx', radius);
    cutout.setAttribute('ry', radius);
    maskEl.setAttribute('width', window.innerWidth);
    maskEl.setAttribute('height', window.innerHeight);
  };

  syncCutout();
  window.addEventListener('resize', syncCutout, { passive: true });

  // 3. 左列悬停弹簧 + 独占聚焦光圈 + 触摸点按。
  //    目标锚定（用户钦定）：落进谁的范围谁就恒定满长、光圈恒亮，范围内怎么
  //    抖都不动；真正越界超过滞回余量才换目标。非目标条常驻一丝突出作联动。
  //    光圈=「松手会被选中的那一条」的预告，与伸长量解绑（独占，永不并存）。
  //    触摸点按：按下锚定条目，之后手抖不改目标；滑动（>10px）= 取消。
  const rail = document.querySelector('.plove-rail');
  const items = rail ? [...rail.querySelectorAll('.plove-rail-item')] : [];
  if (rail && items.length) {
    const frame = cssPx('--plove-frame');
    const w0 = items[0].offsetWidth; // 未动时的基宽（条几何事实源在 css）
    const dotHalf = (items[0].querySelector('.plove-rail-dot')?.offsetWidth || 6) / 2;
    const inset = parseFloat(getComputedStyle(items[0]).paddingRight) || 8;
    const ext = 2 * (inset + dotHalf) + frame; // 满长时圆点恰在条右缘与窗左缘正中

    const LINGER = 0.04;                  // 非目标条常驻突出（联动感的一丝）
    const HYSTERESIS = 8;                 // 换目标需越界余量（px）——手抖不换
    const STIFF_IN = 340, DAMP_IN = 24;   // 拉长：ζ≈0.65，跟手带一点活泼回弹
    const STIFF_OUT = 80, DAMP_OUT = 17;  // 回落：ζ≈0.95，缓而不荡
    const GLOW_ATTACK = 0.05;             // 光圈浮现时间常数（秒）——跟手即现
    const GLOW_RELEASE = 0.28;            // 光圈消散时间常数（秒）——缓散
    const TAP_SLOP = 10;                  // 按下后移动超此距离 = 滑动，不是点按
    const TAP_MAX_MS = 600;               // 超此时长的按住不算点按
    const PULSE_MS = 220;                 // 选择确认脉冲时长
    // 注：不做竖向放大——scaleY 与伸长叠加会把圆角拉成椭圆（本体形变感），
    // 只伸长不变形，圆角全程正圆
    const state = items.map(() => ({ v: 0, vel: 0, cy: 0, g: 0, glowing: false }));
    let pointerY = null;
    let running = false;
    let last = 0;
    let targetIndex = -1;      // 滞回锚定的当前目标
    let pulseSeq = 0;          // 脉冲令牌：新交互作废旧脉冲定时器
    let pulseHold = false;     // 脉冲进行中（触屏隐式 pointerleave 不得打断）
    let tap = null;            // 触摸点按锚：{y0, t0, index, moved}
    let suppressClick = false; // 触摸路径已自行处理选择，吞掉紧随的原生 click

    const measure = () => items.forEach((el, i) => {
      const r = el.getBoundingClientRect();
      state[i].cy = r.top + r.height / 2;
    });

    const nearestIndex = (y) => {
      let best = -1;
      let dist = Infinity;
      state.forEach((s, i) => {
        const d = Math.abs(y - s.cy);
        if (d < dist) { dist = d; best = i; }
      });
      return best;
    };

    const tick = (now) => {
      const dt = Math.min(0.032, (now - last) / 1000 || 1 / 60);
      last = now;
      let active = pointerY != null;
      // 目标锚定（滞回）：落进谁的范围就是谁；换主必须真正越界 HYSTERESIS，
      // 边界上的 ±几px 抖动纹丝不动——伸缩颤抖的根因就此拔掉
      if (pointerY != null) {
        const cand = nearestIndex(pointerY);
        if (targetIndex < 0) {
          targetIndex = cand;
        } else if (cand !== targetIndex
          && Math.abs(pointerY - state[cand].cy)
            < Math.abs(pointerY - state[targetIndex].cy) - HYSTERESIS) {
          targetIndex = cand;
        }
      } else {
        targetIndex = -1;
      }
      items.forEach((el, i) => {
        const s = state[i];
        // 幅度二值化：目标恒满长，非目标常驻一丝突出——与指针微观位置无关
        const targetV = pointerY != null ? (i === targetIndex ? 1 : LINGER) : 0;
        const grow = targetV > s.v;
        const accel = (targetV - s.v) * (grow ? STIFF_IN : STIFF_OUT)
          - s.vel * (grow ? DAMP_IN : DAMP_OUT);
        s.vel += accel * dt;
        s.v += s.vel * dt;
        if (Math.abs(targetV - s.v) < 0.001 && Math.abs(s.vel) < 0.001) {
          s.v = targetV;
          s.vel = 0;
        } else {
          active = true;
        }
        el.style.width = (w0 + ext * s.v).toFixed(2) + 'px';
        // 独占光圈与伸长解绑：目标是唯一可升者、恒亮；离场缓散
        const goal = i === targetIndex && pointerY != null ? 1 : 0;
        const tau = goal > s.g ? GLOW_ATTACK : GLOW_RELEASE;
        s.g += (goal - s.g) * (1 - Math.exp(-dt / tau));
        if (s.g < 0.002 && goal === 0) s.g = 0;
        el.style.setProperty('--plove-glow', s.g.toFixed(3));
        const wantGlow = s.g > 0.01;
        if (wantGlow !== s.glowing) {
          s.glowing = wantGlow;
          el.classList.toggle('is-glowing', wantGlow);
        }
      });
      if (active) requestAnimationFrame(tick);
      else running = false;
    };

    const kick = () => {
      if (!running) {
        running = true;
        last = 0;
        requestAnimationFrame(tick);
      }
    };

    const select = (i) => {
      console.info(`[plove] 选中系统 ${i + 1}`); // TODO: 接真实账号动作（colab-pilot API）
    };

    // 选择确认脉冲：目标条满长+光圈恒亮 PULSE_MS 后缓落缓散。
    // pulseHold 护住：触屏抬手后的隐式 pointerleave 不许掐断动画
    //（这正是此前「手机点击没动画」的根因）；令牌制让新交互作废旧定时器
    const pulseSelect = (i) => {
      const token = ++pulseSeq;
      pulseHold = true;
      pointerY = state[i].cy;
      kick();
      setTimeout(() => {
        if (pulseSeq !== token) return; // 已被新交互接管
        pulseHold = false;
        pointerY = null;
        kick();
      }, PULSE_MS);
    };

    rail.addEventListener('pointermove', (e) => {
      measure();
      if (tap && e.pointerType === 'touch' && Math.abs(e.clientY - tap.y0) > TAP_SLOP) {
        tap.moved = true;
      }
      pointerY = e.clientY;
      kick();
    });
    rail.addEventListener('pointerleave', () => {
      if (pulseHold) return;
      pointerY = null;
      kick();
    });
    rail.addEventListener('pointercancel', () => {
      tap = null;
      if (pulseHold) return;
      pointerY = null;
      kick();
    });

    // 触摸点按：按下即锚定（落下那刻的 cy）——之后手抖不改目标；
    // 按住即有反馈（目标条伸长+光圈亮起），不用等松手
    rail.addEventListener('pointerdown', (e) => {
      if (e.pointerType !== 'touch') return;
      pulseSeq++; // 新交互接管，作废在飞的脉冲定时器
      pulseHold = false;
      measure();
      tap = { y0: e.clientY, t0: performance.now(), index: nearestIndex(e.clientY), moved: false };
      pointerY = e.clientY;
      kick();
    });
    rail.addEventListener('pointerup', (e) => {
      if (e.pointerType !== 'touch') return;
      const t = tap;
      tap = null;
      suppressClick = true; // 选择权在本逻辑，原生 click（若产生）一律吞掉
      if (t && !t.moved && performance.now() - t.t0 < TAP_MAX_MS) {
        select(t.index);
        pulseSelect(t.index); // 松手确认：亮一拍再缓落，点按必有动画
      }
    });

    // 鼠标沿用原生 click；触摸的 click 已被 suppressClick 吞掉
    rail.addEventListener('click', (e) => {
      if (suppressClick) {
        suppressClick = false;
        return;
      }
      const el = e.target.closest('.plove-rail-item');
      if (!el) return;
      select(items.indexOf(el));
    });
  }
})();
