import { useLayoutEffect, useRef, type ReactNode } from 'react';

export function CenteredCard({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const card = ref.current!;
    const viewport = card.closest<HTMLElement>('.login-main')!;
    const position = () => {
      card.style.left = `${Math.max(0, Math.round((viewport.clientWidth - card.offsetWidth) / 2))}px`;
      card.style.top = `${Math.max(0, Math.round((viewport.clientHeight - card.offsetHeight) / 2))}px`;
    };
    position();
    const frame = requestAnimationFrame(() => { card.dataset.positioned = 'true'; });
    const observer = new ResizeObserver(position);
    observer.observe(viewport);
    observer.observe(card);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, []);
  return <div className="card-placement" ref={ref}>{children}</div>;
}
