// 卡片布局引擎 + 3D 透视引擎（自 fortune-card.tsx 移出，原版逐行移植的实体）。
// 纯 DOM，零 React：只吃挂载回调传入的元素与桥接 refs，返回清理函数。
// 职责（与 fortune-card.css 的几何公式成对，改那边必须同步这边）：
//   双固定尺寸弹簧（宽窄 morph）· 内容等比缩放与面板形变 · 设备像素对齐
//   · 倾斜/视差弹簧 · 面板磨砂自绘取景窗 · 指针/外围跟随 · 陀螺仪体感仲裁
// 模式 modeRef（'boot'|'veiled'|'active'|'dormant'）是命令式侧的唯一状态源，
// 权威声明与流转住 fortune-card.tsx（React 壳），引擎只读它。
export const SCREEN_THRESHOLD = 600; // 宽/窄设备判定阈值
export const CONTENT_BASE_WIDTH = 790;
export const CONTENT_BASE_HEIGHT = 474;
export const CONTENT_TALL_RATIO = 1.3333;

export type CardMode = 'boot' | 'veiled' | 'active' | 'dormant';

export interface CardEngineDeps {
  wrap: HTMLElement;
  card: HTMLElement;
  bg: HTMLElement | null; // card-bg（视差层）；缺失时视差与取景窗自动降级
  modeRef: { current: CardMode };
  stageRef: { current: HTMLElement | null }; // 舞台（触摸手势裁决挂这）
  restCardRef: { current: ((immediate?: boolean) => void) | null }; // 桥：tilt 回正（冬眠用）
  frostSyncRef: { current: (() => void) | null }; // 桥：取景窗对位入口
  catchUpRef: { current: (() => void) | null }; // 桥：揭开后的追位
  frostLayerRef: { current: HTMLElement | null }; // 取景窗所在层（.frost-pane-layer）
}

