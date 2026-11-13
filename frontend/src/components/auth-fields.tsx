import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type MouseEvent, type PointerEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { motion } from 'motion/react';
import { FocusIndicator } from './focus-indicator';

type Mode = 'login' | 'register';
type Feedback = { kind: 'error' | 'success' | 'info'; text: string } | null;
const qqEmailPattern = /^[a-z0-9](?:[a-z0-9._-]{0,62}[a-z0-9])?@qq\.com$/;
const validQQEmail = (value: string) => qqEmailPattern.test(value) && !value.includes('..');

const loginPath = 'M 0 8 Q 0 0 8 0 L 98 0 C 114 0 122 34 138 34 L 269 34 Q 276 34 276 41 L 276 73 Q 276 80 269 80 L 7 80 Q 0 80 0 73 L 0 8 Z';
const registerPath = 'M 0 41 Q 0 34 7 34 L 138 34 C 154 34 162 0 178 0 L 268 0 Q 276 0 276 8 L 276 73 Q 276 80 269 80 L 7 80 Q 0 80 0 73 L 0 41 Z';

function AuthFieldBackdrop({ height = 41 }: { height?: number }) {
  return (
    <svg className="auth-folder-svg" viewBox={`0 0 276 ${height}`} preserveAspectRatio="none" aria-hidden="true">
      <path className="auth-folder-active-path" d={`M 7 0 H 269 Q 276 0 276 7 V ${height - 7} Q 276 ${height} 269 ${height} H 7 Q 0 ${height} 0 ${height - 7} V 7 Q 0 0 7 0 Z`} />
    </svg>
  );
}


function FieldIcon({ kind }: { kind: 'user' | 'mail' | 'code' | 'lock' }) {
  const paths = {
    user: <><circle cx="12" cy="8" r="3" /><path d="M5 20v-2a7 7 0 0 1 14 0v2" /></>,
    mail: <><rect x="3" y="5" width="18" height="14" rx="3" /><path d="m4 7 8 6 8-6" /></>,
    code: <><path d="m12 3 8 3v6c0 5-8 9-8 9S4 17 4 12V6Z" /><path d="m8.5 12 2.5 2.5 4.5-5" /></>,
    lock: <><rect x="4" y="10" width="16" height="11" rx="3" /><path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3" /></>,
  };
  return <svg className="auth-field-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{paths[kind]}</svg>;
}

function EyeIcon({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {open ? (
        <>
          <path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z" />
          <circle cx="12" cy="12" r="3" />
        </>
      ) : (
        <>
          <path d="M9.88 9.88a3 3 0 1 0 4.24 4.24" />
          <path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68" />
          <path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61" />
          <line x1="2" x2="22" y1="2" y2="22" />
        </>
      )}
    </svg>
  );
}

/// 全站悬浮提示的唯一通道：气泡 portal 到 body 顶层，fixed 定位贴在触发点上方。
/// 卡片内部到处是 isolation/transform/backdrop-filter 的堆叠上下文，气泡若住在里面，
/// 必然与聚焦光圈等绝对定位层互相打架（遮挡、脏模糊），每个位置都要打 z-index 补丁；
/// 出口在顶层后层级冲突从机制上消失，任何栏位共用这一套，无需再按位置适配。
/// 主题变量定义在卡片作用域上，body 顶层取不到——展开时从触发点读取
/// 已解析的主题配色（计算样式会继承作用域的最终值）内联到气泡上，昼夜自动跟随。
function AuthTip({ label, className, children }: { label: string; className?: string; children: ReactNode }) {
  const [anchor, setAnchor] = useState<{ right: number; top: number } | null>(null);
  const [palette, setPalette] = useState<{ background?: string; text?: string; border?: string } | null>(null);
  const triggerRef = useRef<HTMLSpanElement>(null);
  const tipId = useId();
  const show = () => {
    const rect = triggerRef.current?.getBoundingClientRect();
    if (!rect) return;
    const styles = triggerRef.current ? getComputedStyle(triggerRef.current) : null;
    const read = (name: string) => styles?.getPropertyValue(name).trim() || undefined;
    setPalette({ background: read('--tooltip-background'), text: read('--mica-text'), border: read('--mica-border') });
    setAnchor({ right: Math.max(8, window.innerWidth - rect.right), top: rect.top - 5 });
  };
  const hide = () => setAnchor(null);
  return (
    <>
      <span ref={triggerRef} className={className ? `auth-tip-trigger ${className}` : 'auth-tip-trigger'}
        onPointerEnter={show} onPointerLeave={hide} onFocus={show} onBlur={hide}
        aria-describedby={anchor ? tipId : undefined}>
        {children}
      </span>
      {anchor && createPortal(
        <span style={{ position: 'fixed', right: anchor.right, top: anchor.top, transform: 'translateY(-100%)', pointerEvents: 'none', zIndex: 60 }}>
          <span id={tipId} role="tooltip" className="auth-tip"
            style={palette ? { background: palette.background, color: palette.text, borderColor: palette.border } : undefined}>{label}</span>
        </span>,
        document.body,
      )}
    </>
  );
}

