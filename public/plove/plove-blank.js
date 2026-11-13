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

  // 3. 登录窗舞台：竖屏取景框（1368:3192）——居中、尺寸、窄屏铺满全在这里现算，
  //    写 transform 与宽高，平滑交给 CSS transition：窗口缩放时小窗滑向新中心
  //    （丝滑重新居中，不瞬跳）；跨过 620px 断点时同一组过渡丝滑铺满内容区。
  const stage = document.getElementById('plove-stage');
  const stageHost = document.getElementById('plove-window');
  const STAGE_RATIO = 1368 / 3192; // 宽 ÷ 高
  const STAGE_BASE_W = 390;        // 理想宽
  const STAGE_GAP = 24;            // 与内容区内缘的最小呼吸
  const STAGE_NARROW = window.matchMedia('(max-width: 620px)');
  let stageShown = false;
  // 取景框「本来的样子」：理想宽 390、比例 1368:3192，可用空间不够就等比缩
  const stageIdeal = () => {
    const iw = stageHost.clientWidth;  // border 内缘（padding box）
    const ih = stageHost.clientHeight;
    const maxW = Math.max(0, iw - STAGE_GAP * 2);
    const maxH = Math.max(0, ih - STAGE_GAP * 2);
    let w = Math.min(STAGE_BASE_W, maxW);
    let h = w / STAGE_RATIO;
    if (h > maxH) {
      h = maxH;
      w = h * STAGE_RATIO;
    }
    return { w, h };
  };
  const applyStageRect = (w, h) => {
    const iw = stageHost.clientWidth;
    const ih = stageHost.clientHeight;
    stage.style.width = `${w.toFixed(1)}px`;
    stage.style.height = `${h.toFixed(1)}px`;
    stage.style.transform =
      `translate3d(${((iw - w) / 2).toFixed(1)}px, ${((ih - h) / 2).toFixed(1)}px, 0)`;
  };
  const fitStage = () => {
    if (!stage || !stageHost) return;
    if (STAGE_NARROW.matches) {
      // 铺满整个内容区
      applyStageRect(stageHost.clientWidth, stageHost.clientHeight);
    } else {
      const { w, h } = stageIdeal();
      applyStageRect(w, h);
    }
  };
  fitStage();

  // 出现/收场：页面加载（测试期）与将来的登录按钮共用这一对函数。
  // showStage：先关过渡写入初始态，强制重排让初始态生效，恢复过渡后加
  // is-shown（淡入 + 框线描出）并写回目标尺寸——一次过渡完成。
  // 初始态分两种：宽屏 = 目标的 0.92 倍（微缩起步）；窄屏 = 取景框本来的
  // 小尺寸，然后丝滑铺满全屏（用户钦定：开始小一点点，然后全屏）。
  // 期间 resize 的话 fitStage 写新目标，过渡直接追。
  const showStage = () => {
    if (!stage || stageShown || !stageHost) return;
    stageShown = true;
    if (!stage.style.width) fitStage(); // 几何未就位先算一次
    stage.style.transition = 'none';
    const { w, h } = stageIdeal();
    if (STAGE_NARROW.matches) {
      applyStageRect(w, h);
    } else {
      applyStageRect(w * 0.92, h * 0.92);
    }
    void stage.offsetWidth; // 强制重排：初始态生效
    stage.style.transition = '';
    stage.classList.add('is-shown');
    fitStage(); // 长回目标（窄屏 = 铺满，宽屏 = 居中框）
  };
  const hideStage = () => {
    if (!stage || !stageShown) return;
    stageShown = false;
    stage.classList.remove('is-shown'); // 淡出 + 框线隐去（0.6s）
    stage.classList.remove('is-live');  // 画面层一并隐去
    closeScreenSocket();                // 断屏（后端收 screencast；浏览器照活）
    const { w, h } = stageIdeal();
    applyStageRect(w, h); // 缩回取景框本来的样子——下次 show 从这里长出
  };

  // ---- 接屏：CDP screencast 帧流进取景框（会话由账号面板拉起，见 rail 段） ----
  const stageScreen = document.getElementById('plove-stage-screen');
  const winName = document.getElementById('plove-window-name');
  let screenSocket = null;
  let screenAccount = null; // 正在接屏的账号 id

  const closeScreenSocket = () => {
    if (!screenSocket) return;
    const ws = screenSocket;
    screenSocket = null;
    screenAccount = null;
    ws.onclose = null; // 主动关不走 onclose 的现场清理
    ws.close();
  };

  const connectScreen = (accountId) => {
    closeScreenSocket();
    screenAccount = accountId;
    // 切账号先清旧画面：磨砂闪回待机，新账号首帧到达再浮起——
    // 不清的话新帧到来前一直显示上一个账号的残帧
    stage.classList.remove('is-live');
    if (stageScreen) stageScreen.removeAttribute('src');
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const ws = new WebSocket(`${proto}://${location.host}/api/hosting/accounts/${accountId}/screen`);
    screenSocket = ws;
    ws.onmessage = (event) => {
      let message;
      try { message = JSON.parse(event.data); } catch { return; }
      if (message.type === 'frame' && stageScreen) {
        // 首帧即揭幕：is-live 让画面浮起、磨砂让位（CSS 过渡）
        stageScreen.hidden = false;
        stageScreen.src = `data:image/jpeg;base64,${message.data}`;
        stage.classList.add('is-live');
      } else if (message.type === 'error') {
        console.warn('[plove] 接屏失败:', message.message);
        showError(message.message);
        hideStage();
      }
    };
    ws.onclose = () => {
      if (screenSocket === ws) {
        screenSocket = null;
        screenAccount = null;
        stage?.classList.remove('is-live');
      }
    };
  };

  // 错误昭示：借名称牌一用（纯展示位，亮 2.4s 恢复）。真正的报错 UI 等 UI 重设计
  const showError = (message) => {
    if (!winName) return;
    winName.textContent = message;
    winName.style.color = 'var(--plove-lamp-red)';
    clearTimeout(showError.timer);
    showError.timer = setTimeout(() => {
      winName.textContent = '';
      winName.style.color = '';
    }, 2400);
  };

  // 只走登录钮触发（rail 的操作钮，见下）：小窗默认隐着。
  // diagnostic=static 直接就位（截图/诊断用）
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') {
    stage.classList.add('is-shown'); // 静态诊断：不动效，直接就位
    stageShown = true;
  }
  window.addEventListener('resize', fitStage, { passive: true });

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
    let drag = null;           // 阻力拖拽：{ index, el, x0, y0, t0, active, pull, fromRevealed }

    const measure = () => {
      items.forEach((el, i) => {
        const r = el.getBoundingClientRect();
        state[i].cy = r.top + r.height / 2;
      });
      const rr = rail.getBoundingClientRect(); // 纵向作用带 = 列表盒（含内衬）
      bandTop = rr.top;
      bandBottom = rr.bottom;
    };
    measure();
    window.addEventListener('resize', measure, { passive: true });

    const nearestIndex = (y) => {
      let best = -1;
      let dist = Infinity;
      state.forEach((s, i) => {
        const d = Math.abs(y - s.cy);
        if (d < dist) { dist = d; best = i; }
      });
      return best;
    };

    const select = (i) => {
      items.forEach((el, k) => el.classList.toggle('is-selected', k === i));
      // 内容区归属切换：窗口挂账号标记。内容区具体渲染由后续版本定义
      const win = document.getElementById('plove-window');
      if (win) {
        win.dataset.account = String(i + 1);
        win.setAttribute('aria-label', `工作舞台 · 系统 ${i + 1}`);
      }
      selectedIndex = i;
      ensureScreen(i); // 点条目 = 切到该账号的屏幕（没跑自动拉起）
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

    // 松手确认（用户钦定）：选中的条目白闪两下再回状态色。
    // 与按压常亮分开——按压亮是「指下是谁」，闪两下是「选中的是谁」。
    const confirmLamp = (i) => {
      const el = items[i];
      if (!el) return;
      el.classList.remove('lamp-confirm');
      void el.offsetWidth; // 强制重排：同一条目连点也要重新起闪
      el.classList.add('lamp-confirm');
      el.addEventListener('animationend', () => el.classList.remove('lamp-confirm'), { once: true });
    };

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
    // 形态随账号状态：无账号/未在跑=登录箭头，在跑=断开 X
    const ACTION_ICONS = {
      login: '<svg data-icon="login" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M6.5 2H12a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M2 8h7M6.5 5.5 9 8l-2.5 2.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
      close: '<svg data-icon="close" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>',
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
        // 光圈双角色（用户钦定）：预览=悬停目标（流动旋转，松手预告）；
        // 选中=点进去的条目（静止常亮，不伸出）。选中条宽度目标与其他条一致，
        // 常亮光圈即其唯一标识
        const isPreview = i === targetIndex && pointerY != null;
        const goal = isPreview || i === selectedIndex ? 1 : 0;
        const tau = goal > s.g ? GLOW_ATTACK : GLOW_RELEASE;
        s.g += (goal - s.g) * (1 - Math.exp(-dt / tau));
        if (s.g < 0.002 && goal === 0) s.g = 0;
        el.style.setProperty('--plove-glow', s.g.toFixed(3));
        const wantSpin = isPreview && s.g > 0.01; // 旋转只属于预览；选中的光是静的
        if (wantSpin !== s.glowing) {
          s.glowing = wantSpin;
          el.classList.toggle('is-glowing', wantSpin);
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

    rail.addEventListener('pointermove', (e) => {
      measure();
      if (drag?.active) {
        // 拖拽中纵向大幅偏移 = 用户其实在玩上下滑动：取消本次拖拽并弹回。
        // 否则上下滑动会一路把动作钮拽出来，而且拽的仍是按下时那条。
        if (Math.abs(e.clientY - drag.y0) > 24) {
          const d = drag;
          drag = null;
          d.el.classList.remove('is-dragging');
          d.el.style.transform = '';
          actions[d.index].style.opacity = '0';
          actions[d.index].style.transform = 'scale(0.7)';
        } else {
          // 已激活的横向拖拽：只认水平位移（真实手的纵向抖动不影响）
          const dx = e.clientX - drag.x0;
          if (drag.fromRevealed) {
            // 已锁存态：直接跟手回位，往左拉过关门槛就收起
            const offset = Math.max(0, Math.min(MAXPULL, MAXPULL + dx));
            drag.pull = offset;
            drag.el.style.transform = `translateX(${offset.toFixed(2)}px)`;
          } else {
            // 阻力跟手（性别栏公式同构）：距离幂次衰减 × 时间坡道，封顶 MAXPULL
            const travel = Math.max(0, dx);
            const duration = Math.min(1, (performance.now() - drag.t0) / 140);
            const resisted = Math.min(MAXPULL, MAXPULL * Math.pow(Math.min(1, travel / PULL_REF), 1.2)
              * (0.15 + 0.85 * Math.pow(duration, 1.25)));
            drag.pull = resisted;
            drag.el.style.transform = `translateX(${resisted.toFixed(2)}px)`;
            actions[drag.index].style.opacity = Math.min(1, resisted / 16).toFixed(3);
            actions[drag.index].style.transform = `scale(${(0.7 + 0.3 * Math.min(1, resisted / PULL_GO)).toFixed(3)})`;
          }
          return; // 拖拽期间悬停弹簧目标不动
        }
      }
      if (drag && !drag.rejected) {
        // 方向锁（用户钦定）：只有起手就是横向、且几乎没有纵向位移时才进拖拽。
        // 一旦先出现纵向意图，整个手势永久放弃拖出——上下抖动/全屏滑动只留光效，
        // 不会把动作钮拽出来，也不会拽到按下时那条而不是手指当前所在的条。
        const dx = e.clientX - drag.x0;
        const dy = e.clientY - drag.y0;
        const adx = Math.abs(dx);
        const ady = Math.abs(dy);
        if (ady > 12 && ady >= adx) {
          drag.rejected = true;
        } else if (adx >= 12 && ady <= 8) {
          drag.active = true;
          drag.t0 = performance.now();
          drag.x0 = e.clientX; // 起点重定到激活处：阻力从手当下所在处起算
          drag.y0 = e.clientY;
          drag.el.classList.add('is-dragging');
        }
      }
      if (pressed && !drag?.active) {
        // 按压中：白灯跟着指下的条目走，出带即灭
        const inBand = e.clientY >= bandTop && e.clientY <= bandBottom;
        setLamp(inBand ? nearestIndex(e.clientY) : -1);
      }
      // 触摸隐式捕获：指头滑出列表后 move 仍派发给列表——纵向出带即视为离场
      //（预览熄灭，松手也将弃单），根治「滑到下面松手选上最后一个」
      pointerY = e.clientY >= bandTop && e.clientY <= bandBottom ? e.clientY : null;
      kick();
    });
    rail.addEventListener('pointerleave', () => {
      if (pressed && !drag?.active) clearLamp(); // 指头离列表：灯灭（松手时同样灭）
      pointerY = null;
      kick();
    });
    rail.addEventListener('pointercancel', () => {
      const d = drag;
      drag = null;
      pressed = false;
      clearLamp();
      if (d?.active) {
        d.el.classList.remove('is-dragging');
        d.el.style.transform = '';
        actions[d.index].style.opacity = '0';
        actions[d.index].style.transform = 'scale(0.7)';
      }
      pointerY = null;
      kick();
    });

    // 按下：灯即刻常亮（按压反馈窗口开始），并备好拖拽手势
    rail.addEventListener('pointerdown', (e) => {
      if (e.pointerType === 'mouse' && e.button !== 0) return;
      pressed = true;
      measure();
      setLamp(nearestIndex(e.clientY));
      const el = e.target.closest('.plove-rail-item');
      drag = el ? {
        index: items.indexOf(el), el,
        x0: e.clientX, y0: e.clientY, t0: performance.now(),
        active: false, pull: 0, rejected: false,
        fromRevealed: items.indexOf(el) === revealed,
      } : null;
      // 点别处收钮——但点在锁存钮本体上不收（那一下是要去触发动作的）
      const onRevealedButton = revealed >= 0 && e.target instanceof Element
        && e.target.closest('.plove-rail-action') === actions[revealed];
      if (revealed >= 0 && !onRevealedButton && drag?.index !== revealed) closeReveal();
      if (drag) {
        // 按下即捕获指针：真实拖拽拉出列表边界后 move 仍归列表
        //（否则被舞台截走，拉出量凑不够锁存阈值——真实输入特有，合成测试测不出）
        try { drag.el.setPointerCapture(e.pointerId); } catch { /* 合成事件 */ }
      }
      if (e.pointerType === 'touch') {
        pointerY = e.clientY;
        kick();
      }
    });
    // 松手即提交（用户钦定）：划到哪、松手就选同水平那条；静止点按是它的特例。
    // 落点只认纵向作用带（±BAND_SLOP 容差）——滑出带外松手 = 弃单。
    // 鼠标与触摸同一条路径：按下时 setPointerCapture 会把 up 的 target 钉在
    // 按下那条上，若走原生 click 会选中「按下处」而不是「松手处」——所以
    // 一律按松手点的纵向最近条来选，click 只作兜底（被 suppressClick 吞掉）。
    // 横向拖拽在此分流：拉过阈值「锁存敞开」（点钮触发，不是松手触发），否则弹回。
    rail.addEventListener('pointerup', (e) => {
      const fromList = pressed; // 按下发生在列表上，这一记 up 才作数
      pressed = false;
      clearLamp();
      const d = drag;
      drag = null;
      if (d?.active) {
        suppressClick = true;
        setTimeout(() => { suppressClick = false; }, 400);
        d.el.classList.remove('is-dragging'); // 松手 → CSS 过渡
        if (d.fromRevealed) {
          if (d.pull < 14) closeReveal(); // 往回拉过门槛：收起
          else openReveal(d.index);       // 仍拉住：重新锁存
          return;
        }
        if (d.pull >= PULL_GO && performance.now() - d.t0 >= 60) {
          openReveal(d.index); // 拉出定住（用户钦定：点钮触发，不是松手触发）
        } else {
          d.el.style.transform = '';
          actions[d.index].style.opacity = '0';
          actions[d.index].style.transform = 'scale(0.7)';
        }
        return;
      }
      if (!fromList) return;
      if (e.target instanceof Element && e.target.closest('.plove-rail-action')) return;
      if (e.clientY < bandTop - BAND_SLOP || e.clientY > bandBottom + BAND_SLOP) return;
      const i = nearestIndex(e.clientY);
      if (i < 0) return;
      select(i);
      confirmLamp(i); // 选中的灯闪两下
      suppressClick = true; // 选择权在本逻辑，原生 click（若产生）一律吞掉
      setTimeout(() => { suppressClick = false; }, 400); // 无 click 跟随时自动复位
    });
    // 抬在列表外也必须灭灯（鼠标拖出列表松手不经过 rail 的 pointerup）
    window.addEventListener('pointerup', () => {
      if (pressed) {
        pressed = false;
        clearLamp();
      }
    });
    window.addEventListener('pointercancel', () => {
      if (pressed) {
        pressed = false;
        clearLamp();
      }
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

    // ---- 账号面板：rail 接台账，操作钮=开屏/断屏（触达 stage 段的接屏函数） ----
    // 台账快照：索引 = rail 条目索引（六条固定，多出的账号忽略——远期改动态）
    const accounts = [];

    const actionFor = (account) => (account && account.state === 'running' ? 'close' : 'login');

    const renderAccounts = (list) => {
      items.forEach((el, i) => {
        const account = list[i] || null;
        accounts[i] = account;
        const name = el.querySelector('.plove-rail-name');
        el.dataset.state = account
          ? ({ empty: 'none', seeded: 'ready', linked: 'ready', running: 'running', cooling: 'cooldown' }[account.state] || 'none')
          : 'none';
        if (name) name.textContent = account
          ? (account.meta.displayName || account.meta.email || `账号 #${account.id}`)
          : '';
        if (account) el.dataset.accountId = String(account.id);
        else delete el.dataset.accountId;
        const icon = actionFor(account);
        actions[i].dataset.state = icon;
        actions[i].innerHTML = ACTION_ICONS[icon];
        actions[i].setAttribute('aria-label',
          icon === 'close' ? `断开账号 ${account.id} 的屏幕` : '登录并接入屏幕');
      });
    };

    const loadAccounts = async () => {
      try {
        const res = await fetch('/api/hosting/accounts');
        if (!res.ok) return; // 401/403/离线：保持空演示态（不是管理员就看不到台账）
        const data = await res.json();
        renderAccounts(data.accounts || []);
      } catch { /* 网络/服务异常：保持空态 */ }
    };

    // 点条目 = 切到该账号的屏幕：没跑自动拉起（多实例并存——切走只断流，
    // 别的账号浏览器照跑，回来直接切画面）。已显示中再点 = 忽略。
    const setAccountRunning = (i) => {
      items[i].dataset.state = 'running';
      if (accounts[i]) accounts[i].state = 'running';
      actions[i].dataset.state = 'close';
      actions[i].innerHTML = ACTION_ICONS.close;
    };

    const ensureScreen = async (i) => {
      const el = items[i];
      try {
        if (!el.dataset.accountId) {
          const created = await fetch('/api/hosting/accounts', { method: 'POST' });
          if (!created.ok) { showError('建号失败'); confirmLamp(i); return; }
          const data = await created.json();
          accounts[i] = data.account;
          el.dataset.accountId = String(data.account.id);
          const name = el.querySelector('.plove-rail-name');
          if (name && !name.textContent) name.textContent = `账号 #${data.account.id}`;
        }
        const accountId = Number(el.dataset.accountId);
        if (screenAccount === accountId && screenSocket) return; // 已在显示
        if (accounts[i]?.state !== 'running') {
          const res = await fetch(`/api/hosting/accounts/${accountId}/session`, { method: 'POST' });
          if (!res.ok) {
            const data = await res.json().catch(() => null);
            showError(data?.error?.message || '浏览器拉起失败');
            confirmLamp(i);
            return;
          }
        }
        setAccountRunning(i); // 本地即时亮绿（不等台账回刷）
        showStage();
        connectScreen(accountId);
        loadAccounts(); // 静默回刷全体灯色（后台兜底）
      } catch {
        showError('网络异常');
        confirmLamp(i);
      }
    };

    // X 钮 = 真关浏览器（用户钦定：关了就是关了）：进程死、灯灭、显示中则收窗
    const stopSession = async (i) => {
      const accountId = items[i].dataset.accountId;
      if (!accountId) return;
      try {
        const res = await fetch(`/api/hosting/accounts/${accountId}/session`, { method: 'DELETE' });
        if (!res.ok) { showError('关闭失败'); confirmLamp(i); return; }
        if (screenAccount === Number(accountId)) hideStage(); // 显示中：收窗断流
        // 本地即时诚实化：running → ready（有 profile 没在跑；台账回刷再细调）
        items[i].dataset.state = 'ready';
        if (accounts[i]) accounts[i].state = 'linked';
        actions[i].dataset.state = 'login';
        actions[i].innerHTML = ACTION_ICONS.login;
        loadAccounts();
      } catch {
        showError('网络异常');
        confirmLamp(i);
      }
    };

    actions.forEach((btn, i) => btn.addEventListener('click', () => {
      if (accounts[i]?.state === 'running' || btn.dataset.state === 'close') stopSession(i);
      else ensureScreen(i);
    }));

    loadAccounts();
  }
})();
