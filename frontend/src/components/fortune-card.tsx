// 签到卡片页：自 Avum Hub 卡片移植。
// 结构对齐原版（宽/窄双尺寸形变、内容等比缩放、3D 悬停透视、背景视差），
// 虚拟光标体系不迁。进场编排按设计稿拍板：
//   开演（全屏磨砂 + 骨牌）→ 并行取数 → 分岔：
//   已签 → 消散放行；未签/未知 → 卡面毛玻璃 + 签到按钮待机 → 点击 → 完成后卡面消散。
// v1 数据源仅会话用户名；签到域接入后 fetchCardSnapshot 换接口，流程骨架不动。
// 结构：React 壳（模式状态源/进场编排/签到与唤醒/渲染）住本文件；引擎实体已归位：
//   card-engine.ts 布局+3D 透视 · card-media.ts 壁纸/磨砂管线 · card-dormancy.ts 冬眠 · lib/format.ts 金额

import { useEffect, useRef, useState, type CSSProperties } from 'react';
import { createPortal } from 'react-dom';
// 样式经 styles.css @import 走 tailwind 管道进 comet-card.css
// （CSP style-src 'self'，且本构建只有一条 CSS 产物，JS import 的 css 进不了产物）
import {
  fetchCardSnapshot,
  getExperienceView,
  getFortuneText,
  getLocalGreeting,
  getLocalHitokoto,
  filterHitokotoForTall,
  loadCardDataFiles,
  normalizeCardData,
  postCheckin,
  type CardDataFiles,
  type CardSnapshot,
} from '../fortune-logic';
import { mountCardEngine, SCREEN_THRESHOLD, type CardMode } from './card-engine';
import { applyFrostOrBake, loadWallpaper, pageVeilColor } from './card-media';
import { watchDormancy } from './card-dormancy';
import { numberText } from '../lib/format';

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
const WEEK_DAYS = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000;

/// 北京业务日 YYYY-MM-DD（与服务端签到日同源）。
function beijingToday(now = Date.now()): string {
  const shifted = new Date(now + BEIJING_OFFSET_MS);
  const year = shifted.getUTCFullYear();
  const month = String(shifted.getUTCMonth() + 1).padStart(2, '0');
  const day = String(shifted.getUTCDate()).padStart(2, '0');
  return `${year}-${month}-${day}`;
}

/// 距下一个北京零点的毫秒数（页面跨天自动刷新用）。
function nextBeijingMidnightDelay(now = Date.now()): number {
  const shifted = new Date(now + BEIJING_OFFSET_MS);
  const next = Date.UTC(
    shifted.getUTCFullYear(),
    shifted.getUTCMonth(),
    shifted.getUTCDate() + 1,
  ) - BEIJING_OFFSET_MS;
  return Math.max(1000, next - now);
}

function weekdayForBusinessDay(day: string): string {
  const [year, month, date] = day.split('-').map(Number);
  const index = new Date(Date.UTC(year, month - 1, date)).getUTCDay();
  return WEEK_DAYS[index] ?? '';
}