/// 常驻文本的字池：天庭体系的字
const SCRAMBLE_POOL = '天庭云间司录名籍令凡尘星鹤阙寰仙霄箓篆枢玑琅';
/// 会突然出现/消失的行用这套：真·崩坏乱码（全角位，配汉字）——
/// 锟斤拷/烫式的祖传错码，混腐蚀感的字。不用 U+FFFD：它渲染成黑底问号块，难看
const SCRAMBLE_POOL_CORRUPT = '锟斤拷烫屯尸鬼魍魉蚀冥噬呻殄墟魅魃';
/// 崩坏字库的半角位字池：拉丁/数字位用同宽的错码字符替换（Latin-1 乱码系），
/// 否则一个半角字符换一个全角汉字，像素长度直接翻倍
const SCRAMBLE_POOL_CORRUPT_NARROW = 'ÃÂ¤ØÐÞßþð¥µ¶§¦#$%&@?!';

const isNarrowChar = (value: string) => value.charCodeAt(0) < 0x2E80;
/// 为 source 位置挑一个乱码字：半角位走同宽的半角错码池；
/// used 里已有的字不再出现（同一帧不重复），池子耗尽才允许重复
const pickScrambleChar = (source: string | undefined, pool: string, used: Set<string>) => {
  const activePool = source !== undefined && isNarrowChar(source) ? SCRAMBLE_POOL_CORRUPT_NARROW : pool;
  const choices = [...activePool].filter(candidate => !used.has(candidate));
  const pick = choices.length > 0
    ? choices[Math.floor(Math.random() * choices.length)]
    : activePool[Math.floor(Math.random() * activePool.length)];
  used.add(pick);
  return pick;
};

/// 文本切换的乱码闪动：新文本从左侧逐字锁定，未锁定位在字池里滚动，
/// 约 360ms 收束；新旧字数不同时长度也逐字增减，不一步到位。
/// trigger 未传：target 变化即闪动（常驻文本）；
/// trigger 传了：仅信号变化时闪动，其余 target 变化（如倒计时）直接落定。
/// 尊重系统"减少动态效果"：直接落定不闪。挂载首帧不闪。
function useScramble(target: string, pool: string = SCRAMBLE_POOL, trigger?: unknown) {
  const [display, setDisplay] = useState(target);
  const shown = useRef(target);
  const lastTrigger = useRef(trigger);
  const timer = useRef<number | null>(null);
  useEffect(() => {
    const triggered = lastTrigger.current !== trigger;
    lastTrigger.current = trigger;
    const shouldScramble = trigger === undefined
      ? shown.current !== target
      : triggered;
    // 落定：清掉动画并钉到正确文本。幂等，可被动画收尾或兜底任意一方调用
    const settle = () => {
      if (timer.current !== null) {
        window.clearInterval(timer.current);
        timer.current = null;
      }
      shown.current = target;
      setDisplay(target);
    };
    if (!shouldScramble) {
      if (shown.current !== target) settle();
      return;
    }
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      settle();
      return;
    }
    const start = performance.now();
    const duration = 360;
    const origin = shown.current; // 变换前的原始文本：“相同字保持”的判定基准
    // 锁定顺序打乱：所有位一起滚动、随机先后落定，
    // 不再从左往右腐蚀——任一时刻整段都在变，只是散点归位
    const order = [...Array(Math.max(target.length, origin.length)).keys()];
    for (let i = order.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      [order[i], order[j]] = [order[j], order[i]];
    }
    // 用 setInterval 而非 rAF 链：rAF 链一环偶发异常/丢帧就静默断掉，
    // 乱码会凝固在半路；interval 的回调即使单轮出错也不中断后续轮次
    timer.current = window.setInterval(() => {
      const progress = Math.min(1, (performance.now() - start) / duration);
      const raw = origin.length + Math.floor((target.length - origin.length) * progress);
      // 显式钳制在两端点之间：任何路径都不允许闪出比新旧文本都长的内容
      const length = Math.min(Math.max(raw, Math.min(origin.length, target.length)), Math.max(origin.length, target.length));
      const lockedCount = Math.floor(progress * length);
      const locked = new Set(order.slice(0, lockedCount));
      let out = '';
      const used = new Set<string>();
      for (let index = 0; index < length; index += 1) {
        const keep = index < target.length && (origin[index] === target[index] || locked.has(index));
        if (keep) {
          out += target[index]; // 相同字原地保持 / 已落定，并占住该字本帧不重复
          used.add(target[index]);
        } else {
          out += pickScrambleChar(target[index] ?? origin[index], pool, used);
        }
      }
      shown.current = progress >= 1 ? target : out;
      setDisplay(out);
      if (progress >= 1) settle();
    }, 40);
    // 兜底：无论链路上发生什么，超时后强制落定到正确文本
    const bail = window.setTimeout(settle, duration + 120);
    return () => {
      if (timer.current !== null) window.clearInterval(timer.current);
      window.clearTimeout(bail);
    };
  }, [target, pool, trigger]);
  return display;
}

