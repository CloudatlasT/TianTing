// plove-live-preview.js — plove 编辑器的即时渲染内核（Obsidian 式 Live Preview）
// 依赖：/assets/vendor/cm-core.js（手搓单文件 CM6 内核）
console.info('[plove] 编辑器内核已加载 20261010e');
//
// 设计基准：
// · 一切语法标记（#、**、*、`、~~、>、```、||）用 Decoration.replace 空替换隐藏，
//   并挂 EditorView.atomicRanges——隐藏区是原子的：光标进不去、方向键直接跳过，
//   不会出现“光标掉进看不见的字符里”的陷阱；
// · 光标/选区触及某个语法单元时，该单元两端的标记就地显形（弱化色），整体离开即隐；
// · 标题行挂行装饰放大字号，行高按级别恒定——显隐切换绝不引起行高跳动；
// · 折行走 EditorView.lineWrapping，不碰 CSS white-space；
// · 语法树来自 markdown({ base: markdownLanguage })（GFM：删除线/表格可用）。
// 覆盖面与只读渲染器（plove-boot.js）对齐：标题/粗体/斜体/行内代码/删除线/剧透，
// 另加围栏代码块与引用块的行级样式。

import {
  EditorState,
  EditorView,
  ViewPlugin,
  Decoration,
  RangeSetBuilder,
  StateEffect,
  StateField,
  WidgetType,
  syntaxTree,
  markdown,
  markdownLanguage,
  history,
  historyKeymap,
  defaultKeymap,
  keymap
} from '/assets/vendor/cm-core.js';

// —— 装饰与类名（样式全在 plove.css，CSP 禁内联）——
const revealMark = Decoration.mark({ class: 'plv-token-reveal' });
const boldMark = Decoration.mark({ class: 'plv-bold' });
const italicMark = Decoration.mark({ class: 'plv-italic' });
const codeMark = Decoration.mark({ class: 'plv-code' });
const strikeMark = Decoration.mark({ class: 'plv-strike' });
const spoilerMasked = Decoration.mark({ class: 'plv-spoiler' });
const spoilerOpen = Decoration.mark({ class: 'plv-spoiler is-open' });
// 手搓内核的 replace 直接读 spec.block，无默认空参——必须显式传 {}
const hideReplace = Decoration.replace({});

// 行内节点的正文样式（粗/斜/码/删）
const INLINE_STYLE = {
  StrongEmphasis: boldMark,
  Emphasis: italicMark,
  InlineCode: codeMark,
  Strikethrough: strikeMark
};
// 这些节点的语法标记由哪些子节点承载
const MARK_NODE = new Set(['EmphasisMark', 'CodeMark', 'StrikethroughMark']);

// —— 伪空格矫正 ——
// U+00A0 不换行空格及其近亲（U+2000–200A / U+202F / U+205F，多由网页复制、
// 输入法带入）在 markdown 里不算空白：落在 ## 之后整行标题就哑了，而它们
// 与普通空格肉眼毫无区别，用户只会觉得"语法明明是对的"。见到就换回
// 普通空格。注意 U+3000 不在列——那是 Tab 缩进的有意档位，中文段首缩进靠它
const IMPOSTER_SPACE_RE = /[\u00A0\u2000-\u200A\u202F\u205F]/g;

// —— 全量解析缓存 ——
// 内核语法树是懒解析：编辑事务只带 20ms 同步预算，超了先拿旧树映射变更凑合、
// 真解析转后台（完成后补一个纯效果事务）。装饰若读那棵树，就会出现
// "往前打字渲染正常、往回删到正确语法也不恢复"的前后不对称。
// 干脆每次文档变更自己全量解析一遍（几 KB 正文毫秒级），两个插件共享
// 同一棵树：装饰永远落在真实结构上，不依赖后台解析何时到达。
// 以 Text 对象身份做键——每次编辑 doc 都是新对象，天然失效
let freshTreeCache = { doc: null, tree: null };
const freshTree = (state) => {
  if (freshTreeCache.doc === state.doc) return freshTreeCache.tree;
  const tree = markdownLanguage.parser.parse(state.doc.toString());
  freshTreeCache = { doc: state.doc, tree };
  return tree;
};

/**
 * 内核插件 1：语法树驱动的即时渲染。
 * 遍历语法树先收集，再按序构建三套装饰：
 * 可见装饰 / 原子隐藏集（atomicRanges）/ 行级装饰（标题、围栏、引用）。
 * 行级装饰必须遍历后统一构建——嵌套引用块会重复进入同一行，
 * 直接在遍历中往 RangeSetBuilder 里塞会乱序抛错。
 */
