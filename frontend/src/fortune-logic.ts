// 签到卡片数据协议与渲染派生逻辑。
// 自 Avum Hub 卡片逐行移植：window.setCardData 的字段语义以
// 『生图/server/static/card/README.md』为准；缺失/非法数据一律落到占位，
// 这不是降级而是协议的一等公民（"陌路人"、"—"、等级占位皆由此来）。
// 签到域已接入：fetchCardSnapshot 走 /api/card/snapshot，签到动作走
// postCheckin（POST /api/card/checkin）；数值规则（奖励/运势/事件）在后端。

export type CardSnapshot = {
  name: string | null;
  title: string | null;
  totalExp: number | null;
  gainedExp: number | null;
  walletBalance: number | null;
  bankBalance: number | null;
  signedIn: boolean | null;
  signTime: string | null;
  eventName: string | null;
  eventDescription: string | null;
  luck: number | null;
  fortuneText: string | null;
  hitokoto: string | null;
  businessDay: string | null;
};

export type TimeGreeting = { range: [number, number]; period: string; messages: string[] };
export type LevelInfo = { level: number; levelExp: number; levelName: string };
export type FortuneInfo = { luck: number; desc: string };

export type CardSettings = {
  timeGreetings: TimeGreeting[];
  defaultLevelInfo: LevelInfo[];
  defaultFortuneInfo: FortuneInfo[];
  rarityThresholds: number[];
};

export type CardDataFiles = {
  settings: CardSettings;
  corpus: string[];
  events: { name: string; good: string; bad: string }[];
};

export function cardText(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value.trim() : null;
}

export function cardNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : null;
}

export function cardInteger(value: unknown): number | null {
  return Number.isSafeInteger(value) && value >= 0 ? value : null;
}

export function cardDate(value: unknown): Date | null {
  if (!(value instanceof Date) && typeof value !== 'number' && typeof value !== 'string') return null;
  if (typeof value === 'string') {
    const parts = value.match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,3})?)?(?:Z|[+-]\d{2}:\d{2})$/);
    if (!parts) return null;
    const [, year, month, day, hour, minute, second = '0'] = parts.map((part, i) => (i ? Number(part ?? 0) : part));
    const daysInMonth = new Date(Date.UTC(year, month, 0)).getUTCDate();
    if (month < 1 || month > 12 || day < 1 || day > daysInMonth || hour > 23 || minute > 59 || second > 59) return null;
  }
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

/// 后端业务日：只认 YYYY-MM-DD，非法值按缺失处理。
export function cardDay(value: unknown): string | null {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return null;
  const date = new Date(`${value}T00:00:00+08:00`);
  return Number.isNaN(date.getTime()) ? null : value;
}

export function normalizeCardData(data: Record<string, unknown>): CardSnapshot {
  const luck = cardNumber(data.luck);
  return {
    name: cardText(data.name),
    title: cardText(data.title),
    totalExp: cardInteger(data.totalExp),
    gainedExp: cardInteger(data.gainedExp),
    walletBalance: cardNumber(data.walletBalance),
    bankBalance: cardNumber(data.bankBalance),
    signedIn: typeof data.signedIn === 'boolean' ? data.signedIn : null,
    signTime: cardDate(data.signTime)?.toISOString() ?? null,
    eventName: cardText(data.eventName),
    eventDescription: cardText(data.eventDescription),
    luck: Number.isInteger(luck) && luck <= 100 ? luck : null,
    fortuneText: cardText(data.fortuneText),
    hitokoto: cardText(data.hitokoto),
    businessDay: cardDay(data.businessDay),
  };
}

let greetingSlot: TimeGreeting | null = null;
let greetingMessage = '你好';

export function getLocalGreeting(hour: number, settings: CardSettings | null): string {
  const slots = settings?.timeGreetings;
  const slot = Array.isArray(slots) ? slots.find(item => hour >= item.range[0] && hour < item.range[1]) ?? null : null;
  if (slot !== greetingSlot) {
    greetingSlot = slot;
    const messages = slot?.messages;
    greetingMessage = Array.isArray(messages) && messages.length
      ? messages[Math.floor(Math.random() * messages.length)]
      : '你好';
  }
  return greetingMessage;
}

export function getLocalHitokoto(corpus: string[] | null): string | null {
  if (!Array.isArray(corpus) || !corpus.length) return null;
  return cardText(corpus[Math.floor(Math.random() * corpus.length)])?.replace(/[。？！.?!~～…]+$/, '') || null;
}

// 窄屏（size-tall）一言抽取宽度档（用户钦定）：含前后 "-- " " --" 符号，
// 总宽 ≤18 个等宽字符。等宽计宽：汉字/全角 = 2 格，其余 = 1 格。
// 超长条目直接不进候选池——窄条上不是截断，是根本不抽长的。
export const HITOKOTO_TALL_MAX_CELLS = 18;

export const hitokotoCellWidth = (text: string): number => {
  let cells = 0;
  for (const char of text) cells += /[\u2E80-\u9FFF\uF900-\uFAFF\uFF00-\uFFEF\u3000-\u303F]/.test(char) ? 2 : 1;
  return cells;
};

