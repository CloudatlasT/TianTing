import { useEffect, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

type Theme = 'day' | 'night';
const pageTheme = (): Theme => document.documentElement.dataset.theme === 'day' ? 'day' : 'night';

export function CardEntrance({ children }: { children: (theme: Theme) => ReactNode }) {
  const host = useRef<HTMLDivElement>(null);
  const surface = useRef<HTMLDivElement>(null);
  const [theme, setTheme] = useState(pageTheme);

  useEffect(() => {
    const hostEl = host.current;
    const surfaceEl = surface.current;
    if (!hostEl || !surfaceEl) return;

    let released = !document.querySelector('.login-main')?.hasAttribute('data-wait-for-loader');

    const markReady = () => {
      hostEl.dataset.state = 'ready';
      surfaceEl.removeAttribute('aria-hidden');
      surfaceEl.inert = false;
    };

    if (released) {
      markReady();
    } else {
      const onLoaderFinished = () => {
        released = true;
        markReady();
      };
      window.addEventListener('avum:loader-finished', onLoaderFinished, { once: true });
    }

    const themeObserver = new MutationObserver(() => {
      const next = pageTheme();
      flushSync(() => {
        setTheme(next);
      });
      if (surfaceEl) {
        surfaceEl.dataset.cardTheme = next;
      }
    });

    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    });

    return () => {
      themeObserver.disconnect();
    };
  }, []);

  return (
    <div className="card-entrance" data-state="preparing" ref={host}>
      <div className="card-entrance-surface" data-card-theme={theme} ref={surface}>
        {children(theme)}
      </div>
    </div>
  );
}