const tokenPlugin = ViewPlugin.fromClass(class {
  constructor(view) {
    this.build(view);
  }

  update(update) {
    // 语法树对象变了也必须重建：编辑事务只带 20ms 同步解析预算，超了先拿
    // 旧树映射变更凑合、真解析转后台；后台完成后内核派发的是纯效果事务
    // （无 docChanged/selectionSet），这里不接住它，装饰就永远停在陈旧树上
    // ——症状即"语法明明删回正确了，渲染也不恢复"
    if (update.docChanged || update.selectionSet || update.viewportChanged || update.focusSet
      || syntaxTree(update.startState) !== syntaxTree(update.state)) {
      this.build(update.view);
    }
  }

  build(view) {
    const deco = new RangeSetBuilder();
    const atomic = new RangeSetBuilder();
    const state = view.state;
    // 显形还需要"编辑器在场"：焦点不在（刚挂载、点去了别处）就一律不显——
    // 否则挂载瞬间首行标记就亮起（初始选区停在文档开头），像被偷跑聚焦
    const engaged = view.hasFocus;
    // 显形判据：任一选区与语法单元区间相交（含端点）即显形。
    // 不能按 head 在不在区间里判——框选时 head 是移动端，且隐藏标记是原子区，
    // 指针扫到符号上 head 被钳在区间边缘：一进正文就显形、退回符号又隐去，
    // 符号与正文的交界处反复翻转，长度一变整段折行跟着跳。按选区相交判，
    // 触及整个单元（含标记）就稳定显形，选区整体离开才隐
    const touches = (from, to) =>
      state.selection.ranges.some((r) => r.to >= from && r.from <= to);
    // 行号 → 行级类名集合（同一行可同时是引用行与标题行）
    const lineClasses = new Map();

    const markLine = (lineNumber, cls) => {
      const classes = lineClasses.get(lineNumber);
      if (classes) classes.add(cls);
      else lineClasses.set(lineNumber, new Set([cls]));
    };

    const conceal = (from, to, revealed) => {
      if (revealed) {
        deco.add(from, to, revealMark);
      } else {
        deco.add(from, to, hideReplace);
        atomic.add(from, to, hideReplace);
      }
    };

    freshTree(state).iterate({
      from: view.viewport.from,
      to: view.viewport.to,
      enter(node) {
        const name = node.name;

        // —— 行内语法：粗体/斜体/行内代码/删除线 ——
        if (INLINE_STYLE[name]) {
          const self = node.node;
          const marks = [];
          for (const kind of MARK_NODE) {
            for (const m of self.getChildren(kind)) marks.push(m);
          }
          marks.sort((a, b) => a.from - b.from);
          if (!marks.length) return;
          const revealed = engaged && touches(node.from, node.to);
          // 顺序敏感：首标记 → 正文跨度 → 其余标记，保证 from 单调递增
          conceal(marks[0].from, marks[0].to, revealed);
          const innerFrom = marks[0].to;
          const innerTo = marks[marks.length - 1].from;
          if (innerTo > innerFrom) deco.add(innerFrom, innerTo, INLINE_STYLE[name]);
          for (let i = 1; i < marks.length; i++) conceal(marks[i].from, marks[i].to, revealed);
          return; // 标记子节点已处理，无需再进
        }
        if (MARK_NODE.has(name)) return; // 所属行内节点已处理

        // —— 语法标记（# 与 Setext 下划线）：光标在本行即显形 ——
        if (name === 'HeaderMark') {
          const parent = node.node.parent;
          // 父节点名带级别数字（ATXHeading1/SetextHeading2），不能 endsWith('Heading')
          if (!parent || !/^(ATX|Setext)Heading[1-6]$/.test(parent.name)) return;
          const line = state.doc.lineAt(node.from);
          const revealed = engaged && touches(line.from, line.to);
          let end = node.to;
          if (state.sliceDoc(end, end + 1) === ' ') end += 1; // 连同分隔空格
          conceal(node.from, end, revealed);
          return;
        }

        // —— 标题行：行装饰（字号按级别，行高恒定）；
        //    不 return——子节点 HeaderMark 的显隐由它自己的分支处理 ——
        if (/^(ATX|Setext)Heading[1-6]$/.test(name)) {
          const line = state.doc.lineAt(node.from);
          if (line.from === node.from) markLine(line.number, 'plv-heading-' + name.slice(-1));
        }

        // —— 围栏代码块：整块行级底纹，光标入块显形围栏 ——
        if (name === 'FencedCode') {
        const revealed = engaged && touches(node.from, node.to);
        const first = state.doc.lineAt(node.from).number;
          const last = state.doc.lineAt(node.to).number;
          for (let l = first; l <= last; l++) markLine(l, 'plv-fence');
          node.node.getChildren('CodeMark').forEach((m) => conceal(m.from, m.to, revealed));
          return;
        }

        // —— 引用块：行级左侧线；不 return——QuoteMark 与嵌套引用
        //    还要各自进自己的分支，行类名由 markLine 的 Map 去重 ——
        if (name === 'Blockquote') {
          const first = state.doc.lineAt(node.from).number;
          const last = state.doc.lineAt(node.to).number;
          for (let l = first; l <= last; l++) markLine(l, 'plv-quote');
        }
        if (name === 'QuoteMark') {
          const line = state.doc.lineAt(node.from);
          const revealed = engaged && touches(line.from, line.to);
          let end = node.to;
          if (state.sliceDoc(end, end + 1) === ' ') end += 1;
          conceal(node.from, end, revealed);
          return;
        }
      }
    });

    this.decorations = deco.finish();
    this.atomic = atomic.finish();

    const lines = new RangeSetBuilder();
    for (const lineNumber of [...lineClasses.keys()].sort((a, b) => a - b)) {
      const line = state.doc.line(lineNumber);
      lines.add(line.from, line.from, Decoration.line({ class: ['plv-line', ...lineClasses.get(lineNumber)].join(' ') }));
    }
    this.lineDecorations = lines.finish();
  }
}, {
  decorations: (v) => v.decorations,
  provide: (plugin) => [
    EditorView.atomicRanges.of((view) => {
      const inst = view.plugin(plugin);
      return inst ? inst.atomic : Decoration.none;
    }),
    EditorView.decorations.of((view) => {
      const inst = view.plugin(plugin);
      return inst ? inst.lineDecorations : Decoration.none;
    })
  ]
});

