// 签到卡片数据协议与渲染派生逻辑。
// 自 Avum Hub 卡片逐行移植：window.setCardData 的字段语义以
// 『生图/server/static/card/README.md』为准；缺失/非法数据一律落到占位，
// 这不是降级而是协议的一等公民（"陌路人"、"—"、等级占位皆由此来）。
// 后端签到域接入后，唯一变化是 fetchCardSnapshot 的返回内容。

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

export function getFortuneText(luck: number | null, settings: CardSettings | null): string | null {
  const entries = settings?.defaultFortuneInfo;
  if (luck === null || !Array.isArray(entries)) return null;
  let matched: FortuneInfo | null = null;
  for (const entry of entries) {
    if (entry.luck <= luck && (!matched || entry.luck > matched.luck)) matched = entry;
  }
  return cardText(matched?.desc);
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

// v1 数据源：会话里只有用户名；签到域未接入，signedIn 明确按 false 呈现
// （面板显示"未签到"而非"签到状态"占位）。签到域接入后这里改为快照接口，
// 其余分支逻辑（signedIn 三态、经验、事件、运势）已按协议就位。
export async function fetchCardSnapshot(): Promise<CardSnapshot> {
  try {
    const response = await fetch('/api/auth/me', { credentials: 'same-origin', signal: AbortSignal.timeout(10000) });
    if (!response.ok) return normalizeCardData({ signedIn: false });
    const result = await response.json();
    return normalizeCardData({ name: result?.user?.username, signedIn: false });
  } catch {
    // 取数失败按契约空着：占位即是答案（v1 唯独 signedIn 恒为 false）
    return normalizeCardData({ signedIn: false });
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
          const response = await fetch(`/assets/card-data/${name}.json`, { signal: AbortSignal.timeout(15000) });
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
