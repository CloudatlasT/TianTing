// plove 开场收尾：data-autoplay 的遮罩在 head 期自演，但本页没有页面 bundle
// 接管消散——这里补上。星野由布景脚本在 DOMContentLoaded 挂好，window load 后
// 再驻留 900ms（与登录页开演节奏一致）即消散。diagnostic=static 时不演也不散
// （与 loading-overlay 的跳过条件对齐，避免在静态对照模式自己开一场）
// 版本号日志：F12 控制台核对这行，确认浏览器跑的不是旧缓存的会话
console.info('[plove] 资产版本 20261006s（boot + 编辑器内核同版）');

(() => {
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') return;
  const boot = () => {
    const overlay = window.LoadingOverlay?.play(); // 幂等：返回存活中的遮罩
    if (!overlay) return;
    const release = () => setTimeout(() => overlay.dissolve(), 900);
    if (document.readyState === 'complete') release();
    else window.addEventListener('load', release, { once: true });
  };

  // 左下角身份角标：名字与动作分离——名字纯展示，动作（登录/退出登录）
  // 是唯一可点项。HTML 预置未登录缺省，这里查明登录态后改写；查明前点击按未登录处理
  const setupIdentity = () => {
    const nameEl = document.getElementById('plove-identity-name');
    const actionEl = document.getElementById('plove-identity-action');
    if (!nameEl || !actionEl) return;
    let username = null;

    actionEl.addEventListener('click', async () => {
      if (!username) {
        location.href = '/login';
        return;
      }
      try {
        await fetch('/api/auth/logout', {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: '{}',
          signal: AbortSignal.timeout(10000),
        });
      } catch (e) {
        // 网络失败也按已退出处理：会话态以服务端为准
      }
      location.reload(); // 留在本页变回「过路人 · 登录」
    });

    fetch('/api/auth/me', { credentials: 'same-origin', signal: AbortSignal.timeout(10000) })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        username = data?.user?.username || null;
        if (username) {
          nameEl.textContent = username;
          actionEl.textContent = '退出登录';
        }
      })
      .catch(() => {});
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
      .replace(/`([^`]+)`/g, '<code class="plove-code">$1</code>')
      // 剧透黑块: ||text||
      .replace(/\|\|([^|]+)\|\|/g, '<span class="plove-spoiler" role="button" tabindex="0" data-revealed="false" title="点击查看剧透">$1</span>')
      // 粗体: **text**
      .replace(/\*\*([^*]+)\*\*/g, '<strong class="plove-bold">$1</strong>')
      // 斜体: *text*
      .replace(/\*([^*]+)\*/g, '<em class="plove-italic">$1</em>')
      // 删除线: ~~text~~
      .replace(/~~([^~]+)~~/g, '<del class="plove-strike">$1</del>');
  };

  const renderDiscordMarkdown = (rawText) => {
    // 空内容不落占位行：进编辑模式占位消失会带来整高跳变，且"暂无内容"
    // 本身多余（空就是空）；:empty 让读视图直接收拢
    if (!rawText) return '';
    // 伪空格先行矫正（与编辑器同规）：U+00A0 一类在 markdown 里不算空白，
    // 跟在 ## 后面整行标题就哑掉，肉眼却与普通空格无异；读视图按普通空格解读
    const lines = rawText.replace(/[\u00A0\u2000-\u200A\u202F\u205F]/g, ' ').split('\n');
    const result = [];
    let paraLines = [];

    const flushParagraph = () => {
      if (paraLines.length > 0) {
        result.push(`<p class="plove-p">${paraLines.join('<br>')}</p>`);
        paraLines = [];
      }
    };

    for (let line of lines) {
      const trimmed = line.trim();
      if (!trimmed) {
        flushParagraph();
        // 空行逐行落地成真实空行（仅空格的行同样算空行）：所见即所得，
        // 编辑器里有几个空行读视图就落几个，不再折叠成一段
        result.push('<p class="plove-p plove-blank" aria-hidden="true">&nbsp;</p>');
        continue;
      }

      if (line.startsWith('### ')) {
        flushParagraph();
        result.push(`<h3 class="plove-h3">${parseInline(escapeHtml(line.slice(4)))}</h3>`);
        continue;
      }
      if (line.startsWith('## ')) {
        flushParagraph();
        result.push(`<h2 class="plove-h2">${parseInline(escapeHtml(line.slice(3)))}</h2>`);
        continue;
      }
      if (line.startsWith('# ')) {
        flushParagraph();
        result.push(`<h1 class="plove-h1">${parseInline(escapeHtml(line.slice(2)))}</h1>`);
        continue;
      }

      // 无序列表："- " 起手的行渲染成 · 圆点行（通用惯例：光杆 "-" 也是
      // 空条目，点照常立住），行内语法照常生效
      if (trimmed === '-' || trimmed.startsWith('- ')) {
        flushParagraph();
        const item = trimmed === '-' ? '' : parseInline(escapeHtml(trimmed.slice(2).replace(/^\s+/, '')));
        result.push(
          `<p class="plove-li"><span class="plove-li-dot" aria-hidden="true">·</span>${item}</p>`,
        );
        continue;
      }

      // 行首缩进落成 &nbsp;：HTML 默认折叠行首空白，Tab 缩进一到读视图就被
      // 吃光；逐个空格兑换成不折叠空格，推进量所见即所得
      paraLines.push(
        parseInline(escapeHtml(line).replace(/^ +/, (m) => '&nbsp;'.repeat(m.length)))
      );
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
    const spoiler = e.target.closest('.plove-spoiler');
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
    if ((e.key === 'Enter' || e.key === ' ') && e.target.classList?.contains('plove-spoiler')) {
      e.preventDefault();
      const isRevealed = e.target.getAttribute('data-revealed') === 'true';
      e.target.setAttribute('data-revealed', String(!isRevealed));
    }
  });

  // 原生右键菜单退场：右键交互以后走自研菜单（暂未提供前，右键不响应）
  document.addEventListener('contextmenu', (e) => e.preventDefault());

  // —— 涂抹点灯 × 触屏滚动仲裁 ——
  // 星野的涂抹点灯（login-background.js）靠 pointermove 连续喂点亮；触屏上
  // 竖直拖动会被 .plove-layout 的 pan-y 滚动裁决抢走（pointercancel 掐断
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
  const PLOVE_SCROLL_ZONES = '.plove-pane, .plove-add-pane, .plove-sync-badge, .plove-identity, .theme-toggle';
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
    if (e.target.closest('.plove-spoiler')) {
      e.preventDefault();
      if (e.detail >= 2) e.stopPropagation();
      return;
    }
    // 编辑器里整行选择是 CodeMirror 自己按 detail>=3 实现的，
    // 必须连事件一起拦下不让它看见。单击定位、双击选词不受影响
    if (e.detail >= 3 && e.target.closest('.plove-article-view, .cm-editor')) {
      e.preventDefault();
      e.stopPropagation();
    }
  }, true);

  // ================= 栏目化中枢台：渲染 / 手风琴 / 全局编辑模式 =================
  // 一个栏目 = 一张玻璃卡（标题 + 副标题 + 可折叠正文）。编辑模式是全局开关：
  // 所有栏目同时进编辑器、标题副标题就地成输入框、卡列尾部亮出"添加下一栏目"
  const initPloveContent = async () => {
    const layout = document.getElementById('plove-layout');
    if (!layout) return;

    let canEdit = false;
    let rawSections = [];
    try {
      const res = await fetch('/api/plove/content', {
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
    const sectionStates = [];
    let editorModule = null; // 编辑内核模块（import 一次，全栏目共用）
    let pendingSaves = 0;
    let lastSaveFailed = false;
    let syncDot = null;
    let syncText = null;

    const setBadge = (text, syncing) => {
      if (!syncDot) return;
      syncDot.classList.toggle('is-syncing', syncing);
      if (syncText) syncText.textContent = text;
    };

    const snapshotOf = (section) => ({
      title: section.title,
      subtitle: section.subtitle,
      content: section.content,
    });

    const sameSnapshot = (a, b) =>
      a.title === b.title && a.subtitle === b.subtitle && a.content === b.content;

    // 云端静默自动保存（每栏目独立防抖；新栏目首存由服务端发真实 id）。
    // pendingSaves 记「排队中的请求」数：防抖重排不计重（clearTimeout 吞掉
    // 的那次不会再来，重复 +1 会让计数永远回不到 0——"同步中"焊死的根源）
    const scheduleSave = (section) => {
      if (!canEdit) return;
      const snapshot = snapshotOf(section);
      if (section.lastSaved && sameSnapshot(section.lastSaved, snapshot)) return; // 脏检查

      if (!section.saveQueued) {
        if (pendingSaves === 0) setBadge('同步中...', true);
        pendingSaves += 1;
        section.saveQueued = true;
      }
      clearTimeout(section.saveTimer);
      section.saveTimer = setTimeout(async () => {
        try {
          const res = await fetch('/api/plove/content', {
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
            }),
            signal: AbortSignal.timeout(10000),
          });
          if (res.ok) {
            const data = await res.json();
            if (typeof data.id === 'string') section.id = data.id;
            section.lastSaved = snapshot;
            lastSaveFailed = false;
          } else {
            lastSaveFailed = true;
          }
        } catch (err) {
          lastSaveFailed = true;
        }
        pendingSaves -= 1;
        section.saveQueued = false;
        if (pendingSaves === 0) setBadge(lastSaveFailed ? '未保存' : '云端已同步', false);
        // 请求飞行期间的再编辑不会进已发出的请求体：落定后复查脏标记，
        // 没同步完就再排一轮（否则那些字要等下一次输入才会被保存）
        if (!section.lastSaved || !sameSnapshot(section.lastSaved, snapshotOf(section))) {
          scheduleSave(section);
        }
      }, 600);
    };

    // 手风琴白名单：铅笔、删除钮、拖拽手柄、标题/副标题输入框不是折叠开关
    const isHeaderWidget = (target) =>
      target.closest('.plove-edit-btn, .plove-delete-btn, .plove-drag-handle, .plove-title-input, .plove-subtitle-input');

    // 展开一栏时，若正文会长出视口下缘（最底下一栏最明显），钉底跟到
    // 展开过渡（0.7s）走完：新长出来的正文直接铺在眼前，不用再手动滚。
    // 生长量用收起态 body-inner 的 scrollHeight 预估——内容高度早已在
    // 那里挂着，0 高盒子也能量出来；估多了顶多钉到底，不会滚过头
    const revealGrowth = (section) => {
      const paneBottom = section.els.pane.getBoundingClientRect().bottom;
      const viewBottom = layout.getBoundingClientRect().bottom;
      if (paneBottom + section.els.bodyInner.scrollHeight > viewBottom - 2) {
        pinLayoutBottom(600); // 盖过 0.5s 展开过渡
      }
    };

    // 折叠/展开：高度帽（max-height）不与 0fr 折叠轨道打架，可以一直挂在
    // 内联样式上——折叠动画从帽值高度直接平滑压到 0，不会先弹回完整尺寸
    const togglePane = (section) => {
      const next = section.els.pane.dataset.expanded !== 'true';
      section.els.pane.dataset.expanded = String(next);
      section.els.header.setAttribute('aria-expanded', String(next));
      if (next) revealGrowth(section);
    };
    const syncHeaderFields = (section) => {
      section.els.titleSpan.textContent = section.title || '未命名栏目';
      section.els.subtitleSpan.textContent = section.subtitle;
      if (section.els.titleInput.value !== section.title) section.els.titleInput.value = section.title;
      if (section.els.subtitleInput.value !== section.subtitle) section.els.subtitleInput.value = section.subtitle;
    };

    // 竖屏顶部的无底页标题：内容=第一个栏目的大标题（改名/拖拽换位即刷）。
    // 空标题跟展示态一样记「未命名栏目」；一个栏目都没有就留空——盒子还占着
    // 自己那 30px 星空带，卡片起点不因有无标题而跳
    const pageTitle = document.getElementById('plove-page-title');
    const syncPageTitle = () => {
      if (!pageTitle) return;
      const firstPane = layout.querySelector('.plove-pane');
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
        undoToastEl.className = 'plove-undo-toast';
        undoToastEl.setAttribute('role', 'status');
        const text = document.createElement('span');
        text.className = 'plove-undo-text';
        const btn = document.createElement('button');
        btn.className = 'plove-undo-btn';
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
        id: snapshot.id ?? null, title: snapshot.title, subtitle: snapshot.subtitle, content: snapshot.content,
        lastSaved: null, saveTimer: null, editorView: null, els: null,
        isEditing: false, editPending: false,
      };
      section.lastSaved = snapshotOf(section);
      sectionStates.splice(index, 0, section);
      const nextPane = sectionStates[index + 1]?.els?.pane ?? tailRow;
      layout.insertBefore(makePane(section), nextPane);
      renderSectionReadOnly(section);
      syncEditButtons();
      syncPageTitle();
      const createFallback = () => {
        fetch('/api/plove/content', {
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
            }
          })
          .catch(() => {});
      };
      if (!snapshot.id) {
        createFallback();
        return;
      }
      fetch('/api/plove/section/restore', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: snapshot.id, position: index }),
        signal: AbortSignal.timeout(10000),
      }).then((res) => (res.ok ? res.json() : null))
        .then((data) => {
          if (data?.ok) {
            section.lastSaved = snapshotOf(section);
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
      const snapshot = { id: section.id, title: section.title, subtitle: section.subtitle, content: section.content };
      if (section.saveTimer) {
        clearTimeout(section.saveTimer);
        section.saveTimer = null;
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
        fetch('/api/plove/section', {
          method: 'DELETE',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ id: section.id }),
          signal: AbortSignal.timeout(10000),
        }).catch(() => {});
      }
      syncEditButtons();
      syncPageTitle();
      showUndoToast(snapshot.title.trim() || '未命名栏目', () => restoreSection(snapshot, index));
    };

    const makePane = (section) => {
      const pane = document.createElement('section');
      pane.className = 'plove-pane';
      pane.dataset.expanded = 'false';

      const header = document.createElement('header');
      header.className = 'plove-header';
      header.setAttribute('role', 'button');
      header.tabIndex = 0;
      header.setAttribute('aria-expanded', 'false');

      const left = document.createElement('div');
      left.className = 'plove-header-left';
      const dragHandle = document.createElement('div');
      dragHandle.className = 'plove-drag-handle';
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
      titleSpan.className = 'plove-title';
      titleSpan.textContent = section.title || '未命名栏目';
      const titleInput = document.createElement('input');
      titleInput.className = 'plove-title-input';
      titleInput.type = 'text';
      titleInput.maxLength = 100;
      titleInput.placeholder = '栏目标题';
      titleInput.value = section.title;
      left.append(dragHandle, titleSpan, titleInput);

      const center = document.createElement('div');
      center.className = 'plove-header-center';
      const subtitleSpan = document.createElement('span');
      subtitleSpan.className = 'plove-subtitle';
      subtitleSpan.textContent = section.subtitle;
      const subtitleInput = document.createElement('input');
      subtitleInput.className = 'plove-subtitle-input';
      subtitleInput.type = 'text';
      subtitleInput.maxLength = 100;
      subtitleInput.placeholder = '副标题';
      subtitleInput.value = section.subtitle;
      center.append(subtitleSpan, subtitleInput);

      const right = document.createElement('div');
      right.className = 'plove-header-right';

      let editBtn = null;
      let deleteBtn = null;
      if (canEdit) {
        // 删除钮藏在铅笔底下（DOM 在前、绘制在下）：铅笔被向左拽出才露脸，
        // absolute 定位不挤中线。纯展示引子，落删只认铅笔的拽放手势
        deleteBtn = document.createElement('button');
        deleteBtn.className = 'plove-delete-btn';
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
        editBtn.className = 'plove-edit-btn';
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
      indicator.className = 'plove-collapse-indicator';
      indicator.setAttribute('aria-hidden', 'true');
      indicator.innerHTML = `
        <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <polyline points="4 6 8 10 12 6"></polyline>
        </svg>
      `;
      right.appendChild(indicator);

      header.append(left, center, right);

      const body = document.createElement('div');
      body.className = 'plove-body';
      const bodyInner = document.createElement('div');
      bodyInner.className = 'plove-body-inner';
      const article = document.createElement('article');
      article.className = 'plove-article-view';
      const editorMount = document.createElement('div');
      editorMount.className = 'plove-editor-mount';
      bodyInner.append(article, editorMount);
      const resizeGrip = document.createElement('div');
      resizeGrip.className = 'plove-resize-grip';
      resizeGrip.title = '拖动调整正文区高度（双击复位）';
      body.append(bodyInner, resizeGrip);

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
          scheduleSave(section);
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
      section.els.article.innerHTML = renderDiscordMarkdown(section.content);
      section.els.article.classList.remove('is-hidden');
      section.els.editorMount.classList.remove('is-active');
      section.els.editorMount.innerHTML = '';
    };

    const mountSectionEditor = (section) => {
      section.els.article.classList.add('is-hidden');
      section.els.editorMount.classList.add('is-active');
      section.els.editorMount.innerHTML = '';
      section.editorView = editorModule.createPloveEditor({
        parent: section.els.editorMount,
        initialContent: section.content,
        onChange: (val) => {
          section.content = val;
          scheduleSave(section);
        },
      });
    };

    const isAnyEditing = () => sectionStates.some((s) => s.isEditing);

    // 添加框退场定时器：is-vanishing 挂 320ms 后摘除（样式见 plove.css）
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
      // 进出编辑模式会增/撤"添加下一栏目"这条占位行：原本贴着列底的话，
      // 变化就发生在眼前——钉底跟一拍；在画面外则不打扰
      const wasAtBottom = layout.scrollTop >= layout.scrollHeight - layout.clientHeight - 2;
      layout.classList.toggle('is-editing', editing);
      if (canEdit && wasAtBottom) pinLayoutBottom(400); // 占位瞬切+0.35s 渐显，钉一拍就够
    };

    // 按栏目开关编辑：铅笔只动本栏，不自动展开；多栏可各自在编
    const setSectionEditing = async (section, on) => {
      if (section.editPending || section.isEditing === on) return;
      section.editPending = true;
      try {
        if (on) {
          if (!editorModule) {
            editorModule = await import('/assets/plove-live-preview.js?v=20261006s');
          }
          section.isEditing = true;
          section.els.pane.classList.add('is-editing');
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
          renderSectionReadOnly(section);
        }
      } catch (err) {
        console.error('动态加载即时预览内核失败:', err);
        section.isEditing = false;
        section.els.pane.classList.remove('is-editing');
        renderSectionReadOnly(section);
      }
      section.editPending = false;
      syncEditButtons();
    };

    // —— 拖拽排序：手柄按住拖动，越过邻栏中线即换位（邻栏 FLIP 补间），松手落库 ——
    const domPanes = () => [...layout.querySelectorAll('.plove-pane')];
    const domIndexOf = (section) => domPanes().indexOf(section.els.pane);

    const persistOrder = () => {
      if (!canEdit) return;
      const ids = domPanes()
        .map((pane) => sectionStates.find((s) => s.els.pane === pane))
        .filter((s) => s && s.id)
        .map((s) => s.id);
      fetch('/api/plove/reorder', {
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
        if (e.target.closest('.plove-edit-btn, .plove-delete-btn, .plove-title-input, .plove-subtitle-input')) return;
        e.preventDefault(); // 按住标题栏别变成框选/原生拖拽
        const pane = section.els.pane;
        const pointerId = e.pointerId;
        const startY = e.clientY;
        let suppressClick = false;

        // 布局快照：tops 是槽位几何——按索引固定、不随元素走（相邻换位只让
        // 两个槽位互换占用者，其余槽位坐标纹丝不动）；els/hs 是各槽位上的
        // 元素与其高度，换位时才交换。事件路径上零布局读取；且必须走 offset
        // 链——getBoundingClientRect 会被进行中的 transform 污染（"吸附"病根）
        const GAP = 12; // 卡列缝，与 .plove-layout 的 gap 同数（指针领地判据的半缝容差用）
        let els = domPanes();
        let tops = els.map((p) => p.offsetTop);
        let curIndex = els.indexOf(pane);
        // 指针锚定：面板顶始终跟到「指针内容坐标 - 按点」——跟手且与槽位无关，
        // 换位判据=指针落在哪个槽位的领地，高栏再高也挡不住跨越（中线判据的病根）
        const grabOffset = (e.clientY + layout.scrollTop) - tops[curIndex];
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
          const pointerY = pendingY + layout.scrollTop;
          pane.style.transform = `translateY(${pointerY - grabOffset - tops[curIndex]}px)`;
          header.setPointerCapture(pointerId);
          moved = true;
        };

        const step = () => {
          raf = null;
          const pointerY = pendingY + layout.scrollTop; // 指针在卡列内容坐标系里的位置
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
    // 只动 .plove-body-inner，标题栏高度不参与；展开态才亮出，双击复位 ——
    const attachResize = (section, grip) => {
      grip.addEventListener('pointerdown', (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const inner = section.els.bodyInner;
        const pointerId = e.pointerId;
        const startY = e.clientY;
        const startCap = parseFloat(inner.style.maxHeight) || inner.offsetHeight;
        const maxHeight = Math.max(200, window.innerHeight - 160);

        const onMove = (ev) => {
          if (ev.pointerId !== pointerId) return;
          const next = Math.min(Math.max(startCap + (ev.clientY - startY), 60), maxHeight);
          inner.classList.add('has-height-cap');
          inner.style.maxHeight = `${next}px`;
        };
        const onUp = (ev) => {
          if (ev.pointerId !== pointerId) return;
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
        section.els.bodyInner.style.maxHeight = '';
      });
    };

    // 编辑模式的"添加下一栏目"虚线框：点一下追加一栏空白栏目并就地开编，
    // 只有真正动过笔（改标题/写正文）才会落库——加了又走不留空壳行
    // 列底跟随钉：把视口压到列底并在过渡期间逐帧续钉——内容在下缘生长
    // （点"添加"/进编辑模式亮出占位行）或缩回（退出编辑模式）时，底缘
    // 始终待在原地；用户自己滚（滚轮/触摸起手）就立刻收手让位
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

    const addPane = document.createElement('button');
    addPane.type = 'button';
    addPane.className = 'plove-add-pane';
    addPane.textContent = '＋ 添加下一栏目';
    addPane.addEventListener('click', async () => {
      addPane.blur(); // 焦点留在按钮上时，之后单按 Shift 会凭空描边
      if (!canEdit) return;
      try {
        if (!editorModule) {
          editorModule = await import('/assets/plove-live-preview.js?v=20261006s');
        }
      } catch (err) {
        console.error('动态加载即时预览内核失败:', err);
        return;
      }
      const section = {
        id: null, title: '', subtitle: '', content: '',
        lastSaved: null, saveTimer: null, editorView: null, els: null,
        isEditing: false, editPending: false,
      };
      sectionStates.push(section);
      layout.insertBefore(makePane(section), tailRow);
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
    const tailRow = document.createElement('div');
    if (canEdit) {
      tailRow.className = 'plove-sync-badge';
      tailRow.innerHTML = `
        <span class="plove-sync-dot"></span>
        <span class="plove-sync-text">云端已同步</span>
      `;
      syncDot = tailRow.querySelector('.plove-sync-dot');
      syncText = tailRow.querySelector('.plove-sync-text');
    } else {
      tailRow.className = 'plove-bottom-spacer';
      tailRow.setAttribute('aria-hidden', 'true');
    }

    for (const raw of rawSections) {
      const section = {
        id: typeof raw.id === 'string' ? raw.id : null,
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
      section.lastSaved = snapshotOf(section);
      layout.append(makePane(section));
      renderSectionReadOnly(section);
      sectionStates.push(section);
    }

    layout.append(tailRow);
    if (canEdit) {
      layout.append(addPane);
      // 预温编辑内核（模块缓存共享，activateEditors 拿到的是同一份）：
      // 首次点铅笔不再等 1.1MB 的 cm-core.js 现场下载
      import('/assets/plove-live-preview.js?v=20261006s')
        .then((mod) => { editorModule = mod; })
        .catch(() => {});
    }
    syncEditButtons(); // 空库时点亮 is-empty：新建入口常驻
    syncPageTitle(); // 竖屏页顶的无底标题首次就位
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => {
      boot();
      setupIdentity();
      initPloveContent();
    }, { once: true });
  } else {
    boot();
    setupIdentity();
    initPloveContent();
  }
})();