/**
 * 内核插件 2：剧透黑块（||text||）。
 * 语法树里没有剧透节点（探测确认），按可视行正则匹配；
 * 落在行内代码/代码块里的 || 跳过，避免误伤码文。
 */
const spoilerPlugin = ViewPlugin.fromClass(class {
  constructor(view) {
    this.build(view);
  }

  update(update) {
    // 与 tokenPlugin 同款守卫：后台解析完成派发的纯效果事务也要接住
    if (update.docChanged || update.selectionSet || update.viewportChanged || update.focusSet
      || syntaxTree(update.startState) !== syntaxTree(update.state)) {
      this.build(update.view);
    }
  }

  build(view) {
    const deco = new RangeSetBuilder();
    const atomic = new RangeSetBuilder();
    const state = view.state;
    // 显形还需要"编辑器在场"：焦点不在（刚挂载、点去了别处）就一律不显——
    // 否则挂载瞬间首行标记就亮起（初始选区停在文档开头），像被偷跑聚焦
    const engaged = view.hasFocus;
    // 显形判据与 tokenPlugin 同理：按选区相交，不按 head——
    // 否则指针扫过 || 时同样在符号与正文交界处来回翻转
    const touches = (from, to) =>
      state.selection.ranges.some((r) => r.to >= from && r.from <= to);
    const tree = freshTree(state);
    const regex = /\|\|([^|\n]+?)\|\|/g;

    const firstLine = state.doc.lineAt(view.viewport.from).number;
    const lastLine = state.doc.lineAt(view.viewport.to).number;

    for (let l = firstLine; l <= lastLine; l++) {
      const line = state.doc.line(l);
      // 独立图片行（裸 / ||包裹）由图片域自理：块图自带剧透盖，剧透插件
      // 的 mark/原子区再罩一层只会把整行焊成不可拆的原子——|| 拆不下来
      if (IMG_LINE_RE.test(line.text.trim())) continue;
      regex.lastIndex = 0;
      let match;
      while ((match = regex.exec(line.text)) !== null) {
        const start = line.from + match.index;
        const end = start + match[0].length;
        // 落在代码里（行内代码或围栏块）的 || 不是剧透
        let ctx = tree.resolveInner(start + 1, -1);
        let inCode = false;
        while (ctx) {
          if (ctx.name.includes('Code')) { inCode = true; break; }
          ctx = ctx.parent;
        }
        if (inCode) continue;

        const revealed = engaged && touches(start, end);
        if (revealed) {
          deco.add(start, start + 2, revealMark);
          deco.add(start + 2, end - 2, spoilerOpen);
          deco.add(end - 2, end, revealMark);
        } else {
          deco.add(start, start + 2, hideReplace);
          atomic.add(start, start + 2, hideReplace);
          deco.add(start + 2, end - 2, spoilerMasked);
          deco.add(end - 2, end, hideReplace);
          atomic.add(end - 2, end, hideReplace);
        }
      }
    }

    this.decorations = deco.finish();
    this.atomic = atomic.finish();
  }
}, {
  decorations: (v) => v.decorations,
  provide: (plugin) => EditorView.atomicRanges.of((view) => {
    const inst = view.plugin(plugin);
    return inst ? inst.atomic : Decoration.none;
  })
});

/**
 * 内核插件 3：图片引用（⟦img:名字⟧）的所见即图片渲染。
 * 底层标记是给渲染器读的暗号，编辑器里永远不显示原文：
 * · 独立成行 → 整行 replace 成块级图片（等尺寸占位，宽高查元数据端点）
 * · 嵌在文字里 → 标记遮成行内徽章（自绘符号，hover 显名），图片块以块级
 *   widget 插在该行之后——行内引用、下一行渲染，两端（编辑器/读视图）同构
 * 等尺寸占位的地基：宽高在图片首次进系统时读一次存库，此后渲染只查
 * /api/plove/img/meta/，不再碰图本体；取不到就在原地放空的原尺寸容器，
 * 页面绝不跳。
 */

const IMG_MARK_RE = /⟦img:([^⟧\n]+)⟧/g;
const IMG_PRIVATE_FLAVOR = 'application/x-plove-imgs';
// 保留试验代码：⟦img:x⟧ 的 x 是字面保留名（不是变量），库里永远不会有它。
// 块图位渲染成一行高的示例框，徽章位与普通图片无异——调试排版专用
const IMG_SAMPLE_NAME = 'x';
// 独立图片行：裸标记或紧包的 ||⟦img:⟧||。单身语义（用户定档 2026-10-08）：
// 不放光标、不打字、不支持 ||遮盖||，只能从上下邻行整行删除
const IMG_LINE_RE = /^\s*(?:\|\|\s*)?⟦img:[^⟧]+⟧(?:\s*\|\|)?\s*$/;
// 行内图片标记落在哪个 ||剧透|| 里：返回剧透内容文本，不在任何剧透里返回 null。
// · 块图盖子：只要在剧透里就盖（含紧贴包裹 ||⟦img:⟧||——那是给图片下的剧透指令）
// · 徽章盖子：仅当剧透里还有别的文字才盖；紧贴包裹时徽章保持可见当指示器
const imgSpoilerContent = (lineText, matchIndex, matchLen) => {
  const mid = matchIndex + matchLen / 2;
  const re = /\|\|([^|\n]+?)\|\|/g;
  let m;
  while ((m = re.exec(lineText)) !== null) {
    if (m.index < mid && mid < m.index + m[0].length) return m[1];
  }
  return null;
};
// 名字 → {width, height} | null（查无/失败）；同模块内上传管线也会直接灌缓存
const imgMetaCache = new Map();
const imgMetaPending = new Map();

