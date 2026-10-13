// plove 空白工作台：开演遮罩收场 + 面板镂空几何同步 + 左列悬停弹簧。
// 身份角标行为在 identity-badge.js（全站共享）；几何事实源在 plove.css 变量。
console.info('[plove] 资产版本 20261014c（运行时台账+杀机）');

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
    let revealed = -1;         // 锁存敞开的操作钮（拖出定住，点钮触发；-1 无）
    let suppressClick = false; // 触摸路径已自行处理选择，吞掉紧随的原生 click
    let selectedIndex = -1;    // 选中态：点进去的条目（光圈常亮不伸出，窗口归属它）
    let bandTop = 0;           // 纵向作用带（列表盒上下沿，随 measure 刷新）：
    let bandBottom = 0;        // 触摸隐式捕获会让出带的 move 仍打到列表，出带即离场
    let drag = null;           // 阻力拖拽：{ index, el, x0, y0, t0, active, pull }

    // 操作钮（每个条目一枚，藏在条目底下、向右拖拽时从左缘滑出）：
    // 无账号（data-state=none）= 登录；有账号 = 删除整套。形态随 data-state 同步
    const ACTION_ICONS = {
      login: '<svg data-icon="login" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M6.5 2H12a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M2 8h7M6.5 5.5 9 8l-2.5 2.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
      delete: '<svg data-icon="delete" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M3 4h10M6.5 4V2.5h3V4M4.5 4l.7 9a1 1 0 0 0 1 1h3.6a1 1 0 0 0 1-1l.7-9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>',
      browser: '<svg data-icon="browser" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><rect x="1.5" y="2.5" width="13" height="10.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M1.5 5.5h13M4 4.2h.01M6 4.2h.01" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>',
      // 登录窗：显示器里嵌一个人形——"人在场"的通道（真登录/将来开机器）
      screen: '<svg data-icon="screen" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><rect x="1.5" y="2.5" width="13" height="9.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M6 14h4M8 12v2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="8" cy="6.2" r="1.6" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M5.2 10.2c.6-1.4 4.9-1.4 5.6 0" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>',
    };
    const actions = items.map((item) => {
      const btn = document.createElement('div');
      btn.className = 'plove-rail-action';
      btn.dataset.state = item.dataset.state || 'none';
      btn.setAttribute('aria-hidden', 'true');
      btn.style.top = `${item.offsetTop}px`;
      btn.style.height = `${item.offsetHeight}px`;
      btn.innerHTML = ACTION_ICONS.login + ACTION_ICONS.screen + ACTION_ICONS.browser + ACTION_ICONS.delete;
      rail.appendChild(btn);
      new MutationObserver(() => {
        const acc = rosterData[items.indexOf(item)];
        // profile 账号（真登录）动作钮进 profile 形态：浏览器开关 + 删除
        btn.dataset.state = (acc && acc.profile_login) ? 'profile' : (item.dataset.state || 'none');
      }).observe(item, { attributes: true, attributeFilter: ['data-state'] });
      return btn;
    });

    const measure = () => {
      items.forEach((el, i) => {
        const r = el.getBoundingClientRect();
        state[i].cy = r.top + r.height / 2;
      });
      const rr = rail.getBoundingClientRect(); // 纵向作用带 = 列表盒（含内衬）
      bandTop = rr.top;
      bandBottom = rr.bottom;
    };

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

    const select = (i) => {
      selectedIndex = i;
      if (pasteArmed >= 0) {
        pasteArmed = -1; // 换选：粘贴等待随之取消
        console.info('[plove] 取消等待粘贴');
      }
      items.forEach((el, k) => el.classList.toggle('is-selected', k === i));
      // 内容区归属切换：窗口挂账号标记。内容区具体渲染由后续版本定义
      const win = document.getElementById('plove-window');
      if (win) {
        win.dataset.account = String(i + 1);
        win.setAttribute('aria-label', `工作舞台 · 系统 ${i + 1}`);
      }
      refreshLabel();
      renderStrip();
      console.info(`[plove] 选中系统 ${i + 1}`); // TODO: 接真实账号动作（colab-pilot API）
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

    // 操作钮锁存（用户钦定：拖出来定住，点钮触发）：拉过阈值定住敞开，
    // 点钮执行动作并收起，点别处/往回拖也收起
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
    // 删除=整套删除（端点语义：先优雅关浏览器，再连根拔目录）。毁灭性操作，
    // confirm 一道再办；办理中琥珀常亮，成了槽位归灰，败了红×2
    const fireAction = async (i) => {
      const el = items[i];
      const name = el.dataset.name;
      if (!name) return; // 无账号条目走的是登录钮，进不来删除
      if (!confirm(`整套删除「${name}」？浏览器资料与 cookie 罐一并移除，不可恢复。`)) return;
      el.classList.add('lamp-busy');
      try {
        const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}`, { method: 'DELETE' });
        const out = await res.json().catch(() => ({}));
        el.classList.remove('lamp-busy');
        if (res.ok && out.ok) {
          delete el.dataset.name;
          el.dataset.state = 'none';
          el.querySelector('.plove-rail-name').textContent = '';
          el.setAttribute('aria-label', `系统${CN[i]}`);
          if (selectedIndex === i) refreshLabel();
          console.info(`[plove] ${name} 已整套删除（浏览器资料+罐+台账）`);
        } else {
          blinkLamp(i, 'red');
          console.info(`[plove] 删除失败：${out.error?.message ?? `HTTP ${res.status}`}`);
        }
      } catch (err) {
        el.classList.remove('lamp-busy');
        blinkLamp(i, 'red');
        console.info('[plove] hosting API 没通——删除没成', String(err).slice(0, 60));
      }
    };

    // ---- cookie 搬家（用户钦定）：点登录钮，然后——
    // 电脑：等你在页面任意处按 Ctrl+V（paste 事件，内容直接到手，零权限弹窗）；
    // 手机：点钮当下读一次剪贴板（权限在这次点击手势里申请，读一次就完）。
    // 结果三色：格式不对=红×2；不活/过期=白×2；成功=绿×2（状态转就绪）。
    // 同邮箱合并只在后端默默做（不重复建档），灯永远绿在当前条目
    // 同源接线：控制器已并入天庭 hosting 域（/api/hosting/*，管理员会话门槛）
    const API = '/api/hosting';

    // ---- 名称牌（大窗左上，与日月切换同水平）：显示选中账号的名字，
    // 双击编辑（无边框无底，只有字），回车/失焦提交、Esc 取消；
    // 改名走 PATCH 只动 display_name，成功后左列条目名字同步 ----
    const nameEl = document.getElementById('plove-window-name');
    let editing = false;
    let originalName = '';
    const railNameEl = (i) => items[i]?.querySelector('.plove-rail-name');
    const displayNameOf = (i) => (railNameEl(i)?.textContent || '').trim();
    const refreshLabel = () => {
      nameEl.textContent = selectedIndex >= 0 ? displayNameOf(selectedIndex) : '';
    };
    const endEditing = (restore) => {
      editing = false;
      nameEl.contentEditable = 'false';
      nameEl.classList.remove('is-editing');
      if (restore) nameEl.textContent = originalName;
    };
    const commitRename = async () => {
      if (!editing) return;
      const idx = selectedIndex;
      endEditing(false);
      const text = (nameEl.textContent || '').trim();
      const name = idx >= 0 ? items[idx].dataset.name : '';
      if (!text || text === originalName || !name) {
        nameEl.textContent = originalName; // 空名/没变/没账号：还原
        return;
      }
      try {
        const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}`, {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ display_name: text }),
        });
        const out = await res.json().catch(() => ({}));
        if (res.ok && out.ok) {
          railNameEl(idx).textContent = text;
          items[idx].setAttribute('aria-label', `系统${CN[idx]} · ${text}`);
          console.info(`[plove] ${name} 改名「${text}」，左列已同步`);
        } else {
          nameEl.textContent = originalName;
          blinkLamp(idx, 'red');
          console.info(`[plove] 改名失败：${out.error?.message ?? `HTTP ${res.status}`}`);
        }
      } catch (err) {
        nameEl.textContent = originalName;
        blinkLamp(idx, 'red');
        console.info('[plove] hosting API 没通——改名没成', String(err).slice(0, 60));
      }
    };
    nameEl.addEventListener('dblclick', () => {
      if (editing || selectedIndex < 0 || !items[selectedIndex].dataset.name) return;
      editing = true;
      originalName = displayNameOf(selectedIndex);
      nameEl.textContent = originalName;
      nameEl.contentEditable = 'plaintext-only';
      nameEl.classList.add('is-editing');
      nameEl.focus();
      const range = document.createRange();
      range.selectNodeContents(nameEl);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    });
    nameEl.addEventListener('blur', commitRename);
    nameEl.addEventListener('keydown', (e) => {
      if (!editing) return;
      if (e.key === 'Enter') {
        e.preventDefault();
        nameEl.blur();
      } else if (e.key === 'Escape') {
        e.preventDefault();
        endEditing(true);
        nameEl.blur();
      }
    });

    // 台账铺列：启动即拉一次台账，把账号铺回左列——刷新不失忆。
    // 绑定规则：账号名本来就是槽位名（槽位N），按名归位；对不上号的按序填空槽
    const CN = ['一', '二', '三', '四', '五', '六'];
    const rosterData = [];
    const applyAccount = (idx, acc) => {
      const el = items[idx];
      el.dataset.name = acc.name;
      // 后端 unknown（有罐没验过）面板按灰待；running 未来由内容层驱动
      el.dataset.state = acc.state === 'unknown' ? 'none' : acc.state;
      const shown = acc.display_name ?? acc.email ?? acc.name;
      el.querySelector('.plove-rail-name').textContent = shown ?? '';
      el.setAttribute('aria-label', `系统${CN[idx]}${shown ? ` · ${shown}` : ''}`);
      rosterData[idx] = acc;
      renderStrip();
      refreshLabel();
    };
    const loadRoster = async () => {
      if (items.some((el) => el.classList.contains('lamp-busy'))) return; // 导入往返中不打扰
      let roster = [];
      try {
        const res = await fetch(`${API}/accounts`);
        if (res.ok) roster = (await res.json()).accounts ?? [];
        else console.info(`[plove] 台账没拉到（HTTP ${res.status}——登录了吗？）`);
      } catch {
        console.info('[plove] 台账没拉到（hosting API 没通？）');
        return;
      }
      // 对账式铺列（幂等）：台账每 60s 自刷新反复跑，同一名字必须落回同一槽——
      // 曾经"见空槽就填"，一分钟就把同一账号克隆进下一个空槽（实测 4 分钟四条）。
      // 规则：槽位N 按名归位；其余名字先找同名占槽就地刷新，再按序填空槽
      const bound = new Set();
      for (const acc of roster) {
        const m = /^槽位([1-6])$/.exec(acc.name);
        let idx = -1;
        if (m) {
          idx = Number(m[1]) - 1;
          if (bound.has(idx)) idx = -1;
        } else {
          idx = items.findIndex((el, k) => !bound.has(k) && el.dataset.name === acc.name);
          if (idx < 0) idx = items.findIndex((el, k) => !bound.has(k) && !el.dataset.name);
        }
        if (idx < 0) {
          console.info(`[plove] 台账：${acc.name} 没有槽位可落（面板只六条），先不铺`);
          continue;
        }
        bound.add(idx);
        applyAccount(idx, acc);
        console.info(
          `[plove] 台账：${acc.name}${acc.email ? `（${acc.email}）` : ''} → 槽位${idx + 1}`
          + `，状态=${acc.state}${acc.daemon_alive ? '，浏览器在跑' : ''}`
        );
      }
      // 台账里消失的名字松绑（别处删的号 → 槽位空出；清法与删除成功路径一致）
      items.forEach((el, k) => {
        if (!el.dataset.name || bound.has(k)) return;
        console.info(`[plove] 台账：${el.dataset.name} 不在册，槽位${k + 1} 释放`);
        delete el.dataset.name;
        el.dataset.state = 'none';
        el.querySelector('.plove-rail-name').textContent = '';
        el.setAttribute('aria-label', `系统${CN[k]}`);
        rosterData[k] = null;
        if (selectedIndex === k) refreshLabel();
      });
    };
    // 信息栏：选中账号的状态一行（数据来自台账，60s 自刷新）。
    // 运行时行：选中且真登录的账号异步拉一次 colab VM 台账，点行可杀机
    const runtimeCache = {}; // name → rows
    const loadRuntimes = async (i) => {
      const acc = rosterData[i];
      if (!acc || !acc.profile_login) return;
      const name = items[i].dataset.name;
      try {
        const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}/runtime`);
        if (!res.ok) return;
        const out = await res.json();
        runtimeCache[name] = out.runtimes ?? [];
        if (selectedIndex === i) renderStrip();
      } catch { /* 协议层没通就算了：信息栏不因此报错 */ }
    };
    const renderStrip = () => {
      if (!statusStrip) return;
      const acc = selectedIndex >= 0 ? rosterData[selectedIndex] : null;
      if (!acc) {
        statusStrip.textContent = '';
        statusStrip.classList.remove('is-on');
        return;
      }
      const stateText = {
        ready: '就绪', cooldown: '冷却中', running: '运行中',
        unknown: '待验活', none: '待开通',
      }[acc.state] ?? '';
      const bits = [];
      if (acc.daemon_alive) bits.push('<span class="strip-live">浏览器在跑</span>');
      if (!acc.profile_login) bits.push('<span style="color:var(--plove-lamp-red)">需要先真登录一次</span>');
      if (stateText) bits.push(stateText);
      statusStrip.innerHTML = bits.filter(Boolean).join(' · ');
      // 运行时行（二次加载，异步补挂）：每台 VM 一行短名，点击 confirm 后杀机
      const name = items[selectedIndex]?.dataset.name;
      const runtimes = name ? runtimeCache[name] : null;
      if (runtimes && runtimes.length) {
        const row = document.createElement('div');
        row.className = 'strip-runtimes';
        runtimes.forEach((r) => {
          const chip = document.createElement('button');
          chip.type = 'button';
          chip.className = 'strip-runtime';
          chip.textContent = r.short;
          chip.title = '点击杀掉这台 VM（DeleteAssignment）';
          chip.addEventListener('click', async (e) => {
            e.stopPropagation();
            if (!confirm(`杀掉运行时「${r.short}」？（账号 ${name} 的 VM，不可恢复）`)) return;
            chip.disabled = true;
            try {
              const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}/runtime/${encodeURIComponent(r.short)}/stop`, { method: 'POST' });
              const out = await res.json().catch(() => ({}));
              if (out.ok) {
                runtimeCache[name] = (runtimeCache[name] ?? []).filter((x) => x.short !== r.short);
                renderStrip();
                console.info(`[plove] 运行时 ${r.short} 已杀`);
              } else {
                chip.disabled = false;
                console.info(`[plove] 杀机失败：${out.error?.message ?? res.status}`);
              }
            } catch (err) {
              chip.disabled = false;
              console.info('[plove] 杀机没通', String(err).slice(0, 60));
            }
          });
          row.appendChild(chip);
        });
        statusStrip.appendChild(row);
      }
      statusStrip.classList.toggle('is-on', true);
      if (acc.profile_login && name && runtimeCache[name] === undefined && !acc.daemon_alive === false) {
        // 有罐的账号补拉运行时（防抖：只在没缓存时拉）
        if (!renderStrip._pulling) {
          renderStrip._pulling = true;
          loadRuntimes(selectedIndex).finally(() => { renderStrip._pulling = false; });
        }
      }
    };

    loadRoster();
    setInterval(loadRoster, 60 * 1000); // 页面侧调度：台账每分钟自刷新，灯与信息栏随动

    const blinkLamp = (i, kind, times = 2) => {
      const el = items[i];
      const cls = kind === 'red' ? 'lamp-flash-red' : kind === 'green' ? 'lamp-flash-green' : 'lamp-flash';
      let k = 0;
      const step = () => {
        if (k >= times * 2) {
          el.classList.remove('lamp-flash', 'lamp-flash-red', 'lamp-flash-green');
          return;
        }
        const on = k % 2 === 0;
        el.classList.toggle('lamp-flash', cls === 'lamp-flash' && on);
        el.classList.toggle('lamp-flash-red', cls === 'lamp-flash-red' && on);
        el.classList.toggle('lamp-flash-green', cls === 'lamp-flash-green' && on);
        k += 1;
        setTimeout(step, 150);
      };
      step();
    };

    // 扩展导出格式（Cookie-Editor 等的 cookie 对象数组）或已组好的罐 → 罐
    const parseCookieJson = (text) => {
      try {
        const data = JSON.parse(text);
        const jar = { SAPISID: '', '__Secure-1PSID': '', '__Secure-3PSID': '', extra: {} };
        if (Array.isArray(data)) {
          for (const c of data) {
            if (!c?.name || typeof c.value !== 'string') continue;
            // 只要 .google.com 正主与 colab 本域——谷歌的 .google.com.sg 寄生副本
            // 同名不同值，混进来必 401
            const d = c.domain || '';
            if (d !== '.google.com' && d !== 'google.com' && !d.endsWith('colab.research.google.com')) continue;
            if (c.name === 'SAPISID') jar.SAPISID = c.value;
            else if (c.name === '__Secure-1PSID') jar['__Secure-1PSID'] = c.value;
            else if (c.name === '__Secure-3PSID') jar['__Secure-3PSID'] = c.value;
            else jar.extra[c.name] = c.value;
          }
        } else if (data && typeof data === 'object' && typeof data.SAPISID === 'string') {
          jar.SAPISID = data.SAPISID ?? '';
          jar['__Secure-1PSID'] = data['__Secure-1PSID'] ?? '';
          jar['__Secure-3PSID'] = data['__Secure-3PSID'] ?? '';
          jar.extra = data.extra ?? {};
        } else {
          return null;
        }
        return jar.SAPISID && jar['__Secure-1PSID'] ? jar : null;
      } catch {
        return null;
      }
    };

    // 导入事件的条目展示文案（NDJSON step → 人话）
    const STEP_TEXT = {
      validating: '验活中…',
      merged: '同邮箱：已有账号在管',
      saving: '落盘中…',
      'spawning-browser': '调起浏览器…',
      injecting: '灌种中…',
      'harvesting-identity': '认名中…',
      'closing-browser': '成功',
    };
    const itemStatus = (idx, text) => {
      const span = railNameEl(idx);
      if (span) span.textContent = text;
    };
    // NDJSON 事件流读取：逐行喂给条目当日志，返回终局 done 事件
    const consumeEvents = async (res, idx) => {
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      let out = null;
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let nl;
        while ((nl = buffer.indexOf('\n')) >= 0) {
          const line = buffer.slice(0, nl).trim();
          buffer = buffer.slice(nl + 1);
          if (!line) continue;
          let evt;
          try { evt = JSON.parse(line); } catch { continue; }
          if (evt.step === 'done') {
            out = evt;
          } else if (evt.step === 'error') {
            itemStatus(idx, `出错：${evt.message ?? ''}`);
            console.info(`[plove] 栏目 ${idx + 1}：${evt.message ?? '出错'}`);
          } else if (STEP_TEXT[evt.step]) {
            itemStatus(idx, STEP_TEXT[evt.step]);
            console.info(`[plove] 栏目 ${idx + 1}：${STEP_TEXT[evt.step]}`);
          }
        }
      }
      return out;
    };

    // 账号包导入（开通工具的剪贴板交付物）：整 profile 上传，服务器解包建档
    const handleProfilePackage = async (idx, b64) => {
      const name = items[idx].dataset.name || `槽位${idx + 1}`;
      items[idx].classList.add('lamp-busy');
      itemStatus(idx, '上传中…');
      try {
        const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}/profile-import`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/octet-stream' },
          body: b64,
        });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const out = await consumeEvents(res, idx);
        items[idx].classList.remove('lamp-busy');
        if (out?.ok) {
          items[idx].dataset.name = name;
          items[idx].dataset.state = 'ready';
          itemStatus(idx, name);
          blinkLamp(idx, 'green');
          console.info(`[plove] 栏目 ${idx + 1}：账号包导入成功（${out.imported ?? 0} 项）——守护浏览器拉起即为活卡`);
        } else {
          blinkLamp(idx, 'red');
          console.info(`[plove] 栏目 ${idx + 1}：导入失败（${out?.detail ?? '未知'}）`);
        }
      } catch (err) {
        items[idx].classList.remove('lamp-busy');
        blinkLamp(idx, 'red');
        console.info('[plove] 上传失败', String(err).slice(0, 60));
      }
    };

    const handleCookieText = async (idx, text) => {
      if (text.startsWith('TIANTING-ACCOUNT-V1:')) {
        // 账号包（开通工具交付的整 profile）走导入通道——必须在 parse 之前判
        await handleProfilePackage(idx, text.slice('TIANTING-ACCOUNT-V1:'.length).trim());
        return;
      }
      const jar = parseCookieJson(text);
      if (!jar) {
        blinkLamp(idx, 'red'); // 格式不对：红×2
        console.info(`[plove] 栏目 ${idx + 1}：剪贴板里不是 cookie`
          + `（前缀 ${text.slice(0, 24) || '空'}…，长度 ${text.length}）`);
        return;
      }
      const prevName = displayNameOf(idx);
      items[idx].classList.add('lamp-busy'); // 往返中：琥珀常亮，名字栏当流水日志
      try {
        const name = items[idx].dataset.name || `槽位${idx + 1}`;
        const res = await fetch(`${API}/accounts/${encodeURIComponent(name)}/jar`, {
          method: 'POST',
          headers: { 'Content-Type': 'text/plain' },
          body: JSON.stringify(jar),
        });
        if (!res.ok) throw new Error(`HTTP ${res.status}`); // 401/503 等门槛层错误
        const out = await consumeEvents(res, idx); // NDJSON 逐行吃，事无巨细写上条目
        items[idx].classList.remove('lamp-busy');
        if (!out) { blinkLamp(idx, 'white'); return; }
        if (out.ok && out.alive) {
          const shown = out.display_name ?? (prevName || out.email || name);
          if (out.duplicate && out.existing) {
            // 同邮箱已在库里存活（用户钦定）：绿灯闪在已托管它的那个条目上，
            // 当前条目不响应；库里没绑槽位时才由当前条目收养
            const bound = items.findIndex((el) => el.dataset.name === out.existing);
            if (bound >= 0) {
              blinkLamp(bound, 'green');
              console.info(`[plove] 栏目 ${idx + 1}：粘贴的是「${out.existing}」的会话——对应栏目 ${bound + 1} 亮绿灯，本条目不变`);
            } else {
              items[idx].dataset.name = out.existing;
              items[idx].dataset.state = 'ready';
              itemStatus(idx, shown);
              blinkLamp(idx, 'green');
              console.info(`[plove] 栏目 ${idx + 1}：录入成功（账号 ${out.existing}，收养至本条目），状态=就绪`);
            }
          } else {
            items[idx].dataset.name = name;
            items[idx].dataset.state = 'ready';
            itemStatus(idx, shown);
            blinkLamp(idx, 'green');
            console.info(`[plove] 栏目 ${idx + 1}：录入成功（账号 ${name}${shown ? `，名「${shown}」` : ''}），状态=就绪`);
          }
        } else {
          blinkLamp(idx, 'white'); // 不活/过期：白×2
          console.info(`[plove] 栏目 ${idx + 1}：会话不活（${out.detail ?? '过期/不全'}）`);
        }
      } catch (err) {
        items[idx].classList.remove('lamp-busy');
        blinkLamp(idx, 'white');
        console.info('[plove] hosting API 没通——登录了吗？', String(err).slice(0, 60));
      }
    };

    let pasteArmed = -1; // 电脑：等待 Ctrl+V 的条目（-1 无）
    let lastPointerType = 'mouse'; // 登录钮的分支判据是输入类型，不是窗口宽度
    const onPaste = async (e) => {
      if (pasteArmed < 0) return;
      const idx = pasteArmed;
      pasteArmed = -1;
      const text = e.clipboardData?.getData('text/plain') ?? '';
      await handleCookieText(idx, text);
    };
    document.addEventListener('paste', onPaste);

    const armPaste = (i) => {
      pasteArmed = i;
      console.info(`[plove] 栏目 ${i + 1}：等你在页面任意处按 Ctrl+V`);
    };

    const readOnce = async (i) => {
      try {
        const text = await navigator.clipboard.readText(); // 点击手势内调用：权限只问这一次
        await handleCookieText(i, text ?? '');
      } catch (err) {
        blinkLamp(i, 'red');
        console.info('[plove] 手机读剪贴板失败（权限？）', String(err).slice(0, 50));
      }
    };

    rail.addEventListener('pointermove', (e) => {
      measure();
      if (drag?.active) {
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
      if (drag) {
        // 横向意图确立（累计 ≥10px 且横占优）才激活；真实手有抖动，
        // 永不因单次纵向占优而判死——没激活前弹簧/灯照常跟随
        const dx = e.clientX - drag.x0;
        const dy = e.clientY - drag.y0;
        if (Math.abs(dx) >= 10 && Math.abs(dx) > Math.abs(dy)) {
          drag.active = true;
          drag.t0 = performance.now();
          drag.x0 = e.clientX; // 起点重定到激活处：阻力从手当下所在处起算
          drag.y0 = e.clientY;
          drag.el.classList.add('is-dragging');
          console.info(`[dbg] 激活 dx=${dx.toFixed(1)}`);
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
      lastPointerType = e.pointerType || 'mouse';
      pressed = true;
      measure();
      setLamp(nearestIndex(e.clientY));
      const el = e.target.closest('.plove-rail-item');
      drag = el ? {
        index: items.indexOf(el), el,
        x0: e.clientX, y0: e.clientY, t0: performance.now(),
        active: false, pull: 0,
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
    // 触摸松手即提交（用户钦定）：划到哪、松手就选同水平那条；静止点按是它的
    // 特例。落点只认纵向作用带（±BAND_SLOP 容差）——滑出带外松手 = 弃单。
    // 横向拖拽在此分流：拉过阈值「锁存敞开」（点钮触发，不是松手触发），否则弹回
    rail.addEventListener('pointerup', (e) => {
      pressed = false;
      clearLamp();
      const d = drag;
      drag = null;
      if (d) console.info(`[dbg] 松手 pull=${(d.pull ?? 0).toFixed(1)} active=${d.active}`);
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
      if (e.pointerType !== 'touch') return;
      if (e.target instanceof Element && e.target.closest('.plove-rail-action')) return;
      suppressClick = true; // 选择权在本逻辑，原生 click（若产生）一律吞掉
      setTimeout(() => { suppressClick = false; }, 400); // 无 click 跟随时自动复位
      if (e.clientY < bandTop - BAND_SLOP || e.clientY > bandBottom + BAND_SLOP) return;
      const i = nearestIndex(e.clientY);
      select(i);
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

    // ── 登录窗：守护浏览器画面种进大窗（第二层→第三层的人在场的通道）──
    // 帧：CDP screencast（静止零流量）；键鼠：Input.dispatch 原样注入，
    // 坐标按画布与设备分辨率的缩放比反算。日常操作不走这里（纯协议）。
    let screenState = null; // { ws, canvas, rect, devW, devH }
    const openScreen = async (i) => {
      const accName = items[i].dataset.name;
      if (!accName) return;
      if (screenState) { closeScreen(); return; } // 开着再点=收场
      const win = document.getElementById('plove-window');
      if (!win) return;
      // 画布铺满大窗（大窗本就物理抠空直透星野——登录窗是它的新住客）
      let canvas = win.querySelector('canvas.plove-screen');
      if (!canvas) {
        canvas = document.createElement('canvas');
        canvas.className = 'plove-screen';
        win.appendChild(canvas);
      }
      canvas.width = win.clientWidth;
      canvas.height = win.clientHeight;
      const ctx = canvas.getContext('2d');
      ctx.fillStyle = '#111';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.fillStyle = '#9aa';
      ctx.font = '14px system-ui';
      ctx.fillText('正在接通守护浏览器的画面…', 24, 40);
      canvas.style.display = 'block';
      itemStatus(i, '接通登录窗…');

      const proto = location.protocol === 'https:' ? 'wss' : 'ws';
      const ws = new WebSocket(`${proto}://${location.host}/api/hosting/accounts/${encodeURIComponent(accName)}/screen`);
      screenState = { ws, canvas, win, devW: 0, devH: 0, item: i };
      ws.onmessage = (evt) => {
        let msg = null;
        try { msg = JSON.parse(evt.data); } catch { return; }
        if (msg.type === 'frame' && msg.data) {
          const img = new Image();
          img.onload = () => {
            if (!screenState || screenState.ws !== ws) return;
            screenState.devW = msg.w || img.width;
            screenState.devH = msg.h || img.height;
            ctx.fillStyle = '#111';
            ctx.fillRect(0, 0, canvas.width, canvas.height);
            // contain 适配：整页可见、比例不失真、留边居中
            const scale = Math.min(canvas.width / screenState.devW, canvas.height / screenState.devH);
            const dw = screenState.devW * scale;
            const dh = screenState.devH * scale;
            screenState.rect = { x: (canvas.width - dw) / 2, y: (canvas.height - dh) / 2, scale };
            ctx.drawImage(img, screenState.rect.x, screenState.rect.y, dw, dh);
          };
          img.src = `data:image/jpeg;base64,${msg.data}`;
        } else if (msg.type === 'error') {
          console.info(`[plove] 登录窗：${msg.message}`);
          itemStatus(i, msg.message);
          closeScreen();
        }
      };
      ws.onopen = () => {
        console.info('[plove] 登录窗已接通——在画面里真登录一次（登录=活卡永生）；点画面外任意处或再点画面钮收场');
        itemStatus(i, `${displayNameOf(i)} · 登录窗`);
      };
      ws.onclose = () => {
        if (screenState && screenState.ws === ws) { screenState = null; }
        canvas.style.display = 'none';
      };
    };
    const closeScreen = () => {
      if (!screenState) return;
      const { ws, canvas } = screenState;
      screenState = null;
      try { ws.close(); } catch { /* 已断 */ }
      canvas.style.display = 'none';
      const i = items.indexOf(canvas.closest('.plove-window') ? canvas : null);
      if (i >= 0) itemStatus(i, displayNameOf(i));
    };
    // 键鼠注入：pointer 事件 → Input.dispatchMouseEvent；键盘 → dispatchKeyEvent。
    // 坐标：画布内位置 → 缩放比反算设备坐标（contain 留边不算）
    const toDevice = (e) => {
      if (!screenState || !screenState.rect) return null;
      const canvas = screenState.canvas;
      const b = canvas.getBoundingClientRect();
      const px = ((e.clientX - b.left) / b.width) * canvas.width;
      const py = ((e.clientY - b.top) / b.height) * canvas.height;
      const { x, y, scale } = screenState.rect;
      if (px < x || py < y || px > x + screenState.devW * scale || py > y + screenState.devH * scale) return null;
      return { x: (px - x) / scale, y: (py - y) / scale };
    };
    document.addEventListener('pointerdown', (e) => {
      if (!screenState) return;
      if (!(e.target instanceof Element) || !e.target.closest('canvas.plove-screen')) {
        closeScreen(); // 点画面外任意处收场
        return;
      }
      const pos = toDevice(e);
      if (!pos) return;
      screenState.ws.send(JSON.stringify({ type: 'mouse', params: { type: 'mousePressed', x: pos.x, y: pos.y, button: 'left', clickCount: 1 } }));
    }, true);
    document.addEventListener('pointerup', (e) => {
      if (!screenState || !(e.target instanceof Element) || !e.target.closest('canvas.plove-screen')) return;
      const pos = toDevice(e);
      if (!pos) return;
      screenState.ws.send(JSON.stringify({ type: 'mouse', params: { type: 'mouseReleased', x: pos.x, y: pos.y, button: 'left', clickCount: 1 } }));
    }, true);
    document.addEventListener('pointermove', (e) => {
      if (!screenState || !(e.target instanceof Element) || !e.target.closest('canvas.plove-screen')) return;
      const pos = toDevice(e);
      if (!pos) return;
      screenState.ws.send(JSON.stringify({ type: 'mouse', params: { type: e.buttons ? 'mouseDragged' : 'mouseMoved', x: pos.x, y: pos.y, button: 'left', buttons: e.buttons } }));
    }, true);
    document.addEventListener('wheel', (e) => {
      if (!screenState || !(e.target instanceof Element) || !e.target.closest('canvas.plove-screen')) return;
      e.preventDefault();
      const pos = toDevice(e);
      if (!pos) return;
      screenState.ws.send(JSON.stringify({ type: 'wheel', params: { x: pos.x, y: pos.y, deltaX: e.deltaX, deltaY: e.deltaY } }));
    }, { passive: false, capture: true });
    document.addEventListener('keydown', (e) => {
      if (!screenState) return;
      e.preventDefault();
      screenState.ws.send(JSON.stringify({ type: 'key', params: { type: 'keyDown', key: e.key, code: e.code, windowsVirtualKeyCode: e.keyCode, text: e.key.length === 1 ? e.key : undefined } }));
    }, true);
    document.addEventListener('keyup', (e) => {
      if (!screenState) return;
      e.preventDefault();
      screenState.ws.send(JSON.stringify({ type: 'key', params: { type: 'keyUp', key: e.key, code: e.code, windowsVirtualKeyCode: e.keyCode } }));
    }, true);

    // 点锁存的操作钮：登录=武装剪贴板监听（再点一次取消）；删除=执行动作
    actions.forEach((btn, i) => {
      btn.addEventListener('click', async (e) => {
        e.stopPropagation();
        if (revealed !== i) return;
        const icon = e.target instanceof Element
          ? e.target.closest('svg[data-icon]')?.dataset.icon : null;
        const isProfile = !!(rosterData[i] && rosterData[i].profile_login);
        const action = isProfile
          ? (icon === 'delete' ? 'delete' : icon === 'screen' ? 'screen' : 'browser')
          : ((items[i].dataset.state || 'none') === 'none' ? 'login' : 'delete');
        if (action === 'login') {
          if (lastPointerType === 'touch') readOnce(i); // 手指点的：当下读一次剪贴板
          else armPaste(i); // 鼠标点的：等 Ctrl+V（窗口多窄都是电脑行为）
        } else if (action === 'screen') {
          openScreen(i); // 登录窗：把守护浏览器的画面种进大窗（人在场的活）
        } else if (action === 'browser') {
          // 守护浏览器开关：没跑就拉起（活卡现身），跑着就优雅关停
          const accName = items[i].dataset.name;
          items[i].classList.add('lamp-busy');
          itemStatus(i, rosterData[i]?.daemon_alive ? '关停浏览器…' : '调起浏览器…');
          try {
            const res = await fetch(
              `${API}/accounts/${encodeURIComponent(accName)}/daemon`,
              { method: rosterData[i]?.daemon_alive ? 'DELETE' : 'POST' },
            );
            const out = await res.json().catch(() => ({}));
            if (out.ok) {
              console.info(out.needs_login
                ? '[plove] 浏览器已拉起——在里面真登录一次（登录=活卡永生）'
                : '[plove] 守护浏览器已就位/已关停');
            } else {
              console.info(`[plove] 浏览器调度失败：${out.error?.message ?? res.status}`);
            }
          } catch (err) {
            console.info('[plove] 浏览器调度没通', String(err).slice(0, 60));
          }
          items[i].classList.remove('lamp-busy');
          itemStatus(i, displayNameOf(i));
          setTimeout(loadRoster, 1500); // 灯与信息栏随动
        } else {
          fireAction(i); // 删除整套
        }
        closeReveal();
      });
    });
    // 敞开时点别处：收起（锁存钮自身与所属条目除外——那两处各有语义）
    document.addEventListener('pointerdown', (e) => {
      if (revealed < 0) return;
      const t = e.target;
      if (t instanceof Element
        && (t.closest('.plove-rail-item') === items[revealed]
          || t.closest('.plove-rail-action') === actions[revealed])) return;
      closeReveal();
    });
  }
})();