function ScrambledText({ text, pool, trigger }: { text: string; pool?: string; trigger?: unknown }) {
  return <>{useScramble(text, pool, trigger)}</>;
}

/// 已填内容/固定后缀的显示层闪动：只动 mask（显示层），实际存储/真实文本原封不动；
/// 展开与折叠两个方向都闪；360ms 后回落。闪动为全长随机（无前缀锁定），
/// 避免长文本锁定期间残留旧前缀的观感
function useValueMask(value: string, trigger: unknown) {
  const [mask, setMask] = useState<string | null>(null);
  const lastTrigger = useRef(trigger);
  const timer = useRef<number | null>(null);
  useEffect(() => {
    const flipped = lastTrigger.current !== trigger;
    lastTrigger.current = trigger;
    // 落定：清掉动画并回落到真实内容。幂等，可被动画收尾或兜底任意一方调用
    const stop = () => {
      if (timer.current !== null) {
        window.clearInterval(timer.current);
        timer.current = null;
      }
      setMask(null);
    };
    if (!flipped || !value) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const start = performance.now();
    const duration = 360;
    // 与 useScramble 同理：interval 回调单轮出错不中断后续轮次，另有超时兜底强制回落
    timer.current = window.setInterval(() => {
      const progress = Math.min(1, (performance.now() - start) / duration);
      if (progress >= 1) {
        stop();
        return;
      }
      const used = new Set<string>();
      let out = '';
      for (let index = 0; index < value.length; index += 1) {
        out += pickScrambleChar(value[index], SCRAMBLE_POOL_CORRUPT, used);
      }
      setMask(out);
    }, 40);
    const bail = window.setTimeout(stop, duration + 120);
    return () => {
      if (timer.current !== null) window.clearInterval(timer.current);
      window.clearTimeout(bail);
    };
  }, [trigger, value]);
  return mask;
}

const activeScrollTweens = new WeakMap<HTMLInputElement, number>();
const activeLastScrolls = new WeakMap<HTMLInputElement, number>();

function smoothScrollTo(el: HTMLInputElement, target: number, duration = 380) {
  const start = el.scrollLeft;
  const change = target - start;
  if (Math.abs(change) < 0.5) {
    el.scrollLeft = target;
    activeLastScrolls.set(el, target);
    return;
  }

  const existing = activeScrollTweens.get(el);
  if (existing) cancelAnimationFrame(existing);

  const startTime = performance.now();

  function step(now: number) {
    const elapsed = now - startTime;
    const progress = Math.min(1, elapsed / duration);
    // Quartic ease-out: 启动轻柔，末端细腻减速（打字向右推挤）
    const ease = 1 - Math.pow(1 - progress, 4);
    const current = start + change * ease;
    el.scrollLeft = current;
    activeLastScrolls.set(el, current);
    if (progress < 1) {
      activeScrollTweens.set(el, requestAnimationFrame(step));
    } else {
      activeScrollTweens.delete(el);
      el.scrollLeft = target;
      activeLastScrolls.set(el, target);
    }
  }

  activeScrollTweens.set(el, requestAnimationFrame(step));
}

function handleSmoothOverflow(event: React.FormEvent<HTMLInputElement>) {
  const el = event.currentTarget;
  const maxScroll = el.scrollWidth - el.clientWidth;
  if (maxScroll > 0) {
    smoothScrollTo(el, maxScroll, 380);
  }
}

function handleBlurRollback(event: React.FocusEvent<HTMLInputElement>) {
  const el = event.currentTarget;
  const existing = activeScrollTweens.get(el);
  if (existing) cancelAnimationFrame(existing);

  // 双重保底：若浏览器在 blur 时原生偷跑清零，从内存记录还原
  const recorded = activeLastScrolls.get(el) || 0;
  const current = el.scrollLeft;
  const start = current > 0.5 ? current : recorded;
  if (start <= 0.5) return;

  if (el.scrollLeft !== start) {
    el.scrollLeft = start;
  }

  const startTime = performance.now();
  const duration = 400;

  function step(now: number) {
    const elapsed = now - startTime;
    const progress = Math.min(1, elapsed / duration);
    // Sine Ease-In-Out: 平滑起步、匀速巡航、平稳驻停，彻底消除闪回视觉断层
    const ease = 0.5 * (1 - Math.cos(Math.PI * progress));
    const nextVal = start * (1 - ease);
    el.scrollLeft = nextVal;
    activeLastScrolls.set(el, nextVal);
    if (progress < 1) {
      activeScrollTweens.set(el, requestAnimationFrame(step));
    } else {
      activeScrollTweens.delete(el);
      activeLastScrolls.delete(el);
      el.scrollLeft = 0;
    }
  }

  activeScrollTweens.set(el, requestAnimationFrame(step));
}