const fetchImgMeta = (name) => {
  if (imgMetaCache.has(name)) return Promise.resolve(imgMetaCache.get(name));
  if (!imgMetaPending.has(name)) {
    imgMetaPending.set(
      name,
      fetch(`/api/plove/img/meta/${encodeURIComponent(name)}`, { credentials: 'same-origin' })
        .then((response) => (response.ok ? response.json() : Promise.reject(new Error(String(response.status)))))
        .then((meta) => {
          const value = { width: meta.width, height: meta.height };
          imgMetaCache.set(name, value);
          return value;
        })
        .catch(() => {
          imgMetaCache.set(name, null);
          return null;
        })
        .finally(() => imgMetaPending.delete(name)),
    );
  }
  return imgMetaPending.get(name);
};

// boot 反灌入口（mountSectionEditor 时把读视图已取到的元数据喂进来），
// 漏了 export 会让那次同步静默空转——编辑器只能自己再 fetch 一轮
export const cacheImgMeta = (name, width, height) => {
  imgMetaCache.set(name, { width, height });
};

// 同步peek缓存（不发起请求）：读视图渲染块图占位时先取这里——
// 编辑模式刚显示过的图元数据必在，占位瞬时等尺寸，布局不塌缩
export const peekImgMeta = (name) => imgMetaCache.get(name) ?? null;

// 往占位容器里装 <img>（懒加载，加载成败翻容器状态类）
const attachBlockImage = (fig, name) => {
  const img = document.createElement('img');
  img.loading = 'lazy';
  img.alt = name;
  img.src = `/i/${encodeURIComponent(name)}`;
  img.addEventListener('load', () => fig.classList.add('is-loaded'));
  img.addEventListener('error', () => {
    fig.classList.add('is-broken');
    img.remove();
  });
  fig.appendChild(img);
};

// 徽章图形：双环链（曲别针形）线性图标（用户选型 2026-10-07）。Feather link
// 同款几何，描边 2.2 贴近原图的粗壮感；stroke=currentColor 跟随主题文字色。
// 与 plove-boot.js 的 IMG_BADGE_SVG 必须保持同一段（两文件无共享模块，改一处必改另一处）
const IMG_BADGE_SVG =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" ' +
  'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
  '<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/>' +
  '<path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>' +
  '</svg>';

class ImgBadgeWidget extends WidgetType {
  constructor(name, covered = false) {
    super();
    this.name = name;
    this.covered = covered;
  }
  eq(other) {
    return other.name === this.name && other.covered === this.covered;
  }
  toDOM() {
    const badge = document.createElement('span');
    badge.className = 'plv-img-badge';
    badge.title = this.name;
    badge.innerHTML = IMG_BADGE_SVG;
    if (!this.covered) return badge;
    // 剧透插件的 mark 伸不进 replace widget 的 DOM——被 ||…|| 包住的徽章
    // 自己罩迷你盖，点击揭晓（自持状态）
    const cover = document.createElement('span');
    cover.className = 'plv-img-badge-cover';
    cover.dataset.revealed = 'false';
    cover.addEventListener('click', () => {
      cover.dataset.revealed = cover.dataset.revealed === 'true' ? 'false' : 'true';
    });
    cover.appendChild(badge);
    return cover;
  }
  ignoreEvent() {
    return false;
  }
}

class ImgBlockWidget extends WidgetType {
  constructor(name, covered = false) {
    super();
    this.name = name;
    this.covered = covered;
  }
  eq(other) {
    return other.name === this.name && other.covered === this.covered;
  }
  toDOM() {
    const fig = document.createElement('div');
    fig.className = 'plv-img-block';
    fig.dataset.img = this.name;
    // 保留试验代码 ⟦img:x⟧：x 是字面保留名（不是变量），库里永远没有它。
    // 短路成一行高的示例框（不查元数据、不装图），专供调试排版用；其余
    // 逻辑（徽章/剧透盖/独立成行）与普通图片完全一致
    if (this.name === IMG_SAMPLE_NAME) {
      // is-loaded：示例框没有图可等，天生算"已就位"——骨架流光停转
      // （不加它就永远 is-unknown，shimmer 一直扫，就是"闪光"的来历）
      fig.classList.add('is-sample', 'is-loaded');
      if (!this.covered) return fig;
      const sampleCover = document.createElement('div');
      sampleCover.className = 'plv-img-cover';
      sampleCover.dataset.revealed = 'false';
      sampleCover.title = '点击查看剧透图片';
      sampleCover.addEventListener('click', () => {
        sampleCover.dataset.revealed = sampleCover.dataset.revealed === 'true' ? 'false' : 'true';
      });
      sampleCover.appendChild(fig);
      return sampleCover;
    }
    const meta = imgMetaCache.get(this.name);
    if (meta) {
      fig.style.aspectRatio = `${meta.width} / ${meta.height}`;
      attachBlockImage(fig, this.name);
    } else {
      // 尺寸未知：先立中性占位，元数据到手就地换算成等尺寸并装图
      fig.classList.add('is-unknown');
      fetchImgMeta(this.name).then((value) => {
        if (!value) {
          fig.classList.add('is-broken');
          fig.classList.remove('is-unknown');
          return;
        }
        fig.style.aspectRatio = `${value.width} / ${value.height}`;
        fig.classList.remove('is-unknown');
        attachBlockImage(fig, this.name);
      });
    }
    if (!this.covered) return fig;
    // 剧透包裹 ||⟦img:名字⟧||：本体模糊+盖色，点击就地揭晓。自持状态——
    // 剧透插件的 mark 装饰伸不进 replace widget 的 DOM，只能自己罩
    const cover = document.createElement('div');
    cover.className = 'plv-img-cover';
    cover.dataset.revealed = 'false';
    cover.title = '点击查看剧透图片';
    cover.addEventListener('click', (e) => {
      if (e.target.closest('.plv-img-caret')) return; // 角落条只落光标，不翻转
      cover.dataset.revealed = cover.dataset.revealed === 'true' ? 'false' : 'true';
    });
    cover.appendChild(fig);
    return cover;
  }
  ignoreEvent() {
    return false;
  }
}

