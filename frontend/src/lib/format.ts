// 金额与数值的表现层格式（自 fortune-card.tsx 移出）。
// <10 万走千分位，≥10 万转科学计数法简写（如 2.31^6）——大数额不再把卡面撑爆
export const formatMoney = (value: number) => {
  if (value < 100000) return value.toLocaleString('en-US');
  const [mantissa, exponent] = value.toExponential(2).split('e');
  return `${mantissa}^${parseInt(exponent, 10)}`;
};

export const numberText = (value: number | null) => (value === null ? '—' : formatMoney(value));
