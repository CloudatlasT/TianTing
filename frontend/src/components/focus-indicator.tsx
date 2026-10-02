import { useLayoutEffect, useRef } from 'react';

export function FocusIndicator() {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const indicator = ref.current!;
    const host = indicator.parentElement!;
    let field: HTMLElement | null = null;
    let frame = 0;
    let followUntil = 0;
    let lastBounds = '';
    const fieldFor = (target: EventTarget | null) => target instanceof HTMLInputElement && host.contains(target) && target.type !== 'radio' && !target.disabled
      ? target.closest<HTMLElement>('.auth-field') : null;
    const position = () => {
      if (!field) return;
      const origin = host.getBoundingClientRect();
      const bounds = field.getBoundingClientRect();
      const values = [bounds.left - origin.left, bounds.top - origin.top, bounds.width, bounds.height].map(value => Math.round(value * 64) / 64);
      const nextBounds = values.join(',');
      if (nextBounds === lastBounds) return;
      lastBounds = nextBounds;
      indicator.style.left = `${values[0]}px`;
      indicator.style.top = `${values[1]}px`;
      indicator.style.width = `${values[2]}px`;
      indicator.style.height = `${values[3]}px`;
    };
    const follow = (now: number) => {
      frame = 0;
      if (!field) return;
      position();
      if (now < followUntil) frame = requestAnimationFrame(follow);
    };
    const track = (event?: TransitionEvent) => {
      if (event?.target === indicator) return;
      followUntil = performance.now() + 1400;
      if (!frame && field) frame = requestAnimationFrame(follow);
    };
    const focus = (event: FocusEvent) => {
      field = fieldFor(event.target);
      if (!field) return;
      position();
      if (!indicator.hasAttribute('data-positioned')) {
        indicator.getBoundingClientRect();
        indicator.dataset.positioned = 'true';
      }
      indicator.dataset.visible = 'true';
      track();
    };
    const blur = (event: FocusEvent) => {
      if (fieldFor(event.relatedTarget)) return;
      field = null;
      indicator.dataset.visible = 'false';
      cancelAnimationFrame(frame);
      frame = 0;
    };
    host.addEventListener('focusin', focus);
    host.addEventListener('focusout', blur);
    host.addEventListener('transitionrun', track);
    const observer = new ResizeObserver(position);
    observer.observe(host);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      host.removeEventListener('focusin', focus);
      host.removeEventListener('focusout', blur);
      host.removeEventListener('transitionrun', track);
    };
  }, []);
  return <div className="auth-focus-indicator" ref={ref} aria-hidden="true" />;
}