const imagePlugin = ViewPlugin.fromClass(
  class {
    constructor(view) {
      this.build(view);
    }
    update(update) {
      if (update.docChanged || update.selectionSet || update.viewportChanged || update.focusSet
        || syntaxTree(update.startState) !== syntaxTree(update.state)) {
        this.build(update.view);
      }
    }
    build(view) {
      const deco = new RangeSetBuilder();
      const atomic = new RangeSetBuilder();
      const state = view.state;
      const firstLine = state.doc.lineAt(view.viewport.from).number;
      const lastLine = state.doc.lineAt(view.viewport.to).number;
      for (let l = firstLine; l <= lastLine; l++) {
        const line = state.doc.line(l);
        IMG_MARK_RE.lastIndex = 0;
        let match;
        while ((match = IMG_MARK_RE.exec(line.text)) !== null) {
          // 独立图片行（裸 / ||包裹）整行交给 imageBlockField——内核规定
          // 块级装饰不允许从 plugin 提供；这里只管行内徽章。
          // 不跳过包裹变体会跟 imageBlockField 的整行 replace 撞出
          // 重叠 replace 装饰，内核直接抛错
          if (IMG_LINE_RE.test(line.text.trim())) continue;
          const start = line.from + match.index;
          const end = start + match[0].length;
          const spoiler = imgSpoilerContent(line.text, match.index, match[0].length);
          const covered = spoiler !== null && spoiler.trim() !== match[0];
          deco.add(start, end, Decoration.replace({ widget: new ImgBadgeWidget(match[1], covered) }));
          atomic.add(start, end, Decoration.replace({ widget: new ImgBadgeWidget(match[1], covered) }));
        }
      }
      this.decorations = deco.finish();
      this.atomic = atomic.finish();
    }
  },
  {
    decorations: (v) => v.decorations,
    provide: (plugin) => EditorView.atomicRanges.of((view) => {
      const inst = view.plugin(plugin);
      return inst ? inst.atomic : Decoration.none;
    }),
  },
);

// —— 图片上传管线（粘贴 / 拖拽共用）：占位不进文档，成功才落笔 ——
// 浮条挂编辑器容器底部（不跟光标：上传那几秒光标漂移无所谓，稳定不遮挡）

// —— 上传中占位：原地等尺寸容器 ——
// 粘贴瞬间在光标所在行尾立起按真实宽高比撑住的占位框（block widget，
// 不进文档文本）；上传完同一位置落标记，占位与本体无缝衔接；失败即拆。
// 光标所在行空 → 占位占本行（块图语义）；行有字 → 占位出现在行下方（下一行语义）
const setPendingUploadEffect = StateEffect.define();

class UploadPlaceholderWidget extends WidgetType {
  constructor(name, width, height) {
    super();
    this.name = name;
    this.width = width;
    this.height = height;
  }
  eq(other) {
    return other.name === this.name && other.width === this.width && other.height === this.height;
  }
  toDOM() {
    const fig = document.createElement('div');
    fig.className = 'plv-img-block is-uploading';
    fig.style.aspectRatio = `${this.width} / ${this.height}`;
    const label = document.createElement('span');
    label.className = 'plv-img-uploading-label';
    label.textContent = `上传中：${this.name}`;
    fig.appendChild(label);
    return fig;
  }
}

// 块级装饰的合法载体是 StateField（内核在渲染层强制：plugin 提供的块装饰
// 直接抛错）。imageBlockField 全文档扫描 ⟦img:⟧：
// · 独立成行 → 整行替换成块图（replace block）
// · 行内引用 → 该行行尾插块 widget（下一行渲染语义，与读视图同构）
const imageBlockField = StateField.define({
  create(state) {
    return scanImageBlockDecos(state.doc);
  },
  update(value, transaction) {
    return transaction.docChanged ? scanImageBlockDecos(transaction.state.doc) : value;
  },
  provide: (field) => EditorView.decorations.from(field),
});

