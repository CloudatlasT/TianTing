// plove 工作台：开演遮罩收场 + 面板镂空几何同步 + 左列悬停弹簧。
// 身份角标行为在 identity-badge.js（全站共享）；几何事实源在 plove.css 变量。
// 账号矩阵版：rail 接台账（拖出钮=接入/真关）、登录窗 screencast 接屏 +
// 输入映射（mouse/touch/wheel/key → CDP 注入）、临时登录会话即关即删。
console.info('[plove] 资产版本 20261117a（孤儿会话认领 + 失效提示 + 轮询 8s）');

(() => {
  'use strict';

  // 0. 原生右键菜单退场：与全站 shell 壳页对齐（本页无输入框，全禁）
  document.addEventListener('contextmenu', (event) => event.preventDefault());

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

  // ---- 接屏：CDP screencast 帧流进取景框（正式账号与临时登录会话共用管线） ----
  const stageScreen = document.getElementById('plove-stage-screen');
  const winName = document.getElementById('plove-window-name');
  let screenSocket = null;
  let screenId = null;   // 正在接屏的目标 id（账号号或临时会话号）
  let screenTemp = false; // 是否临时登录会话
  // 接屏状态变化锚点：rail 段（内层作用域）把自己的钮刷新接上来——
  // 外层看不到内层的 syncAllActions，直接调会 ReferenceError（实测的坑）
  let screenChanged = () => {};

  // ---- 输入映射：取景框上的操作 → CDP 注入（画面能看也能摸）----
  // 坐标链：显示坐标 →(cover 反算)→ 帧像素 →(÷DPR)→ 页面 CSS 视口坐标；
  // 消息 {type:"mouse"/"touch"/"key"/"text"/"wheel", params:{...}} 后端原样进 CDP Input。
  const inputCapture = document.getElementById('plove-input-capture');
  let frameCssW = 0;       // 最近帧的页面 CSS 宽（screencast metadata）
  let frameCssH = 0;
  let lastMoveSent = 0;    // pointermove 节流（~16ms 一发，up 时强制发）
  let pendingFrame = null; // 待渲染的最新帧（rAF 合帧，密集到达只画最后一张）
  let rafPending = 0;      // rAF 句柄（0 = 无待渲染帧）

  // ---- 帧看门狗：WS 半开/帧泵半死时自动重接 ----
  // 后端是主动轮询截图（每张截完立即发下一张），静止画面也照出帧——
  // 所以「长时间收不到帧」就是真卡住，不是画面没动。后端判死阈值 15s
  //（3s×5），前端留余量取 20s，避免抢在后端自愈前动手。重连复用现成
  // 页面（不新开、不丢登录态与滚动），只是换一条新鲜的帧泵。
  const STALL_MS = 20000;
  let stallTimer = 0;
  let stallRetries = 0;
  const armStallWatch = () => {
    clearTimeout(stallTimer);
    stallTimer = setTimeout(() => {
      if (!screenSocket || !screenId) return;
      if (stallRetries >= 3) {
        showError('画面卡住，点条目重试');
        return;
      }
      stallRetries++;
      const sid = screenId;
      const stmp = screenTemp;
      connectScreen(sid, stmp); // 内部先断旧流再重接
      showError('画面停滞，正在重连…', 'var(--plove-glow-a)');
    }, STALL_MS);
  };
  const clearStallWatch = () => {
    clearTimeout(stallTimer);
    stallTimer = 0;
    stallRetries = 0;
  };

  const sendInput = (kind, params) => {
    if (!screenSocket || screenSocket.readyState !== WebSocket.OPEN) return;
    screenSocket.send(JSON.stringify({ type: kind, params }));
  };

  // 点画面即聚焦隐形捕获框：手机必须在用户手势的同步栈里 focus() 才弹软键盘；
  // 被控页面的输入框由 touch/mouse 注入自己聚焦，软键盘打的字走捕获框的
  // input 事件（insertText），桌面物理键盘特键仍走 window keydown
  const focusCapture = () => {
    if (!stage?.classList.contains('is-live')) return;
    refillCapture(); // 聚焦前确保哨兵在位：第一下退格就能触发
    inputCapture?.focus({ preventScroll: true });
  };

  // cover 反算：帧内容铺满取景框（短边贴齐、长边居中裁切）。
  // 返回页面 CSS 视口坐标；没画面（无帧/未加载）返回 null
  const toViewport = (clientX, clientY) => {
    if (!stageScreen || !frameCssW || !stageScreen.naturalWidth) return null;
    const rect = stageScreen.getBoundingClientRect();
    if (rect.width < 1 || rect.height < 1) return null;
    const scale = Math.max(rect.width / stageScreen.naturalWidth, rect.height / stageScreen.naturalHeight);
    const shownW = stageScreen.naturalWidth * scale;
    const shownH = stageScreen.naturalHeight * scale;
    const offX = (rect.width - shownW) / 2;  // 裁切偏移（负 = 帧比框宽）
    const offY = (rect.height - shownH) / 2;
    const cssScale = frameCssW / shownW;     // 帧显示像素 → 页面 CSS 像素
    return {
      x: Math.round((clientX - rect.left - offX) * cssScale),
      y: Math.round((clientY - rect.top - offY) * cssScale),
    };
  };

  const onScreenPointer = (e) => {
    if (!stage?.classList.contains('is-live')) return;
    e.preventDefault(); // 灭掉 img 原生拖拽/长按菜单
    const point = toViewport(e.clientX, e.clientY);
    if (!point || point.x < 0 || point.y < 0) return;
    if (e.pointerType === 'touch') {
      // 移动端手势：touch 走 dispatchTouchEvent（页面 UA 是手机的，认 touch）。
      // touchEnd 也要带触点——空触点的合成 click 坐标会漂移（实测 8px）
      const type = e.type === 'pointerdown' ? 'touchStart'
        : e.type === 'pointermove' ? 'touchMove' : 'touchEnd';
      sendInput('touch', {
        type,
        touchPoints: [{ x: point.x, y: point.y }],
      });
      return;
    }
    if (e.button !== 0 && e.type !== 'pointermove') return; // 只注入主键，右键不进（防误触菜单）
    const type = e.type === 'pointerdown' ? 'mousePressed'
      : e.type === 'pointerup' ? 'mouseReleased' : 'mouseMoved';
    if (type === 'mouseMoved') {
      const now = performance.now();
      if (now - lastMoveSent < 16 && e.buttons === 0) return; // 悬停移动节流
      lastMoveSent = now;
    }
    sendInput('mouse', {
      type,
      x: point.x, y: point.y,
      button: type === 'mouseMoved' && e.buttons === 0 ? 'none' : 'left',
      buttons: e.buttons,
      clickCount: 1,
      pointerType: 'mouse',
    });
  };

  const onScreenWheel = (e) => {
    if (!stage?.classList.contains('is-live')) return;
    e.preventDefault();
    const point = toViewport(e.clientX, e.clientY);
    if (!point) return;
    sendInput('wheel', {
      type: 'mouseWheel',
      x: point.x, y: point.y,
      deltaX: e.deltaX, deltaY: e.deltaY,
      pointerType: 'mouse',
    });
  };

  // 键盘：keydown 一步到位——可打印键发 keyDown 带 text（Chrome 直接插入），
  // 特键（Backspace/Enter/方向键）只发 keyDown；keyup 收尾。
  // 画面显示中全捕获 + preventDefault——宿主此刻的主体就是取景框
  const onScreenKey = (e) => {
    if (!stage?.classList.contains('is-live')) return;
    if (e.metaKey || e.ctrlKey) return;
    // 捕获框聚焦时，可打印键交给它的 input 事件（软键盘/IME 的唯一入口，
    // keydown 在 IME 组合期 key 值是乱码）；特键（Enter/Esc/方向…）仍走这里
    if (document.activeElement === inputCapture && e.key.length === 1) return;
    e.preventDefault();
    if (e.type === 'keyup') {
      sendInput('key', {
        type: 'keyUp',
        key: e.key,
        code: e.code,
        windowsVirtualKeyCode: e.keyCode,
      });
      return;
    }
    if (e.type !== 'keydown') return;
    const printable = e.key.length === 1;
    const base = { key: e.key, code: e.code, windowsVirtualKeyCode: e.keyCode };
    if (printable) {
      sendInput('key', { type: 'keyDown', text: e.key, ...base });
    } else {
      sendInput('key', { type: 'keyDown', ...base });
    }
  };


  // 软键盘/IME 输入：捕获框聚焦后手机输入法打的字全走这里。组合中（拼音
  // 候选上屏前）跳过——insertCompositionText 会把过渡态重复注入；中文整串
  // 等 compositionend 拿最终文本一次 insertText。
  //
  // 哨兵字符（2026-11-18 用户实测）：「退格按好多次才响应」的根因是捕获框
  // 永远为空——手机输入法在空框上按退格**什么都不发**（没有内容可删，连
  // input 事件都没有）。所以框里常驻一个空格当哨兵：退格删它必然触发
  // deleteContentBackward，处理完立刻补回。框对用户不可见，哨兵不影响输入。
  const CAPTURE_SENTINEL = ' ';
  const refillCapture = () => {
    if (!inputCapture) return;
    inputCapture.value = CAPTURE_SENTINEL;
    try {
      inputCapture.setSelectionRange(CAPTURE_SENTINEL.length, CAPTURE_SENTINEL.length);
    } catch { /* 老浏览器没有 setSelectionRange */ }
  };

  const onCaptureInput = (e) => {
    const t = e.inputType || '';
    if (t.includes('Composition')) return;
    // 一次可能删掉多个字符（长按退格/选中删除）：按删掉的个数补次数
    const remaining = inputCapture.value.length;
    if (t === 'insertText' && e.data) {
      sendInput('text', { text: e.data });
    } else if (t === 'deleteContentBackward') {
      const removed = Math.max(1, CAPTURE_SENTINEL.length - remaining);
      for (let i = 0; i < removed; i++) {
        sendInput('key', { type: 'keyDown', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
        sendInput('key', { type: 'keyUp', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 });
      }
    } else if (t === 'insertLineBreak' || t === 'insertParagraph') {
      sendInput('key', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
      sendInput('key', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
    }
    refillCapture();
  };
  const onCaptureComposition = (e) => {
    if (e.type === 'compositionend' && e.data) {
      sendInput('text', { text: e.data });
    }
    refillCapture();
  };
  // 页面加载即种哨兵：首次聚焦时框里已经有东西，退格第一下就有效
  refillCapture();
  inputCapture?.addEventListener('input', onCaptureInput);
  inputCapture?.addEventListener('compositionend', onCaptureComposition);

  const attachScreenInput = () => {
    if (!stageScreen) return;
    stageScreen.addEventListener('pointerdown', onScreenPointer);
    stageScreen.addEventListener('pointermove', onScreenPointer);
    stageScreen.addEventListener('pointerup', onScreenPointer);
    stageScreen.addEventListener('pointercancel', onScreenPointer);
    stageScreen.addEventListener('wheel', onScreenWheel, { passive: false });
    window.addEventListener('keydown', onScreenKey);
    window.addEventListener('keyup', onScreenKey);
  };
  const detachScreenInput = () => {
    if (!stageScreen) return;
    stageScreen.removeEventListener('pointerdown', onScreenPointer);
    stageScreen.removeEventListener('pointermove', onScreenPointer);
    stageScreen.removeEventListener('pointerup', onScreenPointer);
    stageScreen.removeEventListener('pointercancel', onScreenPointer);
    stageScreen.removeEventListener('wheel', onScreenWheel);
    window.removeEventListener('keydown', onScreenKey);
    window.removeEventListener('keyup', onScreenKey);
  };

  const closeScreenSocket = () => {
    if (!screenSocket) return;
    const ws = screenSocket;
    screenSocket = null;
    screenId = null;
    screenTemp = false;
    frameCssW = 0;
    frameCssH = 0;
    if (rafPending) { cancelAnimationFrame(rafPending); rafPending = 0; }
    pendingFrame = null;
    clearStallWatch();
    ws.onclose = null; // 主动关不走 onclose 的现场清理
    ws.close();
    detachScreenInput();
    screenChanged(); // 不再推流：旧目标条目的钮落回各自形态
  };

  const connectScreen = (id, isTemp) => {
    closeScreenSocket();
    screenId = id;
    screenTemp = isTemp;
    // 切目标先清旧画面：磨砂闪回待机，新首帧到达再浮起——
    // 不清的话新帧到来前一直显示上一个目标的残帧
    stage.classList.remove('is-live');
    if (stageScreen) stageScreen.removeAttribute('src');
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const path = isTemp
      ? `/api/hosting/sessions/${id}/screen`
      : `/api/hosting/accounts/${id}/screen`;
    const ws = new WebSocket(`${proto}://${location.host}${path}`);
    screenSocket = ws;
    ws.onmessage = (event) => {
      let message;
      try { message = JSON.parse(event.data); } catch { return; }
      // 服务端判定被点元素可输入后回调：输入框才弹软键盘，按钮/空白收起
      if (message.type === 'focusable') {
        if (message.ok) focusCapture();
        else inputCapture?.blur();
        return;
      }
      // 会话失效信号（后端嗅到 Google 跳 CookieMismatch 时推来）：
      // 画面还停着错误页，用户看不出发生了什么——名称牌直接说人话
      if (message.type === 'state' && message.session === 'invalid') {
        showError('登录态已失效，请重新登录');
        return;
      }
      if (message.type === 'frame' && stageScreen) {
        // 旧帧防倒退：兜底截图并发回包可能乱序到达，时间戳比手里这张旧的直接丢
        if (pendingFrame && message.t != null && pendingFrame.t > message.t) return;
        // 帧到了 = 泵活着：重置停滞判据并重新武装看门狗
        stallRetries = 0;
        armStallWatch();
        // 帧渲染节流：JSON.parse 200KB/帧不便宜，帧密集到达时合并到渲染帧
        // 只画最新一张（pendingFrame 换新），弱设备不再被解析塞死
        pendingFrame = message;
        frameCssW = message.w;
        frameCssH = message.h;
        if (!rafPending) {
          rafPending = requestAnimationFrame(() => {
            rafPending = 0;
            const frame = pendingFrame;
            if (!frame || !stageScreen) return;
            pendingFrame = null;
            // 首帧即揭幕：is-live 让画面浮起、磨砂让位（CSS 过渡）
            stageScreen.hidden = false;
            stageScreen.src = `data:image/jpeg;base64,${frame.data}`;
            stage.classList.add('is-live');
          });
        }
      } else if (message.type === 'error') {
        console.warn('[plove] 接屏失败:', message.message);
        showError(message.message);
        hideStage();
      }
    };
    ws.onclose = () => {
      if (screenSocket === ws) {
        screenSocket = null;
        screenId = null;
        screenTemp = false;
        stage?.classList.remove('is-live');
        // 断流要说出来：磨砂回退和「画面卡住」对用户是同一种死寂，
        // 名称牌一句人话区分「断了」（服务重启/网络断开）与「卡了」
        showError('画面已断流');
        screenChanged();
      }
    };
    attachScreenInput();
    armStallWatch();   // 起表：20s 内没有首帧同样算停滞
    screenChanged(); // 新目标条目钮=X，其余落回各自形态
  };





  // 昭示：借名称牌一用（纯展示位，亮 2.4s 恢复）。报错默认红，报喜可传绿。
  // 真正的提示 UI 等 UI 重设计
  const showError = (message, color) => {
    if (!winName) return;
    winName.textContent = message;
    winName.style.color = color || 'var(--plove-lamp-red)';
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
    let revealed = -1;         // 锁存敞开的操作钮（拖出定住；点别处/往回拖也收起）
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
      // 选中即跟随画面：条目挂着活会话（登录中的临时会话 / 在跑的账号）时，
      // 点条目就把屏幕接回来——切走再切回画面不断线（后端复用现成页面，
      // 浏览器照跑，只是断流重推）。不开新会话、不拉新浏览器：那仍是
      // 登录钮 / X 钮的事；空闲账号点条目保持纯归属，不碰后台。
      const el = items[i];
      // 保存中（后台转正）不接屏：浏览器随时会被关，接上了也是闪一下断流
      if (el.dataset.savingNotified) return;
      if (el.dataset.tempSession) {
        const sid = Number(el.dataset.tempSession);
        if (screenId !== sid || screenTemp !== true || !screenSocket) {
          showStage();
          connectScreen(sid, true);
          if (!promoteTimers.has(sid)) startPromotePolling(i, sid);
        }
      } else if (el.dataset.accountId) {
        // 有账号就接屏：不再看台账 state（那是探端口的结果，有延迟，
        // 会导致"点了没反应"）。浏览器没跑由 ensure_browser 拉起，
        // 页面没登录态由 colab 自己跳登录页——点条目就该给画面。
        const aid = Number(el.dataset.accountId);
        if (screenId !== aid || screenTemp !== false || !screenSocket) {
          showStage();
          connectScreen(aid, false);
        }
      }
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

    // 操作钮锁存（用户钦定：拖出来定住）：拉过阈值定住敞开，点别处/往回拖也收起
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
    const ACT_ICON_LOGIN = '<svg data-icon="login" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M6.5 2H12a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M2 8h7M6.5 5.5 9 8l-2.5 2.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    const ACT_ICON_CLOSE = '<svg data-icon="close" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';
    const ACT_ICON_TRASH = '<svg data-icon="trash" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M3 4.5h10M6.5 4.5V3.2a.7.7 0 0 1 .7-.7h1.6a.7.7 0 0 1 .7.7v1.3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/><path d="M4.6 4.5l.6 8.1a.8.8 0 0 0 .8.75h3.9a.8.8 0 0 0 .8-.75l.6-8.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    // 三态语义：登录（空条目）/ 取消（登录中，还没转正）/ 归档（已有账号）
    const ACTION_ICONS = {
      login: ACT_ICON_LOGIN,
      cancel: ACT_ICON_CLOSE,
      archive: ACT_ICON_TRASH,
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
    // 钮形态统一判定：只看"会话/浏览器在不在"——在=X（点了真关，
    // 关了就是关了；后台照跑的也必须有叉号可关）；不在=箭头（点了
    // 拉起浏览器+接屏）。灯色是账号状态，钮形态是存续与否，两者解耦
    const syncAction = (i) => {
      const el = items[i];
      // 三种语义，按「这条现在是什么」分：
      //   正式账号     → 归档（连点两次确认，只打标记不删盘）
      //   临时登录会话 → 取消这次登录（还没转正，不是账号）
      //   空条目       → 登录新账号
      // 之前把「登录中」也算进「有账号」，结果刚点登录还没输账号，
      // 按钮就变成垃圾桶——临时会话不是账号，这两件事不能混。
      let state = 'login';
      if (el.dataset.tempSession) state = 'cancel';
      else if (el.dataset.accountId) state = 'archive';
      actions[i].dataset.state = state;
      actions[i].innerHTML = ACTION_ICONS[state];
      actions[i].setAttribute(
        'aria-label',
        { cancel: '取消这次登录', archive: '归档这条账号', login: '登录一个新账号' }[state]
      );
      actions[i].style.visibility = '';
    };
    const syncAllActions = () => items.forEach((_, i) => syncAction(i));
    screenChanged = syncAllActions; // 接屏状态一变，全部钮形态重算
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

    // 敞开时点别处：收起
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

    // ---- 账号面板：rail 接台账，拖拽出钮接屏/关屏，临时登录会话即关即删 ----
    // 台账快照：索引 = rail 条目索引（六条固定，多出的账号忽略——远期改动态）
    const accounts = [];

    // 画一条：把某个账号（或空）刷到第 i 条上。
    const paintItem = (i, account) => {
      const el = items[i];
      accounts[i] = account || null;
      const name = el.querySelector('.plove-rail-name');
      el.dataset.state = account
        ? ({ empty: 'none', seeded: 'ready', linked: 'ready', running: 'running', cooling: 'cooldown' }[account.state] || 'none')
        : 'none';
      // 名字只认 displayName：没有就留空。编号不是名字，将来单独找地方显示，
      // 不在这里退化成「账号 #N」——那既不像名字，也在暴露内部自增号。
      if (name) name.textContent = account ? (account.meta.displayName || '') : '';
      if (account) el.dataset.accountId = String(account.id);
      else delete el.dataset.accountId;
      syncAction(i);
    };

    // 账号与条目**按 accountId 绑定**，不按索引硬对齐。
    // 按索引对齐在多临时会话下必然错位：你在第二条登录、转正后新账号排在
    // 列表末尾，于是账号长到第一条头上、第二条反而空了（实测踩到的）。
    // 顺序：先让已绑定的条目认领自己的账号，剩下的账号再填空位。
    const renderAccounts = (list) => {
      const byId = new Map((list || []).map((account) => [account.meta.id, account]));
      items.forEach((el, i) => {
        if (el.dataset.tempSession || !el.dataset.accountId) return; // 登录中的条目以本地状态为准
        const mine = byId.get(Number(el.dataset.accountId));
        if (mine) {
          byId.delete(mine.meta.id);
          paintItem(i, mine);
        } else {
          delete el.dataset.accountId; // 绑定失效（账号已归档/被删）：退回空位重新分配
        }
      });
      const rest = [...byId.values()];
      items.forEach((el, i) => {
        if (el.dataset.tempSession || el.dataset.accountId) return;
        paintItem(i, rest.shift() || null);
      });
    };

    const loadAccounts = async () => {
      try {
        const res = await fetch('/api/hosting/accounts');
        if (!res.ok) return; // 401/403/离线：保持空演示态（不是管理员就看不到台账）
        const data = await res.json();
        renderAccounts(data.accounts || []);
        claimOrphanSessions(data.tempSessions || []);
      } catch { /* 网络/服务异常：保持空态 */ }
    };

    // 认领孤儿临时会话：页面刷新会把 dataset.tempSession 丢掉，但后端
    // 会话还活着（Chrome + 槽位内核占着，轮询转正也停了）。台账里带的
    // tempSessions 是全部存活会话号——本地不认识的挂到一个空条目上，
    // 恢复轮询；转正/关闭流程照旧。多刷新几次也幂等：已绑定的不动。
    const claimOrphanSessions = (ids) => {
      const known = new Set(
        items.map((el) => Number(el.dataset.tempSession)).filter(Boolean)
      );
      ids.forEach((sessionId) => {
        if (known.has(Number(sessionId))) return;
        const free = items.findIndex(
          (el) => !el.dataset.tempSession && !el.dataset.accountId
        );
        if (free < 0) return; // 六条占满：会话仍在后端活着，超时任务兜底
        items[free].dataset.tempSession = String(sessionId);
        markTempItem(free);
        startPromotePolling(free, Number(sessionId));
      });
    };

    const setAccountRunning = (i) => {
      items[i].dataset.state = 'running';
      if (accounts[i]) accounts[i].state = 'running';
      // 钮形态由 connectScreen 后的 syncAllActions 统一刷（推流中=X）
    };

    // 临时会话条目的本地状态（台账里没有它：灯绿、名「登录中…」）
    const markTempItem = (i) => {
      items[i].dataset.state = 'running';
      const name = items[i].querySelector('.plove-rail-name');
      if (name) name.textContent = '登录中…';
      syncAction(i); // 空条目→登录中：钮随之从箭头变取消（临时会话不是账号）
    };

    const clearTempItem = (i) => {
      delete items[i].dataset.savingNotified;
      delete items[i].dataset.tempSession;
      items[i].dataset.state = 'none';
      const name = items[i].querySelector('.plove-rail-name');
      if (name) name.textContent = '';
      syncAction(i);
    };

    // 轮询临时会话：登录成功（三段 cookie 齐）后端自动转正 → 刷台账露出新账号。
    // 每个会话一个定时器（多开是钦定的）——单 timer 会把先开会的轮询掐死，
    // 那边登录成功也没人查、永不转正
    const promoteTimers = new Map();
    const stopPromotePolling = (sessionId) => {
      const timer = promoteTimers.get(sessionId);
      if (timer) {
        clearInterval(timer);
        promoteTimers.delete(sessionId);
      }
    };
    const startPromotePolling = (i, sessionId) => {
      stopPromotePolling(sessionId);
      promoteTimers.set(sessionId, setInterval(async () => {
        try {
          const res = await fetch(`/api/hosting/sessions/${sessionId}`);
          if (!res.ok) {
            // 会话没了（服务重启/被删）或转正失败：条目回空态、收窗，
            // 并把后端给的原因说出来（落盘失败要用户重登，不能只说"没了"）
            const failure = await res.json().catch(() => null);
            stopPromotePolling(sessionId);
            clearTempItem(i);
            hideStage();
            showError(failure?.error?.message || '会话已结束');
            return;
          }
          const data = await res.json();
          const el = items[i];
          // 登录成功、后台保存中（2026-11-18 用户要求）：立即收起取景框、
          // 页面转后台，不让人对着 colab 干等 30 秒落盘。后台照常跑，
          // 下一次轮询才拿最终结果。
          if (data.saving) {
            if (screenSocket && screenTemp) hideStage();
            if (!el.dataset.savingNotified) {
              el.dataset.savingNotified = '1';
              showError('登录成功，正在保存…', 'var(--plove-glow-a)');
            }
            return;
          }
          if (data.promoted) {
            stopPromotePolling(sessionId);
            const newId = data.account?.id;
            // 先把它绑回自己这条，再清临时态——否则 loadAccounts 会按
            // 「剩余账号填空位」把它排到别的条目上（多会话时必现）
            if (newId) items[i].dataset.accountId = String(newId);
            delete el.dataset.savingNotified;
            clearTempItem(i);
            hideStage(); // 转正时浏览器已停，收窗；条目刷新为正式账号
            loadAccounts();
            if (newId) showError('登录成功，已录入', 'var(--plove-lamp-green)');
          }
        } catch { /* 网络抖动：下轮再试 */ }
      }, 8000));
    };

    // 点条目 = 切到该目标的屏幕：
    // - 已录入账号：没跑自动拉起（多实例并存，切走只断流别的照跑）
    // - 空条目：开临时登录会话（即关即删，不占号），登录成功自动转正
    const ensureScreen = async (i) => {
      const el = items[i];
      try {
        if (el.dataset.tempSession) {
          const sid = Number(el.dataset.tempSession);
          if (screenId === sid && screenSocket) return; // 已在显示
          showStage();
          connectScreen(sid, true);
          // 切走切回不丢轮询（此前只有最后一个会话的轮询活着）
          if (!promoteTimers.has(sid)) startPromotePolling(i, sid);
          return;
        }
        if (!el.dataset.accountId) {
          // 即时反馈（用户钦定的痛点）：点下就亮灯弹窗，起内核/浏览器
          // 的几秒里画面先出来；pending 防重——没回包前连点不会开几个会话
          if (el.dataset.tempPending) return;
          el.dataset.tempPending = '1';
          markTempItem(i);
          showStage();
          try {
            const res = await fetch('/api/hosting/sessions', { method: 'POST' });
            if (!res.ok) {
              const data = await res.json().catch(() => null);
              showError(data?.error?.message || '会话开启失败');
              confirmLamp(i);
              clearTempItem(i);
              hideStage();
              return;
            }
            const data = await res.json();
            el.dataset.tempSession = String(data.sessionId);
            syncAction(i); // 会话已建立：钮定在「取消」形态
            connectScreen(Number(data.sessionId), true);
            startPromotePolling(i, Number(data.sessionId));
          } finally {
            delete el.dataset.tempPending;
          }
          return;
        }
        const accountId = Number(el.dataset.accountId);
        if (screenId === accountId && !screenTemp && screenSocket) return; // 已在显示
        if (accounts[i]?.state !== 'running') {
          if (el.dataset.acctPending) return; // 正在拉起，连点忽略
          el.dataset.acctPending = '1';
          try {
            const res = await fetch(`/api/hosting/accounts/${accountId}/session`, { method: 'POST' });
            if (!res.ok) {
              const data = await res.json().catch(() => null);
              showError(data?.error?.message || '浏览器拉起失败');
              confirmLamp(i);
              return;
            }
          } finally {
            delete el.dataset.acctPending;
          }
        }
        setAccountRunning(i); // 本地即时亮绿（不等台账回刷）
        showStage();
        connectScreen(accountId, false);
        loadAccounts(); // 静默回刷全体灯色（后台兜底）
      } catch {
        showError('网络异常');
        confirmLamp(i);
      }
    };

    // X 钮 = 真关（用户钦定：关了就是关了）：
    // - 正式账号：SIGTERM 杀进程、灯灭、显示中则收窗
    // - 临时会话：即关即删（杀浏览器 + 删临时 profile），台账纹丝不动
    const stopSession = async (i) => {
      const el = items[i];
      try {
        if (el.dataset.tempSession) {
          const sessionId = el.dataset.tempSession;
          stopPromotePolling(Number(sessionId));
          hideStage(); // 收窗断流
          await fetch(`/api/hosting/sessions/${sessionId}`, { method: 'DELETE' }).catch(() => {});
          clearTempItem(i);
          return;
        }
        const accountId = el.dataset.accountId;
        if (!accountId) return;
        const res = await fetch(`/api/hosting/accounts/${accountId}/session`, { method: 'DELETE' });
        if (!res.ok) { showError('关闭失败'); confirmLamp(i); return; }
        if (screenId === Number(accountId) && !screenTemp) hideStage(); // 显示中：收窗
        // 本地即时诚实化：running → ready（有 profile 没在跑；台账回刷再细调）
        items[i].dataset.state = 'ready';
        if (accounts[i]) accounts[i].state = 'linked';
        syncAction(i);
        loadAccounts();
      } catch {
        showError('网络异常');
        confirmLamp(i);
      }
    };

    // 垃圾桶 = 归档这条账号：从台账消失，但 profile / cookie 罐原样留在磁盘。
    // 跟 stopSession 的区别——那个只关浏览器、条目还在；这个让条目彻底不占位。
    // 因为只是归档，误删不是灾难：将来做「已归档」视图时取消标记就能回来。
    const deleteAccount = async (i) => {
      const el = items[i];
      const accountId = el.dataset.accountId;
      if (!accountId || el.dataset.acctDeleting) return;
      el.dataset.acctDeleting = '1';
      try {
        const res = await fetch(`/api/hosting/accounts/${accountId}`, { method: 'DELETE' });
        if (!res.ok) {
          const data = await res.json().catch(() => null);
          showError(data?.error?.message || '删除失败');
          return;
        }
        if (screenId === Number(accountId) && !screenTemp) hideStage(); // 正在看这条：收窗
        delete el.dataset.accountId;
        el.dataset.state = 'none';
        el.classList.remove('is-selected');
        const nameEl = el.querySelector('.plove-rail-name');
        if (nameEl) nameEl.textContent = '';
        if (winName && selectedIndex === i) winName.textContent = '';
        syncAction(i);
        loadAccounts();
      } catch {
        showError('网络异常');
      } finally {
        delete el.dataset.acctDeleting;
      }
    };

    // 动作钮 = 开关画面（用户钦定：点拖拽出来的按钮唤起小窗拉起浏览器）：
    // 推流中(X)=断开——真关浏览器/关会话（关了就是关了）；箭头=接入——
    // 浏览器在跑的直接接屏（切走照跑、切回接着看），没跑的自动拉起
    // 第一次点不执行：按钮弥散红光进入「武装」态，3 秒内再点一次才归档。
    // 红光就是那一句「我等着，你确定吗」——不弹窗、不打断，错了自动散掉。
    let armedIndex = -1;
    let armedTimer = 0;
    const disarm = () => {
      if (armedIndex >= 0 && actions[armedIndex]) {
        actions[armedIndex].classList.remove('is-armed');
      }
      armedIndex = -1;
      if (armedTimer) {
        clearTimeout(armedTimer);
        armedTimer = 0;
      }
    };
    actions.forEach((btn, i) => btn.addEventListener('click', () => {
      const state = btn.dataset.state;
      if (state === 'login') {
        ensureScreen(i); // 空条目 = 开临时登录会话（登录必须有画面，故连带接屏）
        return;
      }
      if (state === 'cancel') {
        disarm();
        stopSession(i); // 临时会话：即关即删，台账纹丝不动
        return;
      }
      if (state === 'archive') {
        if (armedIndex === i) {
          disarm();
          deleteAccount(i); // 语义是归档：只打标记，profile 留着
          return;
        }
        disarm();
        armedIndex = i;
        btn.classList.add('is-armed');
        armedTimer = setTimeout(disarm, 3000);
      }
    }));

    loadAccounts();
  }
})();
