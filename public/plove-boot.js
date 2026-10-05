// plove 开场收尾：data-autoplay 的遮罩在 head 期自演，但本页没有页面 bundle
// 接管消散——这里补上。星野由布景脚本在 DOMContentLoaded 挂好，window load 后
// 再驻留 900ms（与登录页开演节奏一致）即消散。diagnostic=static 时不演也不散
// （与 loading-overlay 的跳过条件对齐，避免在静态对照模式自己开一场）
(() => {
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') return;
  const boot = () => {
    const overlay = window.LoadingOverlay?.play(); // 幂等：返回存活中的遮罩
    if (!overlay) return;
    const release = () => setTimeout(() => overlay.dissolve(), 900);
    if (document.readyState === 'complete') release();
    else window.addEventListener('load', release, { once: true });
  };

  const setupAccordion = () => {
    const pane = document.getElementById('plove-main');
    const header = document.getElementById('plove-header');
    if (!pane || !header) return;

    const toggle = () => {
      const isExpanded = pane.getAttribute('data-expanded') === 'true';
      const nextState = !isExpanded;
      pane.setAttribute('data-expanded', String(nextState));
      header.setAttribute('aria-expanded', String(nextState));
    };

    header.addEventListener('click', (e) => {
      // 若点击的是编辑切换按钮，不触发折叠切换
      if (e.target.closest('#plove-edit-toggle')) return;
      toggle();
    });

    header.addEventListener('keydown', (e) => {
      if ((e.key === 'Enter' || e.key === ' ') && !e.target.closest('#plove-edit-toggle')) {
        e.preventDefault();
        toggle();
      }
    });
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
    if (!rawText) return '<p class="plove-empty-hint">暂无内容</p>';
    const lines = rawText.split('\n');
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

      paraLines.push(parseInline(escapeHtml(line)));
    }
    flushParagraph();

    return result.join('\n');
  };

  // 全局剧透黑块揭晓切换交互。框选复制松手也会派发 click——此刻选区仍
  // 非折叠，这次点击只是框选收尾，不能当"点击恢复隐藏"把剧透翻回去
  document.addEventListener('click', (e) => {
    const spoiler = e.target.closest('.plove-spoiler');
    if (!spoiler) return;
    const sel = document.getSelection();
    if (sel.rangeCount > 0 && !sel.isCollapsed) return;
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

  // ================= 内容加载与 Obsidian 行级原地编辑 =================
  const initPloveContent = async () => {
    const article = document.getElementById('plove-article-view');
    const bodyInner = document.getElementById('plove-body-inner');
    if (!article || !bodyInner) return;

    let content = '';
    let canEdit = false;

    try {
      const res = await fetch('/api/plove/content');
      if (res.ok) {
        const data = await res.json();
        content = data.content || '';
        canEdit = Boolean(data.can_edit);
      }
    } catch (e) {
      console.warn('获取中枢台文档失败', e);
    }

    // 核心文本内容状态与脏检查基准
    let currentContent = content || '# 欢迎来到『绘妄』酒馆\n这是中枢台前言。支持 **粗体**、*斜体*，以及 ||剧透黑块||。';
    let lastSavedContent = currentContent;
    let isEditMode = false;
    let editorView = null;

    const editorMount = document.getElementById('plove-editor-mount');

    // 渲染只读静态 HTML（显隐全走类切换，CSP 禁内联 style）
    const renderReadOnly = () => {
      article.innerHTML = renderDiscordMarkdown(currentContent);
      article.classList.remove('is-hidden');
      if (editorMount) {
        editorMount.classList.remove('is-active');
        editorMount.innerHTML = '';
      }
    };

    // 云端静默自动保存调度器（带脏检查）
    let saveTimer = null;
    let syncDot = null;
    let syncText = null;

    const triggerSave = (newContent) => {
      if (!canEdit) return;
      if (newContent === lastSavedContent) return; // 脏检查：未改动不发送

      if (syncDot) {
        syncDot.classList.add('is-syncing');
        if (syncText) syncText.textContent = '同步中...';
      }
      clearTimeout(saveTimer);
      saveTimer = setTimeout(async () => {
        try {
          const saveRes = await fetch('/api/plove/content', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ content: newContent }),
          });
          if (saveRes.ok) {
            lastSavedContent = newContent;
            if (syncDot) {
              syncDot.classList.remove('is-syncing');
              if (syncText) syncText.textContent = '云端已同步';
            }
          }
        } catch (err) {
          if (syncDot) {
            syncDot.classList.remove('is-syncing');
            if (syncText) syncText.textContent = '未保存';
          }
        }
      }, 600);
    };

    // 切换到编辑器（仅限管理员按需动态加载）
    const activateEditor = async () => {
      try {
        // 动态引入：普通访客永远不触发该请求。导入完成前只读视图保持原样——
        // 若先清空挂载位再等网络，面板会塌成只剩同步徽标再弹回（进编辑闪一下的根源）；
        // 类切换与内核构建在同一同步段完成，中间不产生空帧
        const { createPloveEditor } = await import('/assets/plove-live-preview.js');
        article.classList.add('is-hidden');
        if (editorMount) {
          editorMount.classList.add('is-active');
          editorMount.innerHTML = '';
        }
        editorView = createPloveEditor({
          parent: editorMount,
          initialContent: currentContent,
          onChange: (val) => {
            currentContent = val;
            triggerSave(val);
          }
        });
        editorView.focus();
      } catch (err) {
        console.error('动态加载即时预览内核失败:', err);
        renderReadOnly();
      }
    };

    // 退出编辑器
    const deactivateEditor = () => {
      if (editorView) {
        currentContent = editorView.state.doc.toString();
        editorView.destroy();
        editorView = null;
      }
      renderReadOnly();
    };

    // 仅管理员：在指示箭头左侧注入专属铅笔按钮
    if (canEdit) {
      const headerRight = document.getElementById('plove-header-right');
      const indicator = headerRight?.querySelector('.plove-collapse-indicator');
      if (headerRight && indicator && !document.getElementById('plove-edit-toggle')) {
        const editBtn = document.createElement('button');
        editBtn.className = 'plove-edit-btn';
        editBtn.id = 'plove-edit-toggle';
        editBtn.type = 'button';
        editBtn.setAttribute('aria-label', '编辑文档');
        editBtn.title = '编辑文档';
        editBtn.innerHTML = `
          <svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
            <path d="M11.5 2.5a1.414 1.414 0 0 1 2 2L4.5 13.5 1.5 14.5l1-3 9-9z"></path>
          </svg>
        `;

        editBtn.addEventListener('click', async (e) => {
          e.stopPropagation();
          const pane = document.getElementById('plove-main');
          const header = document.getElementById('plove-header');
          if (pane && pane.getAttribute('data-expanded') !== 'true') {
            pane.setAttribute('data-expanded', 'true');
            if (header) header.setAttribute('aria-expanded', 'true');
          }
          isEditMode = !isEditMode;
          editBtn.classList.toggle('is-active', isEditMode);
          editBtn.setAttribute('title', isEditMode ? '完成编辑' : '编辑文档');
          editBtn.setAttribute('aria-label', isEditMode ? '完成编辑' : '编辑文档');

          if (isEditMode) {
            await activateEditor();
          } else {
            deactivateEditor();
          }
        });

        headerRight.insertBefore(editBtn, indicator);
      }
    }

    renderReadOnly();

    // 面板底收尾行：管理员是同步呼吸徽标；访客没有徽标，补一条等高空行，
    // 两边底边距节奏一致（内容都不贴死面板底缘）
    if (canEdit && !document.getElementById('plove-sync-badge')) {
      const badge = document.createElement('div');
      badge.className = 'plove-sync-badge';
      badge.id = 'plove-sync-badge';
      badge.innerHTML = `
        <span class="plove-sync-dot"></span>
        <span class="plove-sync-text">云端已同步</span>
      `;
      bodyInner.appendChild(badge);
      syncDot = badge.querySelector('.plove-sync-dot');
      syncText = badge.querySelector('.plove-sync-text');
    } else if (!canEdit && !document.getElementById('plove-bottom-spacer')) {
      const spacer = document.createElement('div');
      spacer.className = 'plove-bottom-spacer';
      spacer.id = 'plove-bottom-spacer';
      spacer.setAttribute('aria-hidden', 'true');
      bodyInner.appendChild(spacer);
    }

    // 管理员预温编辑内核（import 本身有模块缓存，activateEditor 里拿到的是同一份）：
    // 首次点铅笔不再等 1.1MB 的 cm-core.js 现场下载；普通访客不触发该请求
    if (canEdit) {
      import('/assets/plove-live-preview.js').catch(() => {});
    }
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => {
      boot();
      setupAccordion();
      setupIdentity();
      initPloveContent();
    }, { once: true });
  } else {
    boot();
    setupAccordion();
    setupIdentity();
    initPloveContent();
  }
})();
