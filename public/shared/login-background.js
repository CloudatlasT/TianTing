(() => {
  const BATCH_INTERVAL = 3000;
  const TRANSITION_DURATION = 2000;
  // 涂抹点灯：以指针为圆心的作用半径；核心区内必亮，边缘按平方衰减概率亮起；
  // 消散计时在抬笔后统一开始（落笔期间保持全亮）：每颗星在 [PAINTED_HOLD_MIN, PAINTED_HOLD_MAX]
  // 内随机停留后，按与 ambient 灯相同的渐隐动画（TRANSITION_DURATION）错落熄灭
  const PAINT_RADIUS = 27;
  const PAINT_CORE = 0.45;
  const PAINTED_DURATION = 400; // 点亮渐显时长（落笔跟手）
  const PAINTED_HOLD_MIN = 0; // 抬笔后随机停留区间，到点各自开始渐隐
  const PAINTED_HOLD_MAX = 2400;
  const PEN_HOLD = 650; // 程序化离散笔（LoginBackground.paintAt）：每星点亮后各自停留时长（1.3×）
  const PEN_FADE = 2600; // 程序化离散笔的消散时长（1.3× ambient）；零散 ambient 灯不动
  const SCALE_STEPS = [1, 1.2, 2.5, 2.2, 1.5];
  const DAY_START = 7 * 60 + 30;
  const DAY_END = 18 * 60;
  const THEME_STORAGE_KEY = 'avum.theme';
  const DAY_PALETTE = [[201, 75, 85], [182, 106, 34], [47, 142, 115], [71, 121, 185], [134, 97, 179]];
  const THEMES = {
    day: { background: '#F8F4ED', dot: [184, 176, 165] },
    night: { background: '#222222', dot: [102, 102, 102] },
  };

  function timeState(now = new Date()) {
    const minutes = now.getHours() * 60 + now.getMinutes();
    const isDay = minutes >= DAY_START && minutes < DAY_END;
    const boundary = new Date(now);
    if (minutes < DAY_START) boundary.setDate(boundary.getDate() - 1);
    boundary.setHours(isDay ? 7 : 18, isDay ? 30 : 0, 0, 0);
    return {
      theme: isDay ? 'day' : 'night',
      period: boundary.getTime(),
      variant: now.getDate() % 2 ? 'odd' : 'even',
    };
  }

  function paletteColor(phase) {
    const position = ((phase % 1 + 1) % 1) * DAY_PALETTE.length;
    const index = Math.floor(position);
    const amount = position - index;
    const from = DAY_PALETTE[index];
    const to = DAY_PALETTE[(index + 1) % DAY_PALETTE.length];
    return from.map((channel, i) => channel + (to[i] - channel) * amount);
  }

  function easeInOut(value) {
    const target = Math.max(0, Math.min(1, value));
    if (target === 0 || target === 1) return target;
    let low = 0;
    let high = 1;
    let t = target;
    for (let step = 0; step < 12; step++) {
      const x = 3 * (1 - t) ** 2 * t * 0.42 + 3 * (1 - t) * t ** 2 * 0.58 + t ** 3;
      if (x < target) low = t;
      else high = t;
      t = (low + high) / 2;
    }
    return 3 * t ** 2 - 2 * t ** 3;
  }

  // easeInOut 的反解：给定目标不透明度，反推等效的渐显进度。
  // 离散笔续命时用它把"正在渐隐"的星从当前亮度接着点亮，而不是跳回全亮
  function easeInverse(value) {
    const target = Math.max(0, Math.min(1, value));
    if (target === 0 || target === 1) return target;
    let low = 0;
    let high = 1;
    let t = target;
    for (let step = 0; step < 12; step++) {
      if (easeInOut(t) < target) low = t;
      else high = t;
      t = (low + high) / 2;
    }
    return t;
  }

  function coreScale(progress) {
    const position = Math.max(0, Math.min(1, progress)) * (SCALE_STEPS.length - 1);
    const index = Math.min(SCALE_STEPS.length - 2, Math.floor(position));
    return SCALE_STEPS[index] + (SCALE_STEPS[index + 1] - SCALE_STEPS[index]) * easeInOut(position - index);
  }

  const themeStores = new WeakMap();

  function themeStore(view) {
    if (themeStores.has(view)) return themeStores.get(view);
    let storage = null;
    try { storage = view.localStorage; } catch {}
    let preference = null;
    let period = null;

    function read(currentPeriod) {
      const fallback = preference?.period === currentPeriod ? preference : null;
      if (!storage) return fallback;
      let raw;
      try { raw = storage.getItem(THEME_STORAGE_KEY); }
      catch { storage = null; return fallback; }
      let saved;
      try {
        saved = raw === 'day' || raw === 'night'
          ? { theme: raw, period: currentPeriod } : JSON.parse(raw);
      } catch {
        // 存坏的 JSON 清掉，别让每分钟一次的 refresh 反复解析失败
        try { storage.removeItem(THEME_STORAGE_KEY); } catch { storage = null; }
        return null;
      }
      if (saved?.period !== currentPeriod || (saved.theme !== 'day' && saved.theme !== 'night')) return null;
      const valid = { theme: saved.theme, period: currentPeriod };
      if (raw === 'day' || raw === 'night') {
        try { storage.setItem(THEME_STORAGE_KEY, JSON.stringify(valid)); }
        catch { storage = null; }
      }
      return valid;
    }

    function snapshot(reload = false) {
      const current = timeState();
      if (reload || current.period !== period) {
        preference = read(current.period);
        period = current.period;
      }
      return { ...current, theme: preference?.theme || current.theme };
    }

    const store = {
      snapshot,
      toggle() {
        const current = snapshot(true);
        preference = { theme: current.theme === 'day' ? 'night' : 'day', period: current.period };
        try { storage?.setItem(THEME_STORAGE_KEY, JSON.stringify(preference)); }
        catch { storage = null; }
      },
      accepts(event) {
        return (event.key === THEME_STORAGE_KEY || event.key === null)
          && (!event.storageArea || event.storageArea === storage);
      },
    };
    themeStores.set(view, store);
    return store;
  }

  function createThemeController(container, button, onChange) {
    const document = container.ownerDocument;
    const view = document.defaultView;
    const store = themeStore(view);
    let current = store.snapshot(true);
    let timer = null;
    let disposed = false;
    delete container.dataset.ready;
    if (button) delete button.dataset.ready;

    function apply(animate = false) {
      const { theme, variant } = current;
      if (animate) container.dataset.ready = '';
      document.documentElement.dataset.theme = theme;
      document.documentElement.style.colorScheme = theme === 'day' ? 'light' : 'dark';
      container.dataset.theme = theme;
      container.style.setProperty('--star-background', THEMES[theme].background);
      container.style.setProperty('--star-dot-color', `rgb(${THEMES[theme].dot.join(',')})`);
      if (button) {
        if (animate) button.dataset.ready = '';
        button.dataset.theme = theme;
        button.dataset.variant = variant;
        button.setAttribute('aria-pressed', String(theme === 'night'));
        button.title = theme === 'day' ? '切换为夜晚' : '切换为白天';
      }
    }

    function pause() {
      view.clearTimeout(timer);
      timer = null;
    }

    function refresh(reload = false) {
      pause();
      if (disposed) return;
      const next = store.snapshot(reload);
      const changed = current.theme !== next.theme;
      const variantChanged = current.variant !== next.variant;
      current = next;
      if (changed || variantChanged) apply(changed);
      if (changed) onChange();
      if (!document.hidden) timer = view.setTimeout(refresh, 60_000 - Date.now() % 60_000);
    }

    function toggle() {
      if (disposed) return;
      store.toggle();
      refresh();
    }

    function onStorage(event) {
      if (store.accepts(event)) refresh(true);
    }

    apply();
    button?.addEventListener('click', toggle);
    view.addEventListener('storage', onStorage);
    return {
      get theme() { return current.theme; },
      refresh,
      pause,
      destroy() {
        disposed = true;
        pause();
        button?.removeEventListener('click', toggle);
        view.removeEventListener('storage', onStorage);
      },
    };
  }

  function createScene(container) {
    const document = container.ownerDocument;
    const view = document.defaultView;
    const light = document.documentElement.dataset.effects === 'light';
    const margin = light ? 48 : 192;
    // 只留一条边的余量。旧版在左侧多留 max(512, outerWidth-innerWidth)，
    // 容器 fixed 铺满视口，那 700px 画布永远看不到，却按满分辨率逐帧
    // clear + drawImage（16MP × 2 张画布的主要来源）
    const leftMargin = margin;
    const width = Math.max(light ? 0 : 1920, view.screen?.width || 0, view.innerWidth || 0) + leftMargin + margin;
    const height = Math.max(light ? 0 : 1080, view.screen?.height || 0, view.innerHeight || 0) + 2 * margin;
    container.style.width = `${width}px`;
    container.style.height = `${height}px`;
    container.style.left = `${-leftMargin}px`;
    container.style.top = `${-margin}px`;
    return { width, height, light, margin, leftMargin };
  }

  function createStarRenderer(container, scene) {
    const document = container.ownerDocument;
    const view = document.defaultView;
    const style = view.getComputedStyle(container);
    const step = Math.max(1, parseFloat(style.getPropertyValue('--star-step')) || 24);
    const configuredSpeed = parseFloat(style.getPropertyValue('--star-drift-speed'));
    const driftSpeed = Number.isFinite(configuredSpeed) ? Math.max(0, configuredSpeed) : 6;
    const padding = step + 6;
    const width = scene.width + padding * 2;
    const height = scene.height + padding * 2;
    // 8MP 上限（原 16MP）：星点是 0.5px 的点，1080p 上 1.5x 采样已经看不出
    // 差别，两张画布的内存与每帧全量贴图成本却直接减半
    const pixelBudget = scene.light ? 2_000_000 : 8_000_000;
    const ratio = Math.min(view.devicePixelRatio || 1, scene.light ? 1.5 : 2, Math.sqrt(pixelBudget / (width * height)));
    const canvas = document.createElement('canvas');
    canvas.className = 'star-grid';
    canvas.width = Math.ceil(width * ratio);
    canvas.height = Math.ceil(height * ratio);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    canvas.style.left = `${-padding}px`;
    canvas.style.top = `${-padding}px`;
    container.prepend(canvas);
    const context = canvas.getContext('2d');
    const grid = document.createElement('canvas');
    grid.width = canvas.width;
    grid.height = canvas.height;
    const gridContext = grid.getContext('2d');
    if (!context || !gridContext) {
      // 画布数量/显存耗尽时 getContext 可能返回 null：退回静态背景，
      // 不让整页因为一张装饰画布抛异常
      canvas.remove();
      grid.width = grid.height = 0;
      return {
        paint() {}, paintDiscrete() {}, setExclusion() {},
        beginStroke() {}, endStroke() {}, render() {}, destroy() {},
      };
    }
    const glows = new Map();
    const stars = new Map();
    let strokeStars = new Set();
    let paintBuckets = new Map();
    let gridPoints = [];
    let clock = 0;
    let driftCycle = 0;
    let nextBatch = 0;
    let theme = 'night';
    let reducedMotion = false;
    let gridDirty = true;
    let suppressZone = null; // 视口坐标 (vx,vy) → true = ambient 禁区（plove ∞ 图案净空）

    function chooseStars(now) {
      const total = gridPoints.length;
      if (!total) return;
      const count = Math.max(1, Math.round(total * 5 / 108));
      const selected = new Set();
      while (selected.size < count) selected.add(Math.floor(Math.random() * total));
      const keys = new Set();
      for (const index of selected) {
        const { column, row, key } = gridPoints[index];
        if (suppressZone) {
          // 图案净空区不设新 ambient 灯（不然点完就灭，闪个不停）
          const { x, y } = starPosition({ column, row }, clock * driftSpeed / 1000);
          if (suppressZone(x - scene.leftMargin - padding, y - scene.margin - padding)) continue;
        }
        keys.add(key);
        if (!stars.has(key)) {
          const delay = ((row * 18 + column) % 10 + 10) % 10 * 100;
          stars.set(key, { column, row, delay, start: now + delay, end: null });
        }
      }
      for (const [key, star] of stars) {
        if (star.ephemeral) continue; // 涂抹出的临时星不参与 ambient 批次调度
        if (keys.has(key)) star.end = null;
        else if (star.end === null) star.end = now + star.delay;
      }
      nextBatch = now + BATCH_INTERVAL;
    }

    function syncGrid(drift) {
      const halfWidth = scene.width / 2 + padding;
      const halfHeight = scene.height / 2 + padding;
      const span = (halfWidth + halfHeight) / Math.SQRT2;
      const firstRow = Math.ceil((-span - drift) / step - 0.5);
      const lastRow = Math.floor((span - drift) / step - 0.5);
      const visible = new Set();
      gridPoints = [];
      for (let row = firstRow; row <= lastRow; row++) {
        const y = (row + 0.5) * step + drift;
        const left = Math.max(y - halfWidth * Math.SQRT2, -y - halfHeight * Math.SQRT2);
        const right = Math.min(y + halfWidth * Math.SQRT2, -y + halfHeight * Math.SQRT2);
        const firstColumn = Math.ceil(left / step - 0.5);
        const lastColumn = Math.floor(right / step - 0.5);
        for (let column = firstColumn; column <= lastColumn; column++) {
          const key = `${row}:${column}`;
          visible.add(key);
          gridPoints.push({ key, row, column });
        }
      }
      for (const key of stars.keys()) {
        if (!visible.has(key)) stars.delete(key);
      }
      // 涂抹查询用的空间桶：按画布坐标 128px 分桶，随漂移周期重建
      paintBuckets = new Map();
      for (const point of gridPoints) {
        const { x, y } = starPosition(point, drift);
        const bucketKey = `${Math.floor(x / 128)}:${Math.floor(y / 128)}`;
        const bucket = paintBuckets.get(bucketKey);
        if (bucket) bucket.push(point);
        else paintBuckets.set(bucketKey, [point]);
      }
      // 净空巡检：漂进禁区的 ambient 灯就地熄灭（图案星/手画星豁免）
      if (suppressZone) {
        for (const point of gridPoints) {
          const star = stars.get(point.key);
          if (!star || star.ephemeral || star.paint || star.end !== null) continue;
          const { x, y } = starPosition(point, drift);
          if (suppressZone(x - scene.leftMargin - padding, y - scene.margin - padding)) {
            star.end = clock;
          }
        }
      }
      gridDirty = true;
    }

    function paintGrid() {
      gridContext.setTransform(ratio, 0, 0, ratio, 0, 0);
      gridContext.clearRect(0, 0, width, height);
      gridContext.translate(width / 2, height / 2);
      gridContext.rotate(Math.PI / 4);
      gridContext.translate(0, driftCycle * step);
      gridContext.fillStyle = `rgb(${THEMES[theme].dot.join(',')})`;
      gridContext.beginPath();
      for (const point of gridPoints) {
        const x = (point.column + 0.5) * step;
        const y = (point.row + 0.5) * step;
        gridContext.moveTo(x + 0.5, y);
        gridContext.arc(x, y, 0.5, 0, Math.PI * 2);
      }
      gridContext.fill();
      gridDirty = false;
    }

    function glowSprite(color) {
      const key = color.map(Math.round).join(',');
      if (glows.has(key)) return glows.get(key);
      const sprite = document.createElement('canvas');
      sprite.width = Math.ceil(16 * ratio);
      sprite.height = Math.ceil(16 * ratio);
      const spriteContext = sprite.getContext('2d');
      spriteContext.scale(ratio, ratio);
      spriteContext.filter = `blur(${ratio}px)`;
      spriteContext.fillStyle = `rgb(${key})`;
      spriteContext.beginPath();
      spriteContext.arc(8, 8, 2, 0, Math.PI * 2);
      spriteContext.fill();
      if (glows.size >= 2048) glows.delete(glows.keys().next().value);
      glows.set(key, sprite);
      return sprite;
    }

    function flowingColor(x, y) {
      const time = clock / 1000;
      const hue = 180 + 0.16 * (x - 18 * time)
        + 65 * Math.sin((y + 12 * time) / 260)
        + 35 * Math.sin((x + y - 9 * time) / 420);
      return ((hue / 360) % 1 + 1) % 1;
    }

    function starPosition(point, drift) {
      const localX = (point.column + 0.5) * step;
      const localY = (point.row + 0.5) * step + drift;
      const sx = (localX - localY) / Math.SQRT2;
      const sy = (localX + localY) / Math.SQRT2;
      return { x: width / 2 + sx, y: height / 2 + sy };
    }

    /// 涂抹点灯核心：视口坐标 → 画布坐标，半径内挑星点亮——
    /// 核心区（主球）必亮，边缘按平方衰减概率亮起（外层随机层）。
    /// 笔画模式（discrete=false，手指涂抹）：end=null 按住保持，抬笔统一消散；
    /// 离散模式（discrete=true，程序化笔）：每星点亮即带各自熄灭时刻（PEN_HOLD），
    /// 头部经过期间持续续期、头走灯衰——无笔画语义。ambient 星只叠加涂抹光层、
    /// 原生命周期原封不动；无主之星建 ephemeral 条目
    function lightStarsNear(viewX, viewY, discrete) {
      const cx = viewX + scene.leftMargin + padding;
      const cy = viewY + scene.margin + padding;
      const drift = clock * driftSpeed / 1000; // 与 draw() 同源的星格漂移量
      const coreRadius = PAINT_RADIUS * PAINT_CORE;
      // 空间桶查询（外扩一桶容许桶内漂移误差），不再全量扫描——卡顿主因②的修复
      const firstGX = Math.floor((cx - PAINT_RADIUS) / 128) - 1;
      const lastGX = Math.floor((cx + PAINT_RADIUS) / 128) + 1;
      const firstGY = Math.floor((cy - PAINT_RADIUS) / 128) - 1;
      const lastGY = Math.floor((cy + PAINT_RADIUS) / 128) + 1;
      for (let gy = firstGY; gy <= lastGY; gy += 1) {
        for (let gx = firstGX; gx <= lastGX; gx += 1) {
          const bucket = paintBuckets.get(`${gx}:${gy}`);
          if (!bucket) continue;
          for (const point of bucket) {
            const existing = stars.get(point.key);
            if (!discrete && existing?.paint && existing.paint.end === null) continue; // 本笔已点亮
            const { x, y } = starPosition(point, drift);
            const distance = Math.hypot(x - cx, y - cy);
            if (distance > PAINT_RADIUS) continue;
            const falloff = distance <= coreRadius
              ? 1
              : 1 - ((distance - coreRadius) / (PAINT_RADIUS - coreRadius)) ** 2;
            if (Math.random() > falloff) continue;
            if (discrete) {
              const paint = existing?.paint;
              if (paint && paint.end !== null && clock < paint.end + paint.fadeDuration) {
                if (clock < paint.end) {
                  paint.end = clock + PEN_HOLD; // 常亮段内：直接续命
                } else {
                  // 已经进入渐隐：直接推后 end 会让 fade 跳回 1（亮一下）。
                  // 反解当前亮度对应的渐显进度，把 start 往前挪到等效位置，
                  // 让这条星从现在的亮度继续升到全亮，衔接无跳变
                  const alpha = 1 - easeInOut(Math.min(1, (clock - paint.end) / paint.fadeDuration));
                  paint.start = clock - paint.duration * easeInverse(alpha);
                  paint.end = clock + PEN_HOLD;
                }
              } else if (!(paint && paint.end === null)) {
                // 手画笔画正按住的星（end=null）不碰人家的时钟
                const fresh = { start: clock, end: clock + PEN_HOLD, duration: PAINTED_DURATION, fadeDuration: PEN_FADE };
                if (existing) existing.paint = fresh;
                else stars.set(point.key, {
                  column: point.column, row: point.row,
                  delay: 0, start: clock, end: null, ephemeral: true, paint: fresh,
                });
              }
              continue;
            }
            if (existing) {
              existing.paint = { start: clock, end: null, duration: PAINTED_DURATION, fadeDuration: TRANSITION_DURATION };
            } else {
              stars.set(point.key, {
                column: point.column, row: point.row,
                delay: 0, start: clock, end: null, ephemeral: true,
                paint: { start: clock, end: null, duration: PAINTED_DURATION, fadeDuration: TRANSITION_DURATION },
              });
            }
            strokeStars.add(point.key);
          }
        }
      }
    }

    function paintLights(viewX, viewY) {
      lightStarsNear(viewX, viewY, false);
    }

    function draw() {
      const drift = clock * driftSpeed / 1000;
      const cycle = Math.floor(drift / step);
      if (cycle !== driftCycle) {
        driftCycle = cycle;
        syncGrid(drift);
      }
      if (gridDirty) paintGrid();
      const offset = (drift - cycle * step) / Math.SQRT2;
      context.setTransform(ratio, 0, 0, ratio, 0, 0);
      context.clearRect(0, 0, width, height);
      context.drawImage(grid, -offset, offset, width, height);
      if (!reducedMotion && clock >= nextBatch) chooseStars(clock);
      for (const [key, star] of stars) {
        const paint = star.paint;
        // 涂抹光层已消散：ephemeral 星整个摘除；ambient 星摘掉涂抹层、回归原逻辑
        // （duration=点亮渐显，fadeDuration=熄灭渐隐，与 ambient 同为 TRANSITION_DURATION）
        const paintAlive = paint !== undefined && (paint.end === null || clock < paint.end + paint.fadeDuration);
        if (paint !== undefined && !paintAlive) delete star.paint;
        let strength = 0;
        let progress = 0;
        let fade = 1;
        if (star.ephemeral) {
          if (!paintAlive) {
            stars.delete(key);
            continue;
          }
          // 纯涂抹星：生命周期即涂抹层
          progress = Math.min(1, (clock - paint.start) / paint.duration);
          fade = paint.end === null ? 1 : 1 - easeInOut(Math.min(1, Math.max(0, (clock - paint.end) / paint.fadeDuration)));
          strength = easeInOut(progress) * fade;
        } else {
          // ambient 星：原逻辑原时序；被涂抹时叠加一层涂抹光（总量封顶 1），
          // 消散后该位按原逻辑该怎么亮就怎么亮
          const duration = star.duration ?? TRANSITION_DURATION;
          if (star.end !== null && clock >= star.end + duration && !paintAlive) {
            stars.delete(key);
            continue;
          }
          progress = (clock - star.start) / duration;
          fade = star.end === null ? 1 : 1 - easeInOut((clock - star.end) / duration);
          strength = easeInOut(progress) * fade;
          if (paintAlive) {
            const paintProgress = Math.min(1, (clock - paint.start) / paint.duration);
            const paintFade = paint.end === null ? 1 : 1 - easeInOut(Math.min(1, Math.max(0, (clock - paint.end) / paint.fadeDuration)));
            strength = Math.min(1, strength + easeInOut(paintProgress) * paintFade);
            if (paintProgress > progress) {
              progress = paintProgress;
              fade = paintFade;
            }
          }
        }
        if (strength === 0) continue;
        const { x, y } = starPosition(star, drift);
        let color = [255, 255, 255];
        let glowColor = [59, 130, 246];
        if (theme === 'day') {
          color = paletteColor(Math.round(flowingColor(x, y) * 128) / 128);
          glowColor = color;
        }
        const shade = THEMES[theme].dot.map((channel, i) => Math.round(Math.sqrt(channel ** 2 + (color[i] ** 2 - channel ** 2) * strength)));
        const scale = 1 + (coreScale(progress) - 1) * fade;
        context.clearRect(x - 2, y - 2, 4, 4);
        context.globalAlpha = strength * (theme === 'day' ? 0.65 : 1);
        context.drawImage(glowSprite(glowColor), x - 8, y - 8, 16, 16);
        context.globalAlpha = 1;
        context.fillStyle = `rgb(${shade.join(',')})`;
        context.beginPath();
        context.arc(x, y, scale / 2, 0, Math.PI * 2);
        context.fill();
      }
    }

    syncGrid(0);
    return {
      paint: paintLights,
      paintDiscrete: (viewX, viewY) => lightStarsNear(viewX, viewY, true),
      setExclusion(fn) {
        suppressZone = fn;
      },
      beginStroke() {
        strokeStars = new Set();
      },
      endStroke() {
        // 抬笔：本笔点亮的星从此刻统一开始消散计时；
        // 每颗星随机停留后按 ambient 同款渐隐各自熄灭，整片错落消散
        for (const key of strokeStars) {
          const star = stars.get(key);
          if (star?.paint && star.paint.end === null) {
            star.paint.end = clock + PAINTED_HOLD_MIN + Math.random() * (PAINTED_HOLD_MAX - PAINTED_HOLD_MIN);
          }
        }
      },
      render(time, nextTheme, reduced) {
        clock = time;
        if (theme !== nextTheme) gridDirty = true;
        theme = nextTheme;
        if (reduced && !reducedMotion) {
          stars.clear();
          chooseStars(clock);
          for (const star of stars.values()) {
            star.start = clock - TRANSITION_DURATION;
            star.end = null;
          }
        }
        reducedMotion = reduced;
        draw();
      },
      destroy() {
        canvas.remove();
        canvas.width = canvas.height = 0;
        grid.width = grid.height = 0;
        stars.clear();
        glows.clear();
        gridPoints = [];
        // 闭包会被 globalThis.LoginBackground 继续持有：桶、笔画集合与
        // 净空回调一并清掉，别让 ~3500 个网格点跟着页面活到最后
        paintBuckets.clear();
        strokeStars.clear();
        suppressZone = null;
      },
    };
  }


  function mountGlowingStars(container, { themeToggle = null } = {}) {
    const document = container.ownerDocument;
    const view = document.defaultView;
    const motion = view.matchMedia('(prefers-reduced-motion: reduce)');
    let renderer = null;
    let clock = 0;
    let lastTimestamp = null;
    let lastPaint = -Infinity;
    let frame = null;
    let disposed = false;
    const themes = createThemeController(container, themeToggle, () => {
      if (!document.hidden) render();
    });
    let scene = createScene(container);
    const frameInterval = 1000 / (scene.light ? 30 : 60);
    let resizePending = false;
    let resizeUntil = 0;
    let exclusionFn = null;
    renderer = createStarRenderer(container, scene);
    // 程序化点灯入口（plove 待机笔等页面级编舞使用）：闭包引 renderer 变量，
    // resize 重建后自动跟随当前实例
    globalThis.LoginBackground = {
      paintAt: (x, y) => renderer?.paintDiscrete(x, y),
      setExclusion: (fn) => {
        exclusionFn = fn;
        renderer?.setExclusion(fn);
      },
    };

    function render() {
      if (resizePending) {
        resizePending = false;
        const width = Math.max(view.innerWidth, view.screen?.width || 0) + 2 * scene.margin;
        const height = Math.max(view.innerHeight, view.screen?.height || 0) + 2 * scene.margin;
        if (width > scene.width || height > scene.height) {
          renderer.destroy();
          scene = { ...scene, width: Math.max(width, scene.width), height: Math.max(height, scene.height) };
          container.style.width = `${scene.width}px`;
          container.style.height = `${scene.height}px`;
          renderer = createStarRenderer(container, scene);
          if (exclusionFn) renderer.setExclusion(exclusionFn); // 重建后恢复图案净空
        }
      }
      for (const point of pointers.values()) renderer?.paint(point.x, point.y);
      renderer?.render(clock, themes.theme, motion.matches);
    }

    function onResize() {
      resizeUntil = view.performance.now() + 500;
      if (!scene.light) return;
      resizePending = true;
      if (motion.matches && !document.hidden) render();
    }

    // 涂抹点灯：按住并拖动即在背景上点亮星星。
    // 按在登录卡/卡页卡面上不触发（卡内是真实交互），只认背景区域；触屏/笔同样可用。
    // 按 pointerId 记账：多指各自保留坐标，最后一根抬起才收笔——旧版单布尔值
    // + beginStroke 重置集合，第二根手指会让第一根点亮的星永远停在 end=null
    // （paintAlive 恒真，再也不灭，也无法被重新点亮）
    const pointers = new Map();
    function isPaintTarget(event) {
      if (event.pointerType === 'mouse' && event.button !== 0) return false;
      // 基板约定的非画布区：交互面、可选内容、滚动容器不落笔。
      // 手机拖拽的连续性由 shell.js 的非 passive touchmove 仲裁负责，不在这里。
      if (event.target instanceof Element && event.target.closest(
        '[data-shell-interactive], [data-selectable], .shell-scroll, [data-shell-scroll]'
      )) return false;
      if (event.target instanceof Element && event.target.closest('.login-main')) return false;
      // 卡页：摸在卡片上（倾斜/面板交互）不是画画——不然每次落卡都 beginStroke
      // 即时点亮一笔，背景跟着闪一下
      if (event.target instanceof Element && event.target.closest('.card-wrap')) return false;
      return true;
    }
    function onPointerDown(event) {
      if (!isPaintTarget(event)) return;
      if (pointers.size === 0) renderer?.beginStroke();
      pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      renderer?.paint(event.clientX, event.clientY); // 落笔即时亮一下，不等下一帧
    }
    function onPointerMove(event) {
      const point = pointers.get(event.pointerId);
      if (!point) return;
      point.x = event.clientX;
      point.y = event.clientY;
    }
    function onPointerUp(event) {
      if (!pointers.delete(event.pointerId)) return;
      if (pointers.size === 0) renderer?.endStroke();
    }
    // 在窗口外/地址栏上抬指收不到 pointerup：失焦或页面隐藏时统一收笔，
    // 否则那一笔的星 paint.end 永远是 null，永久亮着
    function endAllStrokes() {
      if (pointers.size === 0) return;
      pointers.clear();
      renderer?.endStroke();
    }

    function tick(timestamp) {
      frame = null;
      if (disposed || document.hidden || motion.matches) return;
      if (lastTimestamp !== null) clock += timestamp - lastTimestamp;
      lastTimestamp = timestamp;
      const elapsed = clock - lastPaint;
      const paintInterval = timestamp < resizeUntil ? 1000 / 30 : frameInterval;
      if (elapsed >= paintInterval - 0.01) {
        render();
        lastPaint = Number.isFinite(elapsed)
          ? lastPaint + Math.max(1, Math.floor((elapsed + 0.01) / paintInterval)) * paintInterval
          : clock;
      }
      frame = view.requestAnimationFrame(tick);
    }

    function pause() {
      view.cancelAnimationFrame(frame);
      frame = null;
      lastTimestamp = null;
      themes.pause();
    }

    function resume() {
      pause();
      if (disposed) return;
      themes.refresh(true);
      if (document.hidden) {
        endAllStrokes();
        return;
      }
      render();
      if (!motion.matches) frame = view.requestAnimationFrame(tick);
    }

    function onPageHide(event) {
      endAllStrokes();
      if (event.persisted) pause();
      else destroy();
    }

    function destroy() {
      if (disposed) return;
      disposed = true;
      endAllStrokes();
      pause();
      themes.destroy();
      renderer.destroy();
      document.removeEventListener('visibilitychange', resume);
      motion.removeEventListener('change', resume);
      view.removeEventListener('pagehide', onPageHide);
      view.removeEventListener('pageshow', resume);
      view.removeEventListener('resize', onResize);
      view.removeEventListener('blur', endAllStrokes);
      document.removeEventListener('pointerdown', onPointerDown);
      view.removeEventListener('pointermove', onPointerMove);
      view.removeEventListener('pointerup', onPointerUp);
      view.removeEventListener('pointercancel', onPointerUp);
    }

    document.addEventListener('visibilitychange', resume);
    motion.addEventListener('change', resume);
    view.addEventListener('pagehide', onPageHide);
    view.addEventListener('pageshow', resume);
    view.addEventListener('resize', onResize);
    view.addEventListener('blur', endAllStrokes);
    document.addEventListener('pointerdown', onPointerDown);
    view.addEventListener('pointermove', onPointerMove);
    view.addEventListener('pointerup', onPointerUp);
    view.addEventListener('pointercancel', onPointerUp);
    resume();
    return { destroy };
  }

  function mountStaticReference(container, themeToggle) {
    const document = container.ownerDocument;
    const view = document.defaultView;
    container.hidden = true;
    const themes = createThemeController(container, themeToggle, () => {});
    const refresh = () => themes.refresh(true);

    function onPageHide(event) {
      if (event.persisted) themes.pause();
      else {
        themes.destroy();
        document.removeEventListener('visibilitychange', refresh);
        view.removeEventListener('pageshow', refresh);
        view.removeEventListener('pagehide', onPageHide);
      }
    }

    document.addEventListener('visibilitychange', refresh);
    view.addEventListener('pageshow', refresh);
    view.addEventListener('pagehide', onPageHide);
    refresh();
  }

  globalThis.AvumBackground = { mountGlowingStars };

  if (typeof document !== 'undefined') {
    // 轻档判定：触摸主指针，或低内存设备（Android 平板接鼠标后主指针变成
    // fine，能力查询会误判成桌面档）。deviceMemory 只有 Chromium 系有，
    // 其它浏览器维持原来的能力查询结果
    const coarsePointer = document.defaultView.matchMedia('(hover: none) and (pointer: coarse)').matches;
    const deviceMemory = navigator.deviceMemory;
    const lightEffects = coarsePointer || (typeof deviceMemory === 'number' && deviceMemory <= 4);
    document.documentElement.dataset.effects = lightEffects ? 'light' : 'full';
    const bootTheme = themeStore(document.defaultView).snapshot(true).theme;
    document.documentElement.dataset.theme = bootTheme;
    // 提交导航到首帧之间的浏览器画布也归主题管，不再露出 UA 的白底
    document.documentElement.style.colorScheme = bootTheme === 'day' ? 'light' : 'dark';
    const start = () => {
      const background = document.getElementById('login-background');
      if (!background) return;
      const themeToggle = document.getElementById('theme-toggle');
      if (new URLSearchParams(document.defaultView.location.search).get('diagnostic') === 'static') {
        document.title = '静态对照 · avum';
        mountStaticReference(background, themeToggle);
      } else {
        mountGlowingStars(background, { themeToggle });
      }
    };
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
    else start();
  }
})();
