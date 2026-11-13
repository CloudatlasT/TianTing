import { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import CometCardDemo from './components/comet-card-demo';
import FortuneCardPage from './components/fortune-card';
import { CardEntrance } from './components/card-entrance';
import { CenteredCard } from './components/centered-card';

type OverlayHandle = ReturnType<NonNullable<Window['LoadingOverlay']>['play']>;

// 进场仪式：遮罩先于一切立起（diagnostic=static 取材模式除外）。
// 开演期间并行做开机判定（/api/auth/me），视图落定后由对应页面接管遮罩的消散时机。
// 底色取登录布景的解析实底（昼 #F8F4ED / 夜 #222）——遮罩是全场唯一的开演面，
// 必须是实底才干净；模块默认的半透明主题色会把布景壁纸洗出一层白发灰
const bootVeilColor = () => {
  const backdrop = document.querySelector('.login-background');
  return backdrop ? getComputedStyle(backdrop).backgroundColor : '#222';
};
const diagnosticStatic = new URLSearchParams(location.search).get('diagnostic') === 'static';
const bootOverlay: OverlayHandle | null =
  window.LoadingOverlay && !diagnosticStatic
    ? window.LoadingOverlay.play({ background: bootVeilColor() })
    : null;

const main = document.querySelector<HTMLElement>('.login-main');
const container = document.getElementById('login-card');

// 原生右键菜单全局退场：右键交互以后走自研菜单（暂未提供前，右键不响应）
document.addEventListener('contextmenu', event => event.preventDefault());
document.addEventListener('dragstart', event => {
  if (event.target instanceof Element && event.target.closest('img')) event.preventDefault();
});

type View = 'login' | 'card';

function App() {
  const [view, setView] = useState<View | null>(null);
  const [logoutError, setLogoutError] = useState<string | null>(null);
  // 遮罩句柄跨渲染传递：登录页挂载即消散；卡片页接管到数据就绪
  const overlayRef = useRef<OverlayHandle | null>(bootOverlay);

  useEffect(() => {
    fetch('/api/auth/me', { credentials: 'same-origin', signal: AbortSignal.timeout(10000) })
      .then(response => {
        if (response.ok) {
          history.replaceState(null, '', '/card');
          setView('card');
        } else {
          history.replaceState(null, '', '/login');
          setView('login');
        }
      })
      .catch(() => {
        history.replaceState(null, '', '/login');
        setView('login');
      });
  }, []);

  useEffect(() => {
    const onPop = () => setView(location.pathname === '/card' ? 'card' : 'login');
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  // 登录视图挂载即放行：本页无数据门控，遮罩自己管最短驻留
  useEffect(() => {
    if (view === 'login') overlayRef.current?.dissolve();
  }, [view]);

  const goCard = () => {
    // 丝滑入场的遮罩要盖满全屏后才换场——半透明时就把登录卡卸掉，
    // 卡会当着遮罩的面消失（突兀）。transitionend 失灵有超时兜底；
    // reduced-motion 不演淡入，直接换场
    const overlay =
      window.LoadingOverlay?.play({ background: bootVeilColor(), smooth: true }) ?? null;
    const swap = () => {
      history.pushState(null, '', '/card');
      overlayRef.current = overlay;
      setView('card');
    };
    if (overlay && !window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      let settled = false;
      const once = () => {
        if (settled) return;
        settled = true;
        swap();
      };
      overlay.element.addEventListener('transitionend', event => {
        if (event.propertyName === 'opacity') once();
      });
      setTimeout(once, 1000); // 淡入 0.8s + 余量
    } else {
      swap();
    }
  };

  const goLogin = async () => {
    setLogoutError(null);
    try {
      const response = await fetch('/api/auth/logout', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: '{}',
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      history.pushState(null, '', '/login');
      setView('login');
    } catch {
      // 注销失败不切页：原会话可能仍有效，留在卡片页允许重试
      setLogoutError('退出失败，请重试');
    }
  };

  if (view === null) return null;
  if (view === 'card') {
    return <FortuneCardPage bootOverlay={overlayRef.current} onLogout={goLogin} logoutError={logoutError} />;
  }
  return (
    <CenteredCard>
      <CardEntrance>
        {theme => <CometCardDemo theme={theme} onAuthenticated={goCard} />}
      </CardEntrance>
    </CenteredCard>
  );
}

if (diagnosticStatic) {
  if (main) main.hidden = true;
} else if (container) {
  createRoot(container).render(<App />);
}
