// 卡片页媒体管线：壁纸抓取 → 烘焙待机磨砂 → 铺到蒙版（自 fortune-card.tsx 移出）。
// 取自卡页组件的模块级纯函数，零 React 依赖；注释是行为契约，勿在搬运中丢失。
// 壁纸源走服务端代理：浏览器侧到第三方 CDN 的可达性因代理/网络而异
// （实测：API 通、图片直链断，img 都加载不出），改由服务器取图同源回传。
// 失败即背景留空——原契约不变，不做兜底。
export const BG_SOURCE = '/api/card/wallpaper';

// 开场遮罩底色随登录布景当刻主题：html[data-theme] 由 login-background.js
// 头部脚本定死，取 .login-background 的解析底色（昼 #F8F4ED / 夜 #222）。
// 必须是这枚实底——模块默认的半透明主题色叠在布景壁纸上会透出照片，
// 整屏发白发灰；实底才是干净的色面 + 骨牌
export const pageVeilColor = () => {
  const bg = document.querySelector('.login-background');
  return bg ? getComputedStyle(bg).backgroundColor : '#222';
};

// 壁纸就绪管线：只摇一次号，抓下来的字节按 blob 喂给卡面，decode 完成才算就绪。
// 直接把随机接口塞给 background-image 的话，大图会在揭幕后才逐块栅格化——
// 半透明蒙版下能看到分块接缝闪过（用户看到的"分界线"）；两条通道各请求一次
// 还会各摇各的图。超时/失败回退直连地址，退化为原先"到货即画"的行为。
// 待机磨砂烘焙：壁纸按待机显示规格预缩 + 画布高斯模糊成一张静态图，
// 蒙版直接铺它、不再向下采样——下面的内容是静止还是活着都与蒙版无关，
// 窗口级重组（划标签、顶栏按钮）没有可重估的采样，分割线从机制上消失。
// 底层先铺一遍清晰 cover 兜底，模糊层越界不透底。
export const bakeFrost = (img: HTMLImageElement): string | null => {
  try {
    // 按蒙版显示分辨率烘焙：固定 1400px 在大窗口/高 DPR 下被拉大显示，磨砂连同
    // JPEG 块一起放大——糊上叠脏。分辨率系数 k 同比放大模糊半径与外边距，观感
    // 与 1400 基准一致；图源小于需求时不放大
    const card = document.querySelector('.card');
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const need = card ? Math.round((card.offsetWidth + 160) * dpr) : 1400;
    const W = Math.max(700, Math.min(need, img.naturalWidth || 1400));
    const k = W / 1400;
    const H = Math.round(img.naturalHeight * (W / img.naturalWidth)) || 900;
    const canvas = document.createElement('canvas');
    canvas.width = W;
    canvas.height = H;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    const m = Math.round(70 * k);
    ctx.filter = 'none';
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    ctx.filter = `blur(${(26 * k).toFixed(1)}px)`;
    ctx.drawImage(img, -m, -m, W + m * 2, H + m * 2);
    return canvas.toDataURL('image/jpeg', 0.95);
  } catch {
    return null;
  }
};

export const loadWallpaper = (): Promise<{ bg: string; frost: string | null }> =>
  new Promise(resolve => {
    let settled = false;
    const done = (bg: string, frost: string | null) => {
      if (!settled) { settled = true; resolve({ bg, frost }); }
    };
    const fallback = window.setTimeout(() => done(BG_SOURCE, null), 6000);
    (async () => {
      // 服务端代理直接回图片字节（同源，无 CORS/第三方可达性问题）
      const blob = await (await fetch(`${BG_SOURCE}?t=${Date.now()}`)).blob();
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.src = url;
      await img.decode();
      window.clearTimeout(fallback);
      done(url, bakeFrost(img));
    })().catch(() => done(BG_SOURCE, null));
  });

// 待机蒙版铺烘焙图后放弃采样（tint 以同色渐变叠在图上，尺寸随盒）。
// --frost-dim 是压暗层（等价原版 .card-bg-overlay 的 0.35）：常态 0.35，
// 悬停时降档变明（5s 过渡，见 fortune-card.css 的 @property 注册与 hover 规则）
export const applyFrost = (veil: { element: HTMLElement }, frost: string | null) => {
  if (!frost) return;
  const tint = 'var(--loading-veil-tint, rgba(0, 0, 0, 0.22))';
  veil.element.classList.add('veil-baked');
  veil.element.style.backgroundImage =
    `linear-gradient(rgba(0, 0, 0, var(--frost-dim, 0.35)), rgba(0, 0, 0, var(--frost-dim, 0.35))), ` +
    `linear-gradient(${tint}, ${tint}), url("${frost}")`;
  veil.element.style.backgroundSize = 'auto, auto, cover';
};

// 蒙版磨砂的兜底版：烘焙图缺失（壁纸晚到/烘焙失败/竞态）时，若壁纸地址还在，
// 就地补烘一张再铺——保证"蒙版无磨砂"这类时序问题不再出现
export const applyFrostOrBake = (
  veil: { element: HTMLElement },
  frost: string | null,
  bgUrl: string | null,
) => {
  if (frost) {
    applyFrost(veil, frost);
    return;
  }
  if (!bgUrl) return;
  const img = new Image();
  img.src = bgUrl;
  img.decode()
    .then(() => {
      const baked = bakeFrost(img);
      if (baked) applyFrost(veil, baked);
    })
    .catch(() => { /* 壁纸也拿不到：保持原契约，蒙版无磨砂 */ });
};