export function filterHitokotoForTall(corpus: string[] | null): string[] | null {
  if (!Array.isArray(corpus) || !corpus.length) return null;
  const fitting = corpus.filter(
    raw => {
      const text = cardText(raw)?.replace(/[。？！.?!~～…]+$/, '');
      if (!text) return false;
      return 6 + hitokotoCellWidth(text) <= HITOKOTO_TALL_MAX_CELLS; // 6 = "-- " + " --" 的符号与空格
    },
  );
  return fitting.length ? fitting : null;
}

export function getFortuneText(luck: number | null, settings: CardSettings | null): string | null {
  const entries = settings?.defaultFortuneInfo;
  if (luck === null || !Array.isArray(entries)) return null;
  let matched: FortuneInfo | null = null;
  for (const entry of entries) {
    if (entry.luck <= luck && (!matched || entry.luck > matched.luck)) matched = entry;
  }
  // 原身 getFortuneInfo：同档描述有多条时随机取一条（每次渲染可不同）
  const best = matched;
  const candidates = best ? entries.filter(entry => entry.luck === best.luck) : [];
  if (!candidates.length) return null;
  return cardText(candidates[Math.floor(Math.random() * candidates.length)]?.desc);
}

export type ExperienceView = {
  level: number | null;
  label: string;
  text: string;
  oldPercent: number;
  newPercent: number;
  rarity: number;
};

const numberFormat = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 2 });

export function getExperienceView(data: CardSnapshot, settings: CardSettings | null): ExperienceView {
  const empty: ExperienceView = { level: null, label: '等级 —', text: '—', oldPercent: 0, newPercent: 0, rarity: 0 };
  const configured = settings?.defaultLevelInfo;
  if (data.totalExp === null || !Array.isArray(configured)) return empty;
  const levels = configured
    .filter(item => cardNumber(item.levelExp) !== null && cardNumber(item.level) !== null)
    .slice()
    .sort((a, b) => a.levelExp - b.levelExp);
  let index = -1;
  for (let i = 0; i < levels.length; i += 1) {
    if (data.totalExp >= levels[i].levelExp) index = i;
  }
  if (index < 0) return empty;
  const current = levels[index];
  const next = levels[index + 1];
  const thresholds = settings?.rarityThresholds;
  const rarity = Array.isArray(thresholds)
    ? Math.min(10, thresholds.reduce((rank, minLevel, i) => (current.level >= minLevel ? i + 1 : rank), 0))
    : 0;
  const view: ExperienceView = {
    ...empty,
    level: current.level,
    label: cardText(current.levelName) || `等级 ${current.level}`,
    rarity,
  };
  if (!next) return { ...view, text: 'MAX', oldPercent: 100 };

  const required = next.levelExp - current.levelExp;
  const earned = data.totalExp - current.levelExp;
  const previousTotal = data.totalExp - Math.min(data.gainedExp ?? 0, data.totalExp);
  const previousEarned = Math.max(0, Math.min(earned, previousTotal - current.levelExp));
  return {
    ...view,
    text: `${numberFormat.format(earned)} / ${numberFormat.format(required)}`,
    oldPercent: (previousEarned / required) * 100,
    newPercent: ((earned - previousEarned) / required) * 100,
  };
}

// 签到域快照接口：一次聚合身份名 + 档案（钱包/银行/经验/称号）+ 今日签到
// （运势/事件/时间）。取数失败按契约空着放行：占位即是答案（未签待机）。
export async function fetchCardSnapshot(): Promise<CardSnapshot> {
  try {
    const response = await fetch('/api/card/snapshot', { credentials: 'same-origin', signal: AbortSignal.timeout(10000) });
    if (!response.ok) return normalizeCardData({ signedIn: false });
    return normalizeCardData(await response.json());
  } catch {
    return normalizeCardData({ signedIn: false });
  }
}

// 签到动作（POST 空对象，幂等）：后端结算奖励并返回签到后的快照。
// 失败返回 null——调用方保持磨砂待机、可再点，不揭幕不假装成功。
export async function postCheckin(): Promise<CardSnapshot | null> {
  try {
    const response = await fetch('/api/card/checkin', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: '{}',
      signal: AbortSignal.timeout(15000),
    });
    if (!response.ok) return null;
    const result = await response.json();
    return result?.snapshot ? normalizeCardData(result.snapshot) : null;
  } catch {
    return null;
  }
}

let dataFilesCache: Promise<CardDataFiles> | null = null;

// 语料/事件/设置三份静态数据：仅卡片页拉取（登录页零负担），模块级缓存只取一次
export function loadCardDataFiles(): Promise<CardDataFiles> {
  if (!dataFilesCache) {
    dataFilesCache = (async () => {
      const empty: CardDataFiles = {
        settings: { timeGreetings: [], defaultLevelInfo: [], defaultFortuneInfo: [], rarityThresholds: [] },
        corpus: [],
        events: [],
      };
      const load = async (name: string) => {
        try {
          const response = await fetch(`/assets/card/card-data/${name}.json`, { signal: AbortSignal.timeout(15000) });
          return response.ok ? await response.json() : null;
        } catch {
          return null;
        }
      };
      const [settings, corpus, events] = await Promise.all([load('settings'), load('corpus'), load('events')]);
      return {
        settings: settings ?? empty.settings,
        corpus: Array.isArray(corpus) ? corpus : empty.corpus,
        events: Array.isArray(events) ? events : empty.events,
      };
    })();
  }
  return dataFilesCache;
}
