// 身份角标（全站共享行为，结构样式在 shared/identity-badge.css）：页面只放
// 一个 <div class="identity-badge" data-identity> 空壳，结构由这里注入。
// 名字与动作分离——名字纯展示，动作（登录/退出登录）是唯一可点项。
// 查明登录态后改写；查明前点击按未登录处理。defer 加载，DOM 就绪后执行。
(() => {
  'use strict';

  const root = document.querySelector('[data-identity]');
  if (!root) return;
  let nameEl = root.querySelector('[data-identity-name]');
  let actionEl = root.querySelector('[data-identity-action]');
  if (!nameEl || !actionEl) {
    root.innerHTML =
      '<span class="identity-badge-name" data-identity-name>过路人</span>' +
      '<span class="identity-badge-dot" aria-hidden="true">·</span>' +
      '<button class="identity-badge-action" data-identity-action type="button">登录</button>';
    nameEl = root.querySelector('[data-identity-name]');
    actionEl = root.querySelector('[data-identity-action]');
  }

  let username = null;

  actionEl.addEventListener('click', async () => {
    if (!username) {
      location.href = '/login';
      return;
    }
    try {
      await fetch('/api/auth/logout', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: '{}',
        signal: AbortSignal.timeout(10000),
      });
    } catch (e) {
      // 网络失败也按已退出处理：会话态以服务端为准
    }
    location.reload(); // 留在本页变回「过路人 · 登录」
  });

  fetch('/api/auth/me', { credentials: 'same-origin', signal: AbortSignal.timeout(10000) })
    .then((res) => (res.ok ? res.json() : null))
    .then((data) => {
      username = data?.user?.username || null;
      if (username) {
        nameEl.textContent = username;
        actionEl.textContent = '退出登录';
      }
    })
    .catch(() => {});
})();
