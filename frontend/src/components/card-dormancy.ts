// 卡片冬眠：标签页隐入后台或前台 5 分钟无输入 → 活卡退回磨砂待机（自 fortune-card.tsx 移出）。
// 纯函数（非 hook）：返回清理函数，由 React 壳的 useEffect 挂载。
import { applyFrostOrBake } from './card-media';

// 前台无输入的冬眠阈值
export const DORMANT_IDLE_MS = 5 * 60 * 1000;

export interface DormancyDeps {
  signingRef: { current: boolean }; // 签到转场中不接管
  cardRef: { current: HTMLElement | null };
  stageRef: { current: HTMLElement | null };
  modeRef: { current: 'boot' | 'veiled' | 'active' | 'dormant' };
  veilRef: { current: { element: HTMLElement; dissolve: (onDone?: () => void) => void } | null };
  veilKindRef: { current: 'sign' | 'dormant' | null };
  wakeRef: { current: () => void };
  restCardRef: { current: ((immediate?: boolean) => void) | null };
  frostUrlRef: { current: string | null }; // 烘焙待机磨砂
  bgUrlRef: { current: string | null }; // 壁纸地址（磨砂缺失时就地补烘）
  setVeilActive: (active: boolean) => void;
}

export function watchDormancy(deps: DormancyDeps): () => void {
  const { signingRef, cardRef, stageRef, modeRef, veilRef, veilKindRef, wakeRef, restCardRef, frostUrlRef, bgUrlRef, setVeilActive } = deps;
  const enterDormant = () => {
    if (signingRef.current) return;
    const card = cardRef.current;
    const stage = stageRef.current;
    if (!card || !stage || modeRef.current !== 'active') return;
    const hint = document.createElement('div');
    hint.className = 'sign-text';
    hint.textContent = '-- 轻触唤醒 --';
    const veil = window.LoadingOverlay?.veil(card, { button: hint });
    if (!veil) return;
    // 磨砂：烘焙图在就铺；缺了（晚到/竞态/烘焙失败）就地补烘
    applyFrostOrBake(veil, frostUrlRef.current, bgUrlRef.current);
    // 唤醒双通道：click + pointerup。触屏轻点常因微位移被 touchmove 的
    // preventDefault 掐掉 click 合成；pointerup 不依赖 click，必到。
    // 两通道都走 wakeRef，wake 内部幂等（veilRef 摘除后即返回）
    const wakeOnce = () => wakeRef.current();
    veil.element.addEventListener('click', wakeOnce);
    veil.element.addEventListener('pointerup', wakeOnce);
    veilRef.current = veil;
    veilKindRef.current = 'dormant';
    modeRef.current = 'veiled';
    setVeilActive(true);
    const setDormant = () => {
      modeRef.current = 'dormant';
      stage.classList.add('dormant');
    };
    if (document.hidden) {
      // 切屏休眠：后台页 rAF 与定时器全冻结，弹簧滑行会停在半途悬着旧角度。
      // 当场写死正位（immediate）+ 磨砂直接盖严，一切在用户看不见时就位，
      // 回来只有静止的正位卡和满幕磨砂
      setDormant();
      restCardRef.current?.(true);
    } else {
      // 前台空闲休眠：先归位再盖幕——归位走弹簧滑行（活着的循环），与磨砂
      // 0.8s 淡入同步铺开、藏在幕布后面；盖严（transitionend 或兜底）才
      // dormant 定格收尾差，全程无可见跳变
      restCardRef.current?.();
      veil.element.classList.add('loading-fade');
      requestAnimationFrame(() => requestAnimationFrame(() => {
        veil.element.classList.remove('loading-fade');
      }));
      const freeze = () => {
        if (veilRef.current !== veil) return; // 定格前已被唤醒，不再动过渡
        setDormant();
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
}
