// mihomo 页面行为：空态节点预览、左侧订阅列与主窗订阅链接输入。
// 开演遮罩收场、右键退场、手机拖拽仲裁在 shared/shell.js，这里不重复。
console.info('[mihomo] 资产版本 20261111f（全局延迟回填·数字三段式变幻）');

(() => {
  'use strict';

  const list = document.getElementById('mihomo-subs');
  const addButton = document.getElementById('mihomo-add');
  const form = document.getElementById('mihomo-sub-form');
  const input = document.getElementById('mihomo-sub-input');
  const selectedRow = document.getElementById('mihomo-selected-row');
  const selectedLine = document.getElementById('mihomo-selected');
  const subDelete = document.getElementById('mihomo-sub-delete');
  const groupsRail = document.getElementById('mihomo-groups-rail');
  const groupsScroll = document.getElementById('mihomo-groups-scroll');
  const groupPreview = document.getElementById('mihomo-groups-preview');
  const groupPreviewGlyph = groupPreview?.querySelector('.mihomo-groups-preview-glyph');
  const groupPreviewName = groupPreview?.querySelector('.mihomo-groups-preview-name');
  const subPreview = document.getElementById('mihomo-subs-preview');
  const subPreviewGlyph = subPreview?.querySelector('.mihomo-subs-preview-glyph');
  const subPreviewName = subPreview?.querySelector('.mihomo-subs-preview-name');
  const card = document.querySelector('.mihomo-card');
  const selectVeil = document.getElementById('mihomo-select-veil');
  const formError = document.getElementById('mihomo-form-error');
  const demo = document.getElementById('mihomo-demo');
  const demoTrack = document.getElementById('mihomo-demo-track');
  const liveScroll = document.getElementById('mihomo-live-scroll');
  const liveScrollThumb = document.getElementById('mihomo-live-scroll-thumb');
  const importPanel = document.getElementById('mihomo-import');
  const importVeil = document.getElementById('mihomo-empty-veil');
  const emptyPrompt = document.getElementById('mihomo-empty-prompt');
  const importButton = document.getElementById('mihomo-import-open');
  const accessNote = document.getElementById('mihomo-access-note');
  if (!list || !addButton || !form || !input || !selectedRow || !selectedLine || !subDelete
      || !groupsRail || !groupsScroll || !groupPreview || !groupPreviewGlyph || !groupPreviewName
      || !subPreview || !subPreviewGlyph || !subPreviewName
      || !card || !selectVeil
      || !formError || !demo || !demoTrack
      || !liveScroll || !liveScrollThumb
      || !importPanel || !importVeil || !emptyPrompt || !importButton || !accessNote) return;
  let accessDenied = false;
  const rail = list.parentElement; // 左列滚动容器（.mihomo-rail）
  // 两端渐隐曲线：透明度 = 可见比例 ^ FADE_POWER。
  // 指数越大越早消散：4 时字形刚被裁掉一点就只剩两三成，裁切边基本看不见。
  const FADE_POWER = 4;
  // 触觉反馈：平台不支持或被策略禁用时安静降级。
  const buzz = (pattern) => {
    try {
      navigator.vibrate?.(pattern);
    } catch {
      // 触觉 API 缺席：不打断交互
    }
  };
  // 字形闪一下：类已经在身上时才需要摘掉重排（重放动画）；第一次碰到直接加，
  // 免得 pointerdown 当场强制布局，手机上会把起步的跟手拖慢一拍。
  const flashItem = (element) => {
    if (!element.classList.contains('data-flash')) {
      element.classList.add('data-flash');
      return;
    }
    element.classList.remove('data-flash');
    void element.offsetWidth;
    element.classList.add('data-flash');
  };
  // 按住检索期间的非 passive touchmove 守卫：个别手机浏览器仍会把竖直拖动
  // 判成页面滚动并掐断 pointer 流，表现为「刚开始拖不跟手，过一下才动」。
  // 触摸落在交互面上时 shell 的全局守卫会跳过，这里自己补上；松手即撤。
  let touchGuard = null;
  let touchGuardTarget = null;
  const armTouchGuard = (target, pointerType) => {
    if (pointerType === 'mouse' || touchGuard) return;
    touchGuard = (event) => {
      if (event.cancelable) event.preventDefault();
    };
    touchGuardTarget = target;
    target.addEventListener('touchmove', touchGuard, { passive: false });
  };
  const disarmTouchGuard = () => {
    if (!touchGuard) return;
    touchGuardTarget?.removeEventListener('touchmove', touchGuard);
    touchGuard = null;
    touchGuardTarget = null;
  };

  const NODE_COUNT = 32;
  const ROW_HEIGHT = 56;
  const REFLOW_DURATION = 1100;
  const SCROLL_SPEED = 28;
  const PROMPT_DURATION = 300;
  const INPUT_DURATION = 360;
  const QUALITY_LABELS = {
    poor: '劣质', weak: '较差', fair: '一般', good: '良好', excellent: '优质'
  };
  const PROTOCOL_POOL = ['AnyTLS', 'VLESS', 'Trojan', 'Hysteria2', 'Shadowsocks', 'VMess'];
  const HAN_POOL = [...'锟斤拷烫屯魍魉蚀冥噬殄墟魅魃'];
  const demoReduce = matchMedia('(prefers-reduced-motion: reduce)');
  const coarsePointer = matchMedia('(pointer: coarse)');
  const demoColumns = [...demoTrack.children];
  const demoViewport = demoTrack.parentElement;
  const demoLoops = demoColumns.map((column) => {
    const element = document.createElement('div');
    element.className = 'mihomo-demo-loop';
    const cycle = document.createElement('div');
    cycle.className = 'mihomo-demo-cycle';
    element.appendChild(cycle);
    column.appendChild(element);
    return {
      element, cycle, repeats: [], length: 0, period: 0, fromLength: 0, offset: 0,
      paintedPeriod: -1, paintedOffset: null,
    };
  });
  const demoNodes = [];
  const occupiedNames = new Set();
  const textTasks = new Set();
  const rowAnimations = new Map();
  const rowFrames = new Map();
  const portalCopies = new Set();
  const portalSlots = new Map();
  const loopCopies = new Set();
  const loopCopyPool = new Map();
  const copyViews = new Map();
  const importAnimations = new Set();
  let namePool = [];
  let columnCount = 2;
  let requestedColumnCount = 2;
  let reflowTimer = null;
  let reflowStarted = 0;
  let demoTimer = null;
  let scrollFrame = null;
  let scrollLast = 0;
  let paintedHeight = -1;
  let importTimer = null;
  let formOpening = false;
  let pageActive = true;
  // 演示/实用两态共享同一面节点墙：demo 用词库假数据，live 用服务器订阅。
  let wallMode = 'demo';
  let liveNodes = [];
  let liveGroups = [];
  let activeGroup = null;
  // 命名一步：订阅已在服务器入库，同一个输入框换 placeholder 等名字。
  let namingSub = null;

  const randomInt = (min, max) => min + Math.floor(Math.random() * (max - min + 1));
  const pickOther = (pool, current) => {
    const choices = pool.filter((value) => value !== current);
    return choices[randomInt(0, choices.length - 1)];
  };
  const shuffled = (values) => {
    const result = [...values];
    for (let index = result.length - 1; index > 0; index -= 1) {
      const other = randomInt(0, index);
      [result[index], result[other]] = [result[other], result[index]];
    }
    return result;
  };
  const randomLatency = (current) => {
    if (current !== null && current !== undefined && Math.random() < 0.07) return null;
    let value;
    do value = randomInt(24, 620); while (value === current);
    return value;
  };
  const latencyBand = (value) => {
    if (value === null) return 'timeout';
    if (value <= 100) return 'fast';
    if (value <= 200) return 'medium';
    if (value <= 400) return 'slow';
    return 'high';
  };
  const notifyLayout = () => window.dispatchEvent(new Event('mihomo:layout'));

  const textField = (element, value, suffix = '') => {
    element.textContent = value + suffix;
    return { element, value, target: value, suffix, task: null };
  };
  const settleText = (field) => {
    const complete = field.task?.complete;
    field.value = field.target;
    field.element.textContent = field.value + field.suffix;
    field.task = null;
    textTasks.delete(field);
    if (complete) complete();
  };
  const scrambleChar = (character, used) => {
    let pool;
    if (/[A-Z]/.test(character)) pool = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'];
    else if (/[a-z]/.test(character)) pool = [...'abcdefghijklmnopqrstuvwxyz'];
    else if (/[0-9]/.test(character)) pool = [...'0123456789'];
    else if (/\p{Script=Han}/u.test(character)) pool = HAN_POOL;
    else return character;
    const choices = pool.filter((value) => value !== character && !used.has(value));
    const active = choices.length ? choices : pool.filter((value) => value !== character);
    const value = active[randomInt(0, active.length - 1)];
    used.add(value);
    return value;
  };
  // 原文停留120ms，全乱码240ms，再按随机位置逐字归位360ms。
  const paintText = (field, now) => {
    const task = field.task;
    if (!task) return;
    const elapsed = now - task.started;
    if (elapsed < 120) return;
    if (elapsed >= 720) {
      settleText(field);
      return;
    }
    const target = task.target;
    const used = new Set();
    if (elapsed < 360) {
      const length = task.sameFormat
        ? task.origin.length + Math.floor((target.length - task.origin.length) * (elapsed - 120) / 240)
        : target.length;
      let output = '';
      for (let index = 0; index < length; index += 1) {
        const character = target[index] ?? task.origin[index];
        output += scrambleChar(character, used);
      }
      field.element.textContent = output + field.suffix;
      return;
    }
    const progress = (elapsed - 360) / 360;
    const locked = new Set(task.order.slice(0, Math.floor(progress * target.length)));
    const output = target.map((character, index) => {
      if (locked.has(index)) {
        used.add(character);
        return character;
      }
      return scrambleChar(character, used);
    }).join('');
    field.element.textContent = output + field.suffix;
  };
  const scrambleText = (field, target, suffix = '', complete = null) => {
    if (field.task) settleText(field);
    const origin = [...field.value];
    const sameFormat = field.suffix === suffix;
    field.target = target;
    field.suffix = suffix;
    field.task = {
      origin,
      target: [...target],
      sameFormat,
      complete,
      started: performance.now(),
      order: shuffled(Array.from({ length: [...target].length }, (_, index) => index)),
    };
    textTasks.add(field);
  };
  const changeName = (entry) => {
    if (entry.name.task) return;
    const choices = namePool.filter((name) => !occupiedNames.has(name));
    if (!choices.length) return;
    const target = choices[randomInt(0, choices.length - 1)];
    const previous = entry.name.value;
    occupiedNames.add(target);
    scrambleText(entry.name, target, '', () => occupiedNames.delete(previous));
  };
  const changeLatency = (entry, value) => {
    entry.latency = value;
    entry.delay.element.setAttribute('data-latency', latencyBand(value));
    if (value === null) entry.point.hidden = true;
    scrambleText(entry.delay, value === null ? '超时' : String(value), value === null ? '' : ' ms', () => {
      entry.point.hidden = entry.latency === null;
    });
  };
  const changeQuality = (entry, value) => {
    entry.qualityValue = value;
    entry.quality.setAttribute('data-quality', value);
    entry.quality.setAttribute('aria-label', `质量：${QUALITY_LABELS[value]}`);
  };

  const layers = [
    { wait: [950, 2000], change: changeName },
    { wait: [1100, 2200], change: (entry) => scrambleText(entry.protocol, pickOther(PROTOCOL_POOL, entry.protocol.value)) },
    { wait: [750, 1600], change: (entry) => changeLatency(entry, randomLatency(entry.latency)) },
    { wait: [1200, 2300], change: (entry) => changeQuality(entry, pickOther(Object.keys(QUALITY_LABELS), entry.qualityValue)) },
  ];
  const tickDemo = () => {
    const now = performance.now();
    // 氛围变化只属于演示模式；实用模式的真实节点不做任何假变化，
    // 但仍借用这套时钟推进上墙乱码归位与副本同步。
    if (wallMode === 'demo') {
      for (const layer of layers) {
        if (now < layer.next) continue;
        layer.next = now + randomInt(...layer.wait);
        for (const entry of shuffled(demoNodes).slice(0, randomInt(2, 4))) layer.change(entry);
      }
    }
    for (const field of textTasks) paintText(field, now);
    syncCopies();
    // 实用墙只借这口时钟跑乱码归位：任务排空就把定时器还回去
    if (wallMode === 'live' && textTasks.size === 0) syncDemoAnimation();
  };

  const makeCopy = (entry, kind) => {
    const copy = entry.item.cloneNode(true);
    copy.removeAttribute('data-node-id');
    copy.setAttribute(`data-${kind}-copy`, entry.id);
    const [head, meta] = copy.children;
    copyViews.set(copy, {
      entry, name: head.children[0], quality: head.children[1], point: head.children[1].children[0],
      protocol: meta.children[0], delay: meta.children[1],
      qualityValue: entry.qualityValue, latency: entry.latency,
    });
    return copy;
  };
  const syncCopies = () => {
    for (const view of copyViews.values()) {
      const entry = view.entry;
      for (const key of ['name', 'protocol']) {
        if (view[key].textContent !== entry[key].element.textContent) {
          view[key].textContent = entry[key].element.textContent;
        }
      }
      if (view.delay.textContent !== entry.delay.element.textContent) view.delay.textContent = entry.delay.element.textContent;
      if (view.latency !== entry.latency) {
        view.delay.setAttribute('data-latency', latencyBand(entry.latency));
        view.latency = entry.latency;
      }
      if (view.qualityValue !== entry.qualityValue) {
        view.quality.setAttribute('data-quality', entry.qualityValue);
        view.quality.setAttribute('aria-label', `质量：${QUALITY_LABELS[entry.qualityValue]}`);
        view.qualityValue = entry.qualityValue;
      }
      if (view.point.hidden !== entry.point.hidden) view.point.hidden = entry.point.hidden;
    }
  };
  const reflowProgress = (now) => {
    const t = Math.max(0, Math.min(1, (now - reflowStarted) / REFLOW_DURATION));
    if (t === 0 || t === 1) return t;
    let low = 0;
    let high = 1;
    let value = t;
    for (let step = 0; step < 16; step += 1) {
      const x = 3 * (1 - value) ** 2 * value * 0.22 + 3 * (1 - value) * value ** 2 * 0.36 + value ** 3;
      if (x < t) low = value;
      else high = value;
      value = (low + high) / 2;
    }
    return 1 - (1 - value) ** 3;
  };
  const paintLoops = (now = performance.now()) => {
    const progress = reflowTimer === null ? 1 : reflowProgress(now);
    // 只在最后输出时对齐触摸屏设备像素，内部滚动相位保持连续。
    const ratio = coarsePointer.matches ? Math.max(1, window.devicePixelRatio || 1) : 0;
    let height = 0;
    for (let index = 0; index < demoLoops.length; index += 1) {
      if (demoColumns[index].hidden) continue;
      const loop = demoLoops[index];
      loop.period = loop.fromLength + (loop.length - loop.fromLength) * progress;
      if (loop.period > 0) {
        loop.offset %= loop.period;
        if (loop.offset > 0) loop.offset -= loop.period;
      }
      if (loop.paintedPeriod !== loop.period) {
        loop.cycle.style.height = `${loop.period}px`;
        for (const repeat of loop.repeats) {
          repeat.element.style.top = `${repeat.direction * loop.period}px`;
          repeat.element.style.height = `${loop.period}px`;
        }
        loop.paintedPeriod = loop.period;
      }
      const offset = ratio ? Math.round(loop.offset * ratio) / ratio : loop.offset;
      if (loop.paintedOffset !== offset) {
        loop.element.style.transform = `translate3d(0, ${offset}px, 0)`;
        loop.paintedOffset = offset;
      }
      height = Math.max(height, loop.period);
    }
    if (paintedHeight !== height) {
      for (const column of demoColumns) column.style.height = `${height}px`;
      paintedHeight = height;
    }
  };
  const tickScroll = (now) => {
    const dt = Math.max(0, Math.min(0.1, (now - scrollLast) / 1000));
    scrollLast = now;
    for (let index = 0; index < demoLoops.length; index += 1) {
      if (!demoColumns[index].hidden) demoLoops[index].offset += SCROLL_SPEED * dt;
    }
    paintLoops(now);
    scrollFrame = requestAnimationFrame(tickScroll);
  };
  const clearLoopCopies = () => {
    loopCopies.clear();
    for (const loop of demoLoops) {
      for (const repeat of loop.repeats) repeat.element.remove();
      loop.repeats.length = 0;
    }
  };
  const resetLoopCopyPool = () => {
    for (const copy of [...copyViews.keys()]) {
      if (copy.classList.contains('mihomo-demo-loop-copy')) copyViews.delete(copy);
    }
    loopCopyPool.clear();
  };
  const repeatCycle = (column) => {
    const loop = demoLoops[column];
    if (!loop.length) return;
    for (const direction of [1]) {
      const element = document.createElement('div');
      element.className = 'mihomo-demo-cycle mihomo-demo-repeat';
      element.style.top = `${direction * loop.length}px`;
      element.style.height = `${loop.length}px`;
      loop.paintedPeriod = -1;
      const repeat = { element, direction };
      loop.repeats.push(repeat);
      loop.element.appendChild(element);
      for (const entry of demoNodes.filter((node) => node.column === column)) {
        const key = `${entry.id}:${direction}`;
        let copy = loopCopyPool.get(key);
        if (!copy) {
          copy = makeCopy(entry, 'loop');
          copy.classList.add('mihomo-demo-loop-copy');
          loopCopyPool.set(key, copy);
        }
        copy.style.top = `${entry.row * ROW_HEIGHT}px`;
        element.appendChild(copy);
        loopCopies.add(copy);
        const frames = rowFrames.get(entry.item);
        if (frames) rowAnimations.set(copy, copy.animate(frames, {
          duration: REFLOW_DURATION, easing: 'cubic-bezier(0.22, 1, 0.36, 1)'
        }));
      }
      for (const slot of portalSlots.values()) {
        if (slot.column !== column) continue;
        addPortalCopy(slot.entry, column, slot.row, slot.keyframes, element, false);
      }
    }
  };

  const splitNodes = (count) => {
    let offset = 0;
    return Array.from({ length: count }, (_, column) => {
      const length = Math.floor(demoNodes.length / count) + (column < demoNodes.length % count ? 1 : 0);
      const entries = demoNodes.slice(offset, offset + length);
      offset += length;
      return entries;
    });
  };
  const clearReflow = () => {
    if (reflowTimer !== null) window.clearTimeout(reflowTimer);
    reflowTimer = null;
    for (const [element, animation] of rowAnimations) {
      animation.cancel();
      element.style.removeProperty('transform');
    }
    rowAnimations.clear();
    rowFrames.clear();
    for (const copy of portalCopies) {
      copyViews.delete(copy);
      copy.remove();
    }
    portalCopies.clear();
    portalSlots.clear();
    for (const column of demoColumns) column.style.removeProperty('height');
    paintedHeight = -1;
    for (const loop of demoLoops) {
      loop.cycle.style.height = `${loop.length}px`;
      loop.paintedPeriod = -1;
    }
  };
  const animateRow = (element, from) => {
    if (Math.abs(from) < 0.5) return;
    const frames = [
      { transform: `translate3d(0, ${from}px, 0)` },
      { transform: 'translate3d(0, 0, 0)' },
    ];
    rowFrames.set(element, frames);
    rowAnimations.set(element, element.animate(frames, {
      duration: REFLOW_DURATION, easing: 'cubic-bezier(0.22, 1, 0.36, 1)'
    }));
  };
  const addPortalCopy = (entry, column, row, keyframes, parent = demoLoops[column].cycle, record = true) => {
    const copy = makeCopy(entry, 'portal');
    copy.classList.add('mihomo-demo-portal-item');
    copy.style.top = `${row * ROW_HEIGHT}px`;
    parent.appendChild(copy);
    portalCopies.add(copy);
    if (record) portalSlots.set(copy, { entry, column, row, keyframes });
    const animation = copy.animate(keyframes, {
      duration: REFLOW_DURATION,
      easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
      fill: 'both',
    });
    rowAnimations.set(copy, animation);
  };
  const shifted = (rows) => ({ transform: `translate3d(0, ${rows * ROW_HEIGHT}px, 0)` });
  const finishReflow = () => {
    clearReflow();
    // 仅复用接缝节点，保留光晕正进行中的 CSS 渐变。
    demoColumns.forEach((column, index) => {
      column.hidden = index >= columnCount;
      const loop = demoLoops[index];
      if (column.hidden) {
        loop.length = 0;
        loop.element.style.transform = 'translate3d(0, 0, 0)';
        loop.paintedOffset = null;
      }
      loop.fromLength = loop.length;
    });
    paintLoops();
    syncCopies();
    if (requestedColumnCount !== columnCount) arrangeNodes(requestedColumnCount);
    notifyLayout();
  };
  const arrangeNodes = (next, animate = true) => {
    if (next !== 2 && next !== 3) return;
    if (reflowTimer !== null) return;
    if (next === columnCount && demoNodes[0]?.column !== undefined) return;
    const previous = columnCount;
    const oldSlots = demoNodes.map((entry) => ({ entry, column: entry.column, row: entry.row }));
    const oldGroups = Array.from({ length: previous }, (_, index) =>
      oldSlots.filter((slot) => slot.column === index).sort((a, b) => a.row - b.row));
    const groups = splitNodes(next);
    const moving = animate && previous !== next && demoNodes.length > 0
      && !demo.hidden && !document.hidden && pageActive && !demoReduce.matches;
    clearReflow();
    clearLoopCopies();
    columnCount = next;
    demoTrack.setAttribute('data-columns', String(next));
    for (let column = 0; column < demoColumns.length; column += 1) {
      const entries = groups[column] ?? [];
      const container = demoColumns[column];
      const loop = demoLoops[column];
      const oldLength = loop.length;
      loop.length = (entries.length || (moving ? oldGroups[column]?.length : 0) || 0) * ROW_HEIGHT;
      loop.fromLength = moving && oldLength ? oldLength : loop.length;
      container.hidden = column >= (moving ? Math.max(previous, next) : next);
      container.setAttribute('data-last-column', String(column === next - 1));
      loop.cycle.replaceChildren(...entries.map((entry) => entry.item));
      entries.forEach((entry, row) => { entry.column = column; entry.row = row; });
    }
    if (moving && next === 3) {
      // 第二列单向下移5行，顶部接入第一列末5项，不再回摆。
      for (const entry of groups[1]) animateRow(entry.item, -5 * ROW_HEIGHT);
      for (const slot of oldGroups[0].slice(-5)) {
        addPortalCopy(slot.entry, 0, slot.row, [shifted(0), shifted(0)]);
      }
      for (const slot of oldGroups[1].slice(-10)) {
        addPortalCopy(slot.entry, 1, slot.row, [shifted(0), shifted(5)]);
      }
    } else if (moving) {
      // 第一列新增的尾部由循环边界逐步揭开，避免在接缝处拉出空白。
      // 第三列先接到旧第二列尾部，整条内容流一起向上5行。
      for (const entry of groups[1]) animateRow(entry.item, 5 * ROW_HEIGHT);
      for (const slot of oldGroups[1].slice(0, 5)) {
        addPortalCopy(slot.entry, 1, slot.row, [shifted(0), shifted(-5)]);
      }
      for (const slot of oldGroups[2]) {
        addPortalCopy(slot.entry, 2, slot.row, [shifted(0), shifted(0)]);
      }
      demoColumns[2].style.height = `${oldGroups[2].length * ROW_HEIGHT}px`;
    }
    if (moving) {
      reflowStarted = performance.now();
      reflowTimer = window.setTimeout(finishReflow, REFLOW_DURATION + 30);
    }
    // 实用模式是静态列表 + 原生滚动，不需要无限循环的接缝副本
    if (wallMode === 'demo') {
      for (let column = 0; column < demoLoops.length; column += 1) repeatCycle(column);
    }
    paintLoops();
    notifyLayout();
  };
  const syncDemoAnimation = () => {
    // 演示墙的滚动循环与氛围变幻只属于演示模式；实用墙是静态列表，
    // 但数字的乱码归位要借同一口时钟（tickDemo 里的 textTasks 推进）。
    const animating = wallMode === 'demo' && demoNodes.length > 0 && !demo.hidden
      && !document.hidden && pageActive && !demoReduce.matches;
    const textRunning = textTasks.size > 0 && !document.hidden && pageActive && !demoReduce.matches;
    demo.toggleAttribute('data-animating', animating);
    if (animating || textRunning) {
      const now = performance.now();
      if (demoTimer === null) {
        if (animating) for (const layer of layers) layer.next = now + randomInt(...layer.wait);
        demoTimer = window.setInterval(tickDemo, 40);
      }
      if (animating && scrollFrame === null) {
        scrollLast = now;
        scrollFrame = requestAnimationFrame(tickScroll);
      }
      return;
    }
    if (demoTimer !== null) window.clearInterval(demoTimer);
    demoTimer = null;
    if (scrollFrame !== null) cancelAnimationFrame(scrollFrame);
    scrollFrame = null;
    for (const field of textTasks) settleText(field);
    if (reflowTimer !== null) finishReflow();
    syncCopies();
  };
  const renderDemo = () => {
    // 词库是异步加载的：若订阅数据先到、已经进了实用模式，演示墙不许覆盖真实列表
    if (wallMode === 'live') return;
    demo.removeAttribute('data-live');
    occupiedNames.clear();
    demoNodes.length = 0;
    const names = shuffled(namePool).slice(0, NODE_COUNT);
    for (let index = 0; index < NODE_COUNT; index += 1) {
      const node = document.createElement('div');
      node.className = 'mihomo-demo-item';
      const id = `demo-${String(index + 1).padStart(2, '0')}`;
      node.setAttribute('data-node-id', id);
      const head = document.createElement('div');
      head.className = 'mihomo-demo-item-head';
      const name = document.createElement('div');
      name.className = 'mihomo-demo-name';
      const nameField = textField(name, names[index]);
      occupiedNames.add(names[index]);
      const quality = document.createElement('span');
      quality.className = 'mihomo-demo-quality';
      quality.setAttribute('role', 'img');
      const point = document.createElement('span');
      point.className = 'mihomo-demo-quality-point';
      quality.style.setProperty('--quality-breath', `${5 + Math.random() * 2}s`);
      quality.style.setProperty('--quality-phase', `${-Math.random() * 7}s`);
      quality.appendChild(point);
      head.append(name, quality);
      const meta = document.createElement('div');
      meta.className = 'mihomo-demo-meta';
      const protocol = document.createElement('span');
      protocol.className = 'mihomo-demo-protocol';
      const protocolField = textField(protocol, PROTOCOL_POOL[randomInt(0, PROTOCOL_POOL.length - 1)]);
      const delay = document.createElement('span');
      delay.className = 'mihomo-demo-delay';
      const latency = randomLatency(undefined);
      point.hidden = latency === null;
      delay.setAttribute('data-latency', latencyBand(latency));
      const delayField = textField(delay, latency === null ? '超时' : String(latency), latency === null ? '' : ' ms');
      const entry = { id, item: node, name: nameField, protocol: protocolField, delay: delayField, quality, point, qualityValue: 'fair', latency };
      changeQuality(entry, Object.keys(QUALITY_LABELS)[randomInt(0, 4)]);
      demoNodes.push(entry);
      meta.append(protocol, delay);
      node.append(head, meta);
    }
    resetLoopCopyPool();
    arrangeNodes(requestedColumnCount, false);
    demo.setAttribute('data-ready', '');
  };
  // ---- 实用模式的真实节点列表 ----
  // 复用节点墙的卡片结构，但静态铺开：不自动滚动、不做乱码/延迟/质量随机变化。
  // 只显示订阅里真实有的信息；倍率不映射成质量，附加信息（延迟/位置）留空。
  const liveWallNodes = () => {
    if (!activeGroup) return liveNodes;
    const groups = new Map(liveGroups.map((group) => [group.name, group]));
    const nodes = new Map(liveNodes.map((node) => [node.name, node]));
    const resolved = [];
    const seen = new Set();
    const visit = (name) => {
      if (seen.has(name)) return;
      seen.add(name);
      const group = groups.get(name);
      if (group) {
        for (const member of Array.isArray(group.members) ? group.members : []) visit(member);
        return;
      }
      const node = nodes.get(name);
      if (node) resolved.push(node);
    };
    visit(activeGroup);
    return resolved.length ? resolved : liveNodes;
  };
  const makeLiveEntry = (node, index) => {
    const id = `live-${String(index + 1).padStart(2, '0')}`;
    const item = document.createElement('div');
    item.className = 'mihomo-demo-item';
    item.setAttribute('data-node-id', id);
    const head = document.createElement('div');
    head.className = 'mihomo-demo-item-head';
    const nameElement = document.createElement('div');
    nameElement.className = 'mihomo-demo-name';
    const name = textField(nameElement, node.name ?? '');
    const quality = document.createElement('span');
    quality.className = 'mihomo-demo-quality';
    quality.setAttribute('role', 'img');
    quality.setAttribute('aria-label', '质量：未测');
    const point = document.createElement('span');
    point.className = 'mihomo-demo-quality-point';
    quality.appendChild(point);
    // 没有质量数据，也不拿倍率硬映射：只还原彩虹条占位，
    // 指示点不亮（与演示墙的超时行同款），等真实测速落位再点亮
    point.hidden = true;
    head.append(nameElement, quality);
    const meta = document.createElement('div');
    meta.className = 'mihomo-demo-meta';
    const protocolElement = document.createElement('span');
    protocolElement.className = 'mihomo-demo-protocol';
    const protocol = textField(protocolElement, node.protocol ?? '');
    const delayElement = document.createElement('span');
    delayElement.className = 'mihomo-demo-delay';
    // 延迟未测：占位一根横线，吃基础灰；不挂 data-latency 免得染成超时红
    const delay = textField(delayElement, '—');
    const entry = {
      id, item, name, protocol, delay, quality, point, qualityValue: 'fair', latency: null,
    };
    // 点延迟数字 = 单节点复测：同步 3 次采样，回来直接回填这一个数
    delayElement.addEventListener('click', () => {
      if (wallMode !== 'live' || delayElement.hasAttribute('data-probing')) return;
      delayElement.setAttribute('data-probing', '');
      (async () => {
        try {
          const response = await fetch('/api/mihomo/probe/node', {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ name: entry.name.value }),
            signal: AbortSignal.timeout(15000),
          });
          if (response.ok) {
            const row = await response.json();
            applyLiveLatency(entry, row.ok > 0 && typeof row.delay === 'number' ? row.delay : null);
          }
        } catch {
          // 失败保持原值
        }
        delayElement.removeAttribute('data-probing');
      })();
    });
    meta.append(protocolElement, delayElement);
    item.append(head, meta);
    return entry;
  };
  // 实用模式的自绘滚动条：列表真溢出时才出现在卡面右侧留白里。
  // 绝对定位、不占正文宽度（列宽公式照旧），拖滑块/点轨道/滚轮都能滚列表。
  const syncLiveScroll = () => {
    const scrollHeight = demoViewport.scrollHeight;
    const clientHeight = demoViewport.clientHeight;
    const max = scrollHeight - clientHeight;
    if (wallMode !== 'live' || demo.hidden || max <= 1) {
      stopLiveScrollTween();
      liveScroll.hidden = true;
      return;
    }
    liveScroll.hidden = false;
    const track = liveScroll.clientHeight;
    const thumb = Math.max(24, Math.round(track * clientHeight / scrollHeight));
    const top = Math.round((demoViewport.scrollTop / max) * (track - thumb));
    liveScrollThumb.style.height = `${thumb}px`;
    liveScrollThumb.style.transform = `translate3d(0, ${top}px, 0)`;
  };
  // 布局事件一帧合并一次，避免测量回调里反复读布局
  let liveScrollFrame = null;
  const queueLiveScroll = () => {
    if (liveScrollFrame !== null) return;
    liveScrollFrame = requestAnimationFrame(() => {
      liveScrollFrame = null;
      syncLiveScroll();
    });
  };
  demoViewport.addEventListener('scroll', () => {
    if (wallMode === 'live') syncLiveScroll();
  }, { passive: true });
  window.addEventListener('resize', queueLiveScroll, { passive: true });
  window.addEventListener('mihomo:layout', queueLiveScroll);

  let liveScrollDrag = null;
  // 点轨道不瞬移：按距离给 160–420ms 的缓入缓出，滚起来才像在「走」。
  // 手动输入（拖块、列表滚轮/触摸）立即接管并掐掉动画。
  let liveScrollTween = null;
  const stopLiveScrollTween = () => {
    if (liveScrollTween === null) return;
    cancelAnimationFrame(liveScrollTween);
    liveScrollTween = null;
  };
  const easeInOutCubic = (t) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
  const scrollLiveTo = (target) => {
    const max = Math.max(0, demoViewport.scrollHeight - demoViewport.clientHeight);
    const next = Math.min(max, Math.max(0, target));
    const from = demoViewport.scrollTop;
    stopLiveScrollTween();
    const distance = next - from;
    if (Math.abs(distance) < 1 || demoReduce.matches) {
      demoViewport.scrollTop = next;
      return;
    }
    const duration = Math.min(420, 160 + Math.abs(distance) / Math.max(1, max) * 260);
    const started = performance.now();
    const step = (now) => {
      const progress = Math.min(1, (now - started) / duration);
      demoViewport.scrollTop = from + distance * easeInOutCubic(progress);
      liveScrollTween = progress < 1 ? requestAnimationFrame(step) : null;
    };
    liveScrollTween = requestAnimationFrame(step);
  };
  const liveScrollMetrics = () => ({
    span: Math.max(1, liveScroll.clientHeight - liveScrollThumb.offsetHeight),
    max: Math.max(1, demoViewport.scrollHeight - demoViewport.clientHeight),
  });
  liveScroll.addEventListener('pointerdown', (event) => {
    if (wallMode !== 'live' || liveScroll.hidden) return;
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    const onThumb = event.target === liveScrollThumb;
    if (onThumb) {
      stopLiveScrollTween();
    } else {
      // 点在轨道上：把滑块中心送到指针处，按下即开始缓动，不是直接落点
      const { span, max } = liveScrollMetrics();
      const rect = liveScroll.getBoundingClientRect();
      const offset = event.clientY - rect.top - liveScrollThumb.offsetHeight / 2;
      scrollLiveTo((Math.min(span, Math.max(0, offset)) / span) * max);
    }
    liveScrollDrag = {
      id: event.pointerId,
      y: event.clientY,
      top: demoViewport.scrollTop,
      startY: event.clientY,
      mode: onThumb ? 'thumb' : 'click',
    };
    liveScroll.setAttribute('data-drag', '');
    liveScroll.setPointerCapture(event.pointerId);
    syncLiveScroll();
    event.preventDefault();
    event.stopPropagation();
  });
  liveScroll.addEventListener('pointermove', (event) => {
    if (!liveScrollDrag || event.pointerId !== liveScrollDrag.id) return;
    // 点轨道后接着拖：先吃掉 3px 抖动，再从动画当前位置无缝接管
    if (liveScrollDrag.mode === 'click') {
      if (Math.abs(event.clientY - liveScrollDrag.startY) < 3) return;
      liveScrollDrag.mode = 'thumb';
      stopLiveScrollTween();
      liveScrollDrag.y = event.clientY;
      liveScrollDrag.top = demoViewport.scrollTop;
      return;
    }
    const { span, max } = liveScrollMetrics();
    demoViewport.scrollTop = liveScrollDrag.top + (event.clientY - liveScrollDrag.y) / span * max;
    event.preventDefault();
  });
  const endLiveScrollDrag = (event) => {
    if (!liveScrollDrag || event.pointerId !== liveScrollDrag.id) return;
    liveScrollDrag = null;
    liveScroll.removeAttribute('data-drag');
    if (liveScroll.hasPointerCapture(event.pointerId)) liveScroll.releasePointerCapture(event.pointerId);
  };
  liveScroll.addEventListener('pointerup', endLiveScrollDrag);
  liveScroll.addEventListener('pointercancel', endLiveScrollDrag);
  liveScroll.addEventListener('lostpointercapture', endLiveScrollDrag);
  liveScroll.addEventListener('wheel', (event) => {
    if (wallMode !== 'live' || liveScroll.hidden) return;
    stopLiveScrollTween();
    const step = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? demoViewport.clientHeight : 1;
    demoViewport.scrollTop += event.deltaY * step;
    event.preventDefault();
  }, { passive: false });
  // 直接在列表上滚（滚轮/触摸）时也让位：手一按就停掉轨道点击的动画
  for (const type of ['wheel', 'touchstart', 'pointerdown']) {
    demoViewport.addEventListener(type, stopLiveScrollTween, { passive: true });
  }

  const renderLiveWall = () => {
    occupiedNames.clear();
    demoNodes.length = 0;
    demo.setAttribute('data-live', '');
    const nodes = liveWallNodes();
    nodes.forEach((node, index) => {
      demoNodes.push(makeLiveEntry(node, index));
    });
    // 列表从顶部开始，不继承演示墙的滚动相位
    for (const loop of demoLoops) {
      loop.offset = 0;
      loop.paintedOffset = null;
      loop.paintedPeriod = -1;
    }
    resetLoopCopyPool();
    arrangeNodes(requestedColumnCount, false);
    demo.setAttribute('data-ready', '');
    demoViewport.scrollTop = 0;
    stopLiveScrollTween();
    syncLiveScroll();
    syncDemoAnimation();
    void refreshLiveMetrics();
    // 全测只在节点集合真的换掉时触发：分组切换/重渲染不重复烧流量
    const signature = liveNodes.map((node) => String(node?.name ?? '')).join('\u0001');
    if (signature !== lastAutoProbeSignature) {
      lastAutoProbeSignature = signature;
      void triggerFullProbe();
    }
  };
  // 进页/切订阅立即全测一轮（约 7–11s），完成后回填；失败静默等定时轮
  let fullProbeInFlight = false;
  // 上次自动全测的节点集合指纹；回演示模式清空，再进页重新全测
  let lastAutoProbeSignature = null;
  const triggerFullProbe = async () => {
    if (wallMode !== 'live' || fullProbeInFlight) return;
    fullProbeInFlight = true;
    try {
      await fetch('/api/mihomo/probe', {
        method: 'POST',
        credentials: 'same-origin',
        signal: AbortSignal.timeout(30000),
      });
    } catch {
      // 定时轮会兜底
    }
    fullProbeInFlight = false;
    void refreshLiveMetrics();
  };
  // ---- 延迟巡测结果上列表 ----
  // 后端每 15 分钟巡一轮（3 采样取中位数），页面进 live 态拉一次、
  // 之后每 60s 轻拉；占位「—」换成实测值。质量维度还没接：
  // 彩虹条维持占位样子，指示点不亮，延迟档位只染延迟数字本身。
  const applyLiveLatency = (entry, value) => {
    entry.latency = value;
    entry.delay.element.setAttribute('data-latency', latencyBand(value));
    entry.point.hidden = true;
    const target = value === null ? '超时' : String(value);
    const suffix = value === null ? '' : ' ms';
    // 60s 轮询常拉到同一条结果：值没变就不重放动画
    if (entry.delay.target === target && entry.delay.suffix === suffix) return;
    // 旧数字 → 新答案复用演示墙的三段式乱码变幻
    // （120ms 原文 → 240ms 全乱码 → 360ms 随机位置逐字归位）
    scrambleText(entry.delay, target, suffix);
    // 实用墙没有常驻动画时钟：任务入列后把 tickDemo 拉起来
    syncDemoAnimation();
  };
  const applyLiveMetrics = (data) => {
    const byName = new Map((data?.nodes ?? []).map((row) => [row.name, row]));
    for (const entry of demoNodes) {
      const row = byName.get(entry.name.value);
      if (!row) continue;
      applyLiveLatency(entry, row.ok > 0 && typeof row.delay === 'number' ? row.delay : null);
    }
  };
  const refreshLiveMetrics = async () => {
    if (wallMode !== 'live') return;
    try {
      const response = await fetch('/api/mihomo/metrics', {
        credentials: 'same-origin',
        signal: AbortSignal.timeout(8000),
      });
      if (!response.ok) return;
      const data = await response.json();
      if (wallMode !== 'live') return;
      applyLiveMetrics(data);
    } catch {
      // 拉不到就保持占位，不打扰
    }
  };
  const loadWords = async () => {
    const response = await fetch('/assets/mihomo/node-words.json');
    if (!response.ok) throw new Error(`节点词库读取失败：${response.status}`);
    const words = await response.json();
    const read = (values) => {
      if (!Array.isArray(values) || values.some((value) => typeof value !== 'string' || !/^[A-Za-z][A-Za-z '-]*$/.test(value.trim()))) {
        throw new Error('节点词库须为英文 locations / roles 数组');
      }
      return values.map((value) => value.trim());
    };
    const candidates = new Map();
    for (const location of read(words.locations)) {
      for (const role of read(words.roles)) {
        const name = `${location} / ${role}`;
        candidates.set(name.toLowerCase(), name);
      }
    }
    namePool = [...candidates.values()];
    if (namePool.length <= NODE_COUNT) throw new Error('节点词库至少需要33个不同组合');
    renderDemo();
    syncDemoAnimation();
    notifyLayout();
  };

  // 订阅台账以服务器为唯一事实源（/api/mihomo/subs，需登录）。
  // 本地不再持久化；旧 localStorage 键留在浏览器里，不再读取。
  let subscriptions = [];
  let selectedId = null;
  const syncDemo = () => {
    // 节点墙两种模式都显示：空态演示用词库假数据（滚动/变幻），
    // 实用模式用真实订阅节点静态铺开；订阅 URL 与删除钮继续搁置。
    const empty = subscriptions.length === 0 && !namingSub;
    demo.hidden = false;
    demo.setAttribute('aria-hidden', 'true');
    groupsRail.hidden = !liveGroups.length;
    selectedRow.hidden = true;
    importPanel.hidden = !empty && form.hidden && !formOpening;
    importVeil.hidden = importPanel.hidden;
    emptyPrompt.hidden = formOpening || !empty || !form.hidden;
    importButton.disabled = formOpening;
    syncDemoAnimation();
    syncLiveScroll();
  };
  const clearImportTransition = () => {
    if (importTimer !== null) window.clearTimeout(importTimer);
    importTimer = null;
    for (const animation of importAnimations) animation.cancel();
    importAnimations.clear();
    formOpening = false;
    input.disabled = false;
  };
  const animateImport = (element, frames, duration) => {
    const animation = element.animate(frames, {
      duration, easing: 'cubic-bezier(0.22, 1, 0.36, 1)', fill: 'both'
    });
    importAnimations.add(animation);
  };
  const finishImportTransition = () => {
    clearImportTransition();
    emptyPrompt.hidden = true;
    form.hidden = false;
    syncDemo();
    notifyLayout();
  };
  const revealInput = () => {
    emptyPrompt.hidden = true;
    form.hidden = false;
    input.disabled = false;
    syncDemo();
    input.focus();
    input.select();
    if (demoReduce.matches || document.hidden || !pageActive) {
      finishImportTransition();
      return;
    }
    animateImport(form, [
      { opacity: 0, transform: 'translate3d(0, 18px, 0)' },
      { opacity: 1, transform: 'translate3d(0, 0, 0)' },
    ], INPUT_DURATION);
    importTimer = window.setTimeout(finishImportTransition, INPUT_DURATION);
    notifyLayout();
  };
  const settleImportTransition = () => {
    if (formOpening && (document.hidden || !pageActive || demoReduce.matches)) finishImportTransition();
  };
  const save = () => {
    try {
      localStorage.setItem(STORE_KEY, JSON.stringify(subscriptions));
    } catch {
      // 私密模式/配额满：本次会话仍然可用，不打断
    }
  };
  // 左列字形：正常取名字首字；纯 IP 名字取第一段号段（47.115.49.124 → 47），
  // 免得没起名时左列只剩一个没有信息量的「4」。
  const railGlyph = (name) => {
    const text = String(name ?? '').trim();
    if (!text) return '订';
    if (/^\d{1,3}(?:\.\d{1,3}){3}$/.test(text)) return text.split('.')[0];
    return [...text][0] ?? '订';
  };

  // 左列两端渐隐：按钮被列的可视范围裁掉多少，就淡出多少（加号同规则）。
  // 滚动视口本身仍负责裁切，但经过边缘的按钮先淡掉，不再露出硬切的字形。
  // 位置没变就直接跳过：拖动/预览跟随期间每帧都会调到这里，别做无用重绘。
  let railFadeKey = '';
  const paintRailFade = () => {
    const viewport = rail.clientHeight;
    if (!viewport) return;
    const scrollTop = rail.scrollTop;
    const key = `${scrollTop.toFixed(2)}:${viewport}:${list.children.length}`;
    if (key === railFadeKey) return;
    railFadeKey = key;
    for (const button of [...list.children, addButton]) {
      const top = button.offsetTop - scrollTop;
      const height = button.offsetHeight || 1;
      const visible = Math.min(viewport, top + height) - Math.max(0, top);
      const opacity = Math.pow(Math.max(0, Math.min(1, visible / height)), FADE_POWER);
      const value = opacity >= 1 ? '' : opacity.toFixed(3);
      if (button.style.opacity !== value) button.style.opacity = value;
    }
  };

  const renderRail = () => {
    railFadeKey = ''; // 换了新节点，渐隐必须重算
    list.replaceChildren();
    for (const subscription of subscriptions) {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'mihomo-rail-item';
      const glyph = document.createElement('span');
      glyph.className = 'mihomo-rail-glyph';
      glyph.textContent = railGlyph(subscription.name);
      button.appendChild(glyph);
      button.title = subscription.name;
      button.setAttribute('aria-current', String(subscription.id === selectedId));
      // 指针路径在按住检索的 pointerup 里选中；这里只接键盘/读屏合成的 click（detail=0）
      button.addEventListener('click', (event) => {
        if (event.detail === 0) void chooseSubscription(subscription.id);
      });
      list.appendChild(button);
    }
    paintRailFade();
  };
  rail.addEventListener('scroll', paintRailFade, { passive: true });
  window.addEventListener('resize', paintRailFade, { passive: true });
  const showSelected = () => {
    // 订阅 URL 不再展示，摘要行连同删除钮整体搁置（版面留给重新设计）
    selectedRow.hidden = true;
  };
  const select = (id) => {
    clearImportTransition();
    selectedId = id;
    // 命名阶段表单不能收——「起个名吧」还等着输入；其余选中场景照旧收起
    form.hidden = !namingSub;
    input.value = '';
    renderRail();
    showSelected();
    syncDemo();
    notifyLayout();
  };

  // ---- 实用模式：服务器订阅 → 右侧分组列；卡片中部留给版面设计 ----

  // 导入后卡片中部清空（留给重新设计），真实节点数据留在内存备用；
  // 订阅组走右侧吸附列，字形取组名首字（emoji 组名正好当标记）。

  // ---- 策略组侧边检索 ----
  // 固定槽高保证静止时首尾完整；放大预览独立于滚动视口。
  const GROUP_SLOT = 32;
  // 超过这个位移才算「滑动检索」，否则松手按单击处理（不出信息行，直接中央砸落）。
  const SLIDE_THRESHOLD = 6;
  const groupItems = [];
  const groupMotion = { x: 0, y: 0, reveal: 0 };
  let groupPointer = null;
  let groupActive = -1;
  let groupPreviewIndex = -1;
  let groupKeyboard = -1;
  let groupFrame = null;
  let groupLast = 0;
  let groupSnap = null;
  let groupScrollTimer = null;
  let groupHoldTimer = null;
  let groupOpen = false;
  let groupBounds = null;

  groupsRail.style.setProperty('--mihomo-group-slot', `${GROUP_SLOT}px`);
  const groupMaxScroll = () => Math.max(0, groupItems.length * GROUP_SLOT - groupsScroll.clientHeight);
  const clampGroupScroll = (value) => Math.max(0, Math.min(groupMaxScroll(), value));
  const groupAlignedScroll = () => clampGroupScroll(Math.round(groupsScroll.scrollTop / GROUP_SLOT) * GROUP_SLOT);
  // 右列两端渐隐：按钮被滚动视口裁掉多少，就淡出多少。
  // 槽高即按钮高，静止整格对齐时首尾都是完全不透明；拖动经过边缘时逐渐淡出。
  // 位置没变就跳过：预览跟随/吸附期间每帧都会调到这里。
  let groupFadeKey = '';
  const paintGroupFade = () => {
    const viewport = groupsScroll.clientHeight;
    if (!viewport) return;
    const scrollTop = groupsScroll.scrollTop;
    const key = `${scrollTop.toFixed(2)}:${viewport}:${groupItems.length}`;
    if (key === groupFadeKey) return;
    groupFadeKey = key;
    for (let index = 0; index < groupItems.length; index += 1) {
      const top = index * GROUP_SLOT - scrollTop;
      const visible = Math.min(viewport, top + GROUP_SLOT) - Math.max(0, top);
      const opacity = Math.pow(Math.max(0, Math.min(1, visible / GROUP_SLOT)), FADE_POWER);
      const value = opacity >= 1 ? '' : opacity.toFixed(3);
      const el = groupItems[index].el;
      if (el.style.opacity !== value) el.style.opacity = value;
    }
  };
  const clearGroupTimer = () => {
    if (groupScrollTimer !== null) window.clearTimeout(groupScrollTimer);
    groupScrollTimer = null;
  };
  const clearGroupHold = () => {
    if (groupHoldTimer !== null) window.clearTimeout(groupHoldTimer);
    groupHoldTimer = null;
  };
  const markGroup = (index) => {
    if (groupActive === index) return;
    groupItems[groupActive]?.el.removeAttribute('data-active');
    groupActive = index;
    const item = groupItems[index];
    if (!item) return;
    groupPreviewIndex = index;
    item.el.setAttribute('data-active', '');
    groupPreviewGlyph.textContent = item.glyph.textContent;
    groupPreviewName.textContent = item.name;
    // 碰到新组：字形亮一下 + 手机轻震一下
    flashItem(item.el);
    buzz(10);
  };
  const paintGroupPreview = () => {
    const { x, y, reveal } = groupMotion;
    groupPreview.style.transform = `translate3d(${x - 22}px, ${y - 22}px, 0)`;
    groupPreview.style.opacity = String(reveal);
    groupPreviewGlyph.style.transform = `scale(${1 + 1.6 * reveal})`;
    groupPreviewName.style.opacity = String(reveal);
  };
  const requestGroupFrame = () => {
    if (groupFrame !== null || document.hidden) return;
    groupLast = performance.now();
    groupFrame = requestAnimationFrame(tickGroups);
  };
  const showGroup = (index) => {
    if (!groupItems[index] || !groupBounds?.height) return;
    markGroup(index);
    groupOpen = true;
    if (groupPreview.hidden) {
      groupMotion.x = groupBounds.left + groupBounds.width / 2;
      groupMotion.y = groupBounds.top + (index + 0.5) * GROUP_SLOT - groupsScroll.scrollTop;
      groupMotion.reveal = 0;
      paintGroupPreview();
      groupPreview.hidden = false;
    }
  };
  const closeGroup = () => {
    groupOpen = false;
    markGroup(-1);
    if (!groupPreview.hidden) requestGroupFrame();
  };
  // 选中落定：只更新列表常亮态和触觉，预览与砸落动画由松手流程接管。
  const applyGroupSelection = (index) => {
    const item = groupItems[index];
    if (!item) return null;
    activeGroup = activeGroup === item.name ? null : item.name;
    for (const entry of groupItems) {
      entry.el.removeAttribute('data-selected');
      // 收掉触摸闪，避免动画末尾把选中态盖成「暗一下再亮」
      entry.el.classList.remove('data-flash');
    }
    if (activeGroup) item.el.setAttribute('data-selected', '');
    buzz([12, 60, 24]);
    return item;
  };

  // 内容切换点：揭底时把节点列表换成当前选中分组的内容；没有分组时回到全量。
  const revealGroupContent = (item) => {
    void item;
    if (wallMode === 'live') renderLiveWall();
  };

  // 预览立刻消失（不执行回收缩），交给中央砸落接上。
  const hideGroupPreviewNow = () => {
    groupOpen = false;
    groupPreview.hidden = true;
    groupPreviewIndex = -1;
    groupMotion.reveal = 0;
    markGroup(-1);
  };

  // 内容区轻微磨砂遮盖：滑动开始像雾一样渐现，砸落揭底时淡出。
  // interactionEpoch：每次新的检索/点击都会 +1，旧的砸落据此判断自己是否已被取代，
  // 动画照常演完，但不再抢着换内容或撤遮盖。
  let veilTimer = null;
  let interactionEpoch = 0;
  const setSelectVeil = (on) => {
    if (veilTimer !== null) {
      window.clearTimeout(veilTimer);
      veilTimer = null;
    }
    const blur = on ? 'blur(4px)' : 'blur(0px)';
    if (on) {
      interactionEpoch += 1;
      // 已经可见就别再强制重排一次；正在淡出的直接反向拉回来。
      if (selectVeil.hidden) {
        selectVeil.hidden = false;
        void selectVeil.offsetWidth;
      }
    }
    selectVeil.style.opacity = on ? '1' : '0';
    selectVeil.style.backdropFilter = blur;
    selectVeil.style.webkitBackdropFilter = blur;
    if (!on) {
      veilTimer = window.setTimeout(() => {
        veilTimer = null;
        selectVeil.hidden = true;
      }, 340);
    }
  };

  // 每次砸落用独立元素：快速连续滑动时，前一个继续演完，不会被后一个顶掉。
  // 不设同时存在上限——每一记都由自己的动画收尾后移除，不做中途硬砍。
  const slamInstances = new Set();
  const createSlam = () => {
    const el = document.createElement('div');
    el.className = 'mihomo-slam';
    el.setAttribute('aria-hidden', 'true');
    const glyph = document.createElement('span');
    glyph.className = 'mihomo-slam-glyph';
    const name = document.createElement('span');
    name.className = 'mihomo-slam-name';
    el.append(glyph, name);
    el.style.opacity = '1';
    document.body.appendChild(el);
    const slam = { el, glyph, name, timer: null };
    slamInstances.add(slam);
    return slam;
  };
  const dropSlam = (slam) => {
    if (slam.timer !== null) {
      window.clearTimeout(slam.timer);
      slam.timer = null;
    }
    for (const animation of slam.el.getAnimations()) animation.cancel();
    slam.el.remove();
    slamInstances.delete(slam);
  };
  const clearSlams = () => {
    for (const slam of [...slamInstances]) dropSlam(slam);
  };

  // 「消散」：砸到底的当帧就化开——模糊和透明度一起走，像雾一样散掉。
  // 首段用快起手，不能先停一下再散。
  const dissolveSlam = (slam) => {
    if (demoReduce.matches) {
      dropSlam(slam);
      return;
    }
    const animation = slam.el.animate([
      { filter: 'blur(0px)', opacity: 1, offset: 0, easing: 'cubic-bezier(0.15, 0.7, 0.4, 1)' },
      { filter: 'blur(6px)', opacity: 0.58, offset: 0.5, easing: 'linear' },
      { filter: 'blur(12px)', opacity: 0, offset: 1 },
    ], { duration: 560, fill: 'forwards' });
    animation.addEventListener('finish', () => dropSlam(slam), { once: true });
  };
  // 行内字形在元素里的中心 + 小窗中心：位置与缩放都围着这个点做。
  const slamGeometry = (slam) => {
    const rect = card.getBoundingClientRect();
    return {
      centerX: rect.left + rect.width / 2,
      centerY: rect.top + rect.height / 2,
      width: slam.el.offsetWidth,
      height: slam.el.offsetHeight,
      glyphX: slam.glyph.offsetLeft + slam.glyph.offsetWidth / 2,
      glyphY: slam.glyph.offsetTop + slam.glyph.offsetHeight / 2,
    };
  };

  // 滑动路径：图标在上、完整信息在下，整行飞到小窗中央。
  // 名字从图标左侧换位到正下方；图标无论松手时预览多大，都在飞行初段补到稳定尺寸。
  // 到原尺寸时雾化消散；缩放只发生在外层容器上，图标保持放大倍数。
  const playSlideSlam = (from, item) => {
    const epoch = interactionEpoch;
    const reveal = () => {
      // 这次选中已被更新的检索/点击取代：动画照常演完，但内容和遮盖交给后来者。
      if (interactionEpoch !== epoch) return;
      // 先换内容再揭遮盖：遮盖淡出时底下已经是新分组的内容。
      revealGroupContent(item);
      setSelectVeil(false);
    };
    if (demoReduce.matches) {
      reveal();
      return;
    }
    const slam = createSlam();
    const { el, glyph, name } = slam;
    glyph.textContent = from.glyph;
    name.textContent = from.name;
    el.style.transform = 'none';
    el.style.transformOrigin = '50% 50%';
    const width = el.offsetWidth;
    const height = el.offsetHeight;
    const glyphX = glyph.offsetLeft + glyph.offsetWidth / 2;
    const glyphY = glyph.offsetTop + glyph.offsetHeight / 2;
    const nameCenterX = name.offsetLeft + name.offsetWidth / 2;
    const nameCenterY = name.offsetTop + name.offsetHeight / 2;
    const rect = card.getBoundingClientRect();
    const centerX = rect.left + rect.width / 2;
    const centerY = rect.top + rect.height / 2;
    const startX = from.x - glyphX;
    const startY = from.y - glyphY;
    const endX = centerX - width / 2;
    const endY = centerY - height / 2;
    const startScale = Math.max(1, from.scale);
    glyph.style.transform = `scale(${startScale})`;
    const duration = 700;
    // 图标尺寸：松手时预览可能还没长到最大，飞行初段统一补到稳定预览的 2.6 倍。
    glyph.animate([
      { transform: `scale(${startScale})`, offset: 0, easing: 'cubic-bezier(0.2, 0.7, 0.3, 1)' },
      { transform: 'scale(2.6)', offset: 0.16, easing: 'linear' },
      { transform: 'scale(2.6)', offset: 1 },
    ], { duration, fill: 'forwards' });
    // 名字起点对齐预览：右缘在图标中心左侧 32px、垂直居中于图标。
    const nameDX = (from.x - 32 - name.offsetWidth / 2) - (startX + nameCenterX);
    const nameDY = from.y - (startY + nameCenterY);
    el.style.transform = `translate3d(${startX}px, ${startY}px, 0)`;
    el.animate([
      { transform: `translate3d(${startX}px, ${startY}px, 0) scale(1)`, offset: 0, easing: 'cubic-bezier(0.2, 0.7, 0.3, 1)' },
      { transform: `translate3d(${endX}px, ${endY}px, 0) scale(1.26)`, offset: 0.5, easing: 'cubic-bezier(0.45, 0, 0.25, 1)' },
      { transform: `translate3d(${endX}px, ${endY}px, 0) scale(1)`, offset: 0.86, easing: 'linear' },
      { transform: `translate3d(${endX}px, ${endY}px, 0) scale(1)`, offset: 1 },
    ], { duration, fill: 'forwards' });
    // 换位：名字从图标左侧滑到图标正下方，随后跟整体一起走。
    name.animate([
      { transform: `translate3d(${nameDX}px, ${nameDY}px, 0)`, offset: 0, easing: 'cubic-bezier(0.2, 0.7, 0.3, 1)' },
      { transform: 'translate3d(0, 0, 0)', offset: 0.38, easing: 'linear' },
      { transform: 'translate3d(0, 0, 0)', offset: 1 },
    ], { duration, fill: 'forwards' });
    // 砸到底的当帧就开始雾化（略早于完全落定，不留停顿），同时揭开底下的内容。
    slam.timer = window.setTimeout(() => {
      slam.timer = null;
      dissolveSlam(slam);
      reveal();
    }, Math.round(duration * 0.82));
  };

  // 单击路径：不出信息行，直接在中央放一个放大的字形，缩小砸落后雾化消散。
  const playTapSlam = (item) => {
    // 单击也在自己底下垫同一张全局磨砂：新的一记永远有底、不和旧的重叠成一团。
    setSelectVeil(true);
    const epoch = interactionEpoch;
    revealGroupContent(item);
    if (demoReduce.matches) {
      setSelectVeil(false);
      return;
    }
    const slam = createSlam();
    const { el, glyph, name } = slam;
    name.textContent = '';
    glyph.textContent = item.glyph.textContent;
    el.setAttribute('data-tap', '');
    el.style.transform = 'none';
    const geo = slamGeometry(slam);
    el.style.transformOrigin = `${geo.glyphX}px ${geo.glyphY}px`;
    el.style.transform = `translate3d(${geo.centerX - geo.width / 2}px, ${geo.centerY - geo.height / 2}px, 0)`;
    const duration = 420;
    glyph.animate([
      { transform: 'scale(2.2)', offset: 0, easing: 'cubic-bezier(0.45, 0, 0.9, 0.5)' },
      { transform: 'scale(1)', offset: 0.66, easing: 'linear' },
      { transform: 'scale(0.95)', offset: 0.76, easing: 'cubic-bezier(0.3, 0, 0.2, 1)' },
      { transform: 'scale(1)', offset: 0.9, easing: 'linear' },
      { transform: 'scale(1)', offset: 1 },
    ], { duration, fill: 'forwards' });
    // 砸到底的当帧就雾化，不留停顿；磨砂跟着一起淡掉（被更新的点击取代则不撤）。
    slam.timer = window.setTimeout(() => {
      slam.timer = null;
      if (interactionEpoch === epoch) setSelectVeil(false);
      dissolveSlam(slam);
    }, Math.round(duration * 0.7));
  };
  const groupIndexAt = (clientY) => {
    if (!groupItems.length || !groupBounds?.height) return -1;
    const localY = Math.max(0, Math.min(groupBounds.height - 0.01, clientY - groupBounds.top));
    return Math.max(0, Math.min(groupItems.length - 1,
      Math.floor((groupsScroll.scrollTop + localY) / GROUP_SLOT)));
  };
  const snapGroupsTo = (target) => {
    clearGroupTimer();
    const aligned = clampGroupScroll(Math.round(target / GROUP_SLOT) * GROUP_SLOT);
    if (demoReduce.matches || Math.abs(aligned - groupsScroll.scrollTop) < 0.05) {
      groupsScroll.scrollTop = aligned;
      groupSnap = null;
      groupsRail.removeAttribute('data-scrolling');
      return;
    }
    // 独立保存小数位置，避免浏览器将 scrollTop 取整后吸附停在最后一像素。
    groupSnap = { position: groupsScroll.scrollTop, target: aligned };
    groupsRail.setAttribute('data-scrolling', '');
    requestGroupFrame();
  };
  const settleGroups = () => snapGroupsTo(groupAlignedScroll());
  const scheduleGroupSettle = () => {
    clearGroupTimer();
    groupScrollTimer = window.setTimeout(() => {
      groupScrollTimer = null;
      if (!groupPointer) settleGroups();
    }, 120);
  };

  function tickGroups(now) {
    groupFrame = null;
    const dt = Math.min(0.05, Math.max(0, (now - groupLast) / 1000));
    groupLast = now;
    let moving = false;

    if (groupPointer) {
      groupBounds = groupsScroll.getBoundingClientRect();
      if (groupPointer.moved && groupBounds.height > 0) {
        const band = Math.min(28, groupBounds.height / 3);
        const localY = groupPointer.y - groupBounds.top;
        const edge = localY < band ? -Math.min(1, (band - localY) / band)
          : localY > groupBounds.height - band ? Math.min(1, (localY - groupBounds.height + band) / band) : 0;
        const before = groupPointer.scroll;
        groupPointer.scroll = clampGroupScroll(before + edge * Math.abs(edge) * 240 * dt);
        groupsScroll.scrollTop = groupPointer.scroll;
        if (Math.abs(groupPointer.scroll - before) > 0.001) {
          groupsRail.setAttribute('data-scrolling', '');
          moving = true;
        }
      }
      if (groupPointer.slid) showGroup(groupIndexAt(groupPointer.y));
    }

    if (groupSnap !== null) {
      const target = clampGroupScroll(groupSnap.target);
      groupSnap.position = target + (groupSnap.position - target) * Math.exp(-dt * 28);
      if (demoReduce.matches || Math.abs(groupSnap.position - target) < 0.05) {
        groupsScroll.scrollTop = target;
        groupSnap = null;
        groupsRail.removeAttribute('data-scrolling');
      } else {
        groupsScroll.scrollTop = groupSnap.position;
        moving = true;
      }
    }

    if (!groupPreview.hidden) {
      const sourceX = groupBounds.left + groupBounds.width / 2;
      const targetX = groupOpen ? Math.max(26, sourceX - 48) : sourceX;
      const sourceY = groupOpen && groupPointer ? groupPointer.y
        : groupPreviewIndex >= 0 ? groupBounds.top + (groupPreviewIndex + 0.5) * GROUP_SLOT - groupsScroll.scrollTop
        : groupMotion.y;
      const targetY = Math.max(26, Math.min(window.innerHeight - 26, sourceY));
      const follow = demoReduce.matches ? 1 : 1 - Math.exp(-dt * 36);
      const reveal = demoReduce.matches ? 1 : 1 - Math.exp(-dt * 30);
      groupMotion.x += (targetX - groupMotion.x) * follow;
      groupMotion.y += (targetY - groupMotion.y) * follow;
      groupMotion.reveal += ((groupOpen ? 1 : 0) - groupMotion.reveal) * reveal;
      if (Math.abs(groupMotion.x - targetX) > 0.05 || Math.abs(groupMotion.y - targetY) > 0.05
          || Math.abs(groupMotion.reveal - (groupOpen ? 1 : 0)) > 0.001) moving = true;
      if (!groupOpen && groupMotion.reveal < 0.001) {
        groupMotion.reveal = 0;
        groupPreview.hidden = true;
      }
      paintGroupPreview();
    }

    paintGroupFade();
    if (moving) groupFrame = requestAnimationFrame(tickGroups);
  }

  const fitGroups = () => {
    const available = Math.max(0, groupsRail.getBoundingClientRect().height);
    // 视口高度用满卡片：末尾允许只露一部分，多出来的半格由两端渐隐收掉。
    // 之前按整格 floor，底部会空出不足一格的一段，列表看着「不到底」。
    const height = Math.min(available, groupItems.length * GROUP_SLOT);
    const resized = groupsScroll.style.height !== `${height}px`;
    if (resized) groupsScroll.style.height = `${height}px`;
    groupBounds = groupsScroll.getBoundingClientRect();
    paintGroupFade();
    if (!height) {
      resetGroups();
      return;
    }
    if (groupPointer) groupPointer.scroll = clampGroupScroll(groupPointer.scroll);
    else if (resized && groupSnap === null) groupsScroll.scrollTop = groupAlignedScroll();
    if (groupPointer || groupKeyboard >= 0 || groupSnap !== null) requestGroupFrame();
  };
  const resetGroups = () => {
    const pointer = groupPointer;
    groupPointer = null;
    if (pointer && groupsScroll.hasPointerCapture(pointer.id)) groupsScroll.releasePointerCapture(pointer.id);
    disarmTouchGuard();
    setSelectVeil(false);
    clearSlams();
    clearGroupTimer();
    clearGroupHold();
    if (groupFrame !== null) cancelAnimationFrame(groupFrame);
    groupFrame = null;
    groupSnap = null;
    groupKeyboard = -1;
    groupOpen = false;
    groupMotion.reveal = 0;
    groupPreview.hidden = true;
    groupPreviewIndex = -1;
    markGroup(-1);
    groupsRail.removeAttribute('data-pressed');
    groupsRail.removeAttribute('data-scrolling');
    groupsScroll.scrollTop = groupAlignedScroll();
  };

  const onGroupPointerDown = (event) => {
    if (!event.isPrimary || event.button !== 0 || groupPointer) return;
    // 上一记砸落不打断：快速连续滑动时让它自己演完（每次一个独立元素）。
    fitGroups();
    if (!groupBounds.height) return;
    clearGroupTimer();
    groupSnap = null;
    groupKeyboard = -1;
    groupPointer = {
      id: event.pointerId, y: event.clientY, startY: event.clientY,
      scroll: groupsScroll.scrollTop, moved: false, slid: false,
    };
    groupsRail.setAttribute('data-pressed', '');
    groupsScroll.setPointerCapture(event.pointerId);
    armTouchGuard(groupsScroll, event.pointerType);
    // 按下先不出预览：位移超过阈值才算滑动检索，否则按单击处理。
    // 按住不动 260ms 也唤出（长按），此后松手在哪都算选中。
    clearGroupHold();
    groupHoldTimer = window.setTimeout(() => {
      groupHoldTimer = null;
      if (!groupPointer || groupPointer.slid) return;
      groupPointer.slid = true;
      setSelectVeil(true);
      showGroup(groupIndexAt(groupPointer.y));
    }, 260);
    requestGroupFrame();
    event.preventDefault();
  };
  const onGroupPointerMove = (event) => {
    if (!groupPointer || event.pointerId !== groupPointer.id) return;
    if (event.pointerType === 'mouse' && (event.buttons & 2) !== 0) {
      // 左键按住期间又按下右键：立即收回，不产生选择。
      cancelGroupScan();
      return;
    }
    const dy = event.clientY - groupPointer.y;
    if (Math.abs(event.clientY - groupPointer.startY) > 1) groupPointer.moved = true;
    // 起步的每一像素都立刻落到 scrollTop：不留 3px 死区，拖多少走多少；
    // moved 只用来决定边缘自滚是否接管。
    groupPointer.scroll = clampGroupScroll(groupPointer.scroll + dy);
    groupsScroll.scrollTop = groupPointer.scroll;
    groupsRail.setAttribute('data-scrolling', '');
    groupPointer.y = event.clientY;
    if (!groupPointer.slid && Math.abs(event.clientY - groupPointer.startY) > SLIDE_THRESHOLD) {
      clearGroupHold();
      groupPointer.slid = true;
      setSelectVeil(true);
      showGroup(groupIndexAt(event.clientY));
    }
    groupBounds = groupsScroll.getBoundingClientRect();
    if (groupPointer.slid) showGroup(groupIndexAt(event.clientY));
    requestGroupFrame();
    event.preventDefault();
  };
  const endGroupPointer = (event) => {
    if (!groupPointer || event.pointerId !== groupPointer.id) return;
    clearGroupHold();
    const slid = groupPointer.slid;
    // 滑动唤出后，松手位置不再决定选中项：选中当前高亮的那个分组。
    const picked = slid && groupActive >= 0 ? groupActive : groupIndexAt(event.clientY);
    const from = {
      x: groupMotion.x,
      y: groupMotion.y,
      glyph: groupPreviewGlyph.textContent,
      name: groupPreviewName.textContent,
      scale: 1 + 1.6 * groupMotion.reveal,
    };
    groupPointer = null;
    groupsRail.removeAttribute('data-pressed');
    disarmTouchGuard();
    if (groupsScroll.hasPointerCapture(event.pointerId)) groupsScroll.releasePointerCapture(event.pointerId);
    if (picked >= 0 && groupItems[picked]) {
      // 不管哪条路径都先把列旁预览收干净（含键盘残留的预览）
      hideGroupPreviewNow();
      const item = applyGroupSelection(picked);
      if (item) {
        if (slid) playSlideSlam(from, item);
        else playTapSlam(item);
      }
    } else {
      closeGroup();
      setSelectVeil(false);
    }
    settleGroups();
  };
  const onGroupScroll = () => {
    if (groupPointer || groupSnap !== null) return;
    paintGroupFade();
    const target = groupAlignedScroll();
    if (Math.abs(target - groupsScroll.scrollTop) < 0.05) {
      clearGroupTimer();
      groupsScroll.scrollTop = target;
      groupsRail.removeAttribute('data-scrolling');
      return;
    }
    groupsRail.setAttribute('data-scrolling', '');
    scheduleGroupSettle();
  };

  const renderGroups = () => {
    resetGroups();
    groupFadeKey = ''; // 换了新节点，渐隐必须重算
    groupItems.length = 0;
    groupsScroll.replaceChildren();
    for (const group of liveGroups) {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'mihomo-group-item';
      button.setAttribute('aria-label', group.name);
      if (activeGroup === group.name) button.setAttribute('data-selected', '');
      const glyph = document.createElement('span');
      glyph.className = 'mihomo-group-glyph';
      glyph.textContent = railGlyph(group.name);
      button.appendChild(glyph);
      groupsScroll.appendChild(button);
      groupItems.push({ el: button, glyph, name: group.name });
    }
    groupsScroll.scrollTop = 0;
    fitGroups();
  };

  // 滑动/长按途中的取消手势：鼠标按右键，或第二根手指点任意位置。
  // 取消 = 收回预览、撤掉磨砂，这次手势不产生选择。
  const cancelGroupScan = () => {
    if (!groupPointer) return;
    clearGroupHold();
    const pointer = groupPointer;
    groupPointer = null;
    groupsRail.removeAttribute('data-pressed');
    disarmTouchGuard();
    if (pointer && groupsScroll.hasPointerCapture(pointer.id)) groupsScroll.releasePointerCapture(pointer.id);
    closeGroup();
    setSelectVeil(false);
    settleGroups();
  };

  groupsScroll.addEventListener('pointerdown', onGroupPointerDown);
  groupsScroll.addEventListener('pointermove', onGroupPointerMove);
  groupsScroll.addEventListener('pointerup', endGroupPointer);
  // 浏览器主动掐断/paint 丢失不算松手：收回去，不产生选择。
  groupsScroll.addEventListener('pointercancel', cancelGroupScan);
  groupsScroll.addEventListener('lostpointercapture', cancelGroupScan);
  groupsScroll.addEventListener('scroll', onGroupScroll, { passive: true });
  // 第二触点/右键必须切到捕获阶段：先于列表的 pointerdown 处理，取消后也不再往下传，
  // 免得同一个第二触点顺手又开一次检索。
  document.addEventListener('pointerdown', (event) => {
    if (!groupPointer) return;
    if (event.pointerType === 'mouse') {
      // 鼠标的左右键是同一个 pointerId，这里按 button 判：只有右键算取消。
      if (event.button !== 2) return;
    } else if (event.pointerId === groupPointer.id) {
      return; // 触摸/笔：同一触点不算第二根手指
    }
    event.preventDefault();
    event.stopPropagation();
    cancelGroupScan();
    if (event.pointerType !== 'mouse') {
      // 取消用的那一下别在页面上点出一颗星：吞掉随后的一次 click。
      const swallow = (clickEvent) => {
        clickEvent.preventDefault();
        clickEvent.stopPropagation();
      };
      document.addEventListener('click', swallow, { capture: true, once: true });
      window.setTimeout(() => document.removeEventListener('click', swallow, { capture: true }), 500);
    }
  }, { capture: true });
  // 鼠标左键按住期间再按右键：Pointer Events 不会为第二个按键补发 pointerdown，
  // 这里用 mousedown 兜底，右键按下即取消这次检索。
  document.addEventListener('mousedown', (event) => {
    if (!groupPointer || event.button !== 2) return;
    event.preventDefault();
    event.stopPropagation();
    cancelGroupScan();
  }, { capture: true });
  groupsScroll.addEventListener('wheel', (event) => {
    if (groupPointer) { event.preventDefault(); return; }
    groupSnap = null;
    groupKeyboard = -1;
    closeGroup();
    // 打断吸附后，即使滚轮已到边界没有产生 scroll，也要重新整格收齐。
    scheduleGroupSettle();
  }, { passive: false });
  groupsScroll.addEventListener('keydown', (event) => {
    const current = groupItems.findIndex((item) => item.el === event.target);
    const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (current < 0 || (!step && event.key !== 'Home' && event.key !== 'End')) return;
    event.preventDefault();
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? groupItems.length - 1
      : Math.max(0, Math.min(groupItems.length - 1, current + step));
    const first = Math.floor(groupsScroll.scrollTop / GROUP_SLOT);
    const visible = groupsScroll.clientHeight / GROUP_SLOT;
    if (next < first) snapGroupsTo(next * GROUP_SLOT);
    else if (next >= first + visible) snapGroupsTo((next - visible + 1) * GROUP_SLOT);
    groupItems[next].el.focus({ preventScroll: true });
    groupKeyboard = next;
    groupBounds = groupsScroll.getBoundingClientRect();
    showGroup(next);
    requestGroupFrame();
  });
  groupsScroll.addEventListener('focusin', (event) => {
    if (groupPointer || !event.target.matches(':focus-visible')) return;
    groupKeyboard = groupItems.findIndex((item) => item.el === event.target);
    groupBounds = groupsScroll.getBoundingClientRect();
    showGroup(groupKeyboard);
    requestGroupFrame();
  });
  groupsScroll.addEventListener('focusout', (event) => {
    if (groupsScroll.contains(event.relatedTarget)) return;
    groupKeyboard = -1;
    closeGroup();
  });
  window.addEventListener('resize', () => { resetGroups(); fitGroups(); }, { passive: true });
  window.addEventListener('mihomo:layout', fitGroups);
  window.addEventListener('pageshow', fitGroups);
  window.addEventListener('blur', resetGroups);
  window.addEventListener('pagehide', resetGroups);
  document.addEventListener('visibilitychange', () => { if (document.hidden) resetGroups(); });
  demoReduce.addEventListener('change', () => {
    if (!groupPointer) settleGroups();
    requestGroupFrame();
  });
  if ('ResizeObserver' in window) new ResizeObserver(fitGroups).observe(groupsRail);

  // ---- 左列订阅的按住检索（照抄右列：滑动放大 / 碰到闪亮+震动 / 松手选中）----
  const subMotion = { x: 0, y: 0, reveal: 0 };
  let subPointer = null;
  let subActive = -1;
  let subPreviewIndex = -1;
  let subFrame = null;
  let subLast = 0;
  let subOpen = false;
  let subBounds = null;

  const subButtons = () => [...list.children];
  const subMaxScroll = () => Math.max(0, rail.scrollHeight - rail.clientHeight);
  const clampSubScroll = (value) => Math.max(0, Math.min(subMaxScroll(), value));
  const subButtonCenter = (index) => {
    const button = subButtons()[index];
    if (!button || !subBounds) return null;
    return subBounds.top + button.offsetTop + button.offsetHeight / 2 - rail.scrollTop;
  };
  const paintSubPreview = () => {
    const { x, y, reveal } = subMotion;
    subPreview.style.transform = `translate3d(${x - 22}px, ${y - 22}px, 0)`;
    subPreview.style.opacity = String(reveal);
    subPreviewGlyph.style.transform = `scale(${1 + 1.6 * reveal})`;
    subPreviewName.style.opacity = String(reveal);
  };
  const requestSubFrame = () => {
    if (subFrame !== null || document.hidden) return;
    subLast = performance.now();
    subFrame = requestAnimationFrame(tickSubs);
  };
  const subIndexAt = (clientY) => {
    const buttons = subButtons();
    if (!buttons.length) return -1;
    subBounds = rail.getBoundingClientRect();
    const localY = Math.max(0, Math.min(rail.clientHeight - 0.01, clientY - subBounds.top));
    const contentY = rail.scrollTop + localY;
    let best = 0;
    let distance = Infinity;
    for (let index = 0; index < buttons.length; index += 1) {
      const button = buttons[index];
      const gap = Math.abs(contentY - (button.offsetTop + button.offsetHeight / 2));
      if (gap < distance) {
        distance = gap;
        best = index;
      }
    }
    return best;
  };
  const markSub = (index) => {
    if (subActive === index) return;
    subButtons()[subActive]?.removeAttribute('data-active');
    subActive = index;
    const button = subButtons()[index];
    if (!button) return;
    subPreviewIndex = index;
    button.setAttribute('data-active', '');
    subPreviewGlyph.textContent = button.textContent;
    subPreviewName.textContent = subscriptions[index]?.name ?? '';
    flashItem(button);
    buzz(10);
  };
  const showSub = (index) => {
    if (index < 0 || !subButtons()[index]) return;
    markSub(index);
    subOpen = true;
    if (subPreview.hidden) {
      subBounds = rail.getBoundingClientRect();
      subMotion.x = subBounds.left + subBounds.width / 2;
      subMotion.y = subButtonCenter(index) ?? subBounds.top + subBounds.height / 2;
      subMotion.reveal = 0;
      paintSubPreview();
      subPreview.hidden = false;
    }
  };
  const closeSub = () => {
    subOpen = false;
    markSub(-1);
    if (!subPreview.hidden) requestSubFrame();
  };
  function tickSubs(now) {
    subFrame = null;
    const dt = Math.min(0.05, Math.max(0, (now - subLast) / 1000));
    subLast = now;
    let moving = false;

    if (subPointer) {
      subBounds = rail.getBoundingClientRect();
      if (subPointer.moved && subBounds.height > 0) {
        const band = Math.min(24, subBounds.height / 3);
        const localY = subPointer.y - subBounds.top;
        const edge = localY < band ? -Math.min(1, (band - localY) / band)
          : localY > subBounds.height - band ? Math.min(1, (localY - subBounds.height + band) / band) : 0;
        const before = subPointer.scroll;
        subPointer.scroll = clampSubScroll(before + edge * Math.abs(edge) * 200 * dt);
        rail.scrollTop = subPointer.scroll;
        if (Math.abs(subPointer.scroll - before) > 0.001) moving = true;
      }
      showSub(subIndexAt(subPointer.y));
      paintRailFade();
    }

    if (!subPreview.hidden) {
      subBounds = rail.getBoundingClientRect();
      const sourceX = subBounds.left + subBounds.width / 2;
      const targetX = subOpen ? Math.min(window.innerWidth - 26, sourceX + 48) : sourceX;
      const sourceY = subOpen && subPointer ? subPointer.y
        : subButtonCenter(subPreviewIndex) ?? subMotion.y;
      const targetY = Math.max(26, Math.min(window.innerHeight - 26, sourceY));
      const follow = demoReduce.matches ? 1 : 1 - Math.exp(-dt * 36);
      const reveal = demoReduce.matches ? 1 : 1 - Math.exp(-dt * 30);
      subMotion.x += (targetX - subMotion.x) * follow;
      subMotion.y += (targetY - subMotion.y) * follow;
      subMotion.reveal += ((subOpen ? 1 : 0) - subMotion.reveal) * reveal;
      if (Math.abs(subMotion.x - targetX) > 0.05 || Math.abs(subMotion.y - targetY) > 0.05
          || Math.abs(subMotion.reveal - (subOpen ? 1 : 0)) > 0.001) moving = true;
      if (!subOpen && subMotion.reveal < 0.001) {
        subMotion.reveal = 0;
        subPreview.hidden = true;
      }
      paintSubPreview();
    }

    if (moving) subFrame = requestAnimationFrame(tickSubs);
  }
  const onSubPointerDown = (event) => {
    if (!event.isPrimary || event.button !== 0 || subPointer) return;
    const button = event.target?.closest?.('.mihomo-rail-item') ?? null;
    if (!button || !list.contains(button)) return;
    const index = subButtons().indexOf(button);
    if (index < 0) return;
    subBounds = rail.getBoundingClientRect();
    subPointer = {
      id: event.pointerId, y: event.clientY, startY: event.clientY,
      scroll: rail.scrollTop, moved: false,
    };
    rail.setAttribute('data-pressed', '');
    rail.setPointerCapture(event.pointerId);
    armTouchGuard(rail, event.pointerType);
    showSub(index);
    requestSubFrame();
    event.preventDefault();
  };
  const onSubPointerMove = (event) => {
    if (!subPointer || event.pointerId !== subPointer.id) return;
    const dy = event.clientY - subPointer.y;
    if (Math.abs(event.clientY - subPointer.startY) > 1) subPointer.moved = true;
    // 同样不留起步死区：第一像素就开始跟手
    subPointer.scroll = clampSubScroll(subPointer.scroll + dy);
    rail.scrollTop = subPointer.scroll;
    subPointer.y = event.clientY;
    showSub(subIndexAt(event.clientY));
    requestSubFrame();
    event.preventDefault();
  };
  const endSubPointer = (event) => {
    if (!subPointer || event.pointerId !== subPointer.id) return;
    const picked = subIndexAt(event.clientY);
    subPointer = null;
    rail.removeAttribute('data-pressed');
    disarmTouchGuard();
    if (rail.hasPointerCapture(event.pointerId)) rail.releasePointerCapture(event.pointerId);
    closeSub();
    const subscription = subscriptions[picked];
    if (subscription) {
      // 松手确认：和右列同节奏震一下
      buzz([12, 60, 24]);
      void chooseSubscription(subscription.id);
    }
  };
  list.addEventListener('pointerdown', onSubPointerDown);
  rail.addEventListener('pointermove', onSubPointerMove);
  rail.addEventListener('pointerup', endSubPointer);
  rail.addEventListener('pointercancel', endSubPointer);
  rail.addEventListener('lostpointercapture', endSubPointer);

  const enterLive = () => {
    wallMode = 'live';
    activeGroup = null;
    renderGroups();
    renderLiveWall();
    syncDemo();
    notifyLayout();
  };

  const backToDemo = () => {
    wallMode = 'demo';
    activeGroup = null;
    liveNodes = [];
    liveGroups = [];
    lastAutoProbeSignature = null;
    renderGroups();
    syncDemo();
    if (namePool.length) renderDemo();
    syncDemoAnimation();
    notifyLayout();
  };

  const activateSubscription = async (id) => {
    try {
      const response = await fetch(`/api/mihomo/subs/${encodeURIComponent(id)}/nodes`, {
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const data = await response.json();
      if (!data || !Array.isArray(data.groups)) throw new Error('分组数据缺失');
      liveNodes = Array.isArray(data.nodes) ? data.nodes : [];
      liveGroups = data.groups;
      enterLive();
    } catch (error) {
      console.warn('[mihomo] 订阅数据加载失败，保持当前版面', error);
    }
  };

  const chooseSubscription = async (id) => {
    select(id);
    try {
      await fetch(`/api/mihomo/subs/${encodeURIComponent(id)}/select`, {
        method: 'POST',
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
    } catch {
      // 展示已切换；服务端激活尽力而为
    }
    await activateSubscription(id);
  };

  const fetchSubsState = async () => {
    let data;
    try {
      const response = await fetch('/api/mihomo/subs', {
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (response.status === 403) {
        showAccessNote('订阅管理仅管理员可用，当前为演示模式。');
        syncDemo();
        return;
      }
      if (response.status === 401) {
        showAccessNote('请先登录后再使用订阅管理。');
        syncDemo();
        return;
      }
      if (!response.ok) return;
      data = await response.json();
    } catch {
      return; // 未登录或网络失败：安静留在演示模式
    }
    if (!data || !Array.isArray(data.subs)) return;
    subscriptions = data.subs.filter((item) => item && typeof item.id === 'string' && typeof item.url === 'string');
    selectedId = typeof data.activeId === 'string' ? data.activeId : null;
    renderRail();
    showSelected();
    if (selectedId) await activateSubscription(selectedId);
    else syncDemo();
  };

  const deleteSelected = async () => {
    if (!selectedId) return;
    const id = selectedId;
    let data = null;
    try {
      const response = await fetch(`/api/mihomo/subs/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) return;
      data = await response.json().catch(() => null);
    } catch {
      return;
    }
    subscriptions = subscriptions.filter((item) => item.id !== id);
    const nextActive = data && typeof data.activeId === 'string' ? data.activeId : null;
    if (nextActive && subscriptions.some((item) => item.id === nextActive)) {
      select(nextActive);
      await activateSubscription(nextActive);
    } else {
      selectedId = null;
      renderRail();
      showSelected();
      backToDemo();
    }
  };
  const openForm = () => {
    if (accessDenied) return;
    if (formOpening || !form.hidden) {
      input.focus();
      return;
    }
    const dissolve = subscriptions.length === 0 && !emptyPrompt.hidden;
    clearImportTransition();
    selectedRow.hidden = true;
    form.hidden = false;
    formOpening = true;
    input.disabled = false;
    syncDemo();
    input.focus();
    input.select();
    if (dissolve && !demoReduce.matches && !document.hidden && pageActive) {
      emptyPrompt.hidden = false;
      animateImport(form, [{ opacity: 0 }, { opacity: 0 }], PROMPT_DURATION);
      animateImport(emptyPrompt, [
        { opacity: 1, transform: 'scale(1)', filter: 'blur(0px)' },
        { opacity: 0, transform: 'scale(1.18)', filter: 'blur(7px)' },
      ], PROMPT_DURATION);
      importTimer = window.setTimeout(() => {
        importTimer = null;
        for (const animation of importAnimations) animation.cancel();
        importAnimations.clear();
        revealInput();
      }, PROMPT_DURATION);
      notifyLayout();
      return;
    }
    revealInput();
  };
  addButton.addEventListener('click', openForm);
  importButton.addEventListener('click', openForm);
  const showFormError = (content) => {
    if (!content) {
      formError.hidden = true;
      formError.replaceChildren();
      return;
    }
    if (typeof content === 'string') {
      formError.textContent = content;
    } else {
      formError.replaceChildren(...content);
    }
    formError.hidden = false;
  };

  const showAccessNote = (text) => {
    accessDenied = true;
    accessNote.textContent = text;
    accessNote.hidden = false;
    addButton.disabled = true;
    addButton.setAttribute('aria-disabled', 'true');
    importButton.disabled = true;
    importButton.setAttribute('aria-disabled', 'true');
    input.disabled = true;
    form.hidden = true;
  };

  const exitNaming = () => {
    namingSub = null;
    input.placeholder = '粘贴订阅链接';
    input.setAttribute('aria-label', '订阅链接');
  };

  const submitSubscription = async () => {
    if (accessDenied) return;
    // 命名阶段：同一个输入框、同一个回车，语义换成确认名字。
    if (namingSub) {
      const sub = namingSub;
      const name = input.value.trim();
      if (!name) {
        showFormError('总得起个名字吧');
        input.focus();
        return;
      }
      input.disabled = true;
      try {
        const response = await fetch(`/api/mihomo/subs/${encodeURIComponent(sub.id)}/rename`, {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ name }),
          signal: AbortSignal.timeout(10000),
        });
        const data = await response.json().catch(() => null);
        if (!response.ok) {
          showFormError(data?.error?.message ?? `命名失败（HTTP ${response.status}）`);
          return;
        }
        if (data?.sub?.name) sub.name = data.sub.name;
      } catch {
        showFormError('命名失败：网络不可达');
        return;
      } finally {
        input.disabled = false;
      }
      // 名字落定才入列、才选它上墙；先退出命名阶段，
      // 否则 closeForm 会把这条当成「Esc 放弃的半成品」删掉
      if (!subscriptions.some((item) => item.id === sub.id)) subscriptions.push(sub);
      exitNaming();
      renderRail();
      closeForm();
      void chooseSubscription(sub.id);
      return;
    }
    const url = input.value.trim();
    if (!url) {
      input.focus();
      return;
    }
    input.disabled = true;
    showFormError(null);
    try {
      const response = await fetch('/api/mihomo/subs', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url }),
        signal: AbortSignal.timeout(20000),
      });
      const data = await response.json().catch(() => null);
      if (!response.ok) {
        if (response.status === 401) {
          const link = document.createElement('a');
          link.href = '/login';
          link.textContent = '登录';
          showFormError(['还没登录，先 ', link, ' 再导入订阅。']);
        } else {
          showFormError(data?.error?.message ?? `导入失败（HTTP ${response.status}）`);
        }
        return;
      }
      const sub = data?.sub;
      if (!sub || typeof sub.id !== 'string') {
        showFormError('导入失败：响应不完整');
        return;
      }
      showFormError(null);
      // 名字不录不加：订阅暂不入列、不上墙，起好名才算数；
      // 这个阶段按 Esc 会被 closeForm 删掉服务器上这条半成品。
      namingSub = sub;
      input.value = '';
      input.placeholder = '起个名吧';
      input.setAttribute('aria-label', '订阅名称');
    } catch {
      showFormError('导入失败：网络不可达');
    } finally {
      input.disabled = false;
      if (!form.hidden) input.focus();
    }
  };
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    void submitSubscription();
  });
  // 命名阶段的放弃：把服务器上那条未命名的半成品删掉，左列不留痕
  const discardSubscription = async (id) => {
    try {
      const response = await fetch(`/api/mihomo/subs/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) return;
      subscriptions = subscriptions.filter((item) => item.id !== id);
    } catch {
      // 留在服务器也无妨：本地从未入列，刷新后台账以服务器为准
    }
  };

  const closeForm = () => {
    const pending = namingSub;
    clearImportTransition();
    // 命名阶段按 Esc：整个导入作废——名字不录不加
    exitNaming();
    input.value = '';
    showFormError(null);
    form.hidden = true;
    showSelected();
    syncDemo();
    notifyLayout();
    addButton.focus();
    if (pending) void discardSubscription(pending.id);
  };
  input.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    closeForm();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || (!formOpening && form.hidden)) return;
    event.preventDefault();
    closeForm();
  });
  window.addEventListener('mihomo:columns', (event) => {
    const next = event.detail;
    if (next !== 2 && next !== 3) return;
    requestedColumnCount = next;
    if (demoNodes.length && next !== columnCount) arrangeNodes(next);
  });
  document.addEventListener('visibilitychange', () => {
    syncDemoAnimation();
    settleImportTransition();
    if (!document.hidden && wallMode === 'live') void refreshLiveMetrics();
  });
  // 巡测 15 分钟一轮，页面 60s 轻拉一次保持新鲜
  window.setInterval(() => {
    if (wallMode === 'live' && !document.hidden) void refreshLiveMetrics();
  }, 60_000);
  demoReduce.addEventListener('change', () => { syncDemoAnimation(); settleImportTransition(); });
  window.addEventListener('pagehide', () => { pageActive = false; syncDemoAnimation(); settleImportTransition(); });
  window.addEventListener('pageshow', () => { pageActive = true; syncDemoAnimation(); });
  subDelete.addEventListener('click', () => { void deleteSelected(); });
  renderRail();
  syncDemo();
  notifyLayout();
  loadWords().catch((error) => console.error('[mihomo] 节点演示未启动', error));
  void fetchSubsState();
})();

// 卡片中心、宽高由同一时钟推进，resize 只改目标，不重置当前位置或速度。
// 订阅列贴卡时直接跟随；吸附点切换单独计时，停在左侧后固定为 7px。
(() => {
  'use strict';

  const stage = document.querySelector('.mihomo-stage');
  const windowEl = document.querySelector('.mihomo-window');
  const cardEl = windowEl?.querySelector('.mihomo-card');
  const bodyEl = document.getElementById('mihomo-body');
  const railEl = document.querySelector('.mihomo-rail');
  const demoTrack = document.getElementById('mihomo-demo-track');
  const groupsRailEl = document.querySelector('.mihomo-groups-rail');
  if (!stage || !windowEl || !cardEl || !bodyEl || !railEl || !groupsRailEl || !demoTrack) return;
  const viewport = demoTrack.parentElement;
  const demoColumns = [...demoTrack.children];

  const MIN_WIDTH = 320;
  const MAX_WIDTH = 680;
  const MIN_NODE_COLUMN_WIDTH = 148;
  const PARK_LEFT = 7;
  const OMEGA = Math.sqrt(80);
  const DOCK_DURATION = 340;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const axis = () => ({ value: 0, velocity: 0, target: 0 });
  const motion = {
    x: axis(), y: axis(), width: axis(), height: axis(), gap: axis(), columnWidth: axis()
  };

  let stageLeft = 0;
  let stageTop = 0;
  let railWidth = 0;
  let groupsRailWidth = 0;
  let docked = null;
  let dockProgress = 0;
  let dockFrom = 0;
  let dockStarted = 0;
  let dockAnimating = false;
  let ready = false;
  let raf = null;
  let last = 0;
  let needsMeasure = false;
  let measuring = false;
  let viewportMaxHeight = null;
  const observedSizes = new WeakMap();

  const pixels = (value) => parseFloat(value) || 0;

  const setDocked = (next) => {
    if (docked === next) return;
    docked = next;
    stage.toggleAttribute('data-squeezed', next);
    if (!ready || reduce.matches) {
      dockProgress = next ? 1 : 0;
      dockAnimating = false;
      return;
    }
    dockFrom = dockProgress;
    dockStarted = performance.now();
    dockAnimating = true;
  };

  const measureHeight = () => {
    const cs = getComputedStyle(cardEl);
    const stageStyle = getComputedStyle(stage);
    const insets = pixels(cs.paddingTop) + pixels(cs.paddingBottom)
      + pixels(cs.borderTopWidth) + pixels(cs.borderBottomWidth);
    // 先独立限制列表视口，再测自然内容；不能用已裁切的高度反推下次上限。
    const availableHeight = stage.clientHeight
      - pixels(stageStyle.paddingTop) - pixels(stageStyle.paddingBottom);
    const maxHeight = Math.max(0, Math.min(224, availableHeight - insets - 54));
    if (viewportMaxHeight !== maxHeight) {
      viewport.style.maxHeight = `${maxHeight}px`;
      viewportMaxHeight = maxHeight;
    }
    motion.height.target = bodyEl.getBoundingClientRect().height + insets;
  };

  const measure = () => {
    const cs = getComputedStyle(stage);
    const rect = stage.getBoundingClientRect();
    const left = pixels(cs.paddingLeft);
    const right = pixels(cs.paddingRight);
    const top = pixels(cs.paddingTop);
    const bottom = pixels(cs.paddingBottom);
    const availableWidth = Math.max(0, stage.clientWidth - left - right);
    const availableHeight = Math.max(0, stage.clientHeight - top - bottom);

    stageLeft = rect.left + stage.clientLeft;
    stageTop = rect.top + stage.clientTop;
    motion.x.target = left + availableWidth / 2;
    motion.y.target = top + availableHeight / 2;
    motion.width.target = Math.max(MIN_WIDTH, Math.min(MAX_WIDTH, availableWidth));
    motion.gap.target = Math.min(19, Math.max(5, document.documentElement.clientWidth * 0.015 - 2));
    railWidth = railEl.getBoundingClientRect().width;
    groupsRailWidth = groupsRailEl.getBoundingClientRect().width;
    const cardStyle = getComputedStyle(cardEl);
    const contentWidth = Math.max(0,
      motion.width.target
      - pixels(cardStyle.paddingLeft) - pixels(cardStyle.paddingRight)
      - pixels(cardStyle.borderLeftWidth) - pixels(cardStyle.borderRightWidth)
      - Math.max(0, viewport.offsetWidth - viewport.clientWidth)
    );
    const columnGap = pixels(getComputedStyle(demoTrack).columnGap);
    const columnCount = contentWidth >= MIN_NODE_COLUMN_WIDTH * 3 + columnGap * 2 ? 3 : 2;
    // 重排期间列宽跟随已接纳的列数；反向请求留到本轮收尾再一起切换。
    const activeColumns = Number(demoTrack.dataset.columns) || 2;
    motion.columnWidth.target = (contentWidth - columnGap * (activeColumns - 1)) / activeColumns;
    window.dispatchEvent(new CustomEvent('mihomo:columns', { detail: columnCount }));
    measureHeight();
    setDocked(availableWidth <= MAX_WIDTH);
  };

  const render = () => {
    const left = motion.x.value - motion.width.value / 2;
    const top = motion.y.value - motion.height.value / 2;
    windowEl.style.width = `${motion.width.value}px`;
    windowEl.style.height = `${motion.height.value}px`;
    windowEl.style.transform = `translate3d(${left}px, ${top}px, 0)`;
    for (const column of demoColumns) column.style.width = `${motion.columnWidth.value}px`;

    const attached = stageLeft + left - motion.gap.value - railWidth;
    const railLeft = dockProgress === 1
      ? PARK_LEFT
      : attached + (PARK_LEFT - attached) * dockProgress;
    const railTop = stageTop + top;
    railEl.style.transform = `translate3d(${railLeft}px, ${railTop}px, 0)`;
    railEl.style.setProperty('--mihomo-rail-top', `${railTop}px`);

    // 右侧分组列：宽布局吸附卡片右缘外一个 gap；
    // 竖屏（dockProgress=1）时居中在小窗右缘与屏幕右缘之间，与左列对称。
    const windowRight = stageLeft + left + motion.width.value;
    const screenRight = window.innerWidth;
    const attachedRight = windowRight + motion.gap.value;
    const parkedRight = windowRight + (screenRight - windowRight) / 2 - groupsRailWidth / 2;
    const groupsRailLeft = dockProgress === 1
      ? parkedRight
      : attachedRight + (parkedRight - attachedRight) * dockProgress;
    groupsRailEl.style.transform = `translate3d(${groupsRailLeft}px, ${railTop}px, 0)`;
    groupsRailEl.style.setProperty('--mihomo-rail-top', `${railTop}px`);
    // 外层定高负责裁切，内层 100% 高度负责滚动；两者跟随同一高度弹簧。
    groupsRailEl.style.height = `${Math.max(0, motion.height.value)}px`;
  };

  const advance = (spring, dt) => {
    const delta = spring.value - spring.target;
    const b = spring.velocity + OMEGA * delta;
    const decay = Math.exp(-OMEGA * dt);
    spring.value = spring.target + (delta + b * dt) * decay;
    spring.velocity = (b - OMEGA * (delta + b * dt)) * decay;
    if (Math.abs(spring.value - spring.target) < 0.05 && Math.abs(spring.velocity) < 0.5) {
      spring.value = spring.target;
      spring.velocity = 0;
      return false;
    }
    return true;
  };

  const tick = (now) => {
    flushMeasure();
    const dt = Math.max(0, (now - last) / 1000);
    last = now;
    let moving = false;
    for (const spring of Object.values(motion)) {
      if (advance(spring, dt)) moving = true;
    }

    if (dockAnimating) {
      const t = Math.min(1, Math.max(0, (now - dockStarted) / DOCK_DURATION));
      const eased = t * t * (3 - 2 * t);
      dockProgress = dockFrom + ((docked ? 1 : 0) - dockFrom) * eased;
      if (t === 1) {
        dockProgress = docked ? 1 : 0;
        dockAnimating = false;
      }
    }

    render();
    raf = moving || dockAnimating || needsMeasure ? requestAnimationFrame(tick) : null;
  };

  const snap = () => {
    if (raf !== null) cancelAnimationFrame(raf);
    raf = null;
    windowEl.style.width = `${motion.width.target}px`;
    for (const column of demoColumns) column.style.width = `${motion.columnWidth.target}px`;
    measureHeight();
    for (const spring of Object.values(motion)) {
      spring.value = spring.target;
      spring.velocity = 0;
    }
    dockProgress = docked ? 1 : 0;
    dockAnimating = false;
    render();
  };

  const flushMeasure = () => {
    if (measuring) return;
    measuring = true;
    // 接纳列数会同步通知布局；在同一次测量中合并，避免事件重入。
    while (needsMeasure) {
      needsMeasure = false;
      measure();
    }
    measuring = false;
  };
  const update = () => {
    needsMeasure = true;
    if (measuring) return;
    if (reduce.matches) {
      flushMeasure();
      snap();
      return;
    }
    if (raf !== null) return;
    last = performance.now();
    raf = requestAnimationFrame(tick);
  };

  needsMeasure = true;
  flushMeasure();
  snap();
  windowEl.setAttribute('data-positioned', '');
  ready = true;

  window.addEventListener('resize', update, { passive: true });
  window.addEventListener('mihomo:layout', update);
  reduce.addEventListener('change', update);
  if ('ResizeObserver' in window) {
    const observer = new ResizeObserver((entries) => {
      let changed = false;
      for (const entry of entries) {
        const { width, height } = entry.contentRect;
        const previous = observedSizes.get(entry.target);
        observedSizes.set(entry.target, { width, height });
        if (!previous || previous.height !== height
            || ((entry.target === stage || entry.target === railEl || entry.target === groupsRailEl)
              && previous.width !== width)) {
          changed = true;
        }
      }
      if (changed) update();
    });
    observer.observe(stage);
    observer.observe(bodyEl);
    observer.observe(demoTrack.parentElement);
    observer.observe(railEl);
    observer.observe(groupsRailEl);
  }
})();

// 底部流量坐标轴
// API：window.dispatchEvent(new CustomEvent('mihomo:traffic', {
//   detail: { running: true, bytesPerSecond: 1024 }
// })); 只接受布尔 running 与非负有限数值；缺失/非法样本整笔忽略。
// 最后有效速率保持到下一笔；false/0 立即清空曲线，暂停期间不补走时间。
(() => {
  'use strict';

  const chart = document.getElementById('mihomo-traffic');
  const svg = document.getElementById('mihomo-traffic-svg');
  if (!chart || !svg) return;
  const baseline = document.getElementById('mihomo-traffic-baseline');
  const highlight = document.getElementById('mihomo-traffic-highlight');
  const upright = document.getElementById('mihomo-traffic-y-line');
  const xTicks = document.getElementById('mihomo-traffic-x-ticks');
  const tickBounds = document.getElementById('mihomo-traffic-tick-bounds');
  const trendBounds = document.getElementById('mihomo-traffic-trend-bounds');
  const trend = document.getElementById('mihomo-traffic-trend');
  const ink = document.getElementById('mihomo-traffic-ink');
  const sweepStops = ink ? [...ink.querySelectorAll('.mihomo-traffic-sweep-stop')] : [];
  const arrow = document.getElementById('mihomo-traffic-arrow');
  const readout = document.getElementById('mihomo-traffic-value');
  const yTicks = [...svg.querySelectorAll('.mihomo-traffic-y-tick')].map((element) => ({
    element, label: element.querySelector('text'), text: ''
  }));
  if (!baseline || !highlight || !upright || !xTicks || !tickBounds
      || !trendBounds || !trend || !ink || sweepStops.length !== 5
      || !arrow || !readout || yTicks.length !== 4) return;

  const SPEED = 18;
  const SPACING = 38;
  const PERIOD = SPACING * 4;
  const MAX_POINTS = 96;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const tickPool = [];
  const history = [];
  const range = { value: 4, target: 4, step: 1, lowSince: null };
  const units = ['B', 'Kb', 'Mb', 'Gb', 'Tb', 'Pb', 'Eb'];
  const pace = { ratio: 0.71, phase: Math.random() * Math.PI * 2 };
  const glow = { energy: 0, phase: 0, lift: null };
  const sweepPainted = sweepStops.map(() => ({ offset: null, opacity: null }));
  const follower = {
    x: 0, y: 0, width: 36, height: 14, text: '', ready: false,
    direction: 'flat', pending: 'flat', since: 0, changed: 0, slope: 0,
    side: 'upper-left', nextChoice: 0, targetX: 0, targetY: 0,
    paintedX: null, paintedY: null,
  };
  let width = 0;
  let height = 0;
  let baselineY = 0;
  let flatY = 0;
  let topY = 10;
  let tip = 0;
  let tipY = 0;
  let tipVelocity = 0;
  let returnVelocity = 0;
  let tipRatio = 0.71;
  let flowBias = 0;
  let running = false;
  let bytesPerSecond = 0;
  let value = 0;
  let clock = 0;
  let phase = 0;
  let sampleEvery = 0.25;
  let sampledAt = -Infinity;
  let pageActive = true;
  let raf = null;
  let last = null;
  let flatDrawing = null;

  const clamp = (number, min, max) => Math.max(min, Math.min(max, number));
  const number = (value) => Number(value.toFixed(2));
  const drawable = () => pageActive && !document.hidden && width > 0 && height > 0;
  const flat = () => !running || bytesPerSecond === 0;
  const sampleX = (point) => point.x - (clock - point.time) * SPEED;
  const yFor = (rate) => flatY - clamp(rate / range.value, 0, 1) * (flatY - topY);

  const niceStep = (value, roundUp) => {
    const power = 10 ** Math.floor(Math.log10(Math.max(1, value)));
    const fraction = value / power;
    const steps = roundUp ? [1, 2, 5, 10] : [10, 5, 2, 1];
    return power * (steps.find((step) => roundUp ? fraction <= step : fraction >= step) || 1);
  };
  const formatRate = (rate, perSecond = false) => {
    const unit = Math.min(units.length - 1, Math.max(0, Math.floor(Math.log2(Math.max(1, rate)) / 10)));
    const scaled = rate / (1024 ** unit);
    return `${Number(scaled.toFixed(scaled < 10 ? 1 : 0))} ${units[unit]}${perSecond ? '/s' : ''}`;
  };
  const syncReadout = () => {
    const text = formatRate(running ? bytesPerSecond : 0, true);
    if (follower.text === text) return;
    follower.text = text;
    readout.textContent = text;
    follower.width = readout.getComputedTextLength() + 4;
    follower.nextChoice = 0;
  };
  const choosePace = () => {
    // 两段不同节奏连续叠加，目标始终在移动，没有追到后等待的驻点。
    pace.ratio = 0.71 + Math.sin(clock * 0.32 + pace.phase) * 0.09
      + Math.sin(clock * 0.49 + pace.phase * 0.63) * 0.012;
  };
  const updateGlow = (dt, previousVelocity) => {
    const speed = Math.abs(tipVelocity);
    const acceleration = dt > 0 ? Math.max(0, speed - Math.abs(previousVelocity)) / dt : 0;
    const energy = clamp(speed / 32 + acceleration / 100, 0, 1);
    glow.energy += (energy - glow.energy) * (1 - Math.exp(-dt / 0.8));
    glow.phase = (glow.phase + dt * (0.85 + glow.energy * 2.4)) % (Math.PI * 2);
  };
  const paintGlow = () => {
    const progress = glow.phase / (Math.PI * 2);
    const head = tip / Math.max(1, width);
    // 脉冲朝左（往回扫）：progress 递增时亮带从线头向回退。
    const center = head * (1.08 - progress * 0.3);
    const radius = head * 0.07;
    const envelope = Math.sin(Math.PI * progress) ** 2;
    const strength = reduce.matches ? 0 : envelope * (0.55 + glow.energy * 0.4);
    const lift = `${Math.round(strength * 100)}%`;
    if (lift !== glow.lift) {
      ink.style.setProperty('--traffic-sweep-lift', lift);
      glow.lift = lift;
    }
    // 亮带只改变原细线的颜色与亮度；两端回到原渐变，扫光循环处自然收淡。
    for (let index = 0; index < sweepStops.length; index += 1) {
      const spread = (index - 2) / 2;
      const offset = Number(clamp(center + radius * spread, 0.36, 1).toFixed(4));
      const base = 0.75 + (offset - 0.36) / 0.64 * 0.2;
      const opacity = Number((base + (1 - base) * strength * (1 - Math.abs(spread))).toFixed(4));
      const painted = sweepPainted[index];
      if (offset !== painted.offset) {
        sweepStops[index].setAttribute('offset', offset);
        painted.offset = offset;
      }
      if (opacity !== painted.opacity) {
        sweepStops[index].setAttribute('stop-opacity', opacity);
        painted.opacity = opacity;
      }
    }
  };
  const updateRange = () => {
    let peak = flat() ? 0 : Math.max(value, bytesPerSecond);
    if (!flat()) for (const point of history) peak = Math.max(peak, point.value);
    // 保留顶部余量；极端有限输入也不让乘法溢出。
    const padded = Math.min(peak, Number.MAX_VALUE / 16) * 1.25;
    const target = niceStep(Math.max(1, padded / 4), true) * 4;
    if (flat() || target > range.target) {
      range.target = target;
      range.lowSince = null;
    } else if (target < range.target && padded < range.target * 0.35) {
      if (range.lowSince === null) range.lowSince = clock;
      if (clock - range.lowSince >= 4) range.target = target;
    } else {
      range.lowSince = null;
    }
  };

  const trendSlope = () => {
    if (flat()) return 0;
    let near = null;
    let far = null;
    for (let index = history.length - 1; index >= 0; index -= 1) {
      const point = history[index];
      const distance = tip - sampleX(point);
      if (distance < 8) continue;
      if (!near) near = point;
      far = point;
      if (distance >= 42 || clock - point.time >= 2.4) break;
    }
    if (!far) return 0;
    const distance = tip - sampleX(far);
    const average = (yFor(far.value) - tipY) / Math.max(12, distance);
    const recent = near ? (yFor(near.value) - tipY) / Math.max(12, tip - sampleX(near)) : average;
    return clamp(average * 0.55 + recent * 0.45, -2, 2);
  };
  const updateDirection = (dt, snap = false) => {
    const slope = trendSlope();
    follower.slope = snap ? slope : follower.slope + (slope - follower.slope) * (1 - Math.exp(-dt / 0.32));
    const threshold = follower.direction === 'flat' ? 0.09 : 0.045;
    const direction = follower.slope > threshold ? 'up' : follower.slope < -threshold ? 'down' : 'flat';
    if (snap) {
      follower.direction = direction;
      follower.pending = direction;
      follower.since = clock;
      follower.changed = clock;
      return;
    }
    if (follower.pending !== direction) {
      follower.pending = direction;
      follower.since = clock;
    }
    if (direction !== follower.direction && clock - follower.since >= 0.28 && clock - follower.changed >= 0.7) {
      follower.direction = direction;
      follower.changed = clock;
      follower.nextChoice = 0;
    }
  };
  const labelCandidates = () => {
    const half = follower.width / 2;
    const drift = clamp(tipVelocity * 0.04, -1, 2);
    const left = tip - half - 6 - drift;
    const upper = tipY - 13;
    const lower = tipY + 14;
    const positions = [
      { side: 'upper-left', x: left, y: upper },
      { side: 'lower-left', x: left, y: lower },
    ];
    const order = follower.direction === 'down'
      ? ['lower-left', 'upper-left'] : ['upper-left', 'lower-left'];
    const marginY = follower.height / 2 + 4;
    for (const position of positions) {
      let score = order.indexOf(position.side) * 12;
      const x = position.x;
      const y = clamp(position.y, marginY, Math.max(marginY, baselineY - marginY - 3));
      score += Math.abs(y - position.y) * 3;
      if (y !== position.y) score += 160;
      position.x = x;
      position.y = y;
      // 只检查头部附近的有限线段，避开文字框及其四周余量。
      let previous = { x: tip, y: tipY };
      for (let index = history.length - 1, checked = 0; index >= 0 && checked < 12; index -= 1, checked += 1) {
        const point = history[index];
        const current = { x: sampleX(point), y: yFor(point.value) };
        const dx = previous.x - current.x;
        const dy = previous.y - current.y;
        const t = clamp(((x - current.x) * dx + (y - current.y) * dy) / Math.max(1, dx * dx + dy * dy), 0, 1);
        const distanceX = Math.abs(current.x + dx * t - x) - half;
        const distanceY = Math.abs(current.y + dy * t - y) - follower.height / 2;
        if (distanceX < 6 && distanceY < 5) score += 48;
        previous = current;
        if (current.x < x - half - 30) break;
      }
      if (position.side === follower.side) score -= 5;
      position.score = score;
    }
    return positions;
  };
  const updateFollower = (dt = 0, snap = false) => {
    updateDirection(dt, snap);
    const positions = labelCandidates();
    let selected = positions.find((position) => position.side === follower.side);
    if (snap || clock >= follower.nextChoice) {
      selected = positions.reduce((best, position) => position.score < best.score ? position : best);
      follower.side = selected.side;
      follower.nextChoice = clock + 0.45;
    }
    follower.targetX = selected.x;
    follower.targetY = selected.y;
    if (snap || !follower.ready) {
      follower.x = selected.x;
      follower.y = selected.y;
      follower.ready = true;
    } else {
      follower.x += (selected.x - follower.x) * (1 - Math.exp(-dt / 0.1));
      follower.y += (selected.y - follower.y) * (1 - Math.exp(-dt / 0.28));
    }
    follower.y = clamp(follower.y, follower.height / 2 + 2, Math.max(follower.height / 2 + 2, baselineY - follower.height / 2 - 3));
  };
  const paintFollower = () => {
    const x = number(follower.x);
    const y = number(follower.y);
    if (x === follower.paintedX && y === follower.paintedY) return;
    readout.setAttribute('transform', `translate(${x} ${y})`);
    follower.paintedX = x;
    follower.paintedY = y;
  };

  const record = (force = false) => {
    if (flat() || (!force && clock - sampledAt < sampleEvery)) return;
    // 回退/减弱动态时去掉头部之后的样本，留下的历史仍以恒定时间速度左移。
    while (history.length && sampleX(history[history.length - 1]) >= tip) history.pop();
    history.push({ time: clock, x: tip, value });
    sampledAt = clock;
    while (history.length > MAX_POINTS - 3
        || (history.length > 1 && sampleX(history[1]) < 0)) history.shift();
  };
  const settle = () => {
    value = flat() ? 0 : bytesPerSecond;
    tipRatio = clamp(pace.ratio + flowBias, 0.57, 0.85);
    tip = width * tipRatio;
    tipVelocity = 0;
    returnVelocity = 0;
    updateRange();
    range.value = range.target;
    tipY = flat() ? flatY : yFor(value);
    syncReadout();
    updateFollower(0, true);
  };
  const advance = (now) => {
    const dt = last === null ? 0 : Math.max(0, (now - last) / 1000);
    last = now;
    clock += dt;
    phase = (phase + dt * SPEED) % PERIOD;
    if (reduce.matches) {
      settle();
    } else {
      choosePace();
      flowBias *= Math.exp(-dt / 3);
      tipRatio = clamp(pace.ratio + flowBias, 0.57, 0.85);
      value = flat() ? 0 : value + (bytesPerSecond - value) * (1 - Math.exp(-dt / 0.55));
      const delta = width * tipRatio - tip;
      const targetVelocity = clamp(delta / (delta > 0 ? 0.9 : 1.5), -SPEED * 0.72, 52);
      const previousVelocity = tipVelocity;
      tipVelocity += (targetVelocity - tipVelocity) * (1 - Math.exp(-dt / 0.45));
      tip += tipVelocity * dt;
      // 超出右侧活动区时额外柔和回收，整段历史与数字一起跟回。
      const overflow = Math.max(0, tip - width * 0.85);
      const recoveryB = returnVelocity + 8 * overflow;
      const recoveryDecay = Math.exp(-8 * dt);
      const remaining = (overflow + recoveryB * dt) * recoveryDecay;
      returnVelocity = Math.min(0, (returnVelocity - 8 * recoveryB * dt) * recoveryDecay);
      const shift = Math.min(0, remaining - overflow);
      if (shift !== 0) {
        tip += shift;
        follower.x += shift;
        for (const point of history) point.x += shift;
      }
      updateGlow(dt, previousVelocity);
      record();
      updateRange();
      range.value += (range.target - range.value) * (1 - Math.exp(-dt / 0.7));
      const targetY = flat() ? flatY : yFor(value);
      tipY += (targetY - tipY) * (1 - Math.exp(-dt / 0.22));
      updateFollower(dt);
    }
  };

  const roundedPath = (points) => {
    let path = `M ${number(points[0].x)} ${number(points[0].y)}`;
    for (let index = 1; index < points.length - 1; index += 1) {
      const previous = points[index - 1];
      const point = points[index];
      const next = points[index + 1];
      const mix = Math.min(0.2, 4 / Math.max(1,
        Math.hypot(point.x - previous.x, point.y - previous.y),
        Math.hypot(next.x - point.x, next.y - point.y)));
      const beforeX = point.x + (previous.x - point.x) * mix;
      const beforeY = point.y + (previous.y - point.y) * mix;
      const afterX = point.x + (next.x - point.x) * mix;
      const afterY = point.y + (next.y - point.y) * mix;
      path += ` L ${number(beforeX)} ${number(beforeY)} Q ${number(point.x)} ${number(point.y)}`
        + ` ${number(afterX)} ${number(afterY)}`;
    }
    const end = points[points.length - 1];
    return `${path} L ${number(end.x)} ${number(end.y)}`;
  };
  const render = () => {
    if (!width || !height) return;
    xTicks.setAttribute('transform', `translate(${-number(phase)} 0)`);
    paintFollower();
    paintGlow();
    const drawing = flat() ? `${width}:${height}:${number(tip)}:${number(tipY)}:${range.value}` : null;
    if (drawing !== null && drawing === flatDrawing) return;
    flatDrawing = drawing;
    range.step = niceStep(Math.max(1, range.value / 4), false);
    yTicks.forEach((tick, index) => {
      const rate = range.step * (index + 1);
      tick.element.setAttribute('transform', `translate(0 ${number(yFor(rate))})`);
      const text = formatRate(rate);
      if (tick.text !== text) { tick.label.textContent = text; tick.text = text; }
    });
    let path;
    if (flat()) {
      path = `M 0 ${number(tipY)} H ${number(tip)}`;
    } else {
      const points = [];
      let previous = { x: 0, y: flatY };
      for (const point of history) {
        const x = sampleX(point);
        const y = yFor(point.value);
        if (x <= 0) { previous = { x, y }; continue; }
        if (x >= tip - 6) break;
        if (!points.length) {
          const fraction = clamp(-previous.x / (x - previous.x), 0, 1);
          points.push({ x: 0, y: previous.y + (y - previous.y) * fraction });
        }
        points.push({ x, y });
      }
      if (!points.length) points.push({ x: 0, y: previous.y });
      points.push({ x: Math.max(0, tip - 6), y: tipY }, { x: tip, y: tipY });
      path = roundedPath(points);
    }
    trend.setAttribute('d', path);
    // 箭头只平移；末端留一小段水平线，任何斜率都保持朝右。
    arrow.setAttribute('transform', `translate(${number(tip)} ${number(tipY)})`);
  };

  const stop = () => {
    if (raf !== null) cancelAnimationFrame(raf);
    raf = null;
  };
  const tick = (now) => {
    raf = null;
    if (!drawable() || reduce.matches) return;
    advance(now);
    render();
    raf = requestAnimationFrame(tick);
  };
  const sync = () => {
    if (!drawable()) { stop(); last = null; return; }
    if (reduce.matches) { stop(); return; }
    if (raf === null) {
      if (last === null) last = performance.now();
      raf = requestAnimationFrame(tick);
    }
  };
  const resume = () => {
    last = null;
    if (drawable()) {
      last = performance.now();
      if (reduce.matches) { settle(); record(true); }
      render();
    }
    sync();
  };

  const measure = (entries) => {
    const rect = entries?.[0]?.contentRect || chart.getBoundingClientRect();
    const nextWidth = Math.max(0, rect.width);
    const nextHeight = Math.max(0, rect.height);
    if (nextWidth === width && nextHeight === height) return;
    const initial = width === 0;
    if (initial) tip = nextWidth * tipRatio;
    width = nextWidth;
    height = nextHeight;
    baselineY = Math.max(8, height - 8);
    flatY = baselineY - 8;
    topY = Math.min(10, flatY);
    sampleEvery = Math.max(0.25, width * 0.85 / SPEED / (MAX_POINTS - 6));
    svg.setAttribute('viewBox', `0 0 ${Math.max(1, width)} ${Math.max(1, height)}`);
    baseline.setAttribute('d', `M -5 ${baselineY} H ${width}`);
    highlight.setAttribute('d', `M -5 ${baselineY - 0.6} H ${width}`);
    upright.setAttribute('d', `M 0 ${topY - 5} V ${baselineY + 5}`);
    tickBounds.setAttribute('y', baselineY - 6);
    tickBounds.setAttribute('width', width);
    tickBounds.setAttribute('height', 12);
    trendBounds.setAttribute('width', width);
    trendBounds.setAttribute('height', height + 16);
    const count = Math.ceil(width / SPACING) + 5;
    // 节点池仅在尺寸变化时扩充；动画帧只移动整个刻度组。
    while (tickPool.length < count) {
      const element = document.createElementNS('http://www.w3.org/2000/svg', 'line');
      const index = tickPool.length;
      if (index % 4 === 0) element.setAttribute('class', 'mihomo-traffic-x-major');
      element.setAttribute('x1', index * SPACING);
      element.setAttribute('x2', index * SPACING);
      xTicks.appendChild(element);
      tickPool.push(element);
    }
    tickPool.forEach((element, index) => {
      element.style.display = index < count ? '' : 'none';
      element.setAttribute('y1', baselineY);
      element.setAttribute('y2', baselineY - (index % 4 === 0 ? 5 : 2.5));
    });
    syncReadout();
    if (initial) {
      tipY = flat() ? flatY : yFor(value);
      updateFollower(0, true);
    }
    if (reduce.matches) settle();
    render();
    sync();
  };

  window.addEventListener('mihomo:traffic', (event) => {
    const detail = event.detail;
    if (!detail || typeof detail.running !== 'boolean'
        || typeof detail.bytesPerSecond !== 'number' || !Number.isFinite(detail.bytesPerSecond)
        || detail.bytesPerSecond < 0) return;
    const visible = drawable();
    if (visible && !reduce.matches) advance(performance.now());
    const previous = running ? bytesPerSecond : 0;
    running = detail.running;
    bytesPerSecond = detail.bytesPerSecond;
    const next = running ? bytesPerSecond : 0;
    const change = (next - previous) / Math.max(1, next, previous);
    flowBias = clamp(change * 0.045, -0.045, 0.045);
    if (flat()) { value = 0; history.length = 0; sampledAt = -Infinity; }
    syncReadout();
    updateRange();
    if (visible) {
      if (reduce.matches) settle();
      record(reduce.matches || !history.length);
      render();
    }
    sync();
  });
  document.addEventListener('visibilitychange', resume);
  reduce.addEventListener('change', resume);
  window.addEventListener('pagehide', () => { pageActive = false; sync(); });
  window.addEventListener('pageshow', () => { pageActive = true; resume(); });
  if (typeof ResizeObserver === 'function') {
    const observer = new ResizeObserver(measure);
    observer.observe(chart);
  } else {
    window.addEventListener('resize', () => measure());
  }
  measure();
})();
