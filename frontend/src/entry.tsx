import { createRoot } from 'react-dom/client';
import CometCardDemo from './components/comet-card-demo';
import { CardEntrance } from './components/card-entrance';
import { CenteredCard } from './components/centered-card';

// 进场仪式：遮罩先于卡片挂载立起，页面资源就绪后消散（5 秒兜底防资源挂起困住画面）。
// diagnostic=static 是无遮罩的取材模式，不放动画。
type LoadingOverlayApi = {
  play: (options?: { minShow?: number }) => { dissolve: (onDone?: () => void) => void };
};
const overlayApi = (window as unknown as { LoadingOverlay?: LoadingOverlayApi }).LoadingOverlay;

const main = document.querySelector<HTMLElement>('.login-main');
const container = document.getElementById('login-card');
const diagnosticStatic = new URLSearchParams(location.search).get('diagnostic') === 'static';

document.addEventListener('contextmenu', event => event.preventDefault());
document.addEventListener('dragstart', event => {
  if (event.target instanceof Element && event.target.closest('img')) event.preventDefault();
});

let overlayHandle: ReturnType<NonNullable<typeof overlayApi>['play']> | null = null;
if (overlayApi && !diagnosticStatic) {
  overlayHandle = overlayApi.play();
  const settle = () => overlayHandle?.dissolve();
  if (document.readyState === 'complete') settle();
  else window.addEventListener('load', settle, { once: true });
  setTimeout(settle, 5000);
}

if (diagnosticStatic) {
  if (main) main.hidden = true;
} else if (container) {
  createRoot(container).render(<CenteredCard><CardEntrance>{theme => <CometCardDemo theme={theme} />}</CardEntrance></CenteredCard>);
}
