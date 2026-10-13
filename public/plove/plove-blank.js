// plove 空白工作台：开演遮罩收场 + 面板镂空几何同步 + 左列悬停弹簧。
// 身份角标行为在 identity-badge.js（全站共享）；几何事实源在 plove.css 变量。
// 纯观感版（用户钦定）：后端接线全部移除——没有轮询、没有灯状态机、没有
// 操作钮动作、没有登录窗。留下的只有特效：∞ 待机、悬停弹簧、聚焦光圈、
// 拖出弹出的动作钮形态（纯视觉，不接任何行为）。
console.info('[plove] 资产版本 20261014f（安全+冻结修复同步）');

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

  // 3. 左列悬停弹簧 + 独占聚焦光圈 + 触摸松手即提交。
  //    目标锚定（用户钦定）：落进谁的范围谁就恒定满长、光圈恒亮，范围内怎么
  //    抖都不动；真正越界超过滞回余量才换目标。非目标条常驻一丝突出作联动。
  //    光圈双角色：预览=悬停/指下的条（流动旋转，松手预告）；选中=点进去的
  //    条（静止常亮，不伸出）。触摸：划到哪松手就选哪条；划出列表松手=弃单。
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
    const BAND_SLOP = 8;                  // 松手落点超出列表带的容差（px）
    const MAXPULL = 34;                   // 拖拽最大拉出距离（露出左侧操作钮）
    const PULL_REF = 40;                  // 阻力参考行程（40px 拖满，曲线温和些）
    const PULL_GO = 16;                   // 松手触发动作的拉出阈值（px）= 钮完整可见点
    // 注：不做竖向放大——scaleY 与伸长叠加会把圆角拉成椭圆（本体形变感），
    // 只伸长不变形，圆角全程正圆
    const state = items.map(() => ({ v: 0, vel: 0, cy: 0, g: 0, glowing: false }));
    let pointerY = null;
    let running = false;
    let last = 0;
    let targetIndex = -1;      // 滞回锚定的当前目标
    let pressed = false;       // 指针按在列表上：状态灯白亮的反馈窗口（按下常亮/抬起瞬灭）
    let lampIndex = -1;        // 当前白灯条目
    let revealed = -1;         // 锁存敞开的操作钮（拖出定住；纯视觉，无动作）
    let suppressClick = false; // 触摸路径已自行处理选择，吞掉紧随的原生 click
    let selectedIndex = -1;    // 选中态：点进去的条目（光圈常亮不伸出，窗口归属它）
    let bandTop = 0;           // 纵向作用带（列表盒上下沿，随 measure 刷新）：
    let bandBottom = 0;        // 触摸隐式捕获会让出带的 move 仍打到列表，出带即离场
    let drag = null;           // 阻力拖拽：{ index, el, x0, y0, t0, active, pull }

    const measure = () => {
      const box = rail.getBoundingClientRect();
      bandTop = box.top;
      bandBottom = box.bottom;
    };
    measure();
    window.addEventListener('resize', measure, { passive: true });

    const select = (i) => {
      if (i === selectedIndex) return;
      items.forEach((el, k) => el.classList.toggle('is-selected', k === i));
      // 内容区归属切换：窗口挂账号标记。内容区具体渲染由后续版本定义
      const win = document.getElementById('plove-window');
      if (win) {
        win.dataset.account = String(i + 1);
        win.setAttribute('aria-label', `工作舞台 · 系统 ${i + 1}`);
      }
      selectedIndex = i;
      console.info(`[plove] 选中系统 ${i + 1}`);
    };

    // 状态灯=按压反馈（用户钦定）：按住常亮、抬手瞬灭，单击就是一记麻利的闪。
    // 灯的本职是状态位（running绿/cooldown红/ready青/none灰），白只是按压瞬时态
    const setLamp = (i) => {
      if (lampIndex === i) return;
      if (lampIndex >= 0) items[lampIndex].classList.remove('lamp-flash');
      lampIndex = i;
      if (i >= 0) items[i].classList.add('lamp-flash');
    };
    const clearLamp = () => setLamp(-1);

    // 操作钮锁存（用户钦定：拖出来定住）：拉过阈值定住敞开，
    // 点别处/往回拖也收起。纯视觉——钮没有动作（后端接线已拆，等 UI 重设计）
    const openReveal = (i) => {
      if (revealed >= 0 && revealed !== i) closeReveal();
      revealed = i;
      items[i].classList.add('is-revealed');
      items[i].style.transform = `translateX(${MAXPULL}px)`;
      actions[i].classList.add('is-open');
      actions[i].style.opacity = '';
      actions[i].style.transform = '';
    };
    const closeReveal = () => {
      if (revealed < 0) return;
      items[revealed].classList.remove('is-revealed');
      items[revealed].style.transform = '';
      actions[revealed].classList.remove('is-open');
      revealed = -1;
    };

    // 操作钮（每个条目一枚，藏在条目底下、向右拖拽时从左缘滑出）——
    // 纯视觉件：无点击行为、无状态语义，等 UI 重设计重新定义
    const ACTION_ICONS = {
      login: '<svg data-icon="login" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M6.5 2H12a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M2 8h7M6.5 5.5 9 8l-2.5 2.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    };
    const actions = items.map((item) => {
      const btn = document.createElement('div');
      btn.className = 'plove-rail-action';
      btn.dataset.state = 'none';
      btn.setAttribute('aria-hidden', 'true');
      btn.innerHTML = ACTION_ICONS.login;
      rail.appendChild(btn);
      return btn;
    });
    // 动作钮贴条目几何：初次定位 + resize 时重算（条目高度随媒体查询变化）
    const placeActions = () => {
      items.forEach((item, i) => {
        actions[i].style.top = `${item.offsetTop}px`;
        actions[i].style.height = `${item.offsetHeight}px`;
      });
    };
    placeActions();
    window.addEventListener('resize', placeActions, { passive: true });

    // ---- 悬停弹簧主循环（临界阻尼+微过冲，见常数表） ----
    const tick = (now) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      let settled = true;
      for (let i = 0; i < items.length; i++) {
        const s = state[i];
        const target = i === targetIndex ? 1 : i === selectedIndex ? 0 : LINGER;
        // 目标带滞回：目标条的弹簧终点是"满长"，其余是"一丝突出"
        const stiffness = target > s.v ? STIFF_IN : STIFF_OUT;
        const damping = target > s.v ? DAMP_IN : DAMP_OUT;
        const a = stiffness * (target - s.v) - damping * s.vel;
        s.vel += a * dt;
        s.v += s.vel * dt;
        if (Math.abs(target - s.v) > 0.001 || Math.abs(s.vel) > 0.01) settled = false;
        else { s.v = target; s.vel = 0; }
        // 光圈值朝目标时间常数收敛（浮现快、消散缓）
        const glowTarget = i === targetIndex || i === selectedIndex ? 1 : 0;
        const tc = glowTarget > s.g ? GLOW_ATTACK : GLOW_RELEASE;
        s.g += (glowTarget - s.g) * (1 - Math.exp(-dt / tc));
        if (Math.abs(glowTarget - s.g) > 0.002) settled = false;
        else s.g = glowTarget;

        const el = items[i];
        el.style.width = `${w0 + s.v * ext}px`;
        el.style.setProperty('--plove-glow', s.g.toFixed(3));
        el.style.zIndex = String(10 + i);
      }
      if (!settled || pointerY !== null) requestAnimationFrame(tick);
      else running = false;
    };
    const wake = () => {
      if (!running) {
        running = true;
        last = performance.now();
        requestAnimationFrame(tick);
      }
    };

    const itemAt = (y) => {
      for (let i = 0; i < items.length; i++) {
        const r = items[i].getBoundingClientRect();
        if (y >= r.top - 4 && y <= r.bottom + 4) return i;
      }
      return -1;
    };

    rail.addEventListener('pointerenter', (e) => {
      if (e.pointerType === 'touch') return;
      pointerY = e.clientY;
      targetIndex = itemAt(pointerY);
      wake();
    });
    rail.addEventListener('pointermove', (e) => {
      if (e.pointerType === 'touch') return; // 触摸走拖拽/松手路径
      pointerY = e.clientY;
      const hit = itemAt(pointerY);
      if (hit !== targetIndex) {
        // 滞回：目标条的弹簧值还高（>0.35）时要求越界余量才换，防手抖跳条
        const cur = state[targetIndex];
        if (targetIndex < 0 || hit < 0 || !cur || cur.v < 0.35 || hit !== -1) {
          targetIndex = hit;
          wake();
        }
      } else wake();
    });
    rail.addEventListener('pointerleave', (e) => {
      if (e.pointerType === 'touch') return;
      pointerY = null;
      targetIndex = -1;
      wake();
    });

    // 触摸：划到哪松手选哪条（划出列表松手=弃单）；拖拽=阻力跟手拉出动作钮
    rail.addEventListener('pointerdown', (e) => {
      const el = e.target instanceof Element ? e.target.closest('.plove-rail-item') : null;
      if (!el) return;
      const i = items.indexOf(el);
      if (i < 0) return;
      if (e.pointerType === 'touch') {
        suppressClick = true;
        setLamp(i); // 按压白灯反馈
        select(i);
        return;
      }
      // 鼠标拖拽：横向意图（位移 x 为主导）才进拖拽，竖直点击交给 click
      drag = { index: i, x0: e.clientX, y0: e.clientY, active: false, pull: 0 };
      setLamp(i);
    });
    window.addEventListener('pointermove', (e) => {
      if (!drag) return;
      const dx = e.clientX - drag.x0;
      const dy = e.clientY - drag.y0;
      if (!drag.active) {
        if (Math.abs(dx) > 6 && Math.abs(dx) > Math.abs(dy)) drag.active = true;
        else if (Math.abs(dy) > 12) { drag = null; clearLamp(); return; }
      }
      if (!drag.active) return;
      // 阻力曲线：前 40px 跟手 1:1，越往后越拽不动（温和的"有东西在那"）
      const pull = Math.max(0, Math.min(MAXPULL, MAXPULL * (1 - Math.exp(-Math.max(0, dx) / PULL_REF))));
      drag.pull = pull;
      const el = items[drag.index];
      el.classList.add('is-revealed');
      el.style.transform = `translateX(${pull}px)`;
      actions[drag.index].style.opacity = String(Math.min(1, pull / PULL_GO));
      wake();
    });
    window.addEventListener('pointerup', (e) => {
      clearLamp();
      if (!drag) return;
      const { index, active, pull } = drag;
      drag = null;
      if (!active) return; // 没进拖拽：单击，交给 click 选择
      const el = items[index];
      if (pull >= PULL_GO) {
        // 拉过阈值：锁存敞开——除非拖的是已敞开的那条且拉回去没过阈值：
        // 手动拖回=收回（用户钦定语义），不是再锁一次
        if (revealed === index && pull < PULL_GO * 2) {
          closeReveal();
        } else {
          openReveal(index);
        }
      } else {
        // 没拉过阈值：条目弹回，钮随之收——若这正是敞开的那条，就是"拖回去"，
        // is-open/opacity 一并清（否则钮悬在原处不消失，实测的 bug）
        if (revealed === index) closeReveal();
        el.classList.remove('is-revealed');
        el.style.transform = '';
        actions[index].style.opacity = '';
      }
    });
    window.addEventListener('pointercancel', () => {
      clearLamp();
      drag = null;
    });

    // 敞开时点别处：收起（纯视觉）
    document.addEventListener('pointerdown', (e) => {
      if (revealed < 0) return;
      const t = e.target;
      if (t instanceof Element
        && (t.closest('.plove-rail-item') === items[revealed]
          || t.closest('.plove-rail-action') === actions[revealed])) return;
      closeReveal();
    });

    // 单击选择（鼠标路径；触摸已在 pointerdown 里 select）
    rail.addEventListener('click', (e) => {
      if (suppressClick) { suppressClick = false; return; }
      const el = e.target instanceof Element ? e.target.closest('.plove-rail-item') : null;
      if (!el) return;
      select(items.indexOf(el));
    });
  }
})();