export default function FortuneCardPage({
  bootOverlay,
  onLogout,
  logoutError = null,
}: {
  bootOverlay?: OverlayHandle | null;
  onLogout: () => void;
  logoutError?: string | null;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const cardRef = useRef<HTMLDivElement>(null);
  const bgRef = useRef<HTMLDivElement>(null);
  const signRef = useRef<() => void>(() => {});
  const veilRef = useRef<VeilHandle | null>(null);
  const veilKindRef = useRef<'sign' | 'dormant' | null>(null);
  const snapshotRef = useRef<CardSnapshot | null>(null);
  const lastRefreshRef = useRef(0);
  // 卡面权威模式（命令式侧的唯一状态源）：boot 数据未定 / veiled 磨砂盖卡
  // （开机待机+签到+休眠共用）/ active 跟随中 / dormant 盖严定格。
  // veiled/dormant 都冻结倾斜跟随——整面卡是点击区，不许在光标下飘
  const modeRef = useRef<CardMode>('boot');
  const restCardRef = useRef<((immediate?: boolean) => void) | null>(null); // 冬眠用：tilt 回正接口（returnCardToRest 的桥）
  const signingRef = useRef(false); // 冬眠守卫：签到转场进行中不接管
  const wakeRef = useRef<() => void>(() => {});
  const frostUrlRef = useRef<string | null>(null); // 烘焙待机磨砂（loadWallpaper 产出）
  const bgUrlRef = useRef<string | null>(null); // 壁纸地址（磨砂缺失时供就地补烘）
  const frostLayerRef = useRef<HTMLDivElement>(null); // 面板磨砂取景窗层（.card 内、card-bg 之上）
  const frostSyncRef = useRef<(() => void) | null>(null); // 取景窗对位入口（布局引擎产出）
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
  // 昼夜主题跟随：布景脚本把主题写在 <html data-theme>，属性一变即重算
  // 卡面压暗档（白天提亮）——卡面与磨砂取景窗共用同一变量，天然同步
  const [theme, setTheme] = useState<'day' | 'night'>(() =>
    document.documentElement.dataset.theme === 'day' ? 'day' : 'night',
  );
  useEffect(() => {
    const root = document.documentElement;
    const observer = new MutationObserver(() =>
      setTheme(root.dataset.theme === 'day' ? 'day' : 'night'),
    );
    observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] });
    return () => observer.disconnect();
  }, []);
  // 卡面压暗档：夜晚维持原版 0.35，白天减到 0.24（浅色布景下整卡显得死黑，
  // 同时给次要文字留足对比度）。
  // 压暗走 --face-dim + multiply 混合（见 .card-bg 注释），图片层永不变——
  // 昼夜切换是纯颜色过渡，磨砂窗不再整图重栅格化
  const faceDim = theme === 'day' ? 0.24 : 0.35;
  const cardFaceImage = bgUrl ? `url('${bgUrl}')` : undefined;

  const applySnapshot = (next: CardSnapshot) => {
    snapshotRef.current = next;
    setSnapshot(next);
  };

  // 未签待机：整面卡可点（毛玻璃层本身是点击区），中央一行轻触提示。
  const createSignVeil = (): VeilHandle | null => {
    if (veilRef.current) return null;
    const card = cardRef.current;
    if (!card || !window.LoadingOverlay) return null;
    const hint = document.createElement('div');
    hint.className = 'sign-text';
    hint.textContent = '-- 轻触签到 --';
    const veil = window.LoadingOverlay.veil(card, { button: hint });
    applyFrostOrBake(veil, frostUrlRef.current, bgUrlRef.current);
    // 签到双通道：click + pointerup（触屏轻点常被 touchmove 的
    // preventDefault 掐掉 click 合成；sign 内部有 signing 守卫，幂等）
    veil.element.addEventListener('click', () => signRef.current());
    veil.element.addEventListener('pointerup', () => signRef.current());
    veilRef.current = veil;
    veilKindRef.current = 'sign';
    modeRef.current = 'veiled';
    setVeilActive(true);
    return veil;
  };

  const hideSignVeil = () => {
    const veil = veilRef.current;
    if (!veil) return;
    veilRef.current = null;
    veilKindRef.current = null;
    setVeilActive(false);
    veil.dissolve(() => {
      if (modeRef.current === 'veiled') modeRef.current = 'active';
      catchUpRef.current?.();
    });
  };

  // 跨天/回前台刷新：签到状态与日期都以服务端业务日为准。
  const refreshSnapshot = async (force = false) => {
    if (signingRef.current) return;
    const now = Date.now();
    if (!force && now - lastRefreshRef.current < 15000) return;
    lastRefreshRef.current = now;
    const next = await fetchCardSnapshot();
    const previous = snapshotRef.current;
    applySnapshot(next);
    if (previous?.businessDay && next.businessDay
      && previous.businessDay !== next.businessDay) {
      setJustSigned(false);
    }
    if (next.signedIn !== true) {
      if (!veilRef.current) createSignVeil();
    } else if (veilKindRef.current === 'sign') {
      hideSignVeil();
    }
  };

  // 布局引擎 + 3D 透视引擎：原版逐行移植（实体住 card-engine.ts，纯 DOM 零 React）；
  // 这里只把 refs 递过去并取回清理函数
  useEffect(() => {
    const cardWrap = wrapRef.current;
    const card = cardRef.current;
    if (!cardWrap || !card) return;
    return mountCardEngine({
      wrap: cardWrap,
      card,
      bg: bgRef.current,
      modeRef,
      stageRef,
      restCardRef,
      frostSyncRef,
      catchUpRef,
      frostLayerRef,
    });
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
      bgUrlRef.current = wallpaper.bg;
      frostUrlRef.current = wallpaper.frost;
      // 壁纸晚到：休眠蒙版可能在烘焙完成前就建了（开页秒切后台/锁屏），
      // 那时 frost 还是 null、蒙版无磨砂且不会再补——这里给在场的蒙版补铺
      if (veilRef.current) {
        applyFrostOrBake(veilRef.current, frostUrlRef.current, bgUrlRef.current);
      }
      applySnapshot(snap);
      setFiles(dataFiles);
      // 窄屏（size-tall）只抽 18 等宽字符内的短一言（用户钦定）；宽屏池子全开。
      // 快照自带的一言（后端下发）不在此限——那是另一条来源
      setPickedHitokoto(
        window.innerWidth >= SCREEN_THRESHOLD
          ? getLocalHitokoto(dataFiles.corpus)
          : getLocalHitokoto(filterHitokotoForTall(dataFiles.corpus)),
      );
      if (snap.signedIn !== true) {
        createSignVeil();
      }
      overlay?.dissolve(undefined, () => {
        setStageVisible(true);
        // 已签用户不建 veil，模式在开机散场即转 active；未签用户停在
        // veiled（签到揭幕才转 active），不能在这里盖掉
        if (modeRef.current === 'boot') modeRef.current = 'active';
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

  // 跨天/回前台刷新：休眠唤醒、标签页切回、bfcache 恢复、北京零点都要重取。
  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const onVisible = () => {
      if (!document.hidden) void refreshSnapshot();
    };
    document.addEventListener('visibilitychange', onVisible);
    window.addEventListener('pageshow', onVisible);
    window.addEventListener('focus', onVisible);
    const scheduleMidnight = () => {
      timer = setTimeout(async () => {
        await refreshSnapshot(true);
        if (!stopped) scheduleMidnight();
      }, nextBeijingMidnightDelay());
    };
    scheduleMidnight();
    return () => {
      stopped = true;
      if (timer !== null) clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVisible);
      window.removeEventListener('pageshow', onVisible);
      window.removeEventListener('focus', onVisible);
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

  // 冬眠双触发（标签页隐入后台 / 前台 5 分钟无输入）：机制与注释住 card-dormancy.ts
  useEffect(
    () =>
      watchDormancy({
        signingRef,
        cardRef,
        stageRef,
        modeRef,
        veilRef,
        veilKindRef,
        wakeRef,
        restCardRef,
        frostUrlRef,
        bgUrlRef,
        setVeilActive,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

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
      applySnapshot(snapshot);
      setJustSigned(true);
      const veil = veilRef.current;
      veilRef.current = null;
      veilKindRef.current = null;
      if (veil) {
        // 摘掉 is-veiled：内衬环此刻随 2.5s 过渡淡回，前 0.8s 藏在正在消散的磨砂后面，
        // 散尽时用户看到的卡面与原版无差。消散走遮罩资产的转场（transitionend 收场），
        // 散尽才交还 3D 跟随
        setVeilActive(false);
        veil.dissolve(() => {
          modeRef.current = 'active';
          setSigning(false);
          signingRef.current = false;
          // 揭开即接管：弹簧从正位零速滑向指针（软起手是固有性质）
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
    veilKindRef.current = null;
    restCardRef.current?.();
    // 摘 dormant：磨砂还在消散，模式退回 veiled（跟随仍冻结），散尽才 active
    stageRef.current?.classList.remove('dormant');
    modeRef.current = 'veiled';
    setVeilActive(false);
    veil.dissolve(() => {
      modeRef.current = 'active';
      catchUpRef.current?.();
      // 跨天/他处已签到等情况：唤醒后若仍未签到，重新挂签到待机。
      if (snapshotRef.current && snapshotRef.current.signedIn !== true) {
        createSignVeil();
      }
    });
  };
  wakeRef.current = wake;

  const data = snapshot ?? EMPTY_SNAPSHOT;
  const now = new Date();
  const todayBusiness = data.businessDay ?? beijingToday();
  const [businessYear, businessMonth, businessDate] = todayBusiness.split('-').map(Number);
  const dateText = `${businessYear}/${String(businessMonth).padStart(2, '0')}/${String(businessDate).padStart(2, '0')} ${weekdayForBusinessDay(todayBusiness)}`;
  const displayName = data.name ?? '陌路人';
  const greeting = getLocalGreeting(now.getHours(), files?.settings ?? null);
  const quote = data.hitokoto ?? pickedHitokoto;
  const hitokotoText = quote ? `-- ${quote} --` : '—';
  const fortune = data.fortuneText ?? getFortuneText(data.luck, files?.settings ?? null);
  const luckText = data.luck === null ? (fortune ?? '运势 —') : `${fortune ? `${fortune} • ` : ''}${data.luck}🍀`;
  const experience = getExperienceView(data, files?.settings ?? null);
  const signTime = data.signTime ? new Date(data.signTime) : null;
  // 业务日以服务端北京日为准；快照跨天未刷新时不再误报“今日已签到”。
  const signedTodaySnapshot =
    data.signedIn === true
    && (!data.businessDay || data.businessDay === beijingToday());
  const signedToday = signedTodaySnapshot || justSigned;
  const signTitle = signedToday
    ? '今日已签到'
    : data.signedIn === false
      ? '未签到'
      : data.signedIn === true
        ? '签到记录'
        : '签到状态';
  // 签到时段按北京时间分档，不用客户端本地时区。
  const signHour = signTime ? (signTime.getUTCHours() + 8) % 24 : null;
  const signPeriod = signTime && signHour !== null
    ? (files?.settings?.timeGreetings ?? []).find(item => signHour >= item.range[0] && signHour < item.range[1])?.period ?? null
    : null;

  // 金额表现（千分位/科学计数法简写）住 lib/format.ts，numberText 已导入
  const cardStyle: CSSProperties = {
    '--exp-old-width': `${experience.oldPercent}%`,
    '--exp-new-width': `${experience.newPercent}%`,
    '--exp-total-width': `${experience.oldPercent + experience.newPercent}%`,
    '--exp-old-display': experience.oldPercent > 0 ? 'block' : 'none',
    '--exp-new-display': experience.newPercent > 0 ? 'block' : 'none',
    // 取景窗内的背景复制品与 .card-bg 同源（见 syncFrostPanes 注释）
    '--card-bg-image': cardFaceImage,
    '--face-dim': faceDim,
  } as CSSProperties;

  const rarityClass = experience.rarity > 0 ? ` rarity-${experience.rarity}` : '';
  const year = businessYear;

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
              style={{ backgroundImage: cardFaceImage }}
            />
            <div className="frost-pane-layer" ref={frostLayerRef} />
            <div className="card-content">
              <div className="header">
                <div className="avatar-wrapper avatar-glow">
                  <img className="avatar-img" src="/assets/card/card-avatar.png" alt="AVATAR" />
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
      {/* 左下角身份出口：名字与动作分离——名字纯展示恒弱化，动作（退出登录/
          登录）是唯一可点的高亮项，悬停只亮自己；快照未及/缺席则整体按未登录示人 */}
      <div className="fortune-logout">
        {logoutError && <span className="fortune-logout-error" role="alert">{logoutError}</span>}
        {data.name ? (
          <>
            <span className="fortune-logout-name">{data.name}</span>
            <span aria-hidden="true">·</span>
            <button className="fortune-logout-action" type="button" onClick={onLogout}>退出登录</button>
          </>
        ) : (
          <button className="fortune-logout-action" type="button" onClick={onLogout}>过路人 · 登录</button>
        )}
      </div>
    </>,
    document.body,
  );
}