const scanImageBlockDecos = (doc) => {
  const builder = new RangeSetBuilder();
  for (let l = 1; l <= doc.lines; l++) {
    const line = doc.line(l);
    IMG_MARK_RE.lastIndex = 0;
    let match;
    const inlineNames = [];
    while ((match = IMG_MARK_RE.exec(line.text)) !== null) {
      if (IMG_LINE_RE.test(line.text.trim())) {
        // 独立图片行：整行替换成块图。单身语义（用户定档 2026-10-08）——
        // 不放光标、不打字、不加 || 遮盖，只能从上下邻行整行删除
        builder.add(
          line.from,
          line.to,
          Decoration.replace({
            widget: new ImgBlockWidget(match[1], false),
            block: true,
          }),
        );
      } else {
        inlineNames.push({
          name: match[1],
          covered: imgSpoilerContent(line.text, match.index, match[0].length) !== null,
        });
      }
    }
    // 行内引用的图片块：落在该行之后（同位置多图用递增 side 保排序）；
    // 徽章被剧透包住时块图连带盖住
    inlineNames.forEach((entry, index) => {
      builder.add(
        line.to,
        line.to,
        Decoration.widget({
          widget: new ImgBlockWidget(entry.name, entry.covered),
          block: true,
          side: index + 1,
        }),
      );
    });
  }
  return builder.finish();
};

// 上传占位同样走 StateField：效果驱动置位/撤销，文档变化时位置自动映射
const uploadPlaceholderField = StateField.define({
  create: () => null,
  update(pending, transaction) {
    let next = pending;
    for (const effect of transaction.effects) {
      if (effect.is(setPendingUploadEffect)) next = effect.value;
    }
    if (next && transaction.docChanged) {
      next = { ...next, pos: transaction.changes.mapPos(next.pos) };
    }
    return next;
  },
  provide: (field) =>
    EditorView.decorations.from(field, (pending) => {
      if (!pending) return Decoration.none;
      const builder = new RangeSetBuilder();
      builder.add(
        pending.pos,
        pending.pos,
        Decoration.widget({
          widget: new UploadPlaceholderWidget(pending.name, pending.width, pending.height),
          block: true,
          // side 必须压过该行已有块图（它们按 index+1 递增）：默认 0 会让
          // 新图的占位排到老图前面——"在已有徽章后粘贴，占位却出现在前面"
          side: 999,
        }),
      );
      return builder.finish();
    }),
});

// 上传反馈一律走"原地占位框"：上传中占位框立着、成功就地变本体、失败
// 占位撤掉（= 看得见的失败信号）。底部胶囊浮条已按用户要求删除
// （用户定档 2026-10-09），信息提示的去处由用户自理

