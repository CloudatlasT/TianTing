// 昼夜切换按钮（全站共享）：三页逐字复制的 43 行 SVG 从此只有这一份。
// 载入顺序契约：本脚本在 login-background.js 之前、以阻塞脚本载入——
// 两边都等 DOMContentLoaded，先注册先执行，按钮先落位，布景启动时
// getElementById('theme-toggle') 才拿得到。位置样式归各页（.theme-toggle）。
(() => {
  'use strict';

  const ICONS = `
    <svg class="theme-icon theme-icon--odd" width="32" height="32" viewBox="0 0 32 32" aria-hidden="true"
      focusable="false">
      <defs>
        <mask id="theme-moon-mask" x="0" y="0" width="32" height="32" maskUnits="userSpaceOnUse" mask-type="luminance">
          <rect width="32" height="32" fill="white" />
          <circle class="theme-cutout" cx="24" cy="12" r="10" fill="black" />
        </mask>
      </defs>
      <g class="sun-rays" fill="currentColor">
        <rect x="15" y="5" width="2" height="4" rx="1" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(45 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(90 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(135 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(180 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(225 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(270 16 16)" />
        <rect x="15" y="5" width="2" height="4" rx="1" transform="rotate(315 16 16)" />
      </g>
      <g mask="url(#theme-moon-mask)">
        <circle class="icon-sun-moon" cx="16" cy="16" r="10" fill="currentColor" />
      </g>
    </svg>
    <svg class="theme-icon theme-icon--even" width="32" height="32" viewBox="0 0 20 20" fill="currentColor"
      stroke="none" aria-hidden="true" focusable="false">
      <defs>
        <mask id="theme-even-moon-mask" x="0" y="0" width="20" height="20" maskUnits="userSpaceOnUse"
          mask-type="luminance">
          <rect width="20" height="20" fill="white" />
          <circle class="theme-even-cutout" cx="11" cy="3" r="8" fill="black" />
        </mask>
      </defs>
      <circle class="theme-even-core" cx="10" cy="10" r="8" mask="url(#theme-even-moon-mask)" />
      <g>
        <circle class="theme-even-ray" cx="18" cy="10" r="1.5" />
        <circle class="theme-even-ray" cx="14" cy="16.928" r="1.5" />
        <circle class="theme-even-ray" cx="6" cy="16.928" r="1.5" />
        <circle class="theme-even-ray" cx="2" cy="10" r="1.5" />
        <circle class="theme-even-ray" cx="6" cy="3.1718" r="1.5" />
        <circle class="theme-even-ray" cx="14" cy="3.1718" r="1.5" />
      </g>
    </svg>`;

  const inject = () => {
    if (document.getElementById('theme-toggle')) return; // 幂等：已有手写按钮则不插
    const button = document.createElement('button');
    button.className = 'theme-toggle';
    button.id = 'theme-toggle';
    button.type = 'button';
    button.setAttribute('aria-label', '夜间模式');
    button.setAttribute('aria-pressed', 'false');
    button.innerHTML = ICONS;
    document.body.appendChild(button);
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', inject, { once: true });
  } else {
    inject();
  }
})();
