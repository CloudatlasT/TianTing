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
  postCheckin,
  type CardDataFiles,
  type CardSnapshot,
} from '../fortune-logic';

const BG_SOURCE = 'https://api.yppp.net/api.php';
const SCREEN_THRESHOLD = 600; // 宽/窄设备判定阈值
const CONTENT_BASE_WIDTH = 790;
const CONTENT_BASE_HEIGHT = 474;
const CONTENT_TALL_RATIO = 1.3333;
const PANEL_MORPH_DURATION = 1200;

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
// 头部脚本定死，取 .login-background 的解析底色（昼 #F8F4ED / 夜 #222）。
// 必须是这枚实底——模块默认的半透明主题色叠在布景壁纸上会透出照片，
// 整屏发白发灰；实底才是干净的色面 + 骨牌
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
    // 按蒙版显示分辨率烘焙：固定 1400px 在大窗口/高 DPR 下被拉大显示，磨砂连同
    // JPEG 块一起放大——糊上叠脏。分辨率系数 k 同比放大模糊半径与外边距，观感
    // 与 1400 基准一致；图源小于需求时不放大
    const card = document.querySelector('.card');
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const need = card ? Math.round((card.offsetWidth + 160) * dpr) : 1400;
    const W = Math.max(700, Math.min(need, img.naturalWidth || 1400));
    const k = W / 1400;
    const H = Math.round(img.naturalHeight * (W / img.naturalWidth)) || 900;
    const canvas = document.createElement('canvas');
    canvas.width = W;
    canvas.height = H;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    const m = Math.round(70 * k);
    ctx.filter = 'none';
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    ctx.filter = `blur(${(26 * k).toFixed(1)}px)`;
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    return canvas.toDataURL('image/jpeg', 0.95);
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
  const signRef = useRef<() => void>(() => {});
  const veilRef = useRef<VeilHandle | null>(null);
  const veiledRef = useRef(false); // 待机期冻结 3D 倾斜：整面卡是点击区，不许在光标下飘
  const restCardRef = useRef<(() => void) | null>(null); // 冬眠用：tilt 回正接口（returnCardToRest 的桥）
  const signingRef = useRef(false); // 冬眠守卫：签到转场进行中不接管
  const wakeRef = useRef<() => void>(() => {});
  const frostUrlRef = useRef<string | null>(null); // 烘焙待机磨砂（loadWallpaper 产出）
  const frostLayerRef = useRef<HTMLDivElement>(null); // 面板磨砂取景窗层（.card 内、card-bg 之上）
  const frostSyncRef = useRef<(() => void) | null>(null); // 取景窗对位入口（布局引擎产出）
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

    // ================= 双固定尺寸管理 =================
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
        setTimeout(() => {
          cardWrap.classList.remove('morphing');
          snapCardToDevice(); // 形变后居中留白变了，重新对齐设备像素
          syncFrostPanes(); // 形变落定按最终几何收位
        }, 800);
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
      syncFrostPanes(); // 缩放/形变全路径的对位钩子：面板几何随内容引擎变化，取景窗跟住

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
    const snapCardToDevice = () => {
      if (cardWrap.classList.contains('tilt-tracking') || cardWrap.classList.contains('tilt-entering')) return;
      snapChase = 0;
      const chase = () => {
        if (applySnap() && snapChase < 3) {
          snapChase++;
          requestAnimationFrame(chase);
        }
      };
      chase();
    };
    const onWrapTransitionEnd = (e: TransitionEvent) => {
      if (e.propertyName === 'width' || e.propertyName === 'height') snapCardToDevice();
    };
    cardWrap.addEventListener('transitionend', onWrapTransitionEnd);

    // 初始化卡片尺寸：按初始视口设定（尺寸永远跟随窗口，签到不改——原版行为）
    evaluateDeviceThreshold();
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
      evaluateDeviceThreshold();
      snapCardToDevice();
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
    let tiltEntryTimer: ReturnType<typeof setTimeout> | null = null;
    let tiltFastTimer: ReturnType<typeof setTimeout> | null = null; // 追位软起手后补挂快档的短计时器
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
      // 变换串不挂 translateZ：800px 透视下任何非零 Z 都会把整卡投影成分数像素盒、
      // 整层双线性重采样（壁纸发糊根因）；backdrop-filter 已弃，静止态降级无碍
      card.style.transform = `rotateY(${rX}deg) rotateX(${rY}deg)`;

      if (cardBg) {
        // 视差量取整到 1px：非零小数位移会让背景层永远停在分数像素上重采样
        // （发糊）。步进由 1s transform 过渡抹平，落定必在整数位；取景窗复制品
        // 走同一取整量，对位不破
        const tX = Math.round(mousePX * -160);
        const tY = Math.round(mousePY * -100);
        cardBg.style.transform = `translateX(${tX}px) translateY(${tY}px)`;
        // 取景窗内的背景复制品走同一视差量（合成器通道，见 syncFrostPanes 注释）
        card.style.setProperty('--bg-parallax-x', `${tX}px`);
        card.style.setProperty('--bg-parallax-y', `${tY}px`);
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
      if (tiltFastTimer !== null) clearTimeout(tiltFastTimer);
      tiltFastTimer = null;
      cardWrap.classList.remove('tilt-tracking', 'tilt-entering');
      mouseX = 0;
      mouseY = 0;
      updateCardTransform();
      // 回正过渡（1s）走完才算落定，落定即补对位——清掉悬停/缩放期间错过的几何变化
      if (frostRestTimer !== null) clearTimeout(frostRestTimer);
      frostRestTimer = setTimeout(() => {
        frostRestTimer = null;
        frostSettled = true;
        snapCardToDevice(); // 倾斜期间 resize 曾被跳过，落定后补一次（幂等）
        syncFrostPanes();
      }, 1100);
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
    // 对位几何的两条来源：落定态用 rect（像素级精确）；倾斜中与回正过渡中的
    // rect 是旋转投影包围盒，量出来就是错的（取景窗会按错几何开窗、糊到空隙上
    // ——实测翻车过的坑）——改走 offset 布局链：offsetLeft/offsetWidth 是布局值，
    // 不受 transform 影响，配合内容缩放 (--content-scale) 映射回卡面局部坐标。
    // 两条路指向同一局部坐标系，交接处结构一致。engage 置未落定，
    // 回正过渡走完（1.1s）置回落定并按 rect 补一次精确对位。
    // 写入走几何比对缓存：没变的帧零写（getComputedStyle 只在补圆角缓存时跑
    // 一次）——形变/缩放期间的逐帧对位只落真变化的笔，静态帧零成本
    let frostSettled = true;
    let frostRestTimer: ReturnType<typeof setTimeout> | null = null;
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
          if (frostSettled) {
            const cardRect = card.getBoundingClientRect();
            const rect = el.getBoundingClientRect();
            if (!cardRect.width || !rect.width) continue;
            placePane(entry, el, rect.left - cardRect.left, rect.top - cardRect.top, rect.width, rect.height, s);
          } else {
            // 倾斜中：布局链 + 内容缩放映射（面板在 .card-content 缩放子树内，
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

    const trackOutsidePointer = (e: MouseEvent) => {
      if (e.clientX === lastPointerX && e.clientY === lastPointerY) return;
      trackCardPointer(e);
      scheduleOutsideRest();
    };

    const onMouseMove = (e: MouseEvent) => trackCardPointer(e);
    // 进出场登记不设待机守卫：tilt-tracking 档位必须在待机期就挂上，
    // 否则毛玻璃散去后 transform 还挂在 1s 回弹缓动上，跟随会"一顿一顿"
    // 入场缓动：3D 管线接管（初次进入或待机/冬眠揭开）时用 0.45s S 曲线滑入，
    // 避免从正位按前载贝塞尔瞬跳到对鼠标的角度；时长须与 CSS 缓启档同步，
    // 线性长档会产生恒速滑行的粘滞感（见 fortune-card.css 缓启档注释）
    const runTiltEntryExpiry = () => {
      if (tiltEntryTimer !== null) clearTimeout(tiltEntryTimer);
      tiltEntryTimer = setTimeout(() => {
        cardWrap.classList.remove('tilt-entering');
        tiltEntryTimer = null;
      }, 500);
    };
    const connectTiltSmoothly = () => {
      cardWrap.classList.add('tilt-entering');
      runTiltEntryExpiry();
    };
    connectTiltSmoothlyRef.current = connectTiltSmoothly;

    // 进卡登记与揭开后追位共用：档位登记 +（外围转场时）入场缓动 + 对准指针。
    // softStart（揭开后追位起手）：先不挂快档，第一段落进常态 1s 缓入缓出——
    // 从静止零速起步、零速到位滑向指针，250ms 后才补挂快档（进行中的过渡
    // 不受档位切换影响）。按进卡档起手的话，前载贝塞尔从静止瞬间全速，
    // 就是唤醒追位那口"突然"
    const engagePointerAt = (clientX: number, clientY: number, opts?: { softStart?: boolean }) => {
      const continuing = isTrackingOutside;
      stopOutsideTracking();
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      mouseLeaveDelay = null;
      // 进卡即离落定态（倾斜中量不得），顺带清掉挂起的回正补对位
      frostSettled = false;
      if (frostRestTimer !== null) clearTimeout(frostRestTimer);
      frostRestTimer = null;
      if (opts?.softStart) {
        cardWrap.classList.remove('tilt-tracking');
        if (tiltFastTimer !== null) clearTimeout(tiltFastTimer);
        tiltFastTimer = setTimeout(() => {
          cardWrap.classList.add('tilt-tracking');
          tiltFastTimer = null;
        }, 250);
        connectTiltSmoothly();
      } else {
        cardWrap.classList.add('tilt-tracking');
        if (!continuing) {
          connectTiltSmoothly();
        } else if (tiltEntryTimer === null && cardWrap.classList.contains('tilt-entering')) {
          runTiltEntryExpiry(); // 外围冻结的慢速档回卡续期：重新计满才交快档
        }
      }
      trackCardPointer({ clientX, clientY });
    };
    const onMouseEnter = (e: MouseEvent) => engagePointerAt(e.clientX, e.clientY);
    const onMouseLeave = () => {
      isTrackingOutside = true;
      window.addEventListener('mousemove', trackOutsidePointer, { passive: true });
      // 外围跟随继承入场慢速档：边缘摸进来、大角度还在慢滑途中就滑出卡外的话，
      // 快档(0.6s 前载贝塞尔)会把慢速意图拦腰打断——外围期间冻结入场缓动的
      // 到期倒计时（类保留、速度不变），回卡内重新计满才交快档，归位时一并清账
      if (tiltEntryTimer !== null) {
        clearTimeout(tiltEntryTimer);
        tiltEntryTimer = null;
      }
      scheduleOutsideRest();
    };
    // 揭开后的追位：指针停在卡内→软起手滑向指针；停在卡外→接外围跟随档
    // （常态 1s 缓入缓出，本就是零速起手的滑行）。跟随本身挂在 mousemove 上，
    // 鼠标不动就没有事件，卡面永远对不准指针
    const catchUpToPointer = () => {
      if (lastClientX === null || lastClientY === null) return;
      const rect = cardWrap.getBoundingClientRect();
      const inside =
        lastClientX >= rect.left && lastClientX <= rect.right &&
        lastClientY >= rect.top && lastClientY <= rect.bottom;
      if (inside) {
        engagePointerAt(lastClientX, lastClientY, { softStart: true });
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
      window.removeEventListener('resize', onWindowResize);
      cardWrap.removeEventListener('transitionend', onWrapTransitionEnd);
      cardWrap.removeEventListener('mousemove', onMouseMove);
      cardWrap.removeEventListener('mouseenter', onMouseEnter);
      cardWrap.removeEventListener('mouseleave', onMouseLeave);
      stopOutsideTracking();
      window.removeEventListener('mousemove', recordPointer);
      if (mouseLeaveDelay !== null) clearTimeout(mouseLeaveDelay);
      if (tiltEntryTimer !== null) clearTimeout(tiltEntryTimer);
      if (tiltFastTimer !== null) clearTimeout(tiltFastTimer);
      if (frostRestTimer !== null) clearTimeout(frostRestTimer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 进场编排：开演期间并行取数，完毕后按签到状态分岔。
  // 进场遮罩全局只有一场——entry.tsx 开演（登录页同款，默认 900ms 最短驻留），
  // 卡片页接管它的消散时机：数据就绪才放行；遮罩已失联（组件重挂）才就地重开。
  // 接管时把底色换成卡页布景实底（pageVeilColor）：登录场的半透明主题色
  // 会让布景壁纸透出来，整屏发白发灰——卡页开演只认实底
  useEffect(() => {
    let cancelled = false;
    let stageClearTimer: ReturnType<typeof setTimeout> | null = null;
    const overlay =
      bootOverlay && bootOverlay.element.isConnected
        ? bootOverlay
        : (window.LoadingOverlay?.play({ background: pageVeilColor() }) ?? null);
    if (bootOverlay && overlay === bootOverlay) {
      overlay.element.style.setProperty('--loading-overlay-bg', pageVeilColor());
    }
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

  // 取景窗首排：壁纸与数据就绪、卡面布局落定后按最终几何开窗（形变/尺寸变化
  // 的重对位由布局引擎内的钩子负责）
  useEffect(() => {
    if (!bgUrl) return;
    const timer = setTimeout(() => frostSyncRef.current?.(), 500);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bgUrl, snapshot]);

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
    // 先 POST 落账（幂等，重复请求返回已签状态），成功才揭幕——失败保持
    // 磨砂待机可再点，绝不假装签上。揭幕时以服务端返回的快照刷新整卡，
    // 经验/钱包/运势/事件与账本严格一致
    (async () => {
      const snapshot = await postCheckin();
      if (!snapshot) {
        setSigning(false);
        signingRef.current = false;
        return;
      }
      setSnapshot(snapshot);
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
          // 揭开即接管：追位软起手，从正位零速滑向指针，而非瞬间全速
          connectTiltSmoothlyRef.current?.();
          catchUpRef.current?.();
        });
      } else {
        setSigning(false);
        signingRef.current = false;
      }
    })();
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
  // 金额表现（原身 utils/format.ts formatMoney 原样）：<10 万走千分位，
  // ≥10 万转科学计数法简写（如 2.31^6）——大数额不再把卡面撑爆
  const formatMoney = (value: number) => {
    if (value < 100000) return value.toLocaleString('en-US');
    const [mantissa, exponent] = value.toExponential(2).split('e');
    return `${mantissa}^${parseInt(exponent, 10)}`;
  };
  const numberText = (value: number | null) => (value === null ? '—' : formatMoney(value));

  const cardStyle: CSSProperties = {
    '--exp-old-width': `${experience.oldPercent}%`,
    '--exp-new-width': `${experience.newPercent}%`,
    '--exp-total-width': `${experience.oldPercent + experience.newPercent}%`,
    '--exp-old-display': experience.oldPercent > 0 ? 'block' : 'none',
    '--exp-new-display': experience.newPercent > 0 ? 'block' : 'none',
    // 取景窗内的背景复制品与 .card-bg 同源（见 syncFrostPanes 注释）
    '--card-bg-image': bgUrl
      ? `linear-gradient(rgba(0, 0, 0, 0.35), rgba(0, 0, 0, 0.35)), url('${bgUrl}')`
      : undefined,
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
            <div className="frost-pane-layer" ref={frostLayerRef} />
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
