// 身份角标（全站共享行为，样式归各页）：页面放一个 data-identity 根元素，
// 内含 data-identity-name 与 data-identity-action。名字与动作分离——名字纯
// 展示，动作（登录/退出登录）是唯一可点项。HTML 预置未登录缺省，这里查明
// 登录态后改写；查明前点击按未登录处理。defer 加载，DOM 就绪后执行。
(() => {
  'use strict';

  const root = document.querySelector('[data-identity]');
  if (!root) return;
  const nameEl = root.querySelector('[data-identity-name]');
  const actionEl = root.querySelector('[data-identity-action]');
  if (!nameEl || !actionEl) return;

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
