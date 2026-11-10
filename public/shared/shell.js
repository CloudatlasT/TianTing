// 页面基板行为：开演遮罩收场 + 手机拖拽仲裁。
//
// 拖拽仲裁是“只能响应首落”的根因修复：touch-action 只挡住大部分手势，
// 个别浏览器/页面仍会把竖直拖动判成滚动，pointercancel 掐断 pointer 流；
// 非 passive touchmove 的 preventDefault 赶在浏览器起滚前把默认动作掐掉，
// pointer 流才能连续喂给星野点灯。pattern 来自 docs 的 drawingPanBlock
// 与卡页的 onStageTouchMove。
//
// 用法：<html data-shell="draw|scroll|manipulation">。只有 draw / scroll
// 启用仲裁；manipulation 页交还浏览器。交互面用 [data-shell-interactive]
// 标记（卡片、按钮、工具条），可选内容用 [data-selectable] 标记，滚动容器
// 用 .shell-scroll 标记——这三类都不抢手势。
console.info('[shell] 资产版本 20261109a');

(() => {
  'use strict';

  const root = document.documentElement;
  const mode = root.dataset.shell || '';

  // 1. 开演遮罩收场：与全站节奏对齐，load 完成且驻留 900ms 后消散；
  //    diagnostic=static 时不演也不散（与 loading-overlay 的跳过条件对齐）。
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

  // 2. 共享交互件标记：主题钮/身份角标是点击目标，不参与涂抹点灯。
  //    等 DOMContentLoaded：theme-toggle.js 与 identity-badge.js 都在那前后
  //    才把真实结构注入，容器先标上，子元素自然被 closest 覆盖。
  const markChrome = () => {
    document.querySelectorAll('.theme-toggle, .identity-badge').forEach((el) => {
      el.setAttribute('data-shell-interactive', '');
    });
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', markChrome, { once: true });
  } else {
    markChrome();
  }

  // 3. 原生右键菜单退场：输入框、可选正文保留原生菜单，其余不响应。
  //    docs / card 同款。页面若要原生菜单，给 <html data-shell-menu="native">。
  if (root.dataset.shellMenu !== 'native') {
    document.addEventListener('contextmenu', (event) => {
      const target = event.target instanceof Element ? event.target : null;
      if (target && target.closest('input, textarea, select, [contenteditable="true"], [data-selectable]')) return;
      event.preventDefault();
    });
  }

  // 4. 手机拖拽仲裁：只在 draw / scroll 模式启用。
  if (mode !== 'draw' && mode !== 'scroll') return;

  const INTERACTIVE = [
    'a', 'button', 'input', 'textarea', 'select', 'label',
    '[contenteditable="true"]', '[data-shell-interactive]',
  ].join(',');
  const SCROLL_ZONE = '.shell-scroll, [data-shell-scroll]';

  let guard = null;
  let guardPointer = null;

  const disarm = () => {
    if (!guard) return;
    document.removeEventListener('touchmove', guard);
    guard = null;
    guardPointer = null;
  };

  const arm = (event) => {
    if (event.pointerType === 'mouse') return;
    const target = event.target instanceof Element ? event.target : null;
    if (target && target.closest(INTERACTIVE)) return;
    if (mode === 'scroll' && target && target.closest(SCROLL_ZONE)) return;

    disarm();
    guardPointer = event.pointerId;
    guard = (ev) => {
      if (ev.touches.length > 1) {
        ev.preventDefault(); // 画布页禁捏合；滚动页的滚动区前面已经排除
        return;
      }
      if (!ev.touches[0]) return;
      // draw 页整页无滚动，从第一个 move 起掐默认动作最稳；
      // scroll 页只对滚动区外的触摸这么做，滚动区里的列表照常滚。
      ev.preventDefault();
    };
    document.addEventListener('touchmove', guard, { passive: false });
  };

  document.addEventListener('pointerdown', arm, { passive: true });
  window.addEventListener('pointerup', (e) => {
    if (guardPointer === null || e.pointerId === guardPointer) disarm();
  }, true);
  window.addEventListener('pointercancel', (e) => {
    if (guardPointer === null || e.pointerId === guardPointer) disarm();
  }, true);
  window.addEventListener('touchend', (e) => {
    if (e.touches.length === 0) disarm();
  }, true);
  window.addEventListener('touchcancel', disarm, true);
  window.addEventListener('blur', disarm);
  window.addEventListener('pagehide', disarm);
})();
