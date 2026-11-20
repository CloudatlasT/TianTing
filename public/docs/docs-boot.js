// docs 开场收尾：data-autoplay 的遮罩在 head 期自演，但本页没有页面 bundle
// 接管消散——这里补上。星野由布景脚本在 DOMContentLoaded 挂好，window load 后
// 再驻留 900ms（与登录页开演节奏一致）即消散。diagnostic=static 时不演也不散
// （与 loading-overlay 的跳过条件对齐，避免在静态对照模式自己开一场）
// 版本号日志：F12 控制台核对这行，确认浏览器跑的不是旧缓存的会话
console.info('[docs] 资产版本 20261013a（public 分组 + 去 ?v=）');

(() => {
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') return;
  const boot = () => {
    const overlay = window.LoadingOverlay?.play(); // 幂等：返回存活中的遮罩
    if (!overlay) return;
    const release = () => setTimeout(() => overlay.dissolve(), 900);
    if (document.readyState === 'complete') release();
    else window.addEventListener('load', release, { once: true });
  };

  // ================= Discord 风格轻量纯文本渲染引擎 =================
  const escapeHtml = (str) => {
    return str
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  };

  const parseInline = (escaped) => {
    return escaped
      // 行内代码: `code`
      .replace(/`([^`]+)`/g, '<code class="docs-code">$1</code>')
      // 剧透黑块: ||text||。紧贴图片徽章的包裹（内容就是纯徽章元素）不盖
      // 徽章——那是给图片下的剧透指令，盖子在块图上，徽章保持可见当
      // 指示器；徽章连带文字一起框的正常剧透照旧盖
      .replace(/\|\|([^|]+)\|\|/g, (whole, content) => {
        const t = content.trim();
        if (t.startsWith('<span class="plv-img-badge"') && t.endsWith('</span>')) return content;
        return `<span class="docs-spoiler" role="button" tabindex="0" data-revealed="false" title="点击查看剧透">${content}</span>`;
      })
      // 粗体: **text**
      .replace(/\*\*([^*]+)\*\*/g, '<strong class="docs-bold">$1</strong>')
      // 斜体: *text*
      .replace(/\*([^*]+)\*/g, '<em class="docs-italic">$1</em>')
      // 删除线: ~~text~~
      .replace(/~~([^~]+)~~/g, '<del class="docs-strike">$1</del>');
  };

  // ================= 图片引用渲染（⟦img:名字⟧） =================
  // 与编辑器（docs-live-preview.js）同构的规则：行内引用遮成自绘徽章、
  // 图片块落在所在段之后；独立成行的标记直接落成块图。
  // 宽高只查 /api/docs/img/meta/（首次进系统时已读一次入库），不碰图本体；
  // 元数据缺席就原地放空的原尺寸容器（broken 态），页面绝不跳。

  const PLOVE_IMG_META_CACHE = new Map();
  const PLOVE_IMG_META_PENDING = new Map();

  const fetchPloveImgMeta = (name) => {
    if (PLOVE_IMG_META_CACHE.has(name)) return Promise.resolve(PLOVE_IMG_META_CACHE.get(name));
    if (!PLOVE_IMG_META_PENDING.has(name)) {
      PLOVE_IMG_META_PENDING.set(
        name,
        fetch(`/api/docs/img/meta/${encodeURIComponent(name)}`, { credentials: 'same-origin' })
          .then((response) => (response.ok ? response.json() : Promise.reject(new Error(String(response.status)))))
          .then((meta) => {
            const value = { width: meta.width, height: meta.height };
            PLOVE_IMG_META_CACHE.set(name, value);
            return value;
          })
          .catch(() => {
            PLOVE_IMG_META_CACHE.set(name, null);
            return null;
          })
          .finally(() => PLOVE_IMG_META_PENDING.delete(name)),
      );
    }
    return PLOVE_IMG_META_PENDING.get(name);
  };

  // 渲染完读视图后跑一遍：给每个块图占位补元数据与 <img>
  // —— 诊断埋点：控制台输 __docsDiag 可导出全部事件，复现 bug 靠它说话 ——
  const docsDiag = (event, detail = {}) => {
    const record = { at: new Date().toTimeString().slice(0, 8), event, ...detail };
    (window.__docsDiag = window.__docsDiag || []).push(record);
    console.info('[docs诊断]', event, detail);
  };

  // 编辑内核模块（import 一次，全栏目共用）。声明必须挂在外层：读视图 hydrate
  // 要读它的元数据缓存（peekImgMeta）做瞬时等尺寸占位——之前声明困在
  // initPloveContent 里，hydrate 一引用就 ReferenceError，每个块图被单图
  // 隔离 catch 打成 is-broken（预览失效、编辑器却正常的根源）
  let editorModule = null;

  const hydratePloveImages = (root) => {
    let figCount = 0;
    root.querySelectorAll('.plv-img-block[data-img]').forEach((fig) => {
      figCount += 1;
      // 单图隔离：一张图的元数据/加载出任何岔子都不许中断渲染管线
      // （中断过一次：article 忘了摘 is-hidden → 内容区空壳 + editPending 卡死）
      try {
        const name = fig.dataset.img;
        // 保留试验代码 ⟦img:x⟧：不查元数据（库里必然没有，查了只会落
        // is-broken 坏图态），示例框由 CSS 直接画成一行高
        if (name === 'x') return;
        // 编辑器模块刚显示过的图，元数据同步就在缓存里——占位瞬时等尺寸，
        // 布局不经历塌缩（退出编辑模式时尤其关键：塌缩会把滚动位置钳到新底）
        const cached = editorModule?.peekImgMeta?.(name);
        if (cached) {
          applyPloveImgMeta(fig, name, cached);
          return;
        }
        fetchPloveImgMeta(name).then((meta) => {
          docsDiag('img-meta-fetched', { name, ok: !!meta });
          applyPloveImgMeta(fig, name, meta);
        });
      } catch (err) {
        docsDiag('hydrate-fig-crash', { name: fig.dataset.img, error: String(err && err.message || err) });
        fig.classList.add('is-broken');
      }
    });
    docsDiag('hydrate', { figs: figCount });
  };

  const applyPloveImgMeta = (fig, name, meta) => {
    if (!meta) {
      docsDiag('img-meta-null', { name });
      fig.classList.add('is-broken');
      return;
    }
    fig.style.aspectRatio = `${meta.width} / ${meta.height}`;
    const img = document.createElement('img');
    img.loading = 'lazy';
    img.alt = name;
    img.src = `/i/${encodeURIComponent(name)}`;
    img.addEventListener('load', () => {
      docsDiag('img-loaded', { name, w: img.naturalWidth, h: img.naturalHeight });
      fig.classList.add('is-loaded');
    });
    img.addEventListener('error', () => {
      docsDiag('img-error', {
        name,
        src: img.src,
        complete: img.complete,
        naturalW: img.naturalWidth,
        visible: fig.offsetHeight > 0,
      });
      fig.classList.add('is-broken');
      img.remove();
    });
    fig.appendChild(img);
  };

  // 名字捕获自 escapeHtml 之后的文本（⟦⟧ 非 HTML 特殊字符不受转义影响），
  // 直接安全入 title/data 属性
  // 徽章图形：双环链（曲别针形）线性图标（用户选型 2026-10-07）——与
  // docs-live-preview.js 的 IMG_BADGE_SVG 必须保持同一段（两文件无共享模块）
  const IMG_BADGE_SVG =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" ' +
    'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
    '<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/>' +
    '<path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>' +
    '</svg>';
  const makeImgBadgeHtml = (name) =>
    `<span class="plv-img-badge" title="${name}">${IMG_BADGE_SVG}</span>`;
  const makeImgBlockHtml = (name) =>
    `<div class="plv-img-block${name === 'x' ? ' is-sample is-loaded' : ''}" data-img="${name}"></div>`;
  // 剧透包裹的块图：模糊+盖色，点击揭晓（点击代理在 spoiler 的同一处，
  // data-revealed 语义与文字剧透完全一致）
  const makeImgCoverHtml = (name) =>
    `<div class="docs-img-cover" data-revealed="false" role="button" tabindex="0" title="点击查看剧透图片">${makeImgBlockHtml(name)}</div>`;

  const renderDiscordMarkdown = (rawText) => {
    // 空内容不落占位行：进编辑模式占位消失会带来整高跳变，且"暂无内容"
    // 本身多余（空就是空）；:empty 让读视图直接收拢
    if (!rawText) return '';
    // 伪空格先行矫正（与编辑器同规）：U+00A0 一类在 markdown 里不算空白，
    // 跟在 ## 后面整行标题就哑掉，肉眼却与普通空格无异；读视图按普通空格解读
    const lines = rawText.replace(/[\u00A0\u2000-\u200A\u202F\u205F]/g, ' ').split('\n');
    const result = [];
    let paraLines = [];
    // 本段落收集到的行内图片引用：段落闭合后块图依次落段后。
    // covered = 徽章被 ||剧透|| 包住（标记中点落在任一剧透区间内）——
    // 盖徽章必须连它引出的块图一起盖，否则剧透形同虚设
    let pendingImgBlocks = [];

    const imgInSpoiler = (lineText, matchIndex, matchLen) => {
      const mid = matchIndex + matchLen / 2;
      const re = /\|\|([^|\n]+?)\|\|/g;
      let m;
      while ((m = re.exec(lineText)) !== null) {
        if (m.index < mid && mid < m.index + m[0].length) return true;
      }
      return false;
    };

    const flushImgs = () => {
      for (const { name, covered } of pendingImgBlocks) {
        result.push(covered ? makeImgCoverHtml(name) : makeImgBlockHtml(name));
      }
      pendingImgBlocks = [];
    };

    const flushParagraph = () => {
      if (paraLines.length > 0) {
        result.push(`<p class="docs-p">${paraLines.join('<br>')}</p>`);
      }
      flushImgs();
      paraLines = [];
    };

    for (let line of lines) {
      const trimmed = line.trim();
      if (!trimmed) {
        flushParagraph();
        // 空行逐行落地成真实空行（仅空格的行同样算空行）：所见即所得，
        // 编辑器里有几个空行读视图就落几个，不再折叠成一段
        result.push('<p class="docs-p docs-blank" aria-hidden="true">&nbsp;</p>');
        continue;
      }

      // 独立成行的图片引用 → 块图（与编辑器块渲染同构）。
      // 单身语义（用户定档 2026-10-08）：独立行不支持 ||遮盖||——紧包的
      // ||⟦img:x⟧|| 按普通独立图片行渲染（存量内容不该沦为乱码），文案里
      // 的剧透遮盖只在"文字 + 徽章"那条线上生效
      const standaloneImg = /^(?:\|\|\s*)?⟦img:([^⟧\n]+)⟧(?:\s*\|\|)?$/.exec(trimmed);
      if (standaloneImg) {
        flushParagraph();
        // 独立图片行的名字也必须走 HTML 转义：它会被拼进 data-img 属性。
        result.push(makeImgBlockHtml(escapeHtml(standaloneImg[1])));
        continue;
      }

      if (line.startsWith('### ')) {
        flushParagraph();
        result.push(`<h3 class="docs-h3">${parseInline(escapeHtml(line.slice(4)))}</h3>`);
        continue;
      }
      if (line.startsWith('## ')) {
        flushParagraph();
        result.push(`<h2 class="docs-h2">${parseInline(escapeHtml(line.slice(3)))}</h2>`);
        continue;
      }
      if (line.startsWith('# ')) {
        flushParagraph();
        result.push(`<h1 class="docs-h1">${parseInline(escapeHtml(line.slice(2)))}</h1>`);
        continue;
      }

      // 无序列表："- " 起手的行渲染成 · 圆点行（通用惯例：光杆 "-" 也是
      // 空条目，点照常立住），行内语法照常生效
      if (trimmed === '-' || trimmed.startsWith('- ')) {
        flushParagraph();
        const body = trimmed === '-' ? '' : escapeHtml(trimmed.slice(2).replace(/^\s+/, ''));
        // 行内图片引用遮成徽章，块图随列表行落段后
        const item = parseInline(body.replace(/⟦img:([^⟧\n]+)⟧/g, (whole, name, offset) => {
          pendingImgBlocks.push({ name, covered: imgInSpoiler(body, offset, whole.length) });
          return makeImgBadgeHtml(name);
        }));
        result.push(
          `<p class="docs-li"><span class="docs-li-dot" aria-hidden="true">·</span>${item}</p>`,
        );
        flushImgs();
        continue;
      }

      // 行首缩进落成 &nbsp;：HTML 默认折叠行首空白，Tab 缩进一到读视图就被
      // 吃光；逐个空格兑换成不折叠空格，推进量所见即所得。
      // 行内图片引用遮成徽章（名字在 escape 之后捕获，安全入属性）；
      // 徽章被 ||剧透|| 包住时，它引出的块图连带盖住。剧透判定与替换
      // 必须在同一个字符串上做（escape/缩进替换会改变长度，offset 只对
      // 同一坐标系有效）
      const worked = escapeHtml(line).replace(/^ +/, (m) => '&nbsp;'.repeat(m.length));
      paraLines.push(
        parseInline(
          worked.replace(/⟦img:([^⟧\n]+)⟧/g, (whole, name, offset) => {
            pendingImgBlocks.push({ name, covered: imgInSpoiler(worked, offset, whole.length) });
            return makeImgBadgeHtml(name);
          }),
        ),
      );
      // 落块是行级的：哪行有标记，图就落在哪行的下一行（与编辑器
      // imageBlockField 同构）——不能等段落闭合，否则图会漂到段尾
      if (pendingImgBlocks.length) flushParagraph();
    }
    flushParagraph();

    return result.join('\n');
  };

  // 全局剧透黑块揭晓切换交互。并非所有 click 都算"点击"：框选松手、双击选词
  // 都会派发 click。判据是这次按下→点击之间选区动没动：
  // · 动了（这次手势拖出新选区/选了词）→ 只是选择手势的收尾，不翻转；
  // · 没动 → 真点击，照常翻转。遮盖块 user-select:none 会吃掉 mousedown 的
  //   收拢动作，旧选区原样保留——这种"带着旧选区的点击"必须放行，
  //   否则从外部框选连入黑块后就再也点不开它
  let downSelection = null;
  document.addEventListener('mousedown', () => {
    const sel = document.getSelection();
    downSelection = sel && sel.rangeCount > 0
      ? { collapsed: sel.isCollapsed, text: sel.toString() }
      : null;
  }, true);

  document.addEventListener('click', (e) => {
    const spoiler = e.target.closest('.docs-spoiler, .docs-img-cover');
    if (!spoiler) return;
    const sel = document.getSelection();
    const now = sel && sel.rangeCount > 0
      ? { collapsed: sel.isCollapsed, text: sel.toString() }
      : null;
    const untouched = (downSelection === null && now === null)
      || (downSelection !== null && now !== null
        && downSelection.collapsed === now.collapsed
        && downSelection.text === now.text);
    if (!untouched) return;
    const isRevealed = spoiler.getAttribute('data-revealed') === 'true';
    spoiler.setAttribute('data-revealed', String(!isRevealed));
  });

  document.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ')
      && e.target.closest?.('.docs-spoiler, .docs-img-cover')) {
      e.preventDefault();
      const spoiler = e.target.closest('.docs-spoiler, .docs-img-cover');
      const isRevealed = spoiler.getAttribute('data-revealed') === 'true';
      spoiler.setAttribute('data-revealed', String(!isRevealed));
    }
  });

  // 原生右键菜单退场：右键交互以后走自研菜单（暂未提供前，右键不响应）
  document.addEventListener('contextmenu', (e) => e.preventDefault());

  // —— 涂抹点灯 × 触屏滚动仲裁 ——
  // 星野的涂抹点灯（login-background.js）靠 pointermove 连续喂点亮；触屏上
  // 竖直拖动会被 .docs-layout 的 pan-y 滚动裁决抢走（pointercancel 掐断
  // pointer 流，只有落笔那一下亮，横斜方向没有可滚的轴所以丝滑）。
  // 仲裁：只对「起手在栏目卡/固定组件之外」的触摸，从第一个 touchmove 起
  // preventDefault 屏蔽默认滚动——赶在浏览器起滚之前，pointer 流不断，
  // 点灯全程跟手；栏目卡上的触摸不拦，列表滚动照旧，画画与滚列表各得其所
  let drawingPanBlock = null;
  const stopPanBlock = () => {
    if (drawingPanBlock) {
      document.removeEventListener('touchmove', drawingPanBlock);
      drawingPanBlock = null;
    }
  };
  // 书馆层加进仲裁：走廊触摸不拦（touch-action:none 自管行进 + 星野点灯
  // 照常），书脊墙滚层/编辑面板/浮条是原生滚动与 2D 交互，也不拦
  const PLOVE_SCROLL_ZONES = '.docs-pane, .docs-add-pane, .docs-sync-badge, .identity-badge, .theme-toggle, .docs-spine-rack, .docs-shelf-editor, .docs-shelf-toast';
  document.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'mouse') return;
    const target = e.target instanceof Element ? e.target : null;
    if (target && target.closest(PLOVE_SCROLL_ZONES)) return;
    stopPanBlock();
    drawingPanBlock = (ev) => { ev.preventDefault(); };
    document.addEventListener('touchmove', drawingPanBlock, { passive: false });
  }, true);
  document.addEventListener('pointerup', stopPanBlock, true);
  document.addEventListener('pointercancel', stopPanBlock, true);

  // 多击梯子截断（用户定档）：三击及以上不再升级成整行/整段选择。
  // 读视图的三击是浏览器默认动作，preventDefault 即可；
  // 剧透块内：任何连击都不起选区，点按=干净开关遮盖（手机端原生即如此，
  // 桌面端这里对齐）——preventDefault 掐掉选区起点，click 照常触发切换；
  // 双击及以上的取词/选行连事件一起拦下不让 CodeMirror 和浏览器看见
  document.addEventListener('mousedown', (e) => {
    // 剧透遮盖块一视同仁（文字剧透 + 图片剧透盖）：连击不在里头起选区，
    // 点按=干净开关。图片盖原本漏在白名单外，快速连击会被浏览器按
    // detail>=2 升级成选词/选行——"戳图片盖却框选了别的行"的真身
    if (e.target.closest('.docs-spoiler, .plv-img-cover, .docs-img-cover')) {
      e.preventDefault();
      if (e.detail >= 2) e.stopPropagation();
      return;
    }
    // 编辑器里整行选择是 CodeMirror 自己按 detail>=3 实现的，
    // 必须连事件一起拦下不让它看见。单击定位、双击选词不受影响
    if (e.detail >= 3 && e.target.closest('.docs-article-view, .cm-editor')) {
      e.preventDefault();
      e.stopPropagation();
    }
  }, true);

  // 栏卡之外的星空留白按住拖拽：不许把选区锚进栏目内容。布局层挂不了
  // user-select:none（none 祖先下的选区进不了 getSelection，见 CSS 布局层
  // 注释），Chrome 却放任从留白起手的拖拽把选区一路带进 pane——掐掉
  // mousedown 默认行为，选区没有起点。卡、添加框、按钮/输入框、身份角标
  // 一概放行，只拦真正的空白处
  document.addEventListener('mousedown', (e) => {
    const target = e.target instanceof Element ? e.target : null;
    if (!target || !target.closest('.docs-layout')) return;
    if (target.closest('.docs-pane, .docs-add-pane, button, input, .identity-badge')) return;
    e.preventDefault();
  }, true);

  // ================= 栏目化中枢台：渲染 / 手风琴 / 全局编辑模式 =================
  // 一个栏目 = 一张玻璃卡（标题 + 副标题 + 可折叠正文）。编辑模式是全局开关：
  // 所有栏目同时进编辑器、标题副标题就地成输入框、卡列尾部亮出"添加下一栏目"
  // 书馆协作：本函数由书馆层（shelf.js）点书时经 DocsColumnBridge 惰性唤起，
  // 带 shelfId 就按架取书，带 sectionId 翻开后定位展开那一栏
  const initPloveContent = async (payload = {}) => {
    const layout = document.getElementById('docs-layout');
    const column = document.getElementById('docs-column');
    if (!layout || !column) return;

    // 与 mihomo 一样，从舞台原点直接定位，中心和宽度由同一帧推进。
    const omega = Math.sqrt(80);
    const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
    const center = { value: 0, velocity: 0, target: 0 };
    const width = { value: 0, velocity: 0, target: 0 };
    const axes = [center, width];
    const pageTitle = document.getElementById('docs-page-title');
    let frame = null;
    let lastTime = 0;
    let needsMeasure = true;

    const measureColumn = () => {
      const style = getComputedStyle(layout);
      const viewportWidth = layout.clientWidth;
      const inset = parseFloat(style.paddingLeft) || 0;
      const fraction = parseFloat(style.getPropertyValue('--docs-column-fraction')) || 0.5;
      center.target = viewportWidth / 2;
      width.target = Math.max(0, viewportWidth - 2 * inset) * fraction;
      needsMeasure = false;
    };

    const renderColumn = () => {
      // 快速缩窗时允许超出视口，保持卡列宽度和位置的速度连续。
      const left = center.value - width.value / 2;
      column.style.width = `${width.value}px`;
      column.style.transform = `translate3d(${left}px, 0, 0)`;
    };

    const advance = (axis, elapsed) => {
      const distance = axis.value - axis.target;
      const slope = axis.velocity + omega * distance;
      const decay = Math.exp(-omega * elapsed);
      axis.value = axis.target + (distance + slope * elapsed) * decay;
      axis.velocity = (slope - omega * (distance + slope * elapsed)) * decay;
      if (Math.abs(axis.value - axis.target) < 0.05 && Math.abs(axis.velocity) < 0.5) {
        axis.value = axis.target;
        axis.velocity = 0;
      }
    };

    const tickColumn = (now) => {
      if (needsMeasure) measureColumn();
      const elapsed = Math.max(0, (now - lastTime) / 1000);
      lastTime = now;
      for (const axis of axes) advance(axis, elapsed);
      renderColumn();
      const atRest = axes.every((axis) => axis.value === axis.target && axis.velocity === 0);
      frame = atRest ? null : requestAnimationFrame(tickColumn);
    };

    const snapColumn = () => {
      if (frame !== null) cancelAnimationFrame(frame);
      frame = null;
      measureColumn();
      for (const axis of axes) {
        axis.value = axis.target;
        axis.velocity = 0;
      }
      renderColumn();
    };

    const updateColumn = () => {
      needsMeasure = true;
      if (reduceMotion.matches) {
        snapColumn();
      } else if (frame === null) {
        lastTime = performance.now();
        frame = requestAnimationFrame(tickColumn);
      }
    };
    snapColumn();
    window.addEventListener('resize', updateColumn, { passive: true });
    reduceMotion.addEventListener('change', updateColumn);
    new ResizeObserver(updateColumn).observe(document.documentElement);

    // —— 栏目状态：数据 + DOM 引用 + 编辑器实例 + 保存调度 ——
    // （editorModule 在外层声明：读视图 hydrate 共用它的元数据缓存）
    // 声明在 loadSections 之前：清场段要引用，别撞 TDZ
    const sectionStates = [];
    let pendingSaves = 0;
    let syncDot = null;
    let syncText = null;
    let syncLive = null;
    let tailRow = null;

    // —— 按架取书 + 装配（可重入）：书馆换架翻书时经 DocsColumnReload
    // 重跑本段——编辑器销毁、DOM 清空、状态清零后按新架重新拉取装配 ——
    const loadSections = async (loadPayload = {}) => {
    // 重载路径清场：编辑器实例、保存定时器、DOM、待存计数全清零
    for (const section of sectionStates) {
      if (section.editorView) {
        try { section.editorView.destroy(); } catch { /* 已销毁 */ }
      }
      if (section.saveTimer) clearTimeout(section.saveTimer);
    }
    sectionStates.length = 0;
    pendingSaves = 0;
    column.textContent = '';

    let canEdit = false;
    let rawSections = [];
    const currentShelfId = typeof loadPayload.shelfId === 'string' ? loadPayload.shelfId : null;
    const shelfQuery = currentShelfId
      ? `?shelf=${encodeURIComponent(currentShelfId)}`
      : '';
    try {
      const res = await fetch(`/api/docs/content${shelfQuery}`, {
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (res.ok) {
        const data = await res.json();
        rawSections = Array.isArray(data.sections) ? data.sections : [];
        canEdit = Boolean(data.can_edit);
      }
    } catch (e) {
      console.warn('获取中枢台栏目失败', e);
    }

    // 网络失败按缺省前言兜底展示（只读）；正常路径下库里有种子栏目
    if (!rawSections.length && !canEdit) {
      rawSections = [{
        id: 'intro',
        title: '『绘妄』酒馆',
        subtitle: '前言',
        content: '# 欢迎来到『绘妄』酒馆\n\n中枢台已建立。支持 **粗体**、*斜体*、~~删除线~~，以及 ||剧透黑块（点击可揭秘）||。\n\n管理终端支持随敲即存。',
      }];
    }

    // —— 栏目状态：数据 + DOM 引用 + 编辑器实例 + 保存调度 ——
    // （editorModule 在外层声明：读视图 hydrate 共用它的元数据缓存）
    // 声明已上移至 loadSections 之前（清场段引用，避 TDZ）

    const heightKeyFor = (section) => `docs-height:${section.id || section.localId}`;

    const readSectionHeight = (section) => {
      if (!section.id && !section.localId) return null;
      try {
        const height = Number(localStorage.getItem(heightKeyFor(section)));
        return Number.isFinite(height) && height >= 60 ? height : null;
      } catch {
        return null;
      }
    };

    const saveSectionHeight = (section, height) => {
      if (!section.id) ensureLocalId(section);
      try {
        localStorage.setItem(heightKeyFor(section), String(height));
      } catch {
        // 高度偏好不可用时仍保留本次会话里的调整。
      }
    };

    const setBadge = (text, syncing, blocked = false) => {
      if (!syncDot) return;
      syncDot.classList.toggle('is-syncing', syncing);
      if (syncText) syncText.textContent = text;
      if (syncLive) syncLive.textContent = text;
      if (tailRow) {
        tailRow.classList.toggle('is-blocked', blocked);
        tailRow.setAttribute('aria-label', blocked ? '保存失败，点击重试' : text);
        tailRow.title = blocked ? '保存失败，点击重试' : text;
      }
    };

    const snapshotOf = (section) => ({
      title: section.title,
      subtitle: section.subtitle,
      content: section.content,
    });

    const sameSnapshot = (a, b) =>
      a.title === b.title && a.subtitle === b.subtitle && a.content === b.content;

    const isDirty = (section) =>
      !section.lastSaved || !sameSnapshot(section.lastSaved, snapshotOf(section));

    const ensureLocalId = (section) => {
      if (!section.localId) {
        section.localId = `local-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      }
      return section.localId;
    };

    const draftKeyFor = (section) => {
      if (section.id) return `docs-draft:${section.id}`;
      if (section.localId) return `docs-draft:${section.localId}`;
      return null;
    };

    const writeDraft = (section) => {
      if (!canEdit) return;
      const key = draftKeyFor(section) || `docs-draft:${ensureLocalId(section)}`;
      try {
        localStorage.setItem(
          key,
          JSON.stringify({ ...snapshotOf(section), savedAt: Date.now() }),
        );
      } catch {
        // localStorage 满/隐私模式：本地草稿尽力而为，不阻塞保存
      }
    };

    const clearDraft = (section) => {
      try {
        if (section.id) localStorage.removeItem(`docs-draft:${section.id}`);
        if (section.localId) localStorage.removeItem(`docs-draft:${section.localId}`);
      } catch {
        // 同上
      }
    };

    const readDraft = (key) => {
      try {
        const value = JSON.parse(localStorage.getItem(key) || 'null');
        if (
          !value
          || typeof value.title !== 'string'
          || typeof value.subtitle !== 'string'
          || typeof value.content !== 'string'
        ) {
          return null;
        }
        return value;
      } catch {
        return null;
      }
    };

    const recomputeBadge = () => {
      if (!syncDot) return;
      const blocked = sectionStates.some((section) => section.saveBlocked);
      const dirty = sectionStates.some(isDirty);
      if (blocked) setBadge('保存失败，点击重试', false, true);
      else if (pendingSaves > 0) setBadge('同步中...', true);
      else if (dirty) setBadge('待保存', false);
      else setBadge('云端已同步', false);
    };

    // 云端静默自动保存（每栏目独立防抖；新栏目首存由服务端发真实 id）。
    // pendingSaves 记「排队中的请求」数；saveQueued 表示已计入 pendingSaves。
    const saveSection = async (section) => {
      if (!canEdit || section.saveBlocked || section.saveInFlight) return;
      clearTimeout(section.saveTimer);
      section.saveTimer = null;
      if (!section.saveQueued) {
        section.saveQueued = true;
        pendingSaves += 1;
      }
      section.saveInFlight = true;
      section.saveAttempts = (section.saveAttempts || 0) + 1;
      const snapshot = snapshotOf(section);
      writeDraft(section);
      const previousDraftKey = draftKeyFor(section);
      let transient = false;
      try {
        const res = await fetch('/api/docs/content', {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            id: section.id ?? undefined, // 无 id = 新建，服务端回发 id
            title: section.title,
            subtitle: section.subtitle,
            content: section.content,
            // 新栏目首存带上当前视觉位（拖过再写也落在拖到的位置）
            position: section.id ? undefined : Math.max(0, domIndexOf(section)),
            // 书馆架上添的书落当前架（仅新建时服务端读取）
            shelf_id: section.id ? undefined : (currentShelfId ?? undefined),
          }),
          signal: AbortSignal.timeout(10000),
        });
        if (res.ok) {
          const data = await res.json().catch(() => null);
          if (typeof data?.id === 'string' && data.id !== section.id) {
            const previousHeightKey = heightKeyFor(section);
            const height = readSectionHeight(section);
            section.id = data.id;
            if (height !== null) {
              saveSectionHeight(section, height);
              try { localStorage.removeItem(previousHeightKey); } catch { /* ignore */ }
            }
          }
          section.lastSaved = snapshot;
          section.saveBlocked = false;
          section.saveAttempts = 0;
          clearDraft(section);
          if (previousDraftKey) {
            try { localStorage.removeItem(previousDraftKey); } catch { /* ignore */ }
          }
        } else if (res.status >= 400 && res.status < 500
          && res.status !== 408 && res.status !== 429) {
          // 永久错误（403/413 等）：不自动重试，等用户点同步徽标
          section.saveBlocked = true;
        } else {
          transient = true;
        }
      } catch {
        transient = true;
      } finally {
        section.saveInFlight = false;
        section.saveQueued = false;
        pendingSaves = Math.max(0, pendingSaves - 1);
        recomputeBadge();
      }
      if (section.saveBlocked) return;
      if (transient) {
        const delay = Math.min(
          30000,
          600 * 2 ** Math.min(Math.max(section.saveAttempts - 1, 0), 6),
        );
        section.saveQueued = true;
        pendingSaves += 1;
        section.saveTimer = setTimeout(() => { void saveSection(section); }, delay);
        recomputeBadge();
        return;
      }
      if (section.saveAgain || isDirty(section)) {
        section.saveAgain = false;
        scheduleSave(section);
      }
    };

    const scheduleSave = (section, delay = 600) => {
      if (!canEdit || section.saveBlocked) return;
      const snapshot = snapshotOf(section);
      if (section.lastSaved && sameSnapshot(section.lastSaved, snapshot)) return; // 脏检查
      if (section.saveInFlight) {
        // 飞行中的请求不会带上这次编辑；落定后由 saveSection 再排一轮
        section.saveAgain = true;
        recomputeBadge();
        return;
      }
      if (!section.saveQueued) {
        section.saveQueued = true;
        pendingSaves += 1;
      }
      clearTimeout(section.saveTimer);
      section.saveTimer = setTimeout(() => { void saveSection(section); }, delay);
      recomputeBadge();
    };

    // 用户新输入：解除永久错误锁，重新尝试。手动重试按钮走同一入口。
    const markDirty = (section) => {
      section.saveBlocked = false;
      section.saveAttempts = 0;
      scheduleSave(section);
    };

    // 关页/刷新前把脏栏目落本地草稿；正常保存走 saveSection 的防抖写。
    window.addEventListener('beforeunload', () => {
      if (!canEdit) return;
      for (const section of sectionStates) {
        if (isDirty(section)) writeDraft(section);
      }
    });

    // 手风琴白名单：铅笔、删除钮、拖拽手柄、标题/副标题输入框不是折叠开关
    const isHeaderWidget = (target) =>
      target.closest('.docs-edit-btn, .docs-delete-btn, .docs-drag-handle, .docs-title-input, .docs-subtitle-input');

    // 折叠/展开：高度帽（max-height）不与 0fr 折叠轨道打架，可以一直挂在
    // 内联样式上——折叠动画从帽值高度直接平滑压到 0，不会先弹回完整尺寸。
    // 展开时视口一概不抢方向盘：点的是栏头，栏头必然在眼前——定住顶部
    // 向下展开就是最自然的阅读动线。曾经的"正文长出下缘就钉底"会把视口
    // 拽到页面最底（钉底期间"添加下一栏目"死贴视口底），展开的那栏反而
    // 看不见，故废。钉底只留给"在页面底部主动操作"的场景（新增栏目等）
    const togglePane = (section) => {
      const next = section.els.pane.dataset.expanded !== 'true';
      section.els.pane.dataset.expanded = String(next);
      section.els.header.setAttribute('aria-expanded', String(next));
    };
    // 输入框宽度 = 输入框自己的 scrollWidth（地面真值）：框内文本排版与任何
    // 镜像/span 都有系统性小差，只有框自己量自己不作弊。可见态把框临时压到
    // 0 宽读 scrollWidth（=框内纯文本宽），量完写回 +2 光标余量，全程同步
    // 无闪烁。隐藏态一概不碰宽度——退场时隐藏态 fit 曾用镜像估值覆盖可见态
    // 量好的宽，137↔135 每次进场翻一下，就是"每次进编辑模式副标题往左挪
    // 一点"的真身（t 版诊断：四次进出 measured/set 恒定、box 恒等于 set、
    // paneW/layoutW 恒 501/651——量宽和布局都没病，病在宽度的隐显双轨）
    const fitHeaderInput = (input) => {
      if (input.offsetParent === null) return; // 隐藏态没有布局，也没必要量
      if (!input.value) {
        input.style.width = ''; // 清空交还 CSS 的 6em 占位兜宽，中列居中不横移
        return;
      }
      input.style.width = '0px';
      const internal = input.scrollWidth;
      // +8：scrollWidth 整数取整 + Windows 显示缩放的设备像素取整都会吃安全
      // 边缘。余量加大后必须配文字居中（见 CSS .docs-subtitle-input）——
      // 框宽出文字的部分对称分摊，文字视觉位置与读视图 span 逐像素同位
      input.style.width = `${internal + 8}px`;
      docsDiag('fit-header-input', {
        cls: input.className,
        len: input.value.length,
        internal,
        box: Math.round(input.getBoundingClientRect().width * 10) / 10,
      });
    };
    const syncHeaderFields = (section) => {
      section.els.titleSpan.textContent = section.title || '未命名栏目';
      section.els.subtitleSpan.textContent = section.subtitle;
      if (section.els.titleInput.value !== section.title) section.els.titleInput.value = section.title;
      if (section.els.subtitleInput.value !== section.subtitle) section.els.subtitleInput.value = section.subtitle;
      fitHeaderInput(section.els.titleInput);
      fitHeaderInput(section.els.subtitleInput);
    };

    // 竖屏顶部的无底页标题：内容=第一个栏目的大标题（改名/拖拽换位即刷）。
    // 空标题跟展示态一样记「未命名栏目」；一个栏目都没有就留空——盒子还占着
    // 自己那 30px 星空带，卡片起点不因有无标题而跳
    const syncPageTitle = () => {
      if (!pageTitle) return;
      // 书馆态（走廊/书脊墙）的页顶标题归 shelf.js 管，这里只管阅读态
      if (!layout.classList.contains('is-reading')) return;
      const firstPane = column.querySelector('.docs-pane');
      const first = firstPane
        ? sectionStates.find((s) => s.els && s.els.pane === firstPane)
        : null;
      const text = first ? (first.title.trim() || '未命名栏目') : '';
      if (pageTitle.textContent !== text) pageTitle.textContent = text;
    };

    // —— 删除撤回：删除瞬间快照整栏，浮条挂 8 秒，点「撤回」原位重建 ——
    // 服务端是真删：撤回走"无 id 新建 + position"拿回新 id，位置不变
    let undoToastEl = null;
    let undoTimer = null;
    let undoAction = null;
    const hideUndoToast = () => {
      undoToastEl?.classList.remove('is-visible');
      undoAction = null;
    };
    const showUndoToast = (label, action) => {
      if (!undoToastEl) {
        undoToastEl = document.createElement('div');
        undoToastEl.className = 'docs-undo-toast';
        undoToastEl.setAttribute('role', 'status');
        const text = document.createElement('span');
        text.className = 'docs-undo-text';
        const btn = document.createElement('button');
        btn.className = 'docs-undo-btn';
        btn.type = 'button';
        btn.textContent = '撤回';
        btn.addEventListener('click', () => {
          const act = undoAction;
          clearTimeout(undoTimer);
          hideUndoToast();
          act?.();
        });
        undoToastEl.append(text, btn);
        document.body.append(undoToastEl);
        undoToastEl._text = text;
      }
      undoToastEl._text.textContent = `已删除「${label}」`;
      undoAction = action;
      undoToastEl.classList.add('is-visible');
      clearTimeout(undoTimer);
      undoTimer = setTimeout(hideUndoToast, 8000);
    };

    // 撤回：按快照在原位重建面板。落库优先走解档（原行原 id 找回），
    // 解档不成（从未落库/档没了）兜底为无 id 新建拿新 id
    const restoreSection = (snapshot, index) => {
      const section = {
        id: snapshot.id ?? null,
        localId: snapshot.localId ?? null,
        title: snapshot.title, subtitle: snapshot.subtitle, content: snapshot.content,
        lastSaved: null, saveTimer: null, editorView: null, els: null,
        isEditing: false, editPending: false,
      };
      sectionStates.splice(index, 0, section);
      const nextPane = sectionStates[index + 1]?.els?.pane ?? tailRow;
      column.insertBefore(makePane(section), nextPane);
      renderSectionReadOnly(section);
      syncEditButtons();
      syncPageTitle();
      const createFallback = () => {
        fetch('/api/docs/content', {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            title: snapshot.title,
            subtitle: snapshot.subtitle,
            content: snapshot.content,
            position: index,
          }),
          signal: AbortSignal.timeout(10000),
        }).then((res) => (res.ok ? res.json() : null))
          .then((data) => {
            if (data?.id) {
              section.id = data.id;
              section.lastSaved = snapshotOf(section);
              clearDraft(section);
            } else {
              section.id = null;
              scheduleSave(section, 600);
            }
          })
          .catch(() => {
            section.id = null;
            scheduleSave(section, 600);
          });
      };
      if (!snapshot.id) {
        createFallback();
        return;
      }
      fetch('/api/docs/section/restore', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: snapshot.id, position: index }),
        signal: AbortSignal.timeout(10000),
      }).then((res) => (res.ok ? res.json() : null))
        .then((data) => {
          if (data?.ok) {
            section.id = typeof data.id === 'string' ? data.id : snapshot.id;
            // 解档只恢复旧行；快照里的最新内容必须再落一次库。
            section.lastSaved = null;
            scheduleSave(section, 0);
          } else {
            createFallback();
          }
        })
        .catch(createFallback);
    };

    // 删除栏目：本地先折叠退场（高度与上下缝一起收拢，避免松散跳位），
    // 落库删交给服务端（无 id 的未落库栏只走本地）；随后重算编辑态与页标题
    const deleteSection = (section) => {
      const index = sectionStates.indexOf(section);
      if (index < 0) return;
      const snapshot = {
        id: section.id,
        localId: section.localId || null,
        title: section.title,
        subtitle: section.subtitle,
        content: section.content,
      };
      if (section.saveTimer) {
        clearTimeout(section.saveTimer);
        section.saveTimer = null;
      }
      if (section.saveQueued && !section.saveInFlight) {
        section.saveQueued = false;
        pendingSaves = Math.max(0, pendingSaves - 1);
      }
      if (section.editorView) {
        section.editorView.destroy();
        section.editorView = null;
      }
      const pane = section.els.pane;
      pane.classList.add('is-removing');
      pane.style.minHeight = '0';
      pane.style.maxHeight = `${pane.offsetHeight}px`;
      // 当帧锁住当前高度，下一帧放行过渡收拢到 0（负 margin 抵掉上下缝）
      requestAnimationFrame(() => {
        pane.style.transition =
          'max-height 0.3s ease, opacity 0.2s ease, margin-top 0.3s ease, margin-bottom 0.3s ease';
        pane.style.opacity = '0';
        pane.style.maxHeight = '0px';
        pane.style.marginTop = '-12px';
        pane.style.marginBottom = '-12px';
      });
      setTimeout(() => pane.remove(), 330);
      sectionStates.splice(index, 1);
      if (section.id) {
        fetch('/api/docs/section', {
          method: 'DELETE',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ id: section.id }),
          signal: AbortSignal.timeout(10000),
        }).then((res) => {
          if (res.ok) clearDraft(section);
        }).catch(() => {});
      } else {
        clearDraft(section);
      }
      recomputeBadge();
      syncEditButtons();
      syncPageTitle();
      showUndoToast(snapshot.title.trim() || '未命名栏目', () => restoreSection(snapshot, index));
    };

    const makePane = (section) => {
      const pane = document.createElement('section');
      pane.className = 'docs-pane';
      pane.dataset.expanded = 'false';

      const header = document.createElement('header');
      header.className = 'docs-header';
      header.setAttribute('role', 'button');
      header.tabIndex = 0;
      header.setAttribute('aria-expanded', 'false');

      const left = document.createElement('div');
      left.className = 'docs-header-left';
      const dragHandle = document.createElement('div');
      dragHandle.className = 'docs-drag-handle';
      dragHandle.title = '拖动调整栏目顺序';
      dragHandle.innerHTML = `
        <svg viewBox="0 0 9 14" width="9" height="14" fill="currentColor" aria-hidden="true">
          <circle cx="1.5" cy="2" r="1.3"></circle>
          <circle cx="7.5" cy="2" r="1.3"></circle>
          <circle cx="1.5" cy="7" r="1.3"></circle>
          <circle cx="7.5" cy="7" r="1.3"></circle>
          <circle cx="1.5" cy="12" r="1.3"></circle>
          <circle cx="7.5" cy="12" r="1.3"></circle>
        </svg>
      `;
      const titleSpan = document.createElement('span');
      titleSpan.className = 'docs-title';
      titleSpan.textContent = section.title || '未命名栏目';
      const titleInput = document.createElement('input');
      titleInput.className = 'docs-title-input';
      titleInput.type = 'text';
      titleInput.maxLength = 100;
      titleInput.placeholder = '栏目标题';
      titleInput.value = section.title;
      left.append(dragHandle, titleSpan, titleInput);

      const center = document.createElement('div');
      center.className = 'docs-header-center';
      const subtitleSpan = document.createElement('span');
      subtitleSpan.className = 'docs-subtitle';
      subtitleSpan.textContent = section.subtitle;
      const subtitleInput = document.createElement('input');
      subtitleInput.className = 'docs-subtitle-input';
      subtitleInput.type = 'text';
      subtitleInput.maxLength = 100;
      subtitleInput.placeholder = '副标题';
      subtitleInput.value = section.subtitle;
      center.append(subtitleSpan, subtitleInput);

      const right = document.createElement('div');
      right.className = 'docs-header-right';

      let editBtn = null;
      let deleteBtn = null;
      if (canEdit) {
        // 删除钮藏在铅笔底下（DOM 在前、绘制在下）：铅笔被向左拽出才露脸，
        // absolute 定位不挤中线。纯展示引子，落删只认铅笔的拽放手势
        deleteBtn = document.createElement('button');
        deleteBtn.className = 'docs-delete-btn';
        deleteBtn.type = 'button';
        deleteBtn.setAttribute('aria-label', '删除栏目');
        deleteBtn.title = '删除栏目';
        deleteBtn.tabIndex = -1;
        deleteBtn.innerHTML = `
          <svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M2.5 4h11"></path>
            <path d="M6.5 4V2.8a.8.8 0 0 1 .8-.8h1.4a.8.8 0 0 1 .8.8V4"></path>
            <path d="M4 4l.7 9.1a1 1 0 0 0 1 .9h4.6a1 1 0 0 0 1-.9L12 4"></path>
            <path d="M6.6 7v4M9.4 7v4"></path>
          </svg>
        `;
        editBtn = document.createElement('button');
        editBtn.className = 'docs-edit-btn';
        editBtn.type = 'button';
        editBtn.setAttribute('aria-label', '编辑文档');
        editBtn.title = '编辑文档';
        editBtn.innerHTML = `
          <svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
            <path d="M11.5 2.5a1.414 1.414 0 0 1 2 2L4.5 13.5 1.5 14.5l1-3 9-9z"></path>
          </svg>
        `;
        right.append(deleteBtn, editBtn);

        editBtn.addEventListener('click', (e) => {
          e.stopPropagation();
          // Shift+铅笔：以被点的这栏为准——点的没在编就全部进编，点的在编
          // 就全部收编。松焦点：按钮持有焦点时单按 Shift 也会凭空描边
          if (e.shiftKey) {
            e.preventDefault();
            editBtn.blur();
            const open = !section.isEditing;
            for (const s of sectionStates) setSectionEditing(s, open);
            return;
          }
          setSectionEditing(section, !section.isEditing);
          editBtn.blur(); // 同上：焦点留在铅笔上时，之后单按 Shift 会描边
        });

        // 按住铅笔向左拽：铅笔带着阻力让位，露出底下的删除钮——阻力曲线
        // 与卡页性别栏同款（位移 1.6 次幂吃掉大半 + 140ms 时间坡）。
        // 两段式：拽过一半松手吸附保持全露（红），点删除钮才落删；
        // 没拽够弹回原位；点别处/再按铅笔收回。纯横向手势，竖向意图
        // （滚动）直接让路；拽过的手不当作点击
        let latched = false;
        const unlatchDelete = () => {
          if (!latched) return;
          latched = false;
          editBtn.classList.remove('is-dragging');
          editBtn.style.transform = '';
          deleteBtn.classList.remove('is-latched', 'is-armed');
          deleteBtn.style.opacity = '';
          document.removeEventListener('pointerdown', docUnlatch, true);
        };
        const docUnlatch = (e) => {
          if (e.target instanceof Node && (editBtn.contains(e.target) || deleteBtn.contains(e.target))) return;
          unlatchDelete();
        };
        deleteBtn.addEventListener('click', (e) => {
          e.stopPropagation(); // 别冒泡成栏头折叠；这里就是落删按钮
          unlatchDelete();
          deleteSection(section);
        });

        editBtn.addEventListener('pointerdown', (e) => {
          if (!e.isPrimary || (e.pointerType === 'mouse' && e.button !== 0)) return;
          if (latched) unlatchDelete(); // 已拽出时再按铅笔：先收回再走日常流程
          const startX = e.clientX;
          const startY = e.clientY;
          const pointerId = e.pointerId;
          const startedAt = performance.now();
          let active = false;
          let lastResisted = 0;
          const TRAVEL = 34; // 铅笔让位行程：删除钮完全露脸的距离

          const onMove = (ev) => {
            if (ev.pointerId !== pointerId) return;
            const dx = ev.clientX - startX;
            const dy = ev.clientY - startY;
            if (!active) {
              if (Math.abs(dx) < 6 && Math.abs(dy) < 6) return;
              if (Math.abs(dy) > Math.abs(dx) || dx > 0) {
                // 竖向意图或向右：不是这手势的事，散场，click 照常
                window.removeEventListener('pointermove', onMove, true);
                window.removeEventListener('pointerup', onUp, true);
                window.removeEventListener('pointercancel', onUp, true);
                return;
              }
              active = true;
              editBtn.setPointerCapture(pointerId);
              editBtn.classList.add('is-dragging'); // 摘掉过渡，跟手
              deleteBtn.classList.add('is-revealing');
            }
            const left = Math.max(0, -dx);
            const duration = Math.min(1, (performance.now() - startedAt) / 140);
            lastResisted = TRAVEL
              * Math.pow(Math.min(1, left / 110), 1.6)
              * (0.15 + 0.85 * Math.pow(duration, 1.25));
            editBtn.style.transform = `translateX(${-lastResisted}px)`;
            deleteBtn.style.opacity = String(Math.min(1, lastResisted / TRAVEL));
            deleteBtn.classList.toggle('is-armed', lastResisted >= TRAVEL - 4);
          };
          const onUp = (ev) => {
            if (ev.pointerId !== pointerId) return;
            window.removeEventListener('pointermove', onMove, true);
            window.removeEventListener('pointerup', onUp, true);
            window.removeEventListener('pointercancel', onUp, true);
            editBtn.classList.remove('is-dragging'); // 样式表过渡接管
            deleteBtn.classList.remove('is-revealing');
            if (active && lastResisted >= TRAVEL * 0.55) {
              // 吸附保持：铅笔停在全让位位，删除钮常亮可点——落删交给它的 click
              latched = true;
              editBtn.style.transform = `translateX(${-TRAVEL}px)`;
              deleteBtn.style.opacity = '1';
              deleteBtn.classList.add('is-latched');
              document.addEventListener('pointerdown', docUnlatch, true);
            } else {
              // 没拽够：弹回原位，删除钮淡出
              editBtn.style.transform = '';
              deleteBtn.style.opacity = '';
              deleteBtn.classList.remove('is-armed');
            }
            if (active) {
              // 拽过的手不当作点击：吞掉随后的 click（铅笔 click=切换编辑态）
              window.addEventListener('click', (c) => {
                c.stopPropagation();
                c.preventDefault();
              }, { capture: true, once: true });
            }
          };
          window.addEventListener('pointermove', onMove, true);
          window.addEventListener('pointerup', onUp, true);
          window.addEventListener('pointercancel', onUp, true);
        });
      }

      const indicator = document.createElement('div');
      indicator.className = 'docs-collapse-indicator';
      indicator.setAttribute('aria-hidden', 'true');
      indicator.innerHTML = `
        <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <polyline points="4 6 8 10 12 6"></polyline>
        </svg>
      `;
      right.appendChild(indicator);

      header.append(left, center, right);

      const body = document.createElement('div');
      body.className = 'docs-body';
      const bodyInner = document.createElement('div');
      bodyInner.className = 'docs-body-inner';
      const savedHeight = readSectionHeight(section);
      if (savedHeight !== null) {
        bodyInner.classList.add('has-height-cap');
        bodyInner.style.setProperty('--docs-body-height', `${savedHeight}px`);
      }
      const article = document.createElement('article');
      article.className = 'docs-article-view';
      const editorMount = document.createElement('div');
      editorMount.className = 'docs-editor-mount';
      bodyInner.append(article, editorMount);
      const resizeGrip = document.createElement('div');
      resizeGrip.className = 'docs-resize-grip';
      resizeGrip.title = '拖动调整正文区高度（双击复位）';
      const bodyClip = document.createElement('div');
      bodyClip.className = 'docs-body-clip';
      bodyClip.append(bodyInner);
      body.append(bodyClip, resizeGrip);

      pane.append(header, body);
      attachResize(section, resizeGrip);

      header.addEventListener('click', (e) => {
        if (isHeaderWidget(e.target)) return;
        // Shift+点栏头：以被点的这栏为准——点的是收着的就全部展开，
        // 点的是开着的就是全部收起（不看全局状态）。松焦点：Chromium 在
        // 按钮持有焦点时单按 Shift 也会点亮 :focus-visible 描边
        if (e.shiftKey) {
          e.preventDefault();
          header.blur();
          const open = section.els.pane.dataset.expanded !== 'true';
          for (const s of sectionStates) {
            if ((s.els.pane.dataset.expanded === 'true') !== open) togglePane(s);
          }
          return;
        }
        togglePane(section);
        header.blur(); // 焦点留在栏头上时，之后单按 Shift 会凭空描边
      });
      header.addEventListener('keydown', (e) => {
        if ((e.key === 'Enter' || e.key === ' ') && !isHeaderWidget(e.target)) {
          e.preventDefault();
          togglePane(section);
        }
      });

      // 标题/副标题就地编辑：改动即入保存队列；失焦把值收回展示态。
      // 改的是标题且本栏又是第一栏的话，页顶无底标题跟着走
      for (const [input, key] of [[titleInput, 'title'], [subtitleInput, 'subtitle']]) {
        input.addEventListener('input', () => {
          section[key] = input.value;
          fitHeaderInput(input); // 边敲边量：框体贴着文本长（含 IME 组合中的拼音）
          markDirty(section);
          if (key === 'title') syncPageTitle();
        });
        input.addEventListener('blur', () => syncHeaderFields(section));
        input.addEventListener('keydown', (e) => {
          if (e.key === 'Enter') {
            e.preventDefault();
            input.blur();
          }
        });
      }

      section.els = { pane, header, article, editorMount, bodyInner, titleSpan, titleInput, subtitleSpan, subtitleInput, editBtn, deleteBtn, dragHandle };
      attachDrag(section);
      return pane;
    };

    const renderSectionReadOnly = (section) => {
      // 显示逻辑全部先行：article 摘隐、编辑器卸场。图片水合（hydrate）殿后——
      // 它出任何岔子都不许拦在"内容可见"之前（历史 bug：渲染中断 → 空壳）
      section.els.article.innerHTML = renderDiscordMarkdown(section.content);
      section.els.article.classList.remove('is-hidden');
      section.els.editorMount.classList.remove('is-active');
      section.els.editorMount.innerHTML = '';
      docsDiag('render-read-only', { chars: (section.content || '').length });
      try {
        hydratePloveImages(section.els.article);
      } catch (err) {
        docsDiag('hydrate-crash', { error: String(err && err.message || err) });
      }
    };

    const mountSectionEditor = (section) => {
      section.els.article.classList.add('is-hidden');
      section.els.editorMount.classList.add('is-active');
      section.els.editorMount.innerHTML = '';
      // 读视图攒下的图片元数据反灌编辑器缓存：块图占位即时等尺寸，
      // 免掉 unknown 占位 → 真实尺寸的那一下跳变
      if (editorModule?.cacheImgMeta) {
        for (const [name, meta] of PLOVE_IMG_META_CACHE) {
          editorModule.cacheImgMeta(name, meta.width, meta.height);
        }
      }
      docsDiag('mount-editor', { chars: (section.content || '').length });
      section.editorView = editorModule.createPloveEditor({
        parent: section.els.editorMount,
        initialContent: section.content,
        onChange: (val) => {
          section.content = val;
          markDirty(section);
        },
      });
    };

    const isAnyEditing = () => sectionStates.some((s) => s.isEditing);

    // 添加框退场定时器：is-vanishing 挂 320ms 后摘除（样式见 docs.css）
    let addVanishTimer = null;
    const syncEditButtons = () => {
      for (const section of sectionStates) {
        if (!section.els.editBtn) continue;
        section.els.editBtn.classList.toggle('is-active', section.isEditing);
        const label = section.isEditing ? '完成编辑' : '编辑文档';
        section.els.editBtn.title = label;
        section.els.editBtn.setAttribute('aria-label', label);
      }
      // 布局级"编辑中"标记：任一栏目在编即亮——管虚线添加框与拖拽手柄的显隐。
      // 栏目清零时 is-empty 常亮添加框：没有栏目就没有铅笔可进编辑模式，
      // 新建入口必须自己常驻（canEdit 才有 addPane，访客本就没有）
      const editing = isAnyEditing();
      const wasShown = layout.classList.contains('is-editing') || layout.classList.contains('is-empty');
      // 添加框退场：先在展开几何上原地淡出（is-vanishing 挡住几何瞬切），
      // 淡完再静默收占位；进编时清掉残留动画
      clearTimeout(addVanishTimer);
      addPane.classList.remove('is-vanishing');
      if (canEdit && wasShown && !editing && sectionStates.length > 0) {
        addPane.classList.add('is-vanishing');
        addVanishTimer = setTimeout(() => addPane.classList.remove('is-vanishing'), 320);
      }
      layout.classList.toggle('is-empty', canEdit && sectionStates.length === 0);
      layout.classList.toggle('is-editing', editing);
    };

    // 按栏目开关编辑：铅笔只动本栏，不自动展开；多栏可各自在编。
    // 进出编辑模式时读视图/编辑器互切、高度剧变——浏览器的滚动锚定
    // （overflow-anchor）会"好心"补偿，把视口甩出老远。统一锚定栏头：
    // 记住栏头的屏幕位置，切换完把它的视觉位置原样钉回去——点哪栏、
    // 看哪栏，与展开行为同一原则；高度差全被锚定吃掉，无需判别位置
    const setSectionEditing = async (section, on) => {
      if (section.editPending || section.isEditing === on) return;
      section.editPending = true;
      docsDiag('edit-toggle', { on, wasEditing: section.isEditing, chars: (section.content || '').length });
      try {
        if (on && !editorModule) editorModule = await import('/assets/docs/docs-live-preview.js');
        cancelBottomPin();
        const paneTopBefore = section.els.pane.getBoundingClientRect().top;
        const bodyScrollBefore = section.els.bodyInner.scrollTop;
        if (on) {
          section.isEditing = true;
          section.els.pane.classList.add('is-editing');
          fitHeaderInput(section.els.titleInput); // 每次进场重量：框体贴当前文本
          fitHeaderInput(section.els.subtitleInput);
          mountSectionEditor(section);
        } else {
          section.isEditing = false;
          if (section.editorView) {
            section.content = section.editorView.state.doc.toString();
            section.editorView.destroy();
            section.editorView = null;
          }
          section.els.pane.classList.remove('is-editing');
          syncHeaderFields(section);
          try {
            renderSectionReadOnly(section);
          } catch (renderErr) {
            docsDiag('render-after-edit-crash', { error: String(renderErr && renderErr.message || renderErr) });
          }
        }
        // 几何诊断：切换完成时 pane/滚动容器的宽度——"进编辑往左挪一点"若
        // 是布局宽度变了（滚动条出现/消失，被 pane 的 0.75s 宽度过渡放大成
        // 抖动），这里 on:true / on:false 两组数一对比就现形
        docsDiag('toggle-geometry', {
          on,
          paneW: Math.round(section.els.pane.getBoundingClientRect().width * 10) / 10,
          layoutW: layout.clientWidth,
        });
        section.els.bodyInner.scrollTop = bodyScrollBefore;
        pinPaneTop(section, paneTopBefore, 700); // 异步高度变化（图片加载等）追着钉到过渡走完
      } catch (err) {
        docsDiag('edit-toggle-crash', { on, error: String(err && err.message || err) });
        console.error('编辑模式切换失败:', err);
        section.isEditing = false;
        section.els.pane.classList.remove('is-editing');
        try {
          renderSectionReadOnly(section);
        } catch (renderErr) {
          docsDiag('render-after-crash', { error: String(renderErr && renderErr.message || renderErr) });
        }
      } finally {
        section.editPending = false;
        syncEditButtons();
      }
    };

    // —— 拖拽排序：手柄按住拖动，越过邻栏中线即换位（邻栏 FLIP 补间），松手落库 ——
    const domPanes = () => [...column.querySelectorAll('.docs-pane')];
    const domIndexOf = (section) => domPanes().indexOf(section.els.pane);

    const persistOrder = () => {
      if (!canEdit) return;
      const ids = domPanes()
        .map((pane) => sectionStates.find((s) => s.els.pane === pane))
        .filter((s) => s && s.id)
        .map((s) => s.id);
      fetch('/api/docs/reorder', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids }),
        signal: AbortSignal.timeout(10000),
      }).catch(() => {});
    };

    const attachDrag = (section) => {
      // 起手区=整条标题栏（输入框/铅笔/手柄除外）：把手热区太小、贴屏幕左缘
      // 起手还容易被系统边缘返回手势吃掉——手机上尤甚
      const header = section.els.header;
      header.addEventListener('pointerdown', (e) => {
        if (e.button !== 0 || !layout.classList.contains('is-editing')) return;
        // 输入框/铅笔/删除钮上的按压归它们自己（把手不排除——它就是起手区
        // 的一部分，排除了它六点把手反而拖不动）。删除钮不排除的话，编辑态
        // 拖拽会把指针捕获抢到栏头上，click 被重定向、点删除变成点栏头
        if (e.target.closest('.docs-edit-btn, .docs-delete-btn, .docs-title-input, .docs-subtitle-input')) return;
        e.preventDefault(); // 按住标题栏别变成框选/原生拖拽
        const pane = section.els.pane;
        const pointerId = e.pointerId;
        const startY = e.clientY;
        let suppressClick = false;

        // 布局快照：tops 是槽位几何——按索引固定、不随元素走（相邻换位只让
        // 两个槽位互换占用者，其余槽位坐标纹丝不动）；els/hs 是各槽位上的
        // 元素与其高度，换位时才交换。事件路径上零布局读取；且必须走 offset
        // 链——getBoundingClientRect 会被进行中的 transform 污染（"吸附"病根）
        const GAP = 12; // 卡列缝，与 .docs-column 的 gap 同数（指针领地判据的半缝容差用）
        let els = domPanes();
        let tops = els.map((p) => p.offsetTop);
        let curIndex = els.indexOf(pane);
        // 指针锚定：面板顶始终跟到「指针内容坐标 - 按点」——跟手且与槽位无关，
        // 换位判据=指针落在哪个槽位的领地，高栏再高也挡不住跨越（中线判据的病根）
        const contentY = (clientY) => clientY - layout.getBoundingClientRect().top + layout.scrollTop;
        const grabOffset = contentY(e.clientY) - tops[curIndex];
        let pendingY = e.clientY;
        let raf = null;
        let moved = false;
        pane.classList.add('is-dragging');
        header.setPointerCapture(pointerId);

        // FLIP：邻栏从旧位补间滑到新位。同步强制回流让旧位先"落定"，
        // 再释放交还样式表过渡——跨帧 rAF 释放会在连跨多格时被下一次
        // 清写抢先抹掉旧位态，回位动画没起步就到终点（瞬间跳跃的病根）
        const flip = (el, delta) => {
          if (!delta) return;
          el.style.transition = 'none';
          el.style.transform = `translateY(${delta}px)`;
          void el.offsetWidth; // 强制回流：提交旧位
          el.style.transition = '';
          el.style.transform = '';
        };

        // 换位会把面板子树摘下再插回——指针捕获随之被隐式释放，
        // 所以每次换位后必须重新捕获，否则下一帧事件就断了（拖拽冻死）
        const moveSlot = (dir) => {
          const otherIndex = curIndex + dir;
          const neighbor = els[otherIndex];
          // 换位前后各读一次真实布局（offsetTop 是布局值，不受 transform 污染）：
          // 栏高不一致时，冻结快照与现实差出一个「高度差」且随换位累积——拖高卡
          // 下移越过矮卡后，卡体骑到手指上方、鼠标"握着"变成卡尾（实测病根）。
          // 邻栏回摆量 = 其旧位顶 - 新位顶，同样取真实值
          const neighborOldTop = neighbor.offsetTop;
          if (dir > 0) neighbor.after(pane);
          else neighbor.before(pane);
          [els[curIndex], els[otherIndex]] = [els[otherIndex], els[curIndex]];
          tops = els.map((p) => p.offsetTop);
          flip(neighbor, neighborOldTop - tops[curIndex]);
          curIndex = otherIndex;
          // 当帧就把拖拽面板写到位：不等下一帧 step，换位瞬间零闪跳
          const pointerY = contentY(pendingY);
          pane.style.transform = `translateY(${pointerY - grabOffset - tops[curIndex]}px)`;
          header.setPointerCapture(pointerId);
          moved = true;
        };

        const step = () => {
          raf = null;
          const pointerY = contentY(pendingY); // 指针在卡列内容坐标系里的位置
          const paneTop = pointerY - grabOffset;
          // 目标槽位：最后一个顶边（含半缝容差）在指针之上的槽位
          let target = 0;
          for (let k = 0; k < tops.length; k++) {
            if (pointerY >= tops[k] - GAP / 2) target = k;
          }
          while (curIndex < target) moveSlot(+1);
          while (curIndex > target) moveSlot(-1);
          pane.style.transform = `translateY(${paneTop - tops[curIndex]}px)`;
        };

        const onMove = (ev) => {
          if (ev.pointerId !== pointerId) return;
          // 拖过 6px 才算真拖拽：之后的 click（折叠/展开切换）就地吞掉
          if (!suppressClick && Math.abs(ev.clientY - startY) > 6) suppressClick = true;
          pendingY = ev.clientY;
          if (raf === null) raf = requestAnimationFrame(step);
        };
        const onUp = (ev) => {
          if (ev.pointerId !== pointerId) return;
          window.removeEventListener('pointermove', onMove, true);
          window.removeEventListener('pointerup', onUp, true);
          window.removeEventListener('pointercancel', onUp, true);
          if (raf !== null) { cancelAnimationFrame(raf); raf = null; }
          pane.classList.remove('is-dragging');
          pane.style.transform = ''; // 样式表过渡接管，滑回卡槽
          if (moved) {
            persistOrder();
            syncPageTitle(); // 第一栏换位了的话，页顶标题跟着换主
          }
          if (suppressClick) {
            window.addEventListener('click', (ev) => {
              ev.stopPropagation();
              ev.preventDefault();
            }, { capture: true, once: true });
          }
        };

        // 事件挂 window：换位摘插面板子树会打断捕获链，
        // 挂手柄上的监听会在第一次换位后集体失聪（拖拽冻死的根源）
        window.addEventListener('pointermove', onMove, true);
        window.addEventListener('pointerup', onUp, true);
        window.addEventListener('pointercancel', onUp, true);
      });
    };

    // —— 正文底缘尺寸手柄：竖向拖动调「高度帽」（max-height：内容短就贴着
    // 内容走，超出帽值才内滚——面板永远不会被定死在高做空壳上）；
    // 只动 .docs-body-inner，标题栏高度不参与；展开态才亮出，双击复位 ——
    const attachResize = (section, grip) => {
      grip.addEventListener('pointerdown', (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const inner = section.els.bodyInner;
        const pointerId = e.pointerId;
        const startY = e.clientY;
        const startHeight = inner.offsetHeight;
        const maxHeight = Math.max(60, window.innerHeight - 160);
        let height = null;

        const onMove = (ev) => {
          if (ev.pointerId !== pointerId) return;
          const delta = ev.clientY - startY;
          if (!delta && height === null) return;
          height = Math.round(Math.min(Math.max(startHeight + delta, 60), maxHeight));
          inner.classList.add('has-height-cap');
          inner.style.setProperty('--docs-body-height', `${height}px`);
        };
        const onUp = (ev) => {
          if (ev.pointerId !== pointerId) return;
          if (height !== null) saveSectionHeight(section, height);
          window.removeEventListener('pointermove', onMove, true);
          window.removeEventListener('pointerup', onUp, true);
          window.removeEventListener('pointercancel', onUp, true);
        };
        window.addEventListener('pointermove', onMove, true);
        window.addEventListener('pointerup', onUp, true);
        window.addEventListener('pointercancel', onUp, true);
      });

      grip.addEventListener('dblclick', () => {
        section.els.bodyInner.classList.remove('has-height-cap');
        section.els.bodyInner.style.removeProperty('--docs-body-height');
        if (!section.id && !section.localId) return;
        try {
          localStorage.removeItem(heightKeyFor(section));
        } catch {
          // 高度偏好不可用时仍可在当前会话内复位。
        }
      });
    };

    // 编辑模式的"添加下一栏目"虚线框：点一下追加一栏空白栏目并就地开编，
    // 只有真正动过笔（改标题/写正文）才会落库——加了又走不留空壳行
    // 点"添加"后逐帧跟到列底，让新栏目和添加框保持可见；
    // 用户自己滚（滚轮/触摸起手）就立刻收手让位
    let bottomPinRaf = null;
    let bottomPinDeadline = 0;
    const cancelBottomPin = () => {
      if (bottomPinRaf !== null) {
        cancelAnimationFrame(bottomPinRaf);
        bottomPinRaf = null;
      }
    };
    layout.addEventListener('wheel', cancelBottomPin, { passive: true });
    layout.addEventListener('touchstart', cancelBottomPin, { passive: true });
    const pinLayoutBottom = (ms) => {
      cancelBottomPin();
      cancelPanePin();
      layout.scrollTop = layout.scrollHeight;
      bottomPinDeadline = performance.now() + ms;
      const step = (now) => {
        bottomPinRaf = null;
        if (now >= bottomPinDeadline) return;
        layout.scrollTop = layout.scrollHeight;
        bottomPinRaf = requestAnimationFrame(step);
      };
      bottomPinRaf = requestAnimationFrame(step);
    };

    // 栏头钉扎：进出编辑模式后布局会连续变高变矮（编辑器/读视图互切、
    // 块图异步加载撑高、占位收放），一次性补偿追不完这些异步变化——
    // 每帧把栏头钉回原视觉位置直到过渡走完，谁在滚动都当场抵消；
    // 用户滚轮/触摸即放手（与钉底同一礼节）
    let panePinRaf = null;
    const cancelPanePin = () => {
      if (panePinRaf !== null) {
        cancelAnimationFrame(panePinRaf);
        panePinRaf = null;
      }
    };
    layout.addEventListener('wheel', cancelPanePin, { passive: true });
    layout.addEventListener('touchstart', cancelPanePin, { passive: true });
    const pinPaneTop = (section, startTop, ms) => {
      cancelPanePin();
      const deadline = performance.now() + ms;
      const step = () => {
        const drift = section.els.pane.getBoundingClientRect().top - startTop;
        if (drift) layout.scrollTop += drift;
        if (performance.now() >= deadline) {
          panePinRaf = null;
          return;
        }
        panePinRaf = requestAnimationFrame(step);
      };
      step();
    };

    const addPane = document.createElement('button');
    addPane.type = 'button';
    addPane.className = 'docs-add-pane';
    addPane.textContent = '＋ 添加下一栏目';
    addPane.addEventListener('click', async () => {
      addPane.blur(); // 焦点留在按钮上时，之后单按 Shift 会凭空描边
      if (!canEdit) return;
      try {
        if (!editorModule) {
          editorModule = await import('/assets/docs/docs-live-preview.js');
        }
      } catch (err) {
        console.error('动态加载即时预览内核失败:', err);
        return;
      }
      const section = {
        id: null, localId: null, title: '', subtitle: '', content: '',
        lastSaved: null, saveTimer: null, editorView: null, els: null,
        isEditing: false, editPending: false,
      };
      sectionStates.push(section);
      column.insertBefore(makePane(section), tailRow);
      section.els.pane.dataset.expanded = 'true';
      section.els.header.setAttribute('aria-expanded', 'true');
      section.isEditing = true;
      section.els.pane.classList.add('is-editing');
      mountSectionEditor(section);
      syncEditButtons();
      syncPageTitle();
      // 聚焦自带"滚到焦点元素"会跟钉底打架，掐掉，视口交给 pinLayoutBottom
      section.els.titleInput.focus({ preventScroll: true });
      pinLayoutBottom(700); // 盖过新卡 0.5s 展开过渡：连点时按钮不离开指针
    });

    // 面板底收尾行：管理员是同步呼吸徽标；访客是等高空行。
    // 栏目化后它从卡内移到卡列尾部，管整列的底边距节奏
    if (canEdit) {
      tailRow = document.createElement('button');
      tailRow.type = 'button';
      tailRow.className = 'docs-sync-badge';
      tailRow.innerHTML = `
        <span class="docs-sync-dot"></span>
        <span class="docs-sync-text">云端已同步</span>
      `;
      syncDot = tailRow.querySelector('.docs-sync-dot');
      syncText = tailRow.querySelector('.docs-sync-text');
      syncLive = document.createElement('span');
      syncLive.className = 'docs-sync-live';
      syncLive.setAttribute('role', 'status');
      syncLive.setAttribute('aria-live', 'polite');
      column.append(syncLive);
      tailRow.addEventListener('click', () => {
        if (!canEdit) return;
        let retried = false;
        for (const section of sectionStates) {
          if (section.saveBlocked || isDirty(section)) {
            section.saveBlocked = false;
            section.saveAttempts = 0;
            section.saveAgain = false;
            retried = true;
            scheduleSave(section, 0);
          }
        }
        if (!retried) recomputeBadge();
      });
      setBadge('云端已同步', false);
    } else {
      tailRow = document.createElement('div');
      tailRow.className = 'docs-bottom-spacer';
      tailRow.setAttribute('aria-hidden', 'true');
    }

    const DRAFT_TTL_MS = 7 * 24 * 60 * 60 * 1000;
    const restoredSections = [];
    for (const raw of rawSections) {
      const section = {
        id: typeof raw.id === 'string' ? raw.id : null,
        localId: null,
        title: typeof raw.title === 'string' ? raw.title : '',
        subtitle: typeof raw.subtitle === 'string' ? raw.subtitle : '',
        content: typeof raw.content === 'string' ? raw.content : '',
        lastSaved: null,
        saveTimer: null,
        editorView: null,
        els: null,
        isEditing: false,
        editPending: false,
      };
      // lastSaved 保留服务端快照；若本地草稿更新，则把草稿内容放回
      // section，让它变成脏状态并走自动保存。
      section.lastSaved = snapshotOf(section);
      if (canEdit && section.id) {
        const draft = readDraft(`docs-draft:${section.id}`);
        const fresh = draft && (!draft.savedAt || Date.now() - draft.savedAt <= DRAFT_TTL_MS);
        if (fresh && (draft.title !== section.title
          || draft.subtitle !== section.subtitle
          || draft.content !== section.content)) {
          section.title = draft.title;
          section.subtitle = draft.subtitle;
          section.content = draft.content;
          restoredSections.push(section);
        }
      }
      column.append(makePane(section));
      renderSectionReadOnly(section);
      sectionStates.push(section);
    }

    // 会话内新建、尚未拿到服务端 id 就关页的草稿：按 local- 键恢复成新栏目。
    if (canEdit) {
      const orphanKeys = [];
      try {
        for (let index = 0; index < localStorage.length; index += 1) {
          const key = localStorage.key(index);
          if (key && key.startsWith('docs-draft:local-')) orphanKeys.push(key);
        }
      } catch {
        // localStorage 不可用：没有草稿可恢复
      }
      for (const key of orphanKeys) {
        const draft = readDraft(key);
        if (!draft) continue;
        if (draft.savedAt && Date.now() - draft.savedAt > DRAFT_TTL_MS) {
          try { localStorage.removeItem(key); } catch { /* ignore */ }
          continue;
        }
        const localId = key.slice('docs-draft:'.length);
        if (sectionStates.some((section) => section.localId === localId)) continue;
        const section = {
          id: null,
          localId,
          title: draft.title,
          subtitle: draft.subtitle,
          content: draft.content,
          lastSaved: null,
          saveTimer: null,
          editorView: null,
          els: null,
          isEditing: false,
          editPending: false,
        };
        column.append(makePane(section));
        renderSectionReadOnly(section);
        sectionStates.push(section);
        restoredSections.push(section);
      }
    }

    column.append(tailRow);
    if (canEdit) {
      column.append(addPane);
      // 预温编辑内核（模块缓存共享，activateEditors 拿到的是同一份）：
      // 首次点铅笔不再等 1.1MB 的 cm-core.js 现场下载
      import('/assets/docs/docs-live-preview.js')
        .then((mod) => { editorModule = mod; })
        .catch(() => {});
    }
    for (const section of restoredSections) scheduleSave(section);
    syncEditButtons(); // 空库时点亮 is-empty：新建入口常驻
    syncPageTitle(); // 竖屏页顶的无底标题首次就位

    // —— 翻书落位：书馆点来的书要看到它，定位 + 展开（其余栏保持折叠） ——
    const targetSectionId = typeof loadPayload.sectionId === 'string' ? loadPayload.sectionId : null;
    if (targetSectionId) {
      const target = sectionStates.find((section) => section.id === targetSectionId);
      if (target?.els?.pane) {
        if (target.els.pane.dataset.expanded !== 'true') togglePane(target);
        requestAnimationFrame(() => {
          layout.scrollTo({
            top: Math.max(0, target.els.pane.offsetTop - 8),
            behavior: reduceMotion.matches ? 'auto' : 'smooth',
          });
        });
      }
    }
    // —— 书馆架上添书：装配完直接点亮"添加下一栏目"（新书落当前架） ——
    if (loadPayload.create && canEdit) {
      requestAnimationFrame(() => addPane.click());
    }
    }; // loadSections 结束

    await loadSections(payload);
    // 书馆换架翻书的重载入口（首次启动后 shelf.js 再点别的书时走这里）
    window.DocsColumnReload = (reloadPayload) => {
      loadSections(reloadPayload || {});
    };
  };

  // ================= 入口：书馆优先，卡列惰性唤起 =================
  // 开场遮罩照旧收场；卡列不再自动铺开——书馆层（shelf.js）点书时经桥唤起。
  // 书馆层缺席（脚本没挂上/异常）5 秒兜底直开卡列，行为退回旧长流
  let columnStarted = false;
  const startColumn = (payload) => {
    if (columnStarted) return;
    columnStarted = true;
    // 阅读态开亮：卡列显形、书馆层被 .is-reading 盖走（样式在 shelf.css）
    document.getElementById('docs-layout')?.classList.add('is-reading');
    document.getElementById('docs-column')?.classList.remove('is-dormant');
    initPloveContent(payload || {});
  };
  window.DocsColumnBridge = {
    // shelf.js 点书：{ shelfId, sectionId }；首次唤起卡列，此后换架重载
    open(payload) {
      if (!columnStarted) {
        startColumn(payload);
      } else if (typeof window.DocsColumnReload === 'function') {
        window.DocsColumnReload(payload || {});
      }
    },
  };
  // 书馆层缺席才兜底（shelf.js 活着会挂 DocsLibrary 并自行负责降级），
  // 不然书馆好好开着也会被这段强行拽进卡列长流
  window.setTimeout(() => {
    if (!window.DocsLibrary) startColumn({});
  }, 5000);

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => {
      boot();
    }, { once: true });
  } else {
    boot();
  }
})();
