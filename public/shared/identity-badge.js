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
    if (actionEl.disabled) return;
    const label = actionEl.textContent;
    actionEl.disabled = true;
    actionEl.setAttribute('aria-busy', 'true');
    try {
      const response = await fetch('/api/auth/logout', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: '{}',
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      location.reload(); // 只在服务端确认注销后离开
    } catch {
      actionEl.disabled = false;
      actionEl.removeAttribute('aria-busy');
      actionEl.textContent = '退出失败，重试';
      actionEl.setAttribute('title', '退出失败，请重试');
      window.setTimeout(() => {
        actionEl.textContent = label;
        actionEl.removeAttribute('title');
      }, 4000);
    }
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