const uploadPloveImage = async (view, file, posHint) => {
  const pos = typeof posHint === 'number' ? posHint : view.state.selection.main.head;
  // 尺寸是等尺寸占位的地基，读不出就拒绝（容器没法撑住）
  let width = 0;
  let height = 0;
  try {
    const bitmap = await createImageBitmap(file);
    width = bitmap.width;
    height = bitmap.height;
    bitmap.close();
  } catch {
    width = 0;
  }
  if (!width || !height) return; // 尺寸读不出就什么都不做（无胶囊提示）
  const now = new Date();
  const pad = (value) => String(value).padStart(2, '0');
  const name = `图-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;

  // 原地等尺寸占位：锚在光标所在行行尾——空行即占本行（块图语义），
  // 行有字即出现在行下方（下一行语义），与标记落地后的渲染语义一致
  const anchorLine = view.state.doc.lineAt(pos);
  const anchorPos = anchorLine.to;
  view.dispatch({ effects: setPendingUploadEffect.of({ pos: anchorPos, width, height, name }) });
  try {
    const query = `name=${encodeURIComponent(name)}&width=${width}&height=${height}`;
    const response = await fetch(`/api/plove/img?${query}`, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': file.type || 'application/octet-stream' },
      body: file,
    });
    if (!response.ok) {
      let message = `上传失败（${response.status}）`;
      try {
        const errorBody = await response.json();
        if (errorBody?.error?.message) message = errorBody.error.message;
      } catch {
        // 保底状态码文案
      }
      throw new Error(message);
    }
    const data = await response.json();
    cacheImgMeta(data.name, width, height);
    // 撤占位与落标记同一事务、同一位置：占位框原地变成本体，零跳变。
    // 空行落独立行标记（块图），有字的行落行内徽章（块图渲染在下一行）
    const landedLine = view.state.doc.lineAt(anchorPos);
    const landedEmpty = !landedLine.text.trim();
    const insertPos = landedLine.to;
    const marker = `⟦img:${data.name}⟧`;
    // 两侧一律不加空格：pre-wrap 下标记前后的空格是真空格（显形占位，且
    // 想删标记得按两次删除）。独立行分支也不带换行——块图渲染在标记原位，
    // 多一个 \n 就是图片下方多一行空白。行尾换行由文档载入时统一兜底
    const insert = marker;
    view.dispatch({
      changes: { from: insertPos, insert },
      selection: { anchor: insertPos + insert.length },
      effects: setPendingUploadEffect.of(null),
      userEvent: 'input.paste',
    });
  } catch (error) {
    // 失败即撤占位：占位框消失就是失败信号（无胶囊提示）
    view.dispatch({ effects: setPendingUploadEffect.of(null) });
  }
};

// 复制/剪切：选区含图片标记时，文本层把标记兑换成 U+FFFC（对象替换符，
// "虚拟符号"的标准答案），私有数据层带名字原序表——站内再粘凭私有层
// 精确还原；粘到别的应用，对方读到的只有那个虚拟符号，标记与地址零暴露
const copyWithImageMask = (event, view, isCut) => {
  const range = view.state.selection.main;
  const text = view.state.sliceDoc(range.from, range.to);
  if (!text.includes('⟦img:')) return false;
  const names = [...text.matchAll(/⟦img:([^⟧\n]+)⟧/g)].map((m) => m[1]);
  const plain = text.replace(/⟦img:[^⟧\n]+⟧/g, '\uFFFC');
  event.clipboardData?.setData('text/plain', plain);
  event.clipboardData?.setData(IMG_PRIVATE_FLAVOR, JSON.stringify(names));
  event.preventDefault();
  if (isCut) view.dispatch(view.state.replaceSelection(''), { userEvent: 'delete.cut' });
  return true;
};

// —— Tab 缩进：全角空格制 ——
// 缩进档位用全角空格而非半角：markdown 里行首半角空格攒满 4 个（Tab 两下）
// 整行会被解析成缩进代码块，粗体/斜体/行内码装饰全灭；全角空格不是 markdown
// 空白字符，攒多少都不触发，中文段首缩进的排版惯例本来就是"空两格"。
// 读视图同样不受影响：U+3000 非 ASCII 空白，HTML 不折叠，原样落地
const INDENT_UNIT = '　　';

// 选中区覆盖到的行（去重，单光标即光标所在行）
const selectedLines = (state) => {
  const lines = [];
  const seen = new Set();
  for (const range of state.selection.ranges) {
    const from = state.doc.lineAt(range.from).number;
    const to = state.doc.lineAt(range.to).number;
    for (let n = from; n <= to; n++) {
      if (!seen.has(n)) { seen.add(n); lines.push(state.doc.line(n)); }
    }
  }
  return lines;
};

const indentSelection = ({ state, dispatch }) => {
  if (state.readOnly) return false;
  const multi = state.selection.ranges.some((r) =>
    state.doc.lineAt(r.from).number !== state.doc.lineAt(r.to).number);
  const changes = [];
  for (const line of selectedLines(state)) {
    if (multi && !line.text) continue; // 多行框选时空行不塞缩进
    changes.push({ from: line.from, insert: INDENT_UNIT });
  }
  if (!changes.length) return false;
  dispatch(state.update({ changes }, { userEvent: 'input.indent' }));
  return true;
};

const outdentSelection = ({ state, dispatch }) => {
  if (state.readOnly) return false;
  const changes = [];
  for (const line of selectedLines(state)) {
    // 一档 = 两全角；之前用半角空格攒下的旧档按 ≤4 半角退
    const m = /^(　{1,2}| {1,4})/.exec(line.text);
    if (m) changes.push({ from: line.from, to: line.from + m[0].length });
  }
  if (changes.length) dispatch(state.update({ changes }, { userEvent: 'delete.dedent' }));
  // 没得退也吞键：Shift+Tab 不该把焦点甩出编辑器
  return true;
};

// —— 独立图片行的两步删除（用户定档 2026-10-08） ——
// 独立行不进光标，删除只能从邻行发起，且是"先回落，再删除"两步：
//   独立成行的 ⟦img:x⟧
//   ① 上一行行尾 Delete（或下一行行首 Backspace）→ 图片向前（上）并进邻行
//      末尾，块图回落成徽章（= 撤销"独立"这件事，而不是直接抹掉）
//   ② 再按一次 → 标记本身被删（光标就贴在标记旁，走默认删除即可）
// 拦下默认键是因为内核的"删换行=合并两行"不给分隔空格，标记会黏在文字
// 上（文字⟦img:x⟧），且不保证稳定
const collapseImgLineNeighbor = (view, dir) => {
  const state = view.state;
  const head = state.selection.main.head;
  if (state.selection.ranges.some((r) => !r.empty)) return false; // 有选区交回默认
  const line = state.doc.lineAt(head);
  const targetNo = line.number + dir;
  if (targetNo < 1 || targetNo > state.doc.lines) return false;
  const target = state.doc.line(targetNo);
  if (!IMG_LINE_RE.test(target.text.trim())) return false;
  // 位置校验：Delete 要求光标在本行行尾；Backspace 要求光标在下一行行首
  if (dir > 0 && head !== line.to) return false;
  if (dir < 0 && head !== line.from) return false;
  // 标记文本取整行 trim：早期版本给独立行垫过空格并已存库（" ⟦img:x⟧ "），
  // 合并时若原样带上就会多出一个空格（"文字  ⟦img:x⟧" 两个空格的现场）
  const marker = target.text.trim();
  if (dir > 0) {
    // 图片行并进上一行末尾：整条图片行换成干净标记（不加空格——pre-wrap
    // 下空格显形且让删除多按一次）。独立行降级成行内引用（块图回落成徽章）
    const from = line.to;   // 上一行行尾 = 换行符前
    const to = target.to;   // 图片行行尾（整行覆盖，旧标记一并吃掉）
    const insert = marker;
    const caret = from + insert.length;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: caret, head: caret },
      userEvent: 'delete',
    });
  } else {
    // 下一行行首 Backspace：同上，标记并到下一行行首（视觉上图片往下归位）
    const from = target.from;  // 图片行行首（整行覆盖）
    const to = line.from;      // 下一行行首 = 换行符后
    const insert = marker;
    const caret = from + insert.length;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: caret, head: caret },
      userEvent: 'delete',
    });
  }
  return true;
};

const imgDeleteKeymap = keymap.of([
  { key: 'Delete', run: (v) => collapseImgLineNeighbor(v, 1) },
  { key: 'Backspace', run: (v) => collapseImgLineNeighbor(v, -1) },
]);

/**
 * 创建 plove 即时渲染编辑器实例
 * @param {Object} options
 * @param {HTMLElement} options.parent 挂载的目标父容器
 * @param {string} options.initialContent 初始文本内容
 * @param {Function} options.onChange 内容改变时的回调 (newContent: string) => void
 * @returns {EditorView}
 */

export function createPloveEditor({ parent, initialContent, onChange }) {
  const state = EditorState.create({
    // 载入即矫正：伪空格洗净（U+00A0 一类会让 ## 标题哑掉）。
    // 收尾换行：行内引用的块图挂在「该行之后」，文档末尾没有下一行就无处
    // 安放（图片在最后一行时整张图渲染不出来）
    doc: (initialContent || '')
      .replace(IMPOSTER_SPACE_RE, ' ')
      .replace(/[^\n]$/, (m) => `${m}\n`),
    extensions: [
      markdown({ base: markdownLanguage }),
      history(),
      // 事件层拦截（transactionFilter 数组规格按事务前旧文档坐标解析，不能用）：
      // · paste：图片数据走上传管线；站内复制链（私有层带名字序）还原 ⟦img:⟧；
      //   外来 U+FFFC 无映射直接丢弃；伪空格照旧就地洗掉
      // · drop：图片文件拖入 → 上传管线，落点按鼠标坐标
      // · copy/cut：选区含图片标记时文本层兑换成 U+FFFC + 私有层带名字
      EditorView.domEventHandlers({
        paste: (event, view) => {
          const clipboard = event.clipboardData;
          // 1. 图片数据（截图 / 复制图片文件）→ 上传管线
          const imageItem = clipboard?.items
            ? [...clipboard.items].find((item) => item.type.startsWith('image/'))
            : null;
          if (imageItem) {
            const file = imageItem.getAsFile();
            if (file) {
              event.preventDefault();
              uploadPloveImage(view, file);
              return true;
            }
          }
          if (!clipboard) return false;
          // 2. 站内复制链：私有层带图片名原序表，按 FFFC 出现次序还原标记
          const privateImgs = clipboard.getData(IMG_PRIVATE_FLAVOR);
          if (privateImgs) {
            try {
              const names = JSON.parse(privateImgs);
              if (Array.isArray(names) && names.length) {
                const plain = clipboard.getData('text/plain') || '';
                let restored = '';
                let cursor = 0;
                for (const ch of plain) {
                  if (ch === '\uFFFC') {
                    const name = names[cursor];
                    cursor += 1;
                    restored += name ? `⟦img:${name}⟧` : '';
                  } else {
                    restored += ch;
                  }
                }
                event.preventDefault();
                view.dispatch(view.state.replaceSelection(restored), { userEvent: 'input.paste' });
                return true;
              }
            } catch {
              // 私有层坏了按普通文本走
            }
          }
          const text = clipboard.getData('text/plain');
          if (!text) return false;
          // 3. 外来 U+FFFC（其他应用复制出的对象符）无映射，丢弃防污染文档
          const withoutObjects = text.replace(/\uFFFC/g, '');
          const clean = withoutObjects.replace(IMPOSTER_SPACE_RE, ' ');
          if (clean === text) return false; // 干净内容走默认粘贴路径
          event.preventDefault();
          view.dispatch(view.state.replaceSelection(clean), { userEvent: 'input.paste' });
          return true;
        },
        drop: (event, view) => {
          const files = event.dataTransfer?.files;
          if (!files || !files.length) return false;
          const file = [...files].find((f) => f.type.startsWith('image/'));
          if (!file) return false;
          event.preventDefault();
          const pos = view.posAtCoords({ x: event.clientX, y: event.clientY })
            ?? view.state.selection.main.head;
          uploadPloveImage(view, file, pos);
          return true;
        },
        copy: (event, view) => copyWithImageMask(event, view, false),
        cut: (event, view) => copyWithImageMask(event, view, true),
      }),
      // 不挂 drawSelection——其自绘选区图层在本内核下矩形错位（底部残块根源），
      // 选区交给浏览器原生绘制，永远贴在文字上
      EditorView.lineWrapping,
      // 图片行整行删除优先于默认键（默认键会把独立行合并成行内引用）
      imgDeleteKeymap,
      keymap.of([
        // Tab/Shift-Tab = 选中行（无选区即光标行）段首缩进/反缩进——代码编辑器
        // 习惯。不绑的话 Tab 落回浏览器默认：焦点跳出编辑器去轮转页面按钮
        { key: 'Tab', run: indentSelection, shift: outdentSelection },
        ...defaultKeymap,
        ...historyKeymap
      ]),
      tokenPlugin,
      spoilerPlugin,
      imagePlugin,
      imageBlockField,
      uploadPlaceholderField,
      // 块图与占位是原子区：光标进不去、方向键整块跳过
      EditorView.atomicRanges.of((view) => {
        const field = view.state.field(imageBlockField, false);
        return field || Decoration.none;
      }),
      EditorView.updateListener.of((update) => {
        if (update.docChanged && typeof onChange === 'function') {
          onChange(update.state.doc.toString());
        }
      })
    ]
  });

  const view = new EditorView({ state, parent });
  return view;
}