export function mountCardEngine(deps: CardEngineDeps): () => void {
  const { modeRef, stageRef, restCardRef, frostSyncRef, catchUpRef, frostLayerRef } = deps;
  const cardWrap = deps.wrap;
  const card = deps.card;
  const cardBg = deps.bg;
  // ================= 双固定尺寸管理 =================
  let panelMorphProgress: number | null = null;
  let panelMorphTarget: number | null = null;
  let contentLayoutMetrics: {
    canvasWidth: number;
    width: number;
    firstWidth: number;
    secondWidth: number;
    height: number;
    gap: number;
    expWidth: number;
  } | null = null;
  let lastContentSize: { width: number; height: number } | null = null;

  // ================= 尺寸弹簧（替代最后的 CSS width/height 过渡档位） =================
  // 无条件过渡时，窗口拖拽的每个 resize 事件都在给 0.8s 缓动重定目标——
  // 卡面以不断重启的缓动追窗口（一顿一顿的抽搐）；收进 .morphing 类又会被
  // 800ms 定时器中途掐死（跨阈 morph 突然吸附）。跟指针弹簧同一味药：临界
  // 阻尼弹簧朝目标连续滑行——拖拽时目标随窗口连续移动，速度连续永不重启；
  // 跨阈 morph 是同一条弹簧的一次自然滑行，没有定时器能掐死它
  const SIZE_SPRING_STIFFNESS = 80; // ω≈8.9：morph 全程约 0.6s，拖拽跟随柔而不脱
  const sizeOmega = Math.sqrt(SIZE_SPRING_STIFFNESS);
  // 面板形变比外框慢一档（用户定档"慢一倍"）：ω 减半 = 落定时间翻倍。
  // 两层仍同一条时钟（sizeTick 同频积分、重定目标速度连续），只是滑行更从容
  const panelOmega = sizeOmega * 0.5;
  type SizeSpring = { x: number; v: number; target: number };
  const sizeSpringW: SizeSpring = { x: 0, v: 0, target: 0 };
  const sizeSpringH: SizeSpring = { x: 0, v: 0, target: 0 };
  const springP: SizeSpring = { x: 0, v: 0, target: 0 }; // 面板形变进度 0..1：与尺寸同频积分
  // 中心轴弹簧：flex 居中是瞬时硬吸附——窗口拖拽时卡片中心逐事件瞬移，与
  // 尺寸弹簧的滑行不搭（登录页 .card-placement 的 620ms left/top 过渡即
  // "丝滑归位"）。同款手感走合成器通道：弹簧中心追视口中心，差值取整后写
  // translate3d（整数像素防分数重采样；transform 不触发重排）
  const springCX: SizeSpring = { x: window.innerWidth / 2, v: 0, target: window.innerWidth / 2 };
  const springCY: SizeSpring = { x: window.innerHeight / 2, v: 0, target: window.innerHeight / 2 };
  let lastCenterOffset = '';
  const applyCenterSpring = () => {
    const ox = Math.round(springCX.x - window.innerWidth / 2);
    const oy = Math.round(springCY.x - window.innerHeight / 2);
    const key = `${ox}|${oy}`;
    if (key === lastCenterOffset) return; // 几何没变：一笔不写
    lastCenterOffset = key;
    cardWrap.style.transform = `translate3d(${ox}px, ${oy}px, 0) perspective(800px)`;
  };
  let sizeRaf: number | null = null;
  let sizeLastT = 0;
  let sizeWritten = false; // 首次给尺寸前无从弹（首帧即目标，与旧 CSS 落点一致）
  const applySizeSprings = () => {
    cardWrap.style.width = `${sizeSpringW.x}px`;
    cardWrap.style.height = `${sizeSpringH.x}px`;
  };
  const sizeTick = (now: number) => {
    const dt = Math.min(0.1, Math.max(0.001, (now - sizeLastT) / 1000));
    sizeLastT = now;
    const step = (s: SizeSpring, omega: number) => {
      // 临界阻尼闭式解，与指针弹簧同一套积分（大 dt 一步收敛不爆）
      const d0 = s.x - s.target;
      const b = s.v + omega * d0;
      const e = Math.exp(-omega * dt);
      s.x = s.target + (d0 + b * dt) * e;
      s.v = (b - omega * (d0 + b * dt)) * e;
    };
    step(sizeSpringW, sizeOmega);
    step(sizeSpringH, sizeOmega);
    step(springP, panelOmega);
    step(springCX, sizeOmega);
    step(springCY, sizeOmega);
    const sizeMoving =
      Math.abs(sizeSpringW.target - sizeSpringW.x) > 0.5 || Math.abs(sizeSpringW.v) > 4 ||
      Math.abs(sizeSpringH.target - sizeSpringH.x) > 0.5 || Math.abs(sizeSpringH.v) > 4;
    const pMoving = Math.abs(springP.target - springP.x) > 5e-4 || Math.abs(springP.v) > 2e-3;
    const cMoving =
      Math.abs(springCX.target - springCX.x) > 0.5 || Math.abs(springCX.v) > 4 ||
      Math.abs(springCY.target - springCY.x) > 0.5 || Math.abs(springCY.v) > 4;
    panelMorphProgress = springP.x;
    if (pMoving && lastContentSize) updateCardContentScale(lastContentSize);
    if (sizeMoving || pMoving || cMoving) {
      if (sizeMoving) applySizeSprings();
      applyCenterSpring();
      sizeRaf = requestAnimationFrame(sizeTick);
    } else {
      sizeSpringW.x = sizeSpringW.target; sizeSpringW.v = 0;
      sizeSpringH.x = sizeSpringH.target; sizeSpringH.v = 0;
      springP.x = springP.target; springP.v = 0;
      springCX.x = springCX.target; springCX.v = 0;
      springCY.x = springCY.target; springCY.v = 0;
      panelMorphProgress = springP.x;
      applySizeSprings();
      applyCenterSpring();
      if (lastContentSize) updateCardContentScale(lastContentSize); // 终帧变量写入 + 取景窗同帧收口
      sizeRaf = null;
      snapCardToDevice();
    }
  };
  const ensureSizeLoop = () => {
    if (sizeRaf !== null) return;
    sizeLastT = performance.now();
    sizeRaf = requestAnimationFrame(sizeTick);
  };
  // 尺寸目标：与 fortune-card.css 的 size-tall/size-wide 公式逐字对齐
  // （改那边必须同步这边）。窗口拖拽/跨阈都只动目标，路径交给弹簧
  const refreshSizeTarget = (immediate = false) => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const tall = cardWrap.classList.contains('size-tall');
    const w = tall
      ? Math.min(300, vw * 0.9, vh * 0.85 * 0.75)
      : Math.min(1000, vw * 0.92, vh * 0.85 * 1.6667);
    const h = tall ? w * 1.3333 : w * 0.6;
    if (immediate || !sizeWritten) {
      sizeSpringW.x = sizeSpringW.target = w; sizeSpringW.v = 0;
      sizeSpringH.x = sizeSpringH.target = h; sizeSpringH.v = 0;
      sizeWritten = true;
      applySizeSprings();
      return;
    }
    if (sizeSpringW.target === w && sizeSpringH.target === h) return;
    sizeSpringW.target = w;
    sizeSpringH.target = h;
    ensureSizeLoop();
  };

  const applyCardSize = (sizeClass: string, animated = true) => {
    cardWrap.classList.remove('size-wide', 'size-tall');
    cardWrap.classList.add(sizeClass);
    refreshSizeTarget(!animated); // 类别换了公式就换：弹簧朝新目标滑行
    setPanelLayoutTarget(sizeClass, animated);
  };

  // 面板形变进度挂进尺寸弹簧同一循环（sizeTick 积分 springP）：曾经的
  // 1200ms 线性 rAF 中途重定目标时速度瞬间减半（生硬），且与尺寸弹簧两套
  // 时钟各走各的——尺寸先到、面板还在爬，内容在已定型的卡面里继续滑。
  // 同频积分后重定目标速度连续，两层同时落定
  const setPanelLayoutTarget = (sizeClass: string, animated = true) => {
    const target = sizeClass === 'size-tall' ? 1 : 0;
    if (panelMorphProgress === null || !animated) {
      panelMorphProgress = panelMorphTarget = target;
      springP.x = springP.target = target;
      springP.v = 0;
      return;
    }
    if (target === panelMorphTarget) return;
    panelMorphTarget = target;
    springP.target = target;
    ensureSizeLoop();
  };

  // 取景窗对位的收口时机：必须在内容引擎的全部布局写入（含 --stats-* 面板
  // 变量与 content-reflow 切换）之后。曾经写在变量写入之前——面板几何每帧
  // 都比取景窗新一层，连续形变中取景窗恒慢一帧（暴力拖拽时磨砂“飘”的根源）；
  // 包装层保证所有早退路径也同帧收口
  const updateCardContentScale = ({ width, height }: { width: number; height: number }) => {
    applyCardContentScale({ width, height });
    syncFrostPanes();
  };
  const applyCardContentScale = ({ width, height }: { width: number; height: number }) => {
    if (!card || width <= 0 || height <= 0) return;
    lastContentSize = { width, height };
    if (panelMorphProgress === null) {
      setPanelLayoutTarget(cardWrap.classList.contains('size-tall') ? 'size-tall' : 'size-wide', false);
    }

    const scale = Math.min(1, width / CONTENT_BASE_WIDTH, height / CONTENT_BASE_HEIGHT);
    const canvasWidth = width / scale;
    const canvasHeight = height / scale;
    const rawProgress = (height / width - 0.6) / (CONTENT_TALL_RATIO - 0.6);
    const progress = rawProgress < 0.0001 ? 0 : rawProgress > 0.9999 ? 1 : rawProgress;
    const smooth = (value: number) => {
      const t = Math.max(0, Math.min(1, value));
      return t * t * (3 - 2 * t);
    };
    const separate = smooth(panelMorphProgress! / 0.45);
    const expand = smooth((panelMorphProgress! - 0.45) / 0.55);
    const contentExpand = smooth((progress - 0.45) / 0.55);
    const typeScale = 1 + 0.5 * contentExpand;
    card.style.setProperty('--content-scale', `${scale}`);
    card.style.setProperty('--content-width', `${canvasWidth}px`);
    card.style.setProperty('--content-height', `${canvasHeight}px`);
    card.style.setProperty('--content-top-padding', `${30 + 10 * progress}px`);
    card.style.setProperty('--card-type-scale', `${typeScale}`);
    card.style.setProperty('--panel-type-scale', `${1 + 0.5 * Math.min(contentExpand, expand)}`);
    // 取景窗对位由包装层在本函数全部布局写入之后统一收口

    if (progress === 0 && panelMorphProgress === 0) {
      card.classList.remove('content-reflow');
      return;
    }

    const stats = card.querySelector<HTMLElement>('.center-stats');
    const panels = stats ? stats.querySelectorAll<HTMLElement>('.glass-card') : [];
    if (panels.length !== 2) return;
    const boxSize = (element: HTMLElement) => {
      const style = getComputedStyle(element);
      const extra = (axis: string[]) =>
        style.boxSizing === 'border-box'
          ? 0
          : axis.reduce(
              (sum, side) => sum + parseFloat(style[`padding${side}` as 'paddingLeft']) + parseFloat(style[`border${side}Width` as 'borderLeftWidth']),
              0,
            );
      return {
        width: parseFloat(style.width) + extra(['Left', 'Right']),
        height: parseFloat(style.height) + extra(['Top', 'Bottom']),
      };
    };

    if (!contentLayoutMetrics || contentLayoutMetrics.canvasWidth !== canvasWidth) {
      const previousPanelTypeScale = card.style.getPropertyValue('--panel-type-scale');
      const wasReflowing = card.classList.contains('content-reflow');
      card.classList.remove('content-reflow');
      card.style.setProperty('--card-type-scale', '1');
      card.style.setProperty('--panel-type-scale', '1');
      try {
        const first = boxSize(panels[0]);
        const second = boxSize(panels[1]);
        const expLabel = card.querySelector<HTMLElement>('.exp-num-right');
        contentLayoutMetrics = {
          canvasWidth,
          width: boxSize(stats).width,
          firstWidth: first.width,
          secondWidth: second.width,
          height: Math.max(first.height, second.height),
          gap: parseFloat(getComputedStyle(stats).columnGap),
          expWidth: expLabel ? boxSize(expLabel).width : 0,
        };
      } finally {
        card.classList.toggle('content-reflow', wasReflowing);
        card.style.setProperty('--card-type-scale', `${typeScale}`);
        card.style.setProperty('--panel-type-scale', previousPanelTypeScale);
      }
    }

    card.classList.add('content-reflow');
    const contentElement = card.querySelector<HTMLElement>('.card-content');
    const contentStyle = contentElement ? getComputedStyle(contentElement) : null;
    const header = card.querySelector<HTMLElement>('.header');
    const footer = card.querySelector<HTMLElement>('.footer-area');
    const availableHeight =
      canvasHeight -
      parseFloat(contentStyle?.paddingTop ?? '0') -
      parseFloat(contentStyle?.paddingBottom ?? '0') -
      (header ? boxSize(header).height : 0) -
      (footer ? boxSize(footer).height : 0) -
      parseFloat(getComputedStyle(stats!).marginBottom);
    const mix = (from: number, to: number, t: number) => from + (to - from) * t;
    const base = contentLayoutMetrics;
    // 外框先收完时，为仍在移动的小框保留上下空间。
    const desiredHeight = mix(base.height, Math.max(170, base.height), panelMorphProgress!);
    const panelHeight = Math.min(desiredHeight, Math.max(0, (availableHeight - separate * base.gap) / (1 + separate)));
    const secondTop = separate * (panelHeight + base.gap);
    const lengths: Record<string, number> = {
      '--stats-height': panelHeight + secondTop,
      '--stats-panel-height': panelHeight,
      '--stats-first-width': mix(base.firstWidth, base.width, expand),
      '--stats-second-width': mix(base.secondWidth, base.width, expand),
      '--stats-second-left': (base.firstWidth + base.gap) * (1 - expand),
      '--stats-second-top': secondTop,
      '--exp-label-space': 2 * (base.expWidth + 15) * typeScale,
    };
    for (const [property, value] of Object.entries(lengths)) {
      card.style.setProperty(property, `${value}px`);
    }
  };

  const refreshCardContentLayout = () => {
    contentLayoutMetrics = null;
    if (lastContentSize) updateCardContentScale(lastContentSize);
  };

  const evaluateDeviceThreshold = () => {
    const isWide = window.innerWidth >= SCREEN_THRESHOLD;
    const targetClass = isWide ? 'size-wide' : 'size-tall';
    if (!cardWrap.classList.contains(targetClass)) applyCardSize(targetClass, true);
  };

  // ================= 设备像素对齐 =================
  // card-wrap 的 perspective(800px) + preserve-3d 会关掉子树合成层的像素对齐：
  // CSS 落点含任何小数（居中留白的 .5、DPR 换算产生的小数），整层就按分数原点
  // 双线性重采样——壁纸全局发糊，DPR≠1 时几乎必中。relative 偏移把 wrap 与
  // card-bg 推回整数设备像素，不动布局；卡内几何与取景窗随卡整体平移，无需重算。
  // 卡在倾斜中时 rect 是投影包围盒，禁止此时取值；居中留白会随宽高过渡/字体
  // 就绪微移，对齐后逐帧复核追到稳定为止
  let snapChase = 0;
  let cardBgLeft = -80;
  let cardBgTop = -50;
  const applySnap = (): boolean => {
    const dpr = window.devicePixelRatio || 1;
    let moved = false;
    const wr = cardWrap.getBoundingClientRect();
    if (wr.width || wr.height) {
      // relative 偏移已含在当前 rect 里：布局基点 = rect − 已写入偏移（恒定），
      // 修正量对基点求，才能一轮收敛而不是自我抵消
      const curX = parseFloat(cardWrap.style.left) || 0;
      const curY = parseFloat(cardWrap.style.top) || 0;
      const baseX = wr.left - curX;
      const baseY = wr.top - curY;
      const dx = Math.round(baseX * dpr) / dpr - baseX;
      const dy = Math.round(baseY * dpr) / dpr - baseY;
      moved = dx !== curX || dy !== curY;
      cardWrap.style.left = `${dx}px`;
      cardWrap.style.top = `${dy}px`;
    }
    if (cardBg) {
      const br = cardBg.getBoundingClientRect();
      // 背景基准 = wrap 落点 − 样式表偏移(−80/−50)；cardBgLeft/Top 记着当前
      // 内联值，从当前 rect 反解基点（设备像素、恒定），对基点求整数修正
      const baseDevX = br.left * dpr - (cardBgLeft + 80) * dpr;
      const baseDevY = br.top * dpr - (cardBgTop + 50) * dpr;
      const bx = -80 + (Math.round(baseDevX) - baseDevX) / dpr;
      const by = -50 + (Math.round(baseDevY) - baseDevY) / dpr;
      moved = moved || bx !== cardBgLeft || by !== cardBgTop;
      cardBg.style.left = `${bx}px`;
      cardBg.style.top = `${by}px`;
      cardBgLeft = bx;
      cardBgTop = by;
    }
    return moved;
  };
  // ================= 弹簧动力学（整体替代 CSS 过渡档位体系） =================
  // 归一指针位 mx/my（-0.5..0.5）各挂一根临界阻尼弹簧，倾斜角与视差都由它
  // 派生（同一信号源，取景窗复制品与背景天然同步）。每帧朝目标加速、按距离
  // 衰减：静止入卡速度自然为零（防瞬跳）、跟随指数收敛（无粘滞）、鼠标停后
  // 平滑落位——档位类、缓启/快档计时器、外围冻结续期整套机制不复存在。
  // frostSettled 语义收严为"卡在正位且静止"：只有此时 rect 才可信
  // （倾斜/滑行中是投影包围盒，量不得），snapCardToDevice 的守卫由它承担
  let frostSettled = true;
  const SPRING_STIFFNESS = 180;
  const SPRING_OMEGA = Math.sqrt(SPRING_STIFFNESS);       // ω：15° 摆幅约 0.5s 落位
  const SPRING_POS_EPS = 5e-4;  // 收敛位移阈：≈0.015° / 0.08px，落点瞬跳不可见
  const SPRING_VEL_EPS = 2e-3;  // 收敛速度阈：≈0.06°/s / 0.32px/s
  type Spring = { x: number; v: number; target: number };
  const mkSpring = (): Spring => ({ x: 0, v: 0, target: 0 });
  const springMX = mkSpring();
  const springMY = mkSpring();
  let springRaf: number | null = null;
  let springLastT = 0;
  const applySprings = () => {
    const rX = springMX.x * 30;
    const rY = springMY.x * -30;
    card.style.transform = `rotateY(${rX}deg) rotateX(${rY}deg)`;
    if (cardBg) {
      // 视差逐帧取整到 1px（分数像素落点重采样是发糊老根因），落定写精确
      // 整数目标；取景窗复制品走同一派生值，对位不破
      const tX = Math.round(springMX.x * -160);
      const tY = Math.round(springMY.x * -100);
      cardBg.style.transform = `translateX(${tX}px) translateY(${tY}px)`;
      card.style.setProperty('--bg-parallax-x', `${tX}px`);
      card.style.setProperty('--bg-parallax-y', `${tY}px`);
    }
  };
  const settleCard = () => {
    springRaf = null;
    if (springMX.target === 0 && springMY.target === 0) {
      // 只在回正落定做收尾：倾斜姿态停驻（指针停在卡内）时 rect 仍是投影
      // 包围盒，对位与取景窗都只认布局值路径（frostSettled 维持 false）
      frostSettled = true;
      snapCardToDevice(); // 倾斜期间 resize 曾被跳过，落定后补一次（幂等）
      syncFrostPanes();
    }
  };
  const springTick = (now: number) => {
    const dt = Math.min(0.1, Math.max(0.001, (now - springLastT) / 1000));
    springLastT = now;
    const w = Math.sqrt(SPRING_STIFFNESS); // ω（临界阻尼 ζ=1）
    let moving = false;
    for (const s of [springMX, springMY]) {
      // 临界阻尼闭式解逐步积分：d(t) = (d0 + (v0 + ω·d0)·t)·e^(−ωt)。
      // 数值积分（半隐式欧拉）在临界阻尼上有 ~3% 过冲（实测 15° 目标摆到
      // 15.4°），闭式解精确无过冲，且切屏归来的大 dt 一步收敛不爆
      const d0 = s.x - s.target;
      const b = s.v + w * d0;
      const e = Math.exp(-w * dt);
      s.x = s.target + (d0 + b * dt) * e;
      s.v = (b - w * (d0 + b * dt)) * e;
      if (Math.abs(s.target - s.x) > SPRING_POS_EPS || Math.abs(s.v) > SPRING_VEL_EPS) moving = true;
    }
    if (moving) {
      applySprings();
      springRaf = requestAnimationFrame(springTick);
    } else {
      springMX.x = springMX.target; springMX.v = 0;
      springMY.x = springMY.target; springMY.v = 0;
      applySprings();
      settleCard();
    }
  };
  const ensureSpringLoop = () => {
    if (springRaf !== null) return;
    springLastT = performance.now();
    springRaf = requestAnimationFrame(springTick);
  };

  const snapCardToDevice = () => {
    if (!frostSettled) return;
    snapChase = 0;
    const chase = () => {
      if (applySnap() && snapChase < 3) {
        snapChase++;
        requestAnimationFrame(chase);
      }
    };
    chase();
  };
  // 宽窄 morph 的收尾对位由尺寸弹簧的落定钩子承担，不再监听 width/height
  // transitionend（尺寸已无 CSS 过渡可监听）

  // 初始化卡片尺寸：按初始视口设定（尺寸永远跟随窗口，签到不改——原版行为）
  evaluateDeviceThreshold();
  refreshSizeTarget(true); // 播种内联尺寸（弹簧基线；与 CSS 类公式同值，首帧无跳变）
  snapCardToDevice();

  card.classList.add('content-scaled');
  const contentSizeObserver = new ResizeObserver(([entry]) => updateCardContentScale(entry.contentRect));
  contentSizeObserver.observe(cardWrap);

  const contentElement = card.querySelector('.card-content');
  const contentObserver = contentElement
    ? new MutationObserver(refreshCardContentLayout)
    : null;
  if (contentElement && contentObserver) {
    contentObserver.observe(contentElement, { childList: true, characterData: true, subtree: true });
  }

  let fontsCancelled = false;
  if (document.fonts) document.fonts.ready.then(() => { if (!fontsCancelled) refreshCardContentLayout(); });

  const onWindowResize = () => {
    evaluateDeviceThreshold(); // 跨阈换类别（内部换目标，弹簧滑过去）
    refreshSizeTarget(); // 阈内尺寸跟随窗口：目标连续移动，弹簧连续追
    // 中心轴弹簧跟上新视口中心——丝滑归位（登录页同款手感）
    springCX.target = window.innerWidth / 2;
    springCY.target = window.innerHeight / 2;
    ensureSizeLoop();
  };
  window.addEventListener('resize', onWindowResize);

  // 旧版"签到定格当日尺寸"的遗留键，拆锁后清掉，免得死数据常驻
  try {
    localStorage.removeItem('tianting_card_lock_date');
    localStorage.removeItem('tianting_card_lock_size');
  } catch {}

  // ================= 3D 悬停透视与背景视差 =================
  let mouseX = 0;
  let mouseY = 0;
  let mouseLeaveDelay: ReturnType<typeof setTimeout> | null = null;
  let mouseIdleTimer: ReturnType<typeof setTimeout> | null = null;
  let isTrackingOutside = false;
  let lastPointerX: number | null = null;
  let lastPointerY: number | null = null;
  // 全窗实时记最后一帧指针位：唤醒/签到揭开后追位用——跟随挂在 pointermove
  // 上，指针按住不动时永远不来事件，卡面得自己朝指针已有的方位追一下
  // （pointer 系：鼠标/触摸/触控笔统一事件流，触摸拖动不再只响应首点）
  let lastClientX: number | null = null;
  let lastClientY: number | null = null;
  let lastPointerType = 'mouse';
  const recordPointer = (e: PointerEvent) => {
    lastClientX = e.clientX;
    lastClientY = e.clientY;
    lastPointerType = e.pointerType;
  };
  window.addEventListener('pointermove', recordPointer, { passive: true });

  // 指针 → 弹簧目标：不再每帧直写 transform（那由弹簧循环统一做），这里只
  // 归一化出目标位。档位/重定目标的整套接缝不存在了
  const trackCardPointer = (e: { clientX: number; clientY: number }) => {
    // veiled/dormant（磨砂盖卡或盖严定格）只冻结"跟随"本身：目标照常换算，
    // 散去由追位接上
    if (modeRef.current !== 'active') return;
    const rect = cardWrap.getBoundingClientRect();
    lastPointerX = e.clientX;
    lastPointerY = e.clientY;
    // 严格对齐原版: e.pageX - offsetLeft - width/2
    mouseX = e.clientX - rect.left - cardWrap.offsetWidth / 2;
    mouseY = e.clientY - rect.top - cardWrap.offsetHeight / 2;
    const width = cardWrap.offsetWidth;
    const height = cardWrap.offsetHeight;
    if (!width || !height) return;
    const extent = Math.max(1, Math.abs(mouseX / width) * 2, Math.abs(mouseY / height) * 2);
    springMX.target = mouseX / width / extent;
    springMY.target = mouseY / height / extent;
    frostSettled = false; // 目标离零即离落定态：rect 不可信，snap 守卫靠它
    ensureSpringLoop();
  };

  const stopOutsideTracking = () => {
    // 注意：挂载用的是 'pointermove'，摘除也必须是 'pointermove'——
    // 曾误写 'mousemove' 导致监听器永远摘不掉，"离卡一次后外围移动永远响应"
    // 的老 bug（用户钦定时序：归位后应彻底停止监听，直到重新进卡）
    window.removeEventListener('pointermove', trackOutsidePointer);
    isTrackingOutside = false;
    if (mouseIdleTimer !== null) clearTimeout(mouseIdleTimer);
    mouseIdleTimer = null;
    if (outsideGraceTimer !== null) clearTimeout(outsideGraceTimer);
    outsideGraceTimer = null;
  };

  // immediate：切屏休眠专用——后台 rAF 冻结，弹簧滑不回去，必须当场写死正位
  // （旧体系靠 dormant 的 transition:none 达成同一效果）
  const returnCardToRest = (immediate = false) => {
    stopOutsideTracking();
    if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
    mouseLeaveDelay = null;
    mouseX = 0;
    mouseY = 0;
    springMX.target = 0;
    springMY.target = 0;
    if (immediate) {
      springMX.x = 0; springMX.v = 0;
      springMY.x = 0; springMY.v = 0;
      if (springRaf !== null) { cancelAnimationFrame(springRaf); springRaf = null; }
      applySprings();
      settleCard();
      return;
    }
    frostSettled = false; // 滑行期间 rect 不可信；落定任务由弹簧 settle 统一执行
    ensureSpringLoop();
  };
  restCardRef.current = returnCardToRest;

  // ================= 面板磨砂自绘取景窗（弃 backdrop-filter 采样） =================
  // backdrop-filter 的采样在窗口级重组（划浏览器顶栏、刷新后 UI 落定）时会以
  // 不同的分数像素取样原点重栅格化——own-layer 抬层减轻不了根，静态烘焙又与
  // 活态（视差/提亮/辉光）永远对不齐，每次交接都是丑和闪二选一。这里干脆弃掉
  // 采样管线：每块磨砂面板在 .card 层放一块取景窗（.frost-pane），窗内是卡面
  // 背景的完整复制品（.frost-pane-inner：同源背景、同款视差位移与悬停提亮，
  // 全走合成器通道），按面板圆角开窗、filter: blur 出磨砂。视觉与
  // backdrop-filter 逐像素等价，但 blur 只吃自己层内的内容——重组没有可重估
  // 的采样，闪烁机制性消失；且全程连续，不存在活/静两种表示的交接瞬间。
  // 层序：card-bg(0) < 取景窗(1) < card-content(2)，面板自身半透明底色照旧
  // 盖在窗上，与原采样管线的叠放次序完全一致
  const frostPaneSpecs: Array<{ selector: string; blur: number }> = [
    { selector: '.glass-card', blur: 25 },
    { selector: '.header-info-bar', blur: 10 },
    { selector: '.rarity-10 .exp-bar-container', blur: 6 },
  ];
  const frostPanes = new Map<HTMLElement, { pane: HTMLDivElement; inner: HTMLDivElement; radius: number | null; geo: string }>();
  // 对位几何只有一条来源：offset 布局链（offsetLeft/offsetWidth 是布局值，
  // 不受 transform 影响）+ 内容缩放 (--content-scale) 中心原点映射回卡面
  // 局部坐标。曾经的"落定态用 rect 补一次精确对位"已删——rect 在倾斜/滑行中
  // 是旋转投影包围盒，量出来就是错的（取景窗按错几何开窗、糊到空隙上，实测
  // 翻车过的坑），双路意味着每个调用点都要回答"现在能不能量 rect"；布局链在
  // 任何姿态下都成立，这类 bug 从构造上不存在。已知边界：offset 系按规范取整，
  // 静止态对位最大偏差 0.5px（实测 0.19~0.5px）——糊窗内容 25px 模糊下不可见
  // 写入走几何比对缓存：没变的帧零写（getComputedStyle 只在补圆角缓存时跑
  // 一次）——形变/缩放期间的逐帧对位只落真变化的笔，静态帧零成本。
  // frostSettled 的声明与落定语义在弹簧系统里（"卡在正位且静止"），
  // 现在只服务 snapCardToDevice 的 rect 可信守卫，与取景窗无关
  // offset 链累加：沿 offsetParent 一路加到指定祖先为止（布局值，旋转不变量）
  const chainOffset = (el: HTMLElement, ancestor: HTMLElement) => {
    let x = 0;
    let y = 0;
    let n: HTMLElement | null = el;
    while (n && n !== ancestor) {
      x += n.offsetLeft;
      y += n.offsetTop;
      n = n.offsetParent as HTMLElement | null;
      if (!n) return null; // 链意外脱靶（结构变化），本帧放弃对位
    }
    return { x, y, w: el.offsetWidth, h: el.offsetHeight };
  };
  const placePane = (entry: { pane: HTMLDivElement; inner: HTMLDivElement; radius: number | null; geo: string }, el: HTMLElement, px: number, py: number, pw: number, ph: number, s: number) => {
    // 圆角缓存必须以 null 起步：??= 对 0 不生效，0 起步会让首次读值永不执行，
    // 所有取景窗停在 0 圆角、方角从面板圆角外凸
    const radius = ((entry.radius ??= parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0)) * s;
    const iw = card.offsetWidth + 160;
    const ih = card.offsetHeight + 100;
    const geo = `${px.toFixed(1)}|${py.toFixed(1)}|${pw.toFixed(1)}|${ph.toFixed(1)}|${radius.toFixed(2)}|${iw}x${ih}`;
    if (entry.geo === geo) return; // 几何没变：一笔不写
    entry.geo = geo;
    entry.pane.style.left = `${px}px`;
    entry.pane.style.top = `${py}px`;
    entry.pane.style.width = `${pw}px`;
    entry.pane.style.height = `${ph}px`;
    entry.pane.style.borderRadius = `${radius}px`;
    // 窗内复制品对齐 .card-bg 的实际盒（-80/-50 外延 + 视差行程，与
    // fortune-card.css 的 .card-bg 规则成对，改那边要同步这边）
    entry.inner.style.left = `${-80 - px}px`;
    entry.inner.style.top = `${-50 - py}px`;
    entry.inner.style.width = `${iw}px`;
    entry.inner.style.height = `${ih}px`;
  };
  const syncFrostPanes = () => {
    const layer = frostLayerRef.current;
    if (!layer || !cardBg) return;
    if (!card.offsetWidth || !card.offsetHeight) return;
    const s = Math.max(0.1, parseFloat(card.style.getPropertyValue('--content-scale')) || 1);
    const keep = new Set<HTMLElement>();
    for (const spec of frostPaneSpecs) {
      for (const el of card.querySelectorAll<HTMLElement>(spec.selector)) {
        keep.add(el);
        let entry = frostPanes.get(el);
        if (!entry) {
          const pane = document.createElement('div');
          pane.className = 'frost-pane';
          const inner = document.createElement('div');
          inner.className = 'frost-pane-inner';
          inner.style.filter = `blur(${spec.blur}px)`;
          pane.appendChild(inner);
          layer.appendChild(pane);
          entry = { pane, inner, radius: null, geo: '' };
          frostPanes.set(el, entry);
        }
        // 布局链 + 内容缩放映射（面板在 .card-content 缩放子树内，
        // 其布局盒经 --content-scale 与中心原点映射回卡面坐标）
        const contentEl = card.querySelector<HTMLElement>('.card-content');
        if (!contentEl) continue;
        const contentBox = chainOffset(contentEl, card);
        const local = chainOffset(el, contentEl);
        if (!contentBox || !local) continue;
        const px = contentBox.x + contentBox.w / 2 + (local.x - contentBox.w / 2) * s;
        const py = contentBox.y + contentBox.h / 2 + (local.y - contentBox.h / 2) * s;
        placePane(entry, el, px, py, local.w * s, local.h * s, s);
      }
    }
    for (const [el, entry] of frostPanes) {
      if (keep.has(el)) continue;
      entry.pane.remove();
      frostPanes.delete(el);
    }
  };
  frostSyncRef.current = syncFrostPanes;

  const scheduleOutsideRest = () => {
    if (mouseIdleTimer !== null) clearTimeout(mouseIdleTimer);
    if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
    mouseIdleTimer = setTimeout(() => {
      stopOutsideTracking();
      mouseLeaveDelay = setTimeout(returnCardToRest, 1000);
    }, 1000);
  };

  // 外围跟随（用户钦定的原始时序）：只有"进过卡再离开"才监听；离开后
  // 跟随最多持续 OUTSIDE_GRACE_MS，期间鼠标在外围移动可跟手、停住 1s 即
  // 收线归位；宽限到点 → 收线 + 归位，此后外围移动不再响应，直到指针
  // 重新进入卡片。从未进过卡时外围移动不监听（卡外按压也不驱动）。
  const OUTSIDE_GRACE_MS = 3000;
  let outsideGraceTimer: ReturnType<typeof setTimeout> | null = null;
  const trackOutsidePointer = (e: PointerEvent) => {
    if (e.clientX === lastPointerX && e.clientY === lastPointerY) return;
    trackCardPointer(e);
    scheduleOutsideRest();
  };

  const onPointerMove = (e: PointerEvent) => trackCardPointer(e);
  // 入卡接管：弹簧从当前值（静止=0，速度=0）滑向指针目标——零速起步是弹簧
  // 的固有性质，不需要入场缓动档与到期计时器；唤醒追位同走此路
  const engagePointerAt = (clientX: number, clientY: number) => {
    stopOutsideTracking();
    if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
    mouseLeaveDelay = null;
    // 进卡即离落定态（倾斜中量不得），顺带清掉挂起的回正补对位
    frostSettled = false;
    trackCardPointer({ clientX, clientY });
  };
  const onPointerEnter = (e: PointerEvent) => engagePointerAt(e.clientX, e.clientY);
  const onPointerLeave = () => {
    isTrackingOutside = true;
    window.addEventListener('pointermove', trackOutsidePointer, { passive: true });
    // 外围跟随与卡内同一条弹簧信号，不存在档位接缝。闲置回正只在无体感时
    // 安排：体感接管后 1s 无移动回正会与陀螺仪目标互相拉扯，抬指后的
    // "回正"本就由体感基线承担
    if (!gyroLive) scheduleOutsideRest();
    // 宽限硬上限：离卡后跟随最多几秒，到点收线归位——此后外围移动不再
    // 响应，直到指针重新进入卡片（用户钦定的原始时序）
    if (outsideGraceTimer !== null) clearTimeout(outsideGraceTimer);
    outsideGraceTimer = setTimeout(() => {
      outsideGraceTimer = null;
      stopOutsideTracking();
      returnCardToRest();
    }, OUTSIDE_GRACE_MS);
  };
  // 揭开后的追位：指针停在卡内→接管滑向指针；停在卡外→接外围跟随档。
  // 跟随本身挂在 pointermove 上，指针不动就没有事件，卡面永远对不准指针
  const catchUpToPointer = () => {
    // 触屏/笔不追位：揭开后的那一"点"只是把蒙版点开，卡面不该朝触点歪过去；
    // 之后真正拖动时 pointermove 照常驱动跟随，手感不受影响
    if (lastPointerType === 'touch' || lastPointerType === 'pen') return;
    if (lastClientX === null || lastClientY === null) return;
    const rect = cardWrap.getBoundingClientRect();
    const inside =
      lastClientX >= rect.left && lastClientX <= rect.right &&
      lastClientY >= rect.top && lastClientY <= rect.bottom;
    if (inside) {
      engagePointerAt(lastClientX, lastClientY);
    } else {
      if (!isTrackingOutside) onPointerLeave();
      trackCardPointer({ clientX: lastClientX, clientY: lastClientY });
    }
  };
  catchUpRef.current = catchUpToPointer;

  cardWrap.addEventListener('pointermove', onPointerMove);
  cardWrap.addEventListener('pointerenter', onPointerEnter);
  cardWrap.addEventListener('pointerleave', onPointerLeave);

  // ================= 体感/手动仲裁：手动永远优先，几秒不动自动放平 =================
  // 触摸期间（卡上或背景都算）体感让位——否则 60Hz 的陀螺仪会把手指刚摆的
  // 方向一把盖掉；抬指后目标位驻留 AUTO_FLAT_MS，期间不动就自动放平，放平即
  // 体感回归（基线姿态≈放平，衔接无跳变）。鼠标不算手动占用：桌面本无体感，
  // 悬停跟随另有自己的闲置回正节奏
  const touchIds = new Set<number>();
  let flatTimer: ReturnType<typeof setTimeout> | null = null;
  const AUTO_FLAT_MS = 4000;
  // 体感只在"手指还按着"时让位：放平待发不算忙——"不动才放平"的"不动"
  // 指手机本身，手机一动体感立刻接管（否则刷新后一碰屏幕，体感要干等 4s）
  const gyroBusy = () => touchIds.size > 0;
  const scheduleAutoFlat = () => {
    if (flatTimer !== null) clearTimeout(flatTimer);
    flatTimer = setTimeout(() => {
      flatTimer = null;
      if (touchIds.size === 0 && modeRef.current === 'active') returnCardToRest();
    }, AUTO_FLAT_MS);
  };
  const holdManual = (e: PointerEvent) => {
    if (e.pointerType === 'mouse') return;
    // 磨砂盖卡（veiled/dormant/boot）触摸不接管弹簧：盖层下卡必须纹丝不动，
    // 否则卡被转走后盖层点击区错位——"轻触唤醒"点不中（触屏专属回归，
    // 7eb15ba 重构挪动 holdManual 时门槛丢失）
    if (modeRef.current !== 'active') return;
    touchIds.add(e.pointerId);
    if (flatTimer !== null) { clearTimeout(flatTimer); flatTimer = null; }
  };
  const releaseManual = (e: PointerEvent) => {
    if (!touchIds.delete(e.pointerId)) return;
    if (touchIds.size === 0) scheduleAutoFlat();
  };

  // ================= 陀螺仪体感倾斜（触屏专属，与指针共用同一对弹簧） =================
  // 无触摸时由 deviceorientation 接管弹簧目标位（手机姿态 ±30° 摆满 ±0.5 的
  // 目标行程，等价指针行程），gyroBusy（触摸中/放平待发）期间让位。iOS 13+ 的
  // 权限申请必须发生在用户手势调用栈里：首次按压捕获式触发；Android 无需
  // 权限直接订阅。基线取订阅后首个有效姿态（此刻=正位），横竖屏切换重取
  let gyroLive = false; // 首个有效传感器事件才置位：桌面无数据，鼠标外围跟随不受影响
  let gyroFilt: { dx: number; dy: number } | null = null; // 低通后的姿态（掐手抖）
  let gyroBase: { dx: number; dy: number } | null = null; // 慢漂基线（姿势变化自愈回中）
  let gyroSubscribed = false;
  const GYRO_SPAN = 30;         // 手机姿态 ±30° 摆满 ±0.5 目标行程
  const GYRO_SMOOTH = 0.2;      // 低通系数：高频手抖退场，刻意倾斜保留
  const GYRO_CENTERING = 0.006; // 基线漂移步长：持机姿势变了 ~3s 内回中
  const mapOrientation = (beta: number, gamma: number) => {
    const angle = screen.orientation?.angle ?? 0;
    if (angle === 90) return { dx: -beta, dy: gamma };
    if (angle === 270 || angle === -90) return { dx: beta, dy: -gamma };
    if (angle === 180) return { dx: -gamma, dy: -beta };
    return { dx: gamma, dy: beta };
  };
  const onDeviceOrientation = (e: DeviceOrientationEvent) => {
    if (e.beta === null || e.gamma === null) return;
    gyroLive = true;
    const pose = mapOrientation(e.beta, e.gamma);
    if (!gyroFilt || !gyroBase) {
      gyroFilt = { ...pose };
      gyroBase = { ...pose };
      return;
    }
    // 低通滤波：传感器原始值连手抖都逐帧可见（"精度太高"），高频全掐，
    // 刻意倾斜（低频）保留
    gyroFilt.dx += (pose.dx - gyroFilt.dx) * GYRO_SMOOTH;
    gyroFilt.dy += (pose.dy - gyroFilt.dy) * GYRO_SMOOTH;
    // 基线慢漂：持机姿势变了会逐渐回中——不会卡死在某个固定方向，
    // 开局基线取的是页面加载瞬间的姿势也不要紧。盖章期间照常跟踪：
    // 冻结它会让唤醒瞬间目标=姿态-陈旧基线，卡面一醒就歪（10 月行为，保持）
    gyroBase.dx += (gyroFilt.dx - gyroBase.dx) * GYRO_CENTERING;
    gyroBase.dy += (gyroFilt.dy - gyroBase.dy) * GYRO_CENTERING;
    if (gyroBusy() || modeRef.current !== 'active') return;
    const clamp = (value: number) => Math.max(-0.5, Math.min(0.5, value / GYRO_SPAN));
    springMX.target = clamp(gyroFilt.dx - gyroBase.dx);
    springMY.target = clamp(gyroFilt.dy - gyroBase.dy);
    frostSettled = false; // 倾斜中 rect 不可信：snap 守卫与指针路径同一约定
    ensureSpringLoop();
  };
  const subscribeGyro = () => {
    if (gyroSubscribed) return;
    gyroSubscribed = true;
    window.addEventListener('deviceorientation', onDeviceOrientation);
  };
  const requestGyro = () => {
    if (!('DeviceOrientationEvent' in window)) return;
    const DOE = window.DeviceOrientationEvent as { requestPermission?: () => Promise<string> } | undefined;
    if (DOE && typeof DOE.requestPermission === 'function') {
      // iOS/WebKit：权限申请必须在手势调用栈里；无手势时申请会被拒——
      // 落在 catch 里，等下一次按压再试（授权过则静默通过）
      DOE.requestPermission().then((state) => { if (state === 'granted') subscribeGyro(); }).catch(() => { /* 拒绝即无体感，静默降级 */ });
    } else {
      subscribeGyro();
    }
  };
  // 挂载即订阅：免权限平台（Android/Chromium）刷新后事件立刻就位，不存在
  // "开局没体感"；iOS 未授权时事件压根不触发，靠按压补申请点亮
  subscribeGyro();
  window.addEventListener('pointerdown', requestGyro, { capture: true });
  const onOrientationChange = () => { gyroBase = null; };
  screen.orientation?.addEventListener('change', onOrientationChange);

  // 拖拽指针记账：cancel 只认拖拽中那根指针（多指误触不许掀桌）；
  // 卡上起手的拖拽捕获指针——拖出卡面事件流不断，跟手到底
  let activePointerId: number | null = null;
  // 触摸按压辉光：按住常亮，抬指才熄（用户钦定），不用定时器——长按滑动
  // 不会自己黑掉。触摸用 touch 流记账：个别浏览器拖拽中会 pointercancel
  // 掐断 pointer 流，而 touch 流仍在，touchend 才是真正的抬指信号；
  // 笔没有 touch 流，走自己的 pointer 记账；鼠标走原生 hover
  let glowPointerId: number | null = null; // 仅笔
  const pressGlowOn = () => {
    if (modeRef.current !== 'active') return;
    cardWrap.classList.add('is-pressed');
  };
  const pressGlowOff = () => {
    glowPointerId = null;
    cardWrap.classList.remove('is-pressed');
  };
  const onCardTouchStart = () => pressGlowOn();
  const onWindowTouchEnd = (e: TouchEvent) => {
    if (e.touches.length === 0) pressGlowOff();
  };
  const onCardPointerDown = (e: PointerEvent) => {
    activePointerId = e.pointerId;
    if (e.pointerType === 'pen') {
      glowPointerId = e.pointerId;
      pressGlowOn();
    }
    // 磨砂盖卡在场（待机/休眠/开机）不捕获：盖层是卡的子元素，pointerdown 一
    // 冒泡到这里就被捕获，后续 pointerup/click 全被重定向到 cardWrap——盖层的
    // "轻触签到/唤醒"点击永远收不到（真实输入被偷，合成 dispatch 测不出）。
    // veiled/dormant 本就冻结跟随，捕获只为拖拽服务，非 active 一律放行
    if (modeRef.current !== 'active') return;
    try { cardWrap.setPointerCapture(e.pointerId); } catch { /* 指针已失效等场景忽略 */ }
  };
  const onWindowPointerUp = (e: PointerEvent) => {
    releaseManual(e);
    if (e.pointerId === glowPointerId) pressGlowOff();
    if (e.pointerId === activePointerId) activePointerId = null;
  };
  const onWindowPointerCancel = (e: PointerEvent) => {
    releaseManual(e);
    if (e.pointerId === glowPointerId) pressGlowOff();
    if (e.pointerId !== activePointerId) return;
    activePointerId = null;
    // 不再立即回正：cancel 后 touch 流仍在续喂弹簧（见 onStageTouchMove），
    // 手指没抬就跟手到底，收尾交给放平定时
  };
  cardWrap.addEventListener('pointerdown', onCardPointerDown);
  cardWrap.addEventListener('touchstart', onCardTouchStart, { passive: true });
  window.addEventListener('pointerup', onWindowPointerUp);
  window.addEventListener('pointercancel', onWindowPointerCancel);
  window.addEventListener('touchend', onWindowTouchEnd, { passive: true });
  window.addEventListener('touchcancel', onWindowTouchEnd, { passive: true });

  // 背景触点也接管：触屏没有 hover/leave 语义，首次按压就在卡外时，
  // 外围跟随得显式挂上（之后跟随/体感/回正走同一条编排）。
  // 手动占用的记账在这里统一做（卡上触点也会冒泡到舞台）
  const stage = stageRef.current;
  const onStagePointerDown = (e: PointerEvent) => {
    holdManual(e);
    // 卡外按压不驱动倾斜、也不启动外围跟随——跟随只由"从卡内离开"触发
    // （从未进过卡时外围移动一律不响应，用户钦定的原始时序）
  };
  // 手势裁决的最后一道闸 + 事件流保险。区分轻点与拖动：
  // - 轻点：不能 preventDefault——一拦，浏览器就不再合成 click，
  //   磨砂层的"轻触唤醒/签到"永远收不到（手机点不开蒙版的根因）
  // - 拖动（>8px）：preventDefault 拦掉滚动/缩放/下拉刷新，并续喂弹簧
  //   （touch 流独立于 pointer 流，个别浏览器会 pointercancel 掐断 pointer 流）
  let touchOrigin: { x: number; y: number } | null = null;
  const onStageTouchMove = (e: TouchEvent) => {
    const touch = e.touches[0];
    if (!touch) return;
    if (!touchOrigin) touchOrigin = { x: touch.clientX, y: touch.clientY };
    const dx = touch.clientX - touchOrigin.x;
    const dy = touch.clientY - touchOrigin.y;
    if (Math.hypot(dx, dy) < 12) return;
    e.preventDefault();
    if (modeRef.current !== 'active') return;
    // 只有从卡面上起手的拖动才驱动倾斜（卡外拖动不响应，用户钦定）；
    // 卡上起手后拖出卡面仍跟手（指针已由 cardWrap 捕获，touch.target 不变）
    const target = e.target;
    if (!(target instanceof Node) || !cardWrap.contains(target)) return;
    trackCardPointer({ clientX: touch.clientX, clientY: touch.clientY });
  };
  // 指针流的收尾在个别浏览器上可能漏掉：所有手指抬离时兜底清账，
  // 进入放平倒计时
  const onStageTouchEnd = (e: TouchEvent) => {
    if (e.touches.length > 0) return;
    touchOrigin = null;
    touchIds.clear();
    scheduleAutoFlat();
  };
  if (stage) {
    stage.addEventListener('pointerdown', onStagePointerDown);
    stage.addEventListener('touchmove', onStageTouchMove, { passive: false });
    stage.addEventListener('touchend', onStageTouchEnd);
    stage.addEventListener('touchcancel', onStageTouchEnd);
  }

  return () => {
    fontsCancelled = true;
    contentSizeObserver.disconnect();
    contentObserver?.disconnect();
    window.removeEventListener('resize', onWindowResize);
    if (sizeRaf !== null) cancelAnimationFrame(sizeRaf);
    cardWrap.removeEventListener('pointermove', onPointerMove);
    cardWrap.removeEventListener('pointerenter', onPointerEnter);
    cardWrap.removeEventListener('pointerleave', onPointerLeave);
    window.removeEventListener('deviceorientation', onDeviceOrientation);
    window.removeEventListener('pointerdown', requestGyro);
    screen.orientation?.removeEventListener('change', onOrientationChange);
    cardWrap.removeEventListener('pointerdown', onCardPointerDown);
    cardWrap.removeEventListener('touchstart', onCardTouchStart);
    window.removeEventListener('pointerup', onWindowPointerUp);
    window.removeEventListener('pointercancel', onWindowPointerCancel);
    window.removeEventListener('touchend', onWindowTouchEnd);
    window.removeEventListener('touchcancel', onWindowTouchEnd);
    if (stage) {
      stage.removeEventListener('pointerdown', onStagePointerDown);
      stage.removeEventListener('touchmove', onStageTouchMove);
    }
    stopOutsideTracking();
    window.removeEventListener('pointermove', recordPointer);
    if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
    if (flatTimer !== null) clearTimeout(flatTimer);
    cardWrap.classList.remove('is-pressed');
    if (springRaf !== null) cancelAnimationFrame(springRaf);
  };
}