function handleInputFocus(event: React.FocusEvent<HTMLInputElement>) {
  const el = event.currentTarget;
  const existing = activeScrollTweens.get(el);
  if (existing) {
    cancelAnimationFrame(existing);
    activeScrollTweens.delete(el);
  }
  if (el.scrollLeft > 0) {
    activeLastScrolls.set(el, el.scrollLeft);
  }
}

export function useAuthForm() {
  const [mode, setMode] = useState<Mode>('login');
  const [values, setValues] = useState({ username: '', email: '', code: '', gender: 'undisclosed', customGender: '', password: '', confirm: '' });
  const [feedback, setFeedback] = useState<Feedback>(null);
  const [busy, setBusy] = useState(false);
  const [authenticated, setAuthenticated] = useState(false);
  const [codeSending, setCodeSending] = useState(false);
  const [resendAt, setResendAt] = useState(0);
  const [usernameFlag, setUsernameFlag] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now);
  const codeRequest = useRef<AbortController | null>(null);
  const resendSeconds = Math.max(0, Math.ceil((resendAt - now) / 1000));
  useEffect(() => {
    if (!resendAt) return;
    const timer = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= resendAt) setResendAt(0);
    }, 250);
    return () => clearInterval(timer);
  }, [resendAt]);
  useEffect(() => () => codeRequest.current?.abort(), []);
  // 注册态用户名静默查重：输入停顿 450ms 后询问后端；仅确认占用时亮红叉。
  // 接口不可用、形状不合法、请求被打断一律静默——半截输入不显示任何标记。
  useEffect(() => {
    if (mode !== 'register') return;
    const value = values.username.trim();
    if ([...value].length < 3) return;
    const controller = new AbortController();
    const timer = window.setTimeout(async () => {
      try {
        const response = await fetch('/api/auth/username-check', {
          method: 'POST', credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ username: value }),
          signal: controller.signal,
        });
        if (!response.ok) return;
        const result = await response.json().catch(() => null);
        if (result?.available === false && typeof result.reason === 'string') {
          setUsernameFlag(result.reason);
        }
      } catch { /* 静默 */ }
    }, 450);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [mode, values.username]);
  const update = (name: keyof typeof values, value: string) => {
    setValues(current => ({ ...current, [name]: value, ...(name === 'email' ? { code: '' } : {}) }));
    setFeedback(null);
    setAuthenticated(false);
    if (name === 'username') setUsernameFlag(null);
  };
  const selectMode = (next: Mode) => {
    if (busy) return;
    setMode(next);
    setFeedback(null);
    setAuthenticated(false);
  };

  const sendCode = async (event: MouseEvent<HTMLButtonElement>) => {
    if (busy || codeRequest.current || Date.now() < resendAt) return;
    const email = `${values.email.normalize('NFKC').trim().toLowerCase()}@qq.com`;
    if (!validQQEmail(email)) {
      setFeedback({ kind: 'error', text: '请先填写有效的 QQ 邮箱。' });
      const target = event.currentTarget.form?.querySelector<HTMLInputElement>('input[name="email"]');
      if (target) {
        const isTouch = typeof window !== 'undefined' && window.matchMedia('(pointer: coarse)').matches;
        if (isTouch) {
          target.setAttribute('readonly', 'readonly');
          target.focus({ preventScroll: true });
          setTimeout(() => target.removeAttribute('readonly'), 300);
        } else {
          target.focus();
        }
      }
      return;
    }
    const controller = new AbortController();
    codeRequest.current = controller;
    const timeout = window.setTimeout(() => controller.abort(), 45000);
    setCodeSending(true);
    setFeedback(null);
    try {
      const response = await fetch('/api/auth/email-code', {
        method: 'POST', credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ email, ...(values.username.trim() ? { username: values.username.trim() } : {}) }), signal: controller.signal,
      });
      const result = await response.json();
      const retry = response.ok ? result.retryAfter : Number(response.headers.get('Retry-After'));
      if (Number.isFinite(retry) && retry > 0) {
        const current = Date.now();
        setNow(current);
        setResendAt(current + Math.min(86400, retry) * 1000);
      }
      if (!response.ok) throw new Error(result.error?.message || '验证码发送失败，请稍后重试。');
      const expiresIn = Number(result.expiresIn);
      const minutes = Number.isFinite(expiresIn) && expiresIn > 0 ? Math.round(expiresIn / 60) : 15;
      setFeedback({ kind: 'info', text: `验证码已发送，${minutes} 分钟内有效。` });
    } catch (error) {
      setFeedback({ kind: 'error', text: error instanceof TypeError || error instanceof DOMException ? '发送暂未完成，请稍后查看邮箱或重试。' : error instanceof Error ? error.message : '验证码发送失败，请稍后重试。' });
    } finally {
      clearTimeout(timeout);
      codeRequest.current = null;
      setCodeSending(false);
    }
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy || codeSending || authenticated) return;
    const form = event.currentTarget;
    const username = values.username.normalize('NFKC').trim();
    const email = `${values.email.normalize('NFKC').trim().toLowerCase()}@qq.com`;
    const emailLogin = mode === 'login' && username.includes('@');
    const code = values.code.normalize('NFKC').trim();
    let error = '';
    let field = 'username';
    if (emailLogin && !validQQEmail(username.toLowerCase())) {
      error = '邮箱登录仅支持有效的 QQ 邮箱。';
    } else if (!emailLogin && ([...username].length < 3 || [...username].length > 32 || !/^[\p{L}\p{N}_-]+$/u.test(username))) {
      error = '用户名需为 3–32 个字，支持中文、英文、数字、下划线和连字符。';
    } else if (mode === 'register' && !validQQEmail(email)) {
      error = '请填写 QQ 邮箱的前缀，右侧已固定为 @QQ.com。';
      field = 'email';
    } else if (mode === 'register' && !/^[0-9]{6}$/.test(code)) {
      error = '请输入邮件中的 6 位验证码。';
      field = 'code';
    } else if ([...values.password].length < 8 || [...values.password].length > 128) {
      error = '密码需为 8–128 个字符。';
      field = 'password';
    } else if (mode === 'register' && values.password !== values.confirm) {
      error = '两次输入的密码不一致。';
      field = 'confirm';
    }
    if (error) {
      setFeedback({ kind: 'error', text: error });
      const target = form.querySelector<HTMLInputElement>(`input[name="${field}"]`);
      if (target) {
        const isTouch = typeof window !== 'undefined' && window.matchMedia('(pointer: coarse)').matches;
        if (isTouch) {
          target.setAttribute('readonly', 'readonly');
          target.focus({ preventScroll: true });
          setTimeout(() => target.removeAttribute('readonly'), 300);
        } else {
          target.focus();
        }
      }
      return;
    }
    setBusy(true);
    setFeedback(null);
    try {
      const response = await fetch(`/api/auth/${mode}`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          username,
          password: values.password,
          ...(mode === 'register'
            ? { email, code, gender: values.gender, customGender: values.customGender }
            : {}),
        }),
        signal: AbortSignal.timeout(20000),
      });
      const result = await response.json().catch(() => { throw new Error('暂时无法完成，请稍后再试。'); });
      if (!response.ok) throw new Error(result.error?.message || '暂时无法完成，请稍后再试。');
      setAuthenticated(true);
      setValues(current => ({ ...current, password: '', confirm: '', code: '' }));
      if (mode === 'register') {
        // 注册接口本身已建立会话（Cookie 已随响应下发），切到登录页即已自动登录，无需再请求
        setMode('login');
        setFeedback({ kind: 'success', text: `账号已创建，已自动登录，欢迎 ${result.user.username}。` });
      } else {
        setFeedback({ kind: 'success', text: `欢迎回来，${result.user.username}。` });
      }
    } catch (error) {
      setFeedback({ kind: 'error', text: error instanceof TypeError || (error instanceof DOMException) ? '连接暂时不可用，请稍后重试。' : error instanceof Error ? error.message : '暂时无法完成，请稍后再试。' });
    } finally {
      setBusy(false);
    }
  };

  return { mode, values, feedback, busy, authenticated, codeSending, resendSeconds, usernameFlag, update, selectMode, submit, sendCode };
}

