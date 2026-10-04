// plove 开场收尾：data-autoplay 的遮罩在 head 期自演，但本页没有页面 bundle
// 接管消散——这里补上。星野由布景脚本在 DOMContentLoaded 挂好，window load 后
// 再驻留 900ms（与登录页开演节奏一致）即消散。diagnostic=static 时不演也不散
// （与 loading-overlay 的跳过条件对齐，避免在静态对照模式自己开一场）
(() => {
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') return;
  const boot = () => {
    const overlay = window.LoadingOverlay?.play(); // 幂等：返回存活中的遮罩
    if (!overlay) return;
    const release = () => setTimeout(() => overlay.dissolve(), 900);
    if (document.readyState === 'complete') release();
    else window.addEventListener('load', release, { once: true });
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot, { once: true });
  else boot();
})();
