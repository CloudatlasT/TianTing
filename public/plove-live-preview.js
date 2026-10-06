// plove-live-preview.js — plove 编辑器的即时渲染内核（Obsidian 式 Live Preview）
// 依赖：/assets/vendor/cm-core.js（手搓单文件 CM6 内核）
console.info('[plove] 编辑器内核已加载 20261006s');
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
 * 创建 plove 即时渲染编辑器实例
 * @param {Object} options
 * @param {HTMLElement} options.parent 挂载的目标父容器
 * @param {string} options.initialContent 初始文本内容
 * @param {Function} options.onChange 内容改变时的回调 (newContent: string) => void
 * @returns {EditorView}
 */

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

export function createPloveEditor({ parent, initialContent, onChange }) {
  const state = EditorState.create({
    // 载入即矫正：存量内容里的伪空格不再让标题哑掉（首次编辑保存时顺带洗净入库）
    doc: (initialContent || '').replace(IMPOSTER_SPACE_RE, ' '),
    extensions: [
      markdown({ base: markdownLanguage }),
      history(),
      // 粘贴层拦截：伪空格在进文档之前就地洗掉。放在事件层而不是事务矫正器，
      // 是因为本内核的 transactionFilter 数组规格按事务前旧文档坐标解析，
      // 追加矫正事务会错位
      EditorView.domEventHandlers({
        paste: (event, view) => {
          const text = event.clipboardData?.getData('text/plain');
          if (!text) return false;
          const clean = text.replace(IMPOSTER_SPACE_RE, ' ');
          if (clean === text) return false; // 干净内容走默认粘贴路径
          event.preventDefault();
          view.dispatch(view.state.replaceSelection(clean), { userEvent: 'input.paste' });
          return true;
        }
      }),
      // 不挂 drawSelection——其自绘选区图层在本内核下矩形错位（底部残块根源），
      // 选区交给浏览器原生绘制，永远贴在文字上
      EditorView.lineWrapping,
      keymap.of([
        // Tab/Shift-Tab = 选中行（无选区即光标行）段首缩进/反缩进——代码编辑器
        // 习惯。不绑的话 Tab 落回浏览器默认：焦点跳出编辑器去轮转页面按钮
        { key: 'Tab', run: indentSelection, shift: outdentSelection },
        ...defaultKeymap,
        ...historyKeymap
      ]),
      tokenPlugin,
      spoilerPlugin,
      EditorView.updateListener.of((update) => {
        if (update.docChanged && typeof onChange === 'function') {
          onChange(update.state.doc.toString());
        }
      })
    ]
  });

  return new EditorView({ state, parent });
}