export function AuthFields({ auth }: { auth: ReturnType<typeof useAuthForm> }) {
  const { mode, values, busy, codeSending, resendSeconds, usernameFlag, update, selectMode } = auth;
  const registering = mode === 'register';
  const usernameLabel = registering ? '用户名' : '用户名或邮箱';
  const usernamePlaceholder = useScramble(usernameLabel);
  const passwordPlaceholder = useScramble(registering ? '设置密码' : '密码');
  // 中间行的占位文本：字数恒定不归零，进入/离开注册时用崩坏字库各闪一遍
  const emailPlaceholder = useScramble('邮箱', SCRAMBLE_POOL_CORRUPT, registering);
  const verificationPlaceholder = useScramble('验证码', SCRAMBLE_POOL_CORRUPT, registering);
  const confirmPlaceholder = useScramble('再次输入密码', SCRAMBLE_POOL_CORRUPT, registering);
  // 已填内容与固定后缀的显示层闪动：mask 只动显示，values 存储原封不动；折叠方向同样闪
  const emailMask = useValueMask(values.email, registering);
  const codeMask = useValueMask(values.code, registering);
  const domainMask = useValueMask('@QQ.com', registering);
  const buttonMask = useValueMask('获取验证码', registering);
  // 倒计时/发送中的动态文本直接落定，不参与闪动——闪动只属于“获取验证码”本尊，
  // 否则限流倒计时（“86399s 后重试”）会让按钮闪出十几个字
  const codeButtonLive = codeSending ? '发送中…' : resendSeconds > 0 ? (resendSeconds >= 3600 ? '稍后重试' : `${resendSeconds}s 后重试`) : null;
  const [showPassword, setShowPassword] = useState(false);
  const [showConfirm, setShowConfirm] = useState(false);
  const [genderRevealed, setGenderRevealed] = useState(false);
  const [genderDragOffset, setGenderDragOffset] = useState<number | null>(null);
  const [genderLayout, setGenderLayout] = useState({ travel: 0, helpLeft: 0, clipRight: 0 });
  const genderContent = useRef<HTMLDivElement>(null);
  const genderDrag = useRef<{ pointerId: number; startX: number; startY: number; revealed: boolean; active: boolean; activeAt: number } | null>(null);
  const suppressGenderClick = useRef(false);
  const customGenderSelected = values.gender === 'custom';
  const genderTravel = Math.max(1, genderLayout.travel);
  const genderOffset = genderDragOffset ?? (genderRevealed ? -genderTravel : 0);
  const genderClip = genderLayout.clipRight * (1 + genderOffset / genderTravel);

  useLayoutEffect(() => {
    const content = genderContent.current;
    if (!content) return;
    if (!registering) {
      delete content.dataset.positioned;
      return;
    }
    const rail = content.querySelector<HTMLElement>('.auth-gender-rail')!;
    const labels = [...rail.querySelectorAll<HTMLLabelElement>('label')];
    const spans = labels.map(label => label.querySelector<HTMLSpanElement>('span')!);
    const measure = () => {
      const railBounds = rail.getBoundingClientRect();
      const railWidth = parseFloat(getComputedStyle(rail).width);
      if (!railWidth || !railBounds.width) return;
      const ratio = railBounds.width / railWidth;
      const width = parseFloat(getComputedStyle(content).width);
      const selectedScale = parseFloat(getComputedStyle(content).getPropertyValue('--auth-gender-selected-scale'));
      const extra = spans.map((span, index) => labels[index].querySelector('input')!.checked
        ? parseFloat(getComputedStyle(span).width) * (selectedScale - 1) : 0);
      const left = (labels[0].getBoundingClientRect().left - railBounds.left) / ratio - extra[0] / 2;
      const right = (labels[3].getBoundingClientRect().right - railBounds.left) / ratio + extra[3] / 2;
      const helpLeft = (labels[2].getBoundingClientRect().right - railBounds.left) / ratio + extra[2]
        + parseFloat(getComputedStyle(spans[2]).fontSize) / 2;
      // Center the visible endpoints, including selection scaling.
      const next = {
        travel: Math.max(0, (left + right - width) / 2 - 0.5),
        helpLeft,
        clipRight: Math.max(0, width - helpLeft),
      };
      setGenderLayout(current => Object.keys(next).every(key => Math.abs(current[key as keyof typeof next] - next[key as keyof typeof next]) < 0.05) ? current : next);
    };
    measure();
    const frame = requestAnimationFrame(() => {
      content.getBoundingClientRect();
      content.dataset.positioned = 'true';
    });
    const observer = new ResizeObserver(measure);
    observer.observe(content);
    labels.forEach(label => observer.observe(label));
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [registering, values.gender]);

  const finishGenderDrag = (pointerId: number, clientX?: number) => {
    const drag = genderDrag.current;
    if (!drag || drag.pointerId !== pointerId) return;
    if (drag.active && clientX !== undefined) {
      const delta = clientX - drag.startX;
      const travel = drag.revealed ? delta : -delta;
      if (travel >= 55 && performance.now() - drag.activeAt >= 110) {
        setGenderRevealed(!drag.revealed);
      }
      suppressGenderClick.current = true;
    }
    genderDrag.current = null;
    setGenderDragOffset(null);
  };

  const startGenderDrag = (event: PointerEvent<HTMLFieldSetElement>) => {
    if (busy || !registering || !event.isPrimary || (event.pointerType === 'mouse' && event.button !== 0)) return;
    suppressGenderClick.current = false;
    genderDrag.current = { pointerId: event.pointerId, startX: event.clientX, startY: event.clientY, revealed: genderRevealed, active: false, activeAt: 0 };
  };

  const moveGenderDrag = (event: PointerEvent<HTMLFieldSetElement>) => {
    const drag = genderDrag.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const deltaX = event.clientX - drag.startX;
    const deltaY = event.clientY - drag.startY;
    if (!drag.active) {
      if (Math.abs(deltaX) < 6 && Math.abs(deltaY) < 6) return;
      if (Math.abs(deltaY) > Math.abs(deltaX)) {
        return;
      }
      drag.active = true;
      drag.activeAt = performance.now();
      event.currentTarget.setPointerCapture(event.pointerId);
    }
    const travel = Math.max(0, drag.revealed ? deltaX : -deltaX);
    const duration = Math.min(1, (performance.now() - drag.activeAt) / 140);
    const resisted = genderTravel * Math.pow(Math.min(1, travel / 110), 1.6) * (0.15 + 0.85 * Math.pow(duration, 1.25));
    setGenderDragOffset(drag.revealed ? -genderTravel + resisted : -resisted);
  };

  const handleGenderClick = (event: MouseEvent<HTMLFieldSetElement>) => {
    if (suppressGenderClick.current && event.detail > 0) {
      event.preventDefault();
      event.stopPropagation();
      suppressGenderClick.current = false;
    }
  };

  return (
    <div className="auth-folders" data-mode={mode} data-custom-gender={customGenderSelected}>
      <div className="auth-folder-heading">
        <svg className="auth-folder-svg" viewBox="0 0 276 80" preserveAspectRatio="none" aria-hidden="true">
          <motion.path
            initial={false}
            className="auth-folder-active-path"
            animate={{ d: mode === 'login' ? loginPath : registerPath }}
            transition={{ duration: 0.46, ease: [0.22, 1, 0.36, 1] }}
          />
        </svg>
        <div className="auth-tabs" role="tablist" aria-label="选择登录或注册">
          {(['login', 'register'] as const).map(tab => (
            <button key={tab} type="button" role="tab" id={`auth-tab-${tab}`} aria-selected={mode === tab} aria-controls="auth-panel" tabIndex={mode === tab ? 0 : -1} disabled={busy}
              onClick={() => selectMode(tab)}
              onKeyDown={event => {
                if (['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) {
                  event.preventDefault();
                  const next = event.key === 'Home' ? 'login' : event.key === 'End' ? 'register' : mode === 'login' ? 'register' : 'login';
                  selectMode(next);
                  document.getElementById(`auth-tab-${next}`)?.focus();
                }
              }}>
              {tab === 'login' ? '登录' : '注册'}
            </button>
          ))}
        </div>
        <label className="auth-field auth-account">
          <FieldIcon kind="user" />
          {/* 注册态用未知 token（如 "nope"）：Chrome 对地址类填充无视 "off"，
              未知 token 才能彻底掐断建议，也让这个框不参与整表单的连带填充 */}
          <input name="username" aria-label={usernameLabel} placeholder={usernamePlaceholder} autoComplete={registering ? 'nope' : 'username'} autoCapitalize="none" spellCheck={false} maxLength={registering ? 32 : 71} value={values.username} disabled={busy} onInput={handleSmoothOverflow} onFocus={handleInputFocus} onBlur={handleBlurRollback} onChange={event => update('username', event.target.value)} />
          {registering && usernameFlag && (
            <AuthTip label={usernameFlag} className="auth-username-flag">
              <svg className="auth-username-flag-icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                <circle cx="8" cy="8" r="6.4" />
                <path d="M5.9 5.9l4.2 4.2M10.1 5.9l-4.2 4.2" />
              </svg>
            </AuthTip>
          )}
        </label>
      </div>

      <div id="auth-panel" className="auth-panel" role="tabpanel" aria-labelledby={`auth-tab-${mode}`}>
        <div className="auth-register-fields" inert={!registering} aria-hidden={!registering}>
          <div className="auth-register-inner">
            <div className="auth-contact">
              <label className="auth-field auth-field-surface auth-email">
                <AuthFieldBackdrop />
                <FieldIcon kind="mail" />
                {/* 未知 token：email 会被 Chrome 归类为地址栏，输入的前缀（不带后缀）
                    连同验证码一起被存进"保存的信息"；nope 让它不填也不存 */}
                <input name="email" type="text" inputMode="email" aria-label="QQ 邮箱前缀" aria-describedby="auth-email-domain" placeholder={emailPlaceholder} autoComplete="nope" autoCapitalize="none" spellCheck={false} maxLength={71} required={registering} value={emailMask ?? values.email} readOnly={emailMask !== null} disabled={busy || codeSending || !registering} onInput={handleSmoothOverflow} onFocus={handleInputFocus} onBlur={handleBlurRollback} onChange={event => update('email', event.target.value.normalize('NFKC').trim().replace(/@qq\.com$/i, ''))} />
                <span className="auth-email-domain" id="auth-email-domain">{domainMask ?? '@QQ.com'}</span>
              </label>
              <div className="auth-field-surface auth-verification">
                <AuthFieldBackdrop />
                <label className="auth-field">
                  <FieldIcon kind="code" />
                  <input name="code" aria-label="邮箱验证码" placeholder={verificationPlaceholder} inputMode="numeric" autoComplete="nope" maxLength={6} required={registering} value={codeMask ?? values.code} readOnly={codeMask !== null} disabled={busy || !registering} onInput={handleSmoothOverflow} onFocus={handleInputFocus} onBlur={handleBlurRollback} onChange={event => update('code', event.target.value.normalize('NFKC').replace(/[^0-9]/g, ''))} />
                </label>
                <button type="button" className="auth-code-button" disabled={busy || codeSending || resendSeconds > 0 || !registering} onClick={auth.sendCode}>{codeButtonLive ?? buttonMask ?? '获取验证码'}</button>
              </div>
            </div>
            <fieldset className="auth-gender auth-field-surface" data-value={values.gender} aria-label="性别" disabled={busy || !registering}
              onPointerDown={startGenderDrag} onPointerMove={moveGenderDrag}
              onPointerUp={event => finishGenderDrag(event.pointerId, event.clientX)}
              onPointerCancel={event => finishGenderDrag(event.pointerId)} onClickCapture={handleGenderClick}>
              <AuthFieldBackdrop height={37} />
              <div className="auth-gender-content" ref={genderContent}>
                <div className="auth-gender-viewport" data-dragging={genderDragOffset !== null} style={{ clipPath: `inset(0 ${genderClip}px 0 0)` }}>
                  <div className="auth-gender-rail" data-dragging={genderDragOffset !== null} style={{ transform: `translateX(${genderOffset}px)` }}>
                    {([['male', '男'], ['female', '女'], ['undisclosed', '不愿透露'], ['custom', '自定义']] as const).map(([value, label]) => (
                      <label key={value}>
                        <input type="radio" name="gender" value={value} checked={values.gender === value} onFocus={() => { if (value === 'custom') setGenderRevealed(true); }} onChange={() => update('gender', value)} />
                        <span><ScrambledText text={label} pool={SCRAMBLE_POOL_CORRUPT} trigger={registering} /></span>
                      </label>
                    ))}
                  </div>
                </div>
                <div className="auth-gender-help" data-dragging={genderDragOffset !== null} style={{ left: genderLayout.helpLeft, transform: `translate(${genderOffset}px, -50%)` }}>
                  <AuthTip label="仅作为注册资料记录">
                    <button type="button" className="auth-gender-hint" aria-label="性别说明">
                      <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" aria-hidden="true">
                        <circle cx="6" cy="6" r="4.75" />
                        <path d="M6 3.3v3" strokeLinecap="round" />
                        <circle cx="6" cy="8.4" r="0.55" fill="currentColor" stroke="none" />
                      </svg>
                    </button>
                  </AuthTip>
                </div>
              </div>
            </fieldset>
            {customGenderSelected && (
              <label className="auth-field auth-field-surface auth-custom-gender">
                <AuthFieldBackdrop height={36} />
                <input name="customGender" aria-label="自定义性别" placeholder="自定义性别" autoComplete="off" maxLength={32} value={values.customGender} disabled={busy || !registering} onChange={event => update('customGender', event.target.value)} />
              </label>
            )}
          </div>
        </div>
        <div className="auth-passwords auth-mica">
          <label className="auth-field">
            <FieldIcon kind="lock" />
            <input name="password" key={mode} type={showPassword ? 'text' : 'password'} aria-label="密码" placeholder={passwordPlaceholder} autoComplete={registering ? 'new-password' : 'current-password'} maxLength={128} value={values.password} disabled={busy} onInput={handleSmoothOverflow} onFocus={handleInputFocus} onBlur={handleBlurRollback} onChange={event => update('password', event.target.value)} />
            <button type="button" className="auth-password-toggle" aria-label={showPassword ? '隐藏密码' : '显示密码'} tabIndex={-1} onClick={() => setShowPassword(v => !v)}>
              <EyeIcon open={showPassword} />
            </button>
          </label>
          <div className="auth-confirm-password" inert={!registering} aria-hidden={!registering}>
            <label className="auth-field">
              <FieldIcon kind="lock" />
              {/* 未知 token：Chrome 无视 "off"，会把确认栏当第二个新密码栏，
                  强密码小窗因此连登录态也弹；nope 让它不参与任何密码填充/生成 */}
              <input name="confirm" type={showConfirm ? 'text' : 'password'} aria-label="确认密码" placeholder={confirmPlaceholder} autoComplete="nope" data-lpignore="true" maxLength={128} value={values.confirm} disabled={busy || !registering} onInput={handleSmoothOverflow} onFocus={handleInputFocus} onBlur={handleBlurRollback} onChange={event => update('confirm', event.target.value)} />
              <button type="button" className="auth-password-toggle" aria-label={showConfirm ? '隐藏确认密码' : '显示确认密码'} tabIndex={-1} onClick={() => setShowConfirm(v => !v)}>
                <EyeIcon open={showConfirm} />
              </button>
            </label>
          </div>
        </div>
      </div>
      <FocusIndicator />
    </div>
  );
}

export function AuthSubmit({ busy, authenticated, mode }: { busy: boolean; authenticated: boolean; mode: Mode }) {
  const label = useScramble(busy ? '请稍候' : authenticated ? '已登录' : mode === 'login' ? '登录' : '注册');
  return (
    <button type="submit" className="auth-submit" disabled={busy || authenticated}>
      <span className="auth-submit-gradient" aria-hidden="true" />
      <span className="auth-submit-face">
        <span>{label}</span>
        <svg width="20" height="20" viewBox="0 0 20 20" fill="currentColor" aria-hidden="true"><path clipRule="evenodd" fillRule="evenodd" d="M8.22 5.22a.75.75 0 0 1 1.06 0l4.25 4.25a.75.75 0 0 1 0 1.06l-4.25 4.25a.75.75 0 0 1-1.06-1.06L11.94 10 8.22 6.28a.75.75 0 0 1 0-1.06Z" /></svg>
      </span>
    </button>
  );
}
