// 加载动画资产：全站进场仪式（开演 → 就绪 → 消散）+ 卡面模糊待机（未签仪式）。
// 与 login-background 同级的手改资产，不参与前端构建；与 loading-overlay.css 成对使用——
// 页面以 <link id="loading-overlay-style" href="/assets/loading-overlay.css"> 引入样式
// （全站 CSP style-src 'self'，JS 注入内联样式会被拦，故样式必须是真文件），
// 再引 <script src="/assets/loading-overlay.js">。
//
// 用法：
//   const overlay = LoadingOverlay.play();          // 开演：全屏磨砂遮罩 + 骨牌
//   overlay.dissolve(onDone);                       // 消散：数据就绪后放行（幂等，可重复调）
//   const veil = LoadingOverlay.veil(cardEl, {      // 未签仪式：卡面模糊待机
//     button,                                       //   页面自造按钮，模块负责居中与收场
//   });
//   veil.dissolve(onDone);                          // 卡面模糊消散
//
// 时序契约（设计稿拍板）：开场动画期间并行取数；消散必须由"数据就绪"触发，
// 不由 load 触发——先亮卡片后蹦数据是禁止形态。取数失败时按契约空着放行。
// React 页面接 veil 时经 ref/effect 管理，避免重渲染抹掉遮罩层。
(() => {
  'use strict';

  // 开场最短驻留：太短会频闪，仪式感全无
  const MIN_SHOW_MS = 900;
  // 昼夜与 login-background.js 同一把尺子：北京时间 07:30–18:00 为昼；
  // 遮罩底是半透明磨砂，让页面透出来而不是盖成死灰
  const DAY_START = 7 * 60 + 30;
  const DAY_END = 18 * 60;
  const THEME_BG = { day: 'rgba(248, 244, 237, 0.6)', night: 'rgba(34, 34, 34, 0.6)' };
  const THEME_TINT = { day: 'rgba(255,255,255,0.14)', night: 'rgba(0,0,0,0.22)' };
  const THEME_SOLID = { day: '#F8F4ED', night: '#222222' };

  let stylesChecked = false;

  function ensureStyles() {
    if (stylesChecked) return;
    stylesChecked = true;
    if (!document.getElementById('loading-overlay-style')) {
      console.warn('loading-overlay: 页面未引入 loading-overlay.css（<link id="loading-overlay-style">），动画将无样式');
    }
  }

  function detectTheme() {
    try {
      const saved = localStorage.getItem('avum.theme');
      if (saved === 'day' || saved === 'night') return saved;
    } catch {}
    const minutes = new Date().getHours() * 60 + new Date().getMinutes();
    return minutes >= DAY_START && minutes < DAY_END ? 'day' : 'night';
  }

  function reducedMotion() {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }

  // 消散公共实现：转场开始即回调 onStart（页面借此同步舞台登场），
  // 转场完毕移除节点并回调 onDone；transitionend 失灵有超时兜底
  function dissolveElement(el, onDone, onStart) {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      el.remove();
      if (typeof onDone === 'function') onDone();
    };
    requestAnimationFrame(() => {
      el.classList.add(reducedMotion() ? 'loading-fade' : 'loading-disintegrate');
      if (typeof onStart === 'function') onStart();
      el.addEventListener('transitionend', finish, { once: true });
      setTimeout(finish, 1600);
    });
  }

  let activeOverlay = null;

  /// 开演：全屏遮罩 + 骨牌。返回 { dissolve, element }。
  /// options: { theme: 'day'|'night', background: CSS色, minShow: 毫秒,
  ///            force: 存活遮罩也让位重开一场（卡页仪式覆盖登录场开场用） }
  function play(options = {}) {
    if (!options.force && activeOverlay && activeOverlay.element.isConnected) return activeOverlay;
    ensureStyles();
    const theme = options.theme || detectTheme();
    const element = document.createElement('div');
    element.className = 'loading-overlay';
    element.style.setProperty(
      '--loading-overlay-bg',
      options.background || THEME_BG[theme] || THEME_BG.night,
    );
    const stage = document.createElement('div');
    stage.className = 'loading-stage';
    for (let i = 0; i < 5; i += 1) {
      const bar = document.createElement('span');
      bar.className = 'loading-domino';
      stage.appendChild(bar);
    }
    element.appendChild(stage);
    // head 期自演时 body 还没解析——挂到文档根上，遮罩照常 fixed 全屏
    (document.body ?? document.documentElement).appendChild(element);

    // 丝滑入场（视图书转场用，如登录→卡页）：先以 opacity:0 立起，强制回流
    // 提交初始态后摘类，交给基础 transition 淡入（0.8s，与消散同拍）。
    // 开机抢首帧的场次禁用——那场遮罩必须是首帧本身，淡入等于漏帧
    if (options.smooth && !reducedMotion()) {
      element.classList.add('loading-enter');
      void element.offsetWidth;
      element.classList.remove('loading-enter');
    }

    const started = performance.now();
    const handle = {
      element,
      dissolve(onDone, onStart) {
        activeOverlay = null;
        const elapsed = performance.now() - started;
        const wait = Math.max(0, (options.minShow ?? MIN_SHOW_MS) - elapsed);
        setTimeout(() => dissolveElement(element, onDone, onStart), wait);
      },
    };
    activeOverlay = handle;
    return handle;
  }

  /// 卡面模糊待机：目标元素（需有定位上下文与圆角，卡片一般自带）内部盖一层
  /// 毛玻璃（backdrop-filter 模糊卡面本体），按钮居中悬于其上。
  /// options: { button: 元素, blur: px, tint: CSS色, theme: 'day'|'night' }
  /// 返回 { dissolve, element }；dissolve 后玻璃层与受托按钮一并移除。
  function veil(target, options = {}) {
    ensureStyles();
    if (!target) throw new TypeError('LoadingOverlay.veil: 需要目标元素');
    if (getComputedStyle(target).position === 'static') {
      target.style.position = 'relative'; // 遮罩层的定位锚点；relative 本身无视觉副作用
    }
    const theme = options.theme || detectTheme();
    const element = document.createElement('div');
    element.className = 'loading-veil';
    element.style.setProperty('--loading-veil-blur', `${options.blur ?? 18}px`);
    if (options.tint !== false) {
      element.style.setProperty(
        '--loading-veil-tint',
        options.tint || THEME_TINT[theme] || THEME_TINT.night,
      );
    }
    if (options.button) {
      options.button.classList.add('loading-veil-button');
      element.appendChild(options.button);
    }
    target.appendChild(element);
    return {
      element,
      dissolve(onDone) {
        dissolveElement(element, onDone); // 受托按钮在玻璃层内，随之一起移除
      },
    };
  }

  window.LoadingOverlay = { play, veil };

  // 进场遮罩必须抢在首帧之前立起：本脚本是 head 阻塞脚本，页面 bundle 是 defer——
  // defer 不阻塞首帧，等 bundle 来 play()，首帧与遮罩之间必有真空，刷新时就是那一下闪。
  // 凡以 <script data-autoplay> 引入，就地开演：此刻 body 尚未解析，遮罩直接成为
  // 首帧的一部分；底色取 html 的实底（与布景同源）。页面 bundle 接管同一场
  // （play 幂等返回存活遮罩），只负责消散时机。
  if (document.currentScript?.hasAttribute('data-autoplay')
    && new URLSearchParams(location.search).get('diagnostic') !== 'static') {
    const theme = document.documentElement.dataset.theme || detectTheme();
    let solid = null;
    try {
      const color = getComputedStyle(document.documentElement).backgroundColor;
      if (color && color !== 'transparent' && color !== 'rgba(0, 0, 0, 0)') solid = color;
    } catch { /* 计算值取不到就用主题实底 */ }
    play({ theme, background: solid || THEME_SOLID[theme] || THEME_SOLID.night });
  }
})();
