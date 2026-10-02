// 签到卡片页：自 Avum Hub 卡片移植。
// 结构对齐原版（宽/窄双尺寸形变、内容等比缩放、3D 悬停透视、背景视差），
// 虚拟光标体系不迁。进场编排按设计稿拍板：
//   开演（全屏磨砂 + 骨牌）→ 并行取数 → 分岔：
//   已签 → 消散放行；未签/未知 → 卡面毛玻璃 + 签到按钮待机 → 点击 → 完成后卡面消散。
// v1 数据源仅会话用户名；签到域接入后 fetchCardSnapshot 换接口，流程骨架不动。
import { useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { createPortal } from 'react-dom';
// 样式经 styles.css @import 走 tailwind 管道进 comet-card.css
// （CSP style-src 'self'，且本构建只有一条 CSS 产物，JS import 的 css 进不了产物）
import {
  fetchCardSnapshot,
  getExperienceView,
  getFortuneText,
  getLocalGreeting,
  getLocalHitokoto,
  loadCardDataFiles,
  normalizeCardData,
  type CardDataFiles,
  type CardSnapshot,
} from '../fortune-logic';

const BG_SOURCE = 'https://api.yppp.net/api.php';
const SCREEN_THRESHOLD = 600; // 宽/窄设备判定阈值
const CONTENT_BASE_WIDTH = 790;
const CONTENT_BASE_HEIGHT = 474;
const CONTENT_TALL_RATIO = 1.3333;
const PANEL_MORPH_DURATION = 1200;
const SIZE_LOCK_DATE_KEY = 'tianting_card_lock_date';
const SIZE_LOCK_SIZE_KEY = 'tianting_card_lock_size';

type OverlayHandle = {
  element: HTMLElement;
  dissolve: (onDone?: () => void, onStart?: () => void) => void;
};

type VeilHandle = { element: HTMLElement; dissolve: (onDone?: () => void) => void };

declare global {
  interface Window {
    LoadingOverlay?: {
      play: (options?: { minShow?: number }) => OverlayHandle;
      veil: (target: HTMLElement, options?: { button?: HTMLElement; blur?: number }) => VeilHandle;
    };
  }
}

const EMPTY_SNAPSHOT = normalizeCardData({});

// 开场遮罩底色随登录布景当刻主题：html[data-theme] 由 login-background.js
// 头部脚本定死，取 .login-background 的解析底色（昼 #F8F4ED / 夜 #222），
// 遮罩消散即无缝落回布景。
const pageVeilColor = () => {
  const bg = document.querySelector('.login-background');
  return bg ? getComputedStyle(bg).backgroundColor : '#222';
};

// 前台无输入的冬眠阈值
const DORMANT_IDLE_MS = 5 * 60 * 1000;

// 壁纸就绪管线：只摇一次号，抓下来的字节按 blob 喂给卡面，decode 完成才算就绪。
// 直接把随机接口塞给 background-image 的话，大图会在揭幕后才逐块栅格化——
// 半透明蒙版下能看到分块接缝闪过（用户看到的"分界线"）；两条通道各请求一次
// 还会各摇各的图。超时/失败回退直连地址，退化为原先"到货即画"的行为。
// 待机磨砂烘焙：壁纸按待机显示规格预缩 + 画布高斯模糊成一张静态图，
// 蒙版直接铺它、不再向下采样——下面的内容是静止还是活着都与蒙版无关，
// 窗口级重组（划标签、顶栏按钮）没有可重估的采样，分割线从机制上消失。
// 底层先铺一遍清晰 cover 兜底，模糊层越界不透底。
const bakeFrost = (img: HTMLImageElement): string | null => {
  try {
    const W = 1400;
    const H = Math.round(img.naturalHeight * (W / img.naturalWidth)) || 900;
    const canvas = document.createElement('canvas');
    canvas.width = W;
    canvas.height = H;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    const m = 70;
    ctx.filter = 'none';
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    ctx.filter = 'blur(26px)';
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    return canvas.toDataURL('image/jpeg', 0.9);
  } catch {
    return null;
  }
};

const loadWallpaper = (): Promise<{ bg: string; frost: string | null }> =>
  new Promise(resolve => {
    let settled = false;
    const done = (bg: string, frost: string | null) => {
      if (!settled) { settled = true; resolve({ bg, frost }); }
    };
    const fallback = window.setTimeout(() => done(BG_SOURCE, null), 6000);
    (async () => {
      const blob = await (await fetch(BG_SOURCE)).blob();
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.src = url;
      await img.decode();
      window.clearTimeout(fallback);
      done(url, bakeFrost(img));
    })().catch(() => done(BG_SOURCE, null));
  });

// 待机蒙版铺烘焙图后放弃采样（tint 以同色渐变叠在图上，尺寸随盒）。
// --frost-dim 是压暗层（等价原版 .card-bg-overlay 的 0.35）：常态 0.35，
// 悬停时降档变明（5s 过渡，见 fortune-card.css 的 @property 注册与 hover 规则）
const applyFrost = (veil: { element: HTMLElement }, frost: string | null) => {
  if (!frost) return;
  const tint = 'var(--loading-veil-tint, rgba(0, 0, 0, 0.22))';
  veil.element.classList.add('veil-baked');
  veil.element.style.backgroundImage =
    `linear-gradient(rgba(0, 0, 0, var(--frost-dim, 0.35)), rgba(0, 0, 0, var(--frost-dim, 0.35))), ` +
    `linear-gradient(${tint}, ${tint}), url("${frost}")`;
  veil.element.style.backgroundSize = 'auto, auto, cover';
};

export default function FortuneCardPage({
  bootOverlay,
  onLogout,
}: {
  bootOverlay?: OverlayHandle | null;
  onLogout: () => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const cardRef = useRef<HTMLDivElement>(null);
  const bgRef = useRef<HTMLDivElement>(null);
  const lockSizeRef = useRef<(() => void) | null>(null);
  const signRef = useRef<() => void>(() => {});
  const veilRef = useRef<VeilHandle | null>(null);
  const veiledRef = useRef(false); // 待机期冻结 3D 倾斜：整面卡是点击区，不许在光标下飘
  const restCardRef = useRef<(() => void) | null>(null); // 冬眠用：tilt 回正接口（returnCardToRest 的桥）
  const signingRef = useRef(false); // 冬眠守卫：签到转场进行中不接管
  const wakeRef = useRef<() => void>(() => {});
  const frostUrlRef = useRef<string | null>(null); // 烘焙待机磨砂（loadWallpaper 产出）
  const connectTiltSmoothlyRef = useRef<(() => void) | null>(null); // 揭开时以入场缓动接管 3D
  const catchUpRef = useRef<(() => void) | null>(null); // 揭开后的追位：把卡面对准当前指针（鼠标不动也追）
  const [stageVisible, setStageVisible] = useState(false);
  const [snapshot, setSnapshot] = useState<CardSnapshot | null>(null);
  const [files, setFiles] = useState<CardDataFiles | null>(null);
  const [pickedHitokoto, setPickedHitokoto] = useState<string | null>(null);
  const [justSigned, setJustSigned] = useState(false);
  const [signing, setSigning] = useState(false);
  // 毛玻璃待机中（驱动 is-veiled 类：内衬环临时退场）。走状态而非 classList——
  // className 是 React 受控属性，命令式加的类会被下一次渲染抹掉
  const [veilActive, setVeilActive] = useState(false);
  const [bgUrl, setBgUrl] = useState<string | null>(null);

  // 布局引擎 + 3D 透视引擎：原版逐行移植，只把 getElementById 换成 refs
  useEffect(() => {
    const cardWrap = wrapRef.current;
    const card = cardRef.current;
    const cardBg = bgRef.current;
    if (!cardWrap || !card) return;

    // ================= 双固定尺寸管理与抽卡定格锁定状态机 =================
    let isSizeLocked = false;
    let panelMorphProgress: number | null = null;
    let panelMorphTarget: number | null = null;
    let panelMorphFrame: number | null = null;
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

    const applyCardSize = (sizeClass: string, animated = true) => {
      if (!animated) {
        cardWrap.classList.remove('morphing', 'size-wide', 'size-tall');
        cardWrap.classList.add(sizeClass);
      } else {
        cardWrap.classList.add('morphing');
        cardWrap.classList.remove('size-wide', 'size-tall');
        cardWrap.classList.add(sizeClass);
        setTimeout(() => cardWrap.classList.remove('morphing'), 800);
      }
      setPanelLayoutTarget(sizeClass, animated);
    };

    const setPanelLayoutTarget = (sizeClass: string, animated = true) => {
      const target = sizeClass === 'size-tall' ? 1 : 0;
      if (panelMorphProgress === null || !animated) {
        if (panelMorphFrame !== null) cancelAnimationFrame(panelMorphFrame);
        panelMorphFrame = null;
        panelMorphProgress = panelMorphTarget = target;
        return;
      }
      if (target === panelMorphTarget) return;

      if (panelMorphFrame !== null) cancelAnimationFrame(panelMorphFrame);
      const from = panelMorphProgress;
      const startedAt = performance.now();
      panelMorphTarget = target;
      const tick = (now: number) => {
        const elapsed = Math.min(1, Math.max(0, (now - startedAt) / PANEL_MORPH_DURATION));
        panelMorphProgress = from + (target - from) * elapsed;
        if (lastContentSize) updateCardContentScale(lastContentSize);
        panelMorphFrame = elapsed < 1 ? requestAnimationFrame(tick) : null;
      };
      panelMorphFrame = requestAnimationFrame(tick);
    };

    const updateCardContentScale = ({ width, height }: { width: number; height: number }) => {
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
      if (isSizeLocked) return;
      const isWide = window.innerWidth >= SCREEN_THRESHOLD;
      const targetClass = isWide ? 'size-wide' : 'size-tall';
      if (!cardWrap.classList.contains(targetClass)) applyCardSize(targetClass, true);
    };

    // 初始化卡片尺寸：若今日已定格则锁死，否则按初始视口设定
    try {
      const todayStr = new Date().toDateString();
      if (localStorage.getItem(SIZE_LOCK_DATE_KEY) === todayStr) {
        const savedSize = localStorage.getItem(SIZE_LOCK_SIZE_KEY);
        if (savedSize === 'size-wide' || savedSize === 'size-tall') {
          isSizeLocked = true;
          applyCardSize(savedSize, false);
        }
      }
    } catch {
      // localStorage 不可用时按视口实时判定
    }
    if (!isSizeLocked) evaluateDeviceThreshold();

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

    window.addEventListener('resize', evaluateDeviceThreshold);

    // 供签到动作调用的锁定接口：点击签到时定格当前尺寸，本日内永不改变
    lockSizeRef.current = () => {
      isSizeLocked = true;
      const currentSize = cardWrap.classList.contains('size-wide') ? 'size-wide' : 'size-tall';
      try {
        localStorage.setItem(SIZE_LOCK_DATE_KEY, new Date().toDateString());
        localStorage.setItem(SIZE_LOCK_SIZE_KEY, currentSize);
      } catch {}
      return currentSize;
    };

    // ================= 3D 悬停透视与背景视差 =================
    let mouseX = 0;
    let mouseY = 0;
    let mouseLeaveDelay: ReturnType<typeof setTimeout> | null = null;
    let mouseIdleTimer: ReturnType<typeof setTimeout> | null = null;
    let tiltEntryTimer: ReturnType<typeof setTimeout> | null = null;
    let isTrackingOutside = false;
    let lastPointerX: number | null = null;
    let lastPointerY: number | null = null;
    // 全窗实时记最后一帧指针位：唤醒/签到揭开后追位用——跟随挂在 mousemove 上，
    // 鼠标按住不动时永远不来事件，卡面得自己朝指针已有的方位追一下
    let lastClientX: number | null = null;
    let lastClientY: number | null = null;
    const recordPointer = (e: MouseEvent) => {
      lastClientX = e.clientX;
      lastClientY = e.clientY;
    };
    window.addEventListener('mousemove', recordPointer, { passive: true });

    const updateCardTransform = () => {
      const width = cardWrap.offsetWidth;
      const height = cardWrap.offsetHeight;
      if (!width || !height) return;
      const extent = Math.max(1, Math.abs(mouseX / width) * 2, Math.abs(mouseY / height) * 2);
      const mousePX = mouseX / width / extent;
      const mousePY = mouseY / height / extent;

      const rX = mousePX * 30;
      const rY = mousePY * -30;
      card.style.transform = `rotateY(${rX}deg) rotateX(${rY}deg)`;

      if (cardBg) {
        const tX = mousePX * -160;
        const tY = mousePY * -100;
        cardBg.style.transform = `translateX(${tX}px) translateY(${tY}px)`;
      }
    };

    const trackCardPointer = (e: { clientX: number; clientY: number }) => {
      // 待机期（毛玻璃未散）只冻结"跟随"本身：档位登记照常，散去即刻无缝接上
      if (veiledRef.current) return;
      const rect = cardWrap.getBoundingClientRect();
      lastPointerX = e.clientX;
      lastPointerY = e.clientY;
      // 严格对齐原版: e.pageX - offsetLeft - width/2
      mouseX = e.clientX - rect.left - cardWrap.offsetWidth / 2;
      mouseY = e.clientY - rect.top - cardWrap.offsetHeight / 2;
      updateCardTransform();
    };

    const stopOutsideTracking = () => {
      window.removeEventListener('mousemove', trackOutsidePointer);
      isTrackingOutside = false;
      if (mouseIdleTimer !== null) clearTimeout(mouseIdleTimer);
      mouseIdleTimer = null;
    };

    const returnCardToRest = () => {
      stopOutsideTracking();
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      mouseLeaveDelay = null;
      if (tiltEntryTimer !== null) clearTimeout(tiltEntryTimer);
      tiltEntryTimer = null;
      cardWrap.classList.remove('tilt-tracking', 'tilt-entering');
      mouseX = 0;
      mouseY = 0;
      updateCardTransform();
    };
    restCardRef.current = returnCardToRest;

    const scheduleOutsideRest = () => {
      if (mouseIdleTimer !== null) clearTimeout(mouseIdleTimer);
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      mouseIdleTimer = setTimeout(() => {
        stopOutsideTracking();
        mouseLeaveDelay = setTimeout(returnCardToRest, 1000);
      }, 1000);
    };

    const trackOutsidePointer = (e: MouseEvent) => {
      if (e.clientX === lastPointerX && e.clientY === lastPointerY) return;
      trackCardPointer(e);
      scheduleOutsideRest();
    };

    const onMouseMove = (e: MouseEvent) => trackCardPointer(e);
    // 进出场登记不设待机守卫：tilt-tracking 档位必须在待机期就挂上，
    // 否则毛玻璃散去后 transform 还挂在 1s 回弹缓动上，跟随会"一顿一顿"
    // 入场缓动：3D 管线接管（初次进入或待机/冬眠揭开）时用 0.8s 线性滑入，
    // 避免从正位按前载贝塞尔瞬跳到对鼠标的角度
    const connectTiltSmoothly = () => {
      if (tiltEntryTimer !== null) clearTimeout(tiltEntryTimer);
      cardWrap.classList.add('tilt-entering');
      tiltEntryTimer = setTimeout(() => {
        cardWrap.classList.remove('tilt-entering');
        tiltEntryTimer = null;
      }, 800);
    };
    connectTiltSmoothlyRef.current = connectTiltSmoothly;

    // 进卡登记与揭开后追位共用：档位登记 +（外围转场时）入场缓动 + 对准指针
    const engagePointerAt = (clientX: number, clientY: number) => {
      const continuing = isTrackingOutside;
      stopOutsideTracking();
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      mouseLeaveDelay = null;
      cardWrap.classList.add('tilt-tracking');
      if (!continuing) connectTiltSmoothly();
      trackCardPointer({ clientX, clientY });
    };
    const onMouseEnter = (e: MouseEvent) => engagePointerAt(e.clientX, e.clientY);
    const onMouseLeave = () => {
      isTrackingOutside = true;
      window.addEventListener('mousemove', trackOutsidePointer, { passive: true });
      scheduleOutsideRest();
    };
    // 揭开后的追位：指针停在卡内→按进卡同款立即对准；停在卡外→接外围跟随档。
    // 调用时机是磨砂散尽的回调（veiledRef 已摘），入场缓动由调用方先行接好——
    // 跟随本身挂在 mousemove 上，鼠标不动就没有事件，卡面永远对不准指针
    const catchUpToPointer = () => {
      if (lastClientX === null || lastClientY === null) return;
      const rect = cardWrap.getBoundingClientRect();
      const inside =
        lastClientX >= rect.left && lastClientX <= rect.right &&
        lastClientY >= rect.top && lastClientY <= rect.bottom;
      if (inside) {
        engagePointerAt(lastClientX, lastClientY);
      } else {
        if (!isTrackingOutside) onMouseLeave();
        trackCardPointer({ clientX: lastClientX, clientY: lastClientY });
      }
    };
    catchUpRef.current = catchUpToPointer;

    cardWrap.addEventListener('mousemove', onMouseMove);
    cardWrap.addEventListener('mouseenter', onMouseEnter);
    cardWrap.addEventListener('mouseleave', onMouseLeave);

    return () => {
      fontsCancelled = true;
      if (panelMorphFrame !== null) cancelAnimationFrame(panelMorphFrame);
      contentSizeObserver.disconnect();
      contentObserver?.disconnect();
      window.removeEventListener('resize', evaluateDeviceThreshold);
      cardWrap.removeEventListener('mousemove', onMouseMove);
      cardWrap.removeEventListener('mouseenter', onMouseEnter);
      cardWrap.removeEventListener('mouseleave', onMouseLeave);
      stopOutsideTracking();
      window.removeEventListener('mousemove', recordPointer);
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      if (tiltEntryTimer !== null) clearTimeout(tiltEntryTimer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 进场编排：开演期间并行取数，完毕后按签到状态分岔。
  // 卡页仪式按原版节奏重开一场：布景主题底 + 2.2s 最短驻留（原版 MIN_CYCLES_DURATION）；
  // 登录场带来的开场遮罩（半透明、900ms）让位，在其之下消散。
  useEffect(() => {
    let cancelled = false;
    let stageClearTimer: ReturnType<typeof setTimeout> | null = null;
    const boot = bootOverlay && bootOverlay.element.isConnected ? bootOverlay : null;
    boot?.dissolve();
    const overlay =
      window.LoadingOverlay?.play({
        force: true,
        minShow: 2200,
        background: pageVeilColor(),
      }) ?? null;
    (async () => {
      const [snap, dataFiles, wallpaper] = await Promise.all([
        fetchCardSnapshot(),
        loadCardDataFiles(),
        loadWallpaper(),
      ]);
      if (cancelled) return;
      setBgUrl(wallpaper.bg);
      frostUrlRef.current = wallpaper.frost;
      setSnapshot(snap);
      setFiles(dataFiles);
      setPickedHitokoto(getLocalHitokoto(dataFiles.corpus));
      const unsigned = snap.signedIn !== true;
      if (unsigned && cardRef.current && window.LoadingOverlay) {
        // 未签待机：整面卡可点（修"按钮难点"），中央一行轻触提示（文案用户定稿）。
        // is-veiled 同时把卡面内衬环临时藏起，防止毛玻璃把这条线糊成晕边
        const hint = document.createElement('div');
        hint.className = 'sign-text';
        hint.textContent = '-- 轻触签到 --';
        const veil = window.LoadingOverlay.veil(cardRef.current, { button: hint });
        applyFrost(veil, frostUrlRef.current);
        veil.element.addEventListener('click', () => signRef.current());
        veilRef.current = veil;
        veiledRef.current = true;
        setVeilActive(true);
      }
      overlay?.dissolve(undefined, () => {
        setStageVisible(true);
        // 原版 blur-in 的残留 filter: blur(0px) 会让 fixed 舞台每帧背着渲染表面走
        // （虚拟光标每帧成本 2~3 倍的最大单因子）：转场（0.2s 延迟 + 0.8s）结束后
        // 清成 none，视觉无差、合成成本归零
        stageClearTimer = setTimeout(() => {
          const stage = stageRef.current;
          if (stage) stage.style.filter = 'none';
        }, 1100);
      });
    })();
    return () => {
      cancelled = true;
      if (stageClearTimer !== null) clearTimeout(stageClearTimer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 卡页沿用登录布景与右上角主题切换，仅锁滚动
  useEffect(() => {
    document.body.classList.add('fortune-view');
    return () => {
      document.body.classList.remove('fortune-view');
    };
  }, []);

  // 冬眠双触发：标签页隐入后台，或前台 5 分钟无任何输入——活卡（已签到）
  // 退回未签待机同款磨砂：入眠先归位（切屏瞬时、空闲走动画藏在幕布后），
  // 盖严后 dormant 掐掉卡面全部动画/过渡定格，保活成本趋零；字样
  // "-- 轻触唤醒 --"，数值留在前端内存，唤醒只消散磨砂、不重取数。
  // 未签待机本就是磨砂态，不重复处理；签到转场中不接管；
  // 冬眠期输入只续命计时器（enterDormant 自守卫），轻触才真唤醒。
  useEffect(() => {
    const enterDormant = () => {
      if (signingRef.current) return;
      const card = cardRef.current;
      const stage = stageRef.current;
      if (!card || !stage || veiledRef.current) return;
      const hint = document.createElement('div');
      hint.className = 'sign-text';
      hint.textContent = '-- 轻触唤醒 --';
      const veil = window.LoadingOverlay?.veil(card, { button: hint });
      if (!veil) return;
      applyFrost(veil, frostUrlRef.current);
      veil.element.addEventListener('click', () => wakeRef.current());
      veilRef.current = veil;
      veiledRef.current = true;
      setVeilActive(true);
      if (document.hidden) {
        // 切屏休眠：后台页 rAF 与定时器全冻结，淡入/定格若按前台节奏等
        // transitionend，整条链路会推迟到回来的那一帧齐爆——旧角度悬着、
        // 磨砂突现、归位闪跳。改为当场掐过渡瞬时归位定格、磨砂直接盖严，
        // 一切在用户看不见时就位，回来只有静止的正位卡和满幕磨砂。
        stage.classList.add('dormant');
        restCardRef.current?.();
      } else {
        // 前台空闲休眠：先归位再盖幕——归位走活着的过渡动画（悬停 0.6s /
        // 常态 1s 档原样），与磨砂 0.8s 淡入同步铺开、藏在幕布后面；盖严
        // （transitionend 或兜底）才 dormant 定格收尾差，全程无可见跳变。
        restCardRef.current?.();
        veil.element.classList.add('loading-fade');
        requestAnimationFrame(() => requestAnimationFrame(() => {
          veil.element.classList.remove('loading-fade');
        }));
        const freeze = () => {
          if (veilRef.current !== veil) return; // 定格前已被唤醒，不再动过渡
          stage.classList.add('dormant');
          restCardRef.current?.();
        };
        veil.element.addEventListener('transitionend', function onFade(event) {
          if (event.target !== veil.element || event.propertyName !== 'opacity') return;
          veil.element.removeEventListener('transitionend', onFade);
          freeze();
        });
        window.setTimeout(freeze, 1200); // 兜底：transitionend 可能不回火
      }
    };
    const onVisibility = () => {
      if (document.hidden) enterDormant();
    };
    let idleTimer: ReturnType<typeof setTimeout> | null = null;
    const resetIdle = () => {
      if (idleTimer !== null) clearTimeout(idleTimer);
      idleTimer = setTimeout(enterDormant, DORMANT_IDLE_MS);
    };
    const onActivity = () => resetIdle();
    const activityEvents = ['mousemove', 'pointerdown', 'keydown', 'wheel'] as const;
    activityEvents.forEach(event => window.addEventListener(event, onActivity, { passive: true }));
    document.addEventListener('visibilitychange', onVisibility);
    resetIdle();
    return () => {
      if (idleTimer !== null) clearTimeout(idleTimer);
      activityEvents.forEach(event => window.removeEventListener(event, onActivity));
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, []);

  const sign = () => {
    if (signing) return;
    setSigning(true);
    signingRef.current = true;
    // v1：签到域未接入，锁定本日尺寸后直接放行；后端就位后此处先 POST 再消散
    lockSizeRef.current?.();
    setJustSigned(true);
    const veil = veilRef.current;
    veilRef.current = null;
    if (veil) {
      // 摘掉 is-veiled：内衬环此刻随 2.5s 过渡淡回，前 0.8s 藏在正在消散的磨砂后面，
      // 散尽时用户看到的卡面与原版无差。消散走遮罩资产的转场（transitionend 收场），
      // 散尽才交还 3D 跟随
      setVeilActive(false);
      veil.dissolve(() => {
        veiledRef.current = false;
        setSigning(false);
        signingRef.current = false;
        // 揭开即接管：入场缓动让首次角度响应线性滑入，而非从正位突跳
        connectTiltSmoothlyRef.current?.();
        catchUpRef.current?.();
      });
    } else {
      setSigning(false);
      signingRef.current = false;
    }
  };
  signRef.current = sign;

  // 冬眠唤醒：不重取数——揭幕前先压平残角（dormant 未摘、过渡全斩，瞬时且藏在
  // 满幕磨砂后面，任何时序意外都无从闪复位），再摘 dormant 恢复过渡、按签到
  // 同款节奏消散磨砂；散尽接管 3D 并朝指针当前方位追一下
  const wake = () => {
    const veil = veilRef.current;
    if (!veil) return;
    veilRef.current = null;
    restCardRef.current?.();
    stageRef.current?.classList.remove('dormant');
    setVeilActive(false);
    veil.dissolve(() => {
      veiledRef.current = false;
      connectTiltSmoothlyRef.current?.();
      catchUpRef.current?.();
    });
  };
  wakeRef.current = wake;

  const data = snapshot ?? EMPTY_SNAPSHOT;
  const now = new Date();
  const weekDays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
  const dateText = `${now.getFullYear()}/${String(now.getMonth() + 1).padStart(2, '0')}/${String(now.getDate()).padStart(2, '0')} ${weekDays[now.getDay()]}`;
  const displayName = data.name ?? '陌路人';
  const greeting = getLocalGreeting(now.getHours(), files?.settings ?? null);
  const quote = data.hitokoto ?? pickedHitokoto;
  const hitokotoText = quote ? `-- ${quote} --` : '—';
  const fortune = data.fortuneText ?? getFortuneText(data.luck, files?.settings ?? null);
  const luckText = data.luck === null ? (fortune ?? '运势 —') : `${fortune ? `${fortune} • ` : ''}${data.luck}🍀`;
  const experience = getExperienceView(data, files?.settings ?? null);
  const signTime = data.signTime ? new Date(data.signTime) : null;
  const signedTodaySnapshot =
    data.signedIn === true && (!signTime || (signTime <= now && signTime.toDateString() === now.toDateString()));
  const signedToday = signedTodaySnapshot || justSigned;
  const signTitle = signedToday
    ? '今日已签到'
    : data.signedIn === false
      ? '未签到'
      : data.signedIn === true
        ? '签到记录'
        : '签到状态';
  const signPeriod = signTime
    ? (files?.settings?.timeGreetings ?? []).find(item => signTime.getHours() >= item.range[0] && signTime.getHours() < item.range[1])?.period ?? null
    : null;
  const numberText = (value: number | null) =>
    value === null ? '—' : new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 2 }).format(value);

  const cardStyle: CSSProperties = {
    '--exp-old-width': `${experience.oldPercent}%`,
    '--exp-new-width': `${experience.newPercent}%`,
    '--exp-total-width': `${experience.oldPercent + experience.newPercent}%`,
    '--exp-old-display': experience.oldPercent > 0 ? 'block' : 'none',
    '--exp-new-display': experience.newPercent > 0 ? 'block' : 'none',
  } as CSSProperties;

  const rarityClass = experience.rarity > 0 ? ` rarity-${experience.rarity}` : '';
  const year = now.getFullYear();

  return createPortal(
    <>
      <div className={`fortune-stage${stageVisible ? ' visible' : ''}`} ref={stageRef}>
        <div className="card-wrap" ref={wrapRef}>
          <div
            className={`card content-scaled${signedToday ? ' is-signed-in' : ''}${veilActive ? ' is-veiled' : ''}${rarityClass}`}
            ref={cardRef}
            style={cardStyle}
          >
            <div
              className="card-bg"
              ref={bgRef}
              style={{
                backgroundImage: bgUrl
                  ? `linear-gradient(rgba(0, 0, 0, 0.35), rgba(0, 0, 0, 0.35)), url('${bgUrl}')`
                  : undefined,
              }}
            />
            <div className="card-content">
              <div className="header">
                <div className="avatar-wrapper avatar-glow">
                  <img className="avatar-img" src="/assets/card-avatar.png" alt="AVATAR" />
                </div>
                <div className="header-info-bar">
                  <span className="greeting">{greeting}, {displayName}</span>
                  <span className="date-info">{dateText}</span>
                </div>
              </div>
              <div className="center-stats">
                <div className="glass-card" style={{ flex: 1 }}>
                  <div className="sign-title">{signTitle}</div>
                  <div className="sign-sub">{signPeriod ? `${signPeriod} ` : ''}{data.eventName ?? '—'}</div>
                  <div className="sign-exp-hint">{data.eventDescription ?? '—'}</div>
                </div>
                <div className="glass-card" style={{ flex: 1 }}>
                  <div className="asset-line">
                    <span className="asset-label">🪙 钱包</span>
                    <div className="asset-content">
                      <div className="asset-val">{numberText(data.walletBalance)}</div>
                    </div>
                  </div>
                  <div className="asset-line">
                    <span className="asset-label">🏦 银行</span>
                    <div className="asset-content">
                      <div className="asset-val">{numberText(data.bankBalance)}</div>
                    </div>
                  </div>
                </div>
              </div>
              <div className="footer-area">
                <div className="level-luck-row">
                  <div className="info-text">
                    <span className="user-title" style={{ display: data.title ? 'inline' : 'none' }}>
                      {data.title ? `[${data.title}] ` : ''}
                    </span>
                    <span>{experience.label}</span>
                  </div>
                  <div className="info-text luck-info">{luckText}</div>
                </div>
                <div className="exp-bar-container">
                  <div className="bar-old" />
                  <div className="bar-new" />
                  <div className="bar-empty" />
                  <div className="bar-content-layer">
                    <span className="hitokoto-inline">{hitokotoText}</span>
                    <span className="exp-num-right">{experience.text}</span>
                  </div>
                </div>
                <div className="copyright">For {displayName} | TianTing © {year}</div>
              </div>
            </div>
          </div>
        </div>
      </div>
      <button className="fortune-logout" type="button" onClick={onLogout}>退出登录</button>
    </>,
    document.body,
  );
}
