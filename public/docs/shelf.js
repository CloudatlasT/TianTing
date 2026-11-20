// shelf.js — 书馆场景引擎：走廊（书架侧板纵深排列）→ 聚焦（视角转到正面）
// → 书脊墙 → 翻书（交棒 docs-boot.js 的卡列层）。
// 几何真源在本文件：量视口算参数（架距/架深/正面宽），每面独立内联定位，
// 相机三参数 (θ, tx, tz) 弹簧驱动轨道 transform——聚焦就是参数插值，
// "视角转到正面"是同一场 3D 里的连续过渡。书脊墙落定后由 2D 层接管
// （preserve-3d 下 overflow 滚动不可靠），3D 面只当视觉壳。
// 与 boot.js 的协作走 window 桥（无构建工具，手改资产，全局脚本同款）：
//   本文件暴露 window.DocsLibrary.close()（卡列态回走廊）；
//   boot.js 挂 window.DocsColumnBridge.open({shelfId, sectionId})，翻书时调。

console.info('[shelf] 书馆场景 20261120a');

(() => {
  if (new URLSearchParams(location.search).get('diagnostic') === 'static') return;

  // ================= 状态 =================

  const layoutEl = document.getElementById('docs-layout');
  const pageTitle = document.getElementById('docs-page-title');
  if (!layoutEl) return;

  const state = {
    shelves: [],            // [{id, name, photo, books:[{id,title,subtitle,updated_at}]}]
    canEdit: false,
    mode: 'corridor',       // corridor | focus | reading（reading 由 boot 接管）
    focusIndex: -1,
    walk: 0,                // 走廊行进值（0..walkMax）
    dragTarget: null,       // 行进拖拽期间的目标值（松手落回 walk）
    // 相机三参数：当前值 + 速度 + 目标（弹簧推进）
    cam: { rot: 0, tx: 0, tz: 0 },
    vel: { rot: 0, tx: 0, tz: 0 },
    camTarget: { rot: 0, tx: 0, tz: 0 },
    frame: null,
    lastTime: 0,
  };

  // 几何参数（resize 重算）：架距 S / 架深 D / 正面宽 L / 侧板高 H /
  // 书架墙偏移 W（书架贴走廊右墙，侧板中心在 x = W + D/2——相机站走廊
  // 中轴看右墙，一排端面向消失点收敛成纵深斜线）
  let G = { S: 0, D: 0, H: 0, L: 0, W: 0, vertical: true };

  const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
  const omega = Math.sqrt(80); // 与 docs-boot.js 卡列引擎同一组弹簧参数

  // ================= DOM 骨架 =================

  const library = document.createElement('div');
  library.className = 'docs-library';
  library.id = 'docs-library';
  const corridor = document.createElement('div');
  corridor.className = 'docs-corridor';
  library.append(corridor);

  // 书脊墙 2D 层：聚焦落定后接管交互（滚动/拖拽/点击都在平地上做）
  const spineWall = document.createElement('div');
  spineWall.className = 'docs-shelf-face docs-spine-wall';
  spineWall.style.display = 'none';
  library.append(spineWall);

  // 行进提示（首次滑动后散去）
  const hint = document.createElement('div');
  hint.className = 'docs-library-hint';
  hint.textContent = '滑动前进 · 点书架翻面';
  library.append(hint);

  // 编辑面板（管理态）：改名 + 相片带 + 删除
  const editor = document.createElement('div');
  editor.className = 'docs-shelf-editor';
  editor.innerHTML = `
    <input type="text" class="docs-shelf-name-input" maxlength="100" placeholder="书架名">
    <div class="docs-shelf-photos"></div>
    <div class="docs-shelf-editor-actions">
      <button type="button" class="docs-shelf-del is-danger">归档书架</button>
      <button type="button" class="docs-shelf-cancel">取消</button>
      <button type="button" class="docs-shelf-save is-primary">保存</button>
    </div>`;
  library.append(editor);

  // 撤回 toast（归档架的 8 秒后悔药）
  const toast = document.createElement('div');
  toast.className = 'docs-shelf-toast';
  toast.style.display = 'none';
  library.append(toast);

  // 回书馆悬浮钮：翻书进卡列后亮出，点回走廊
  const returnBtn = document.createElement('button');
  returnBtn.type = 'button';
  returnBtn.className = 'docs-library-return is-hidden';
  returnBtn.innerHTML = `<svg viewBox="0 0 16 16" width="14" height="14" fill="none"
    stroke="currentColor" stroke-width="1.6" aria-hidden="true">
    <path d="M6 3 2 8l4 5M2 8h12" stroke-linecap="round" stroke-linejoin="round"/></svg>回书馆`;
  returnBtn.addEventListener('click', () => closeReading());
  document.body.append(returnBtn);

  layoutEl.append(library);

  // ================= 几何 =================

  const measure = () => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    G.vertical = vw <= 910; // 与 docs.css 的竖屏断点一致
    G.D = Math.round(G.vertical ? vw * 0.24 : 128);   // 架深 = 侧板宽
    G.H = Math.round(G.vertical ? vh * 0.52 : vh * 0.62); // 侧板高
    G.L = vw;                                          // 正面宽 = 视口宽
    G.W = Math.round(G.vertical ? vw * 0.22 : 240);    // 墙偏移（右墙，近架右缘留边）
    G.S = Math.round(G.L + G.D + (G.vertical ? vw * 0.08 : 80)); // 架距
  };

  // 行进上限：管理态走到"新书架"虚位正前（虚位在第 N 格）；游客止步末架
  const walkMax = () =>
    Math.max(0, (state.shelves.length - (state.canEdit ? 0 : 1)) * G.S);

  // 每面独立内联定位（世界坐标直接写，组不参与变换）：
  // 侧板贴右墙，中心 (W + D/2, 0, -iS) 法线朝相机；正面在墙面
  // x = W 平面，中心 (W, 0, -iS-L/2) 法线朝走廊中轴（朝左）
  const placeShelf = (group, index) => {
    group.style.transform = `translate3d(0, 0, ${-index * G.S}px)`;
    const side = group.querySelector('.docs-shelf-side');
    const face = group.querySelector('.docs-shelf-face-shell');
    side.style.width = `${G.D}px`;
    side.style.height = `${G.H}px`;
    side.style.transform = `translate3d(${G.W}px, ${-G.H / 2}px, 0)`;
    face.style.width = `${G.L}px`;
    face.style.height = `${window.innerHeight}px`;
    face.style.transform = `translate3d(${G.W}px, 0, ${-G.L / 2}px) rotateY(-90deg)`;
  };

  const placeAddSlot = (slot) => {
    slot.style.transform = `translate3d(0, 0, ${-state.shelves.length * G.S}px)`;
    const side = slot.querySelector('.docs-shelf-side');
    side.style.width = `${G.D}px`;
    side.style.height = Math.round(G.H * 0.72) + 'px';
    side.style.transform = `translate3d(${G.W}px, ${-G.H / 2}px, 0)`;
  };

  // ================= 相机 =================

  const corridorTarget = () => ({ rot: 0, tx: 0, tz: state.walk });
  const focusTarget = (index) => ({
    rot: 90,
    tx: -G.W, // 把右墙拉到眼前：正面（书脊墙）贴上视轴
    tz: index * G.S + G.L / 2,
  });

  // 正面壳的显隐跟相机旋转角绑定：走廊态（rot≈0）面片近乎侧对视线，
  // backface 判定在临界角不可靠（Chrome 会渲染出一条透视梯形长条）——
  // 干脆 rot<2° 整体藏掉，聚焦转动中随角度渐显
  let faceShells = [];
  const syncFaceShells = () => {
    const hidden = state.cam.rot < 2;
    const opacity = Math.min(1, state.cam.rot / 40);
    for (const face of faceShells) {
      face.style.visibility = hidden ? 'hidden' : 'visible';
      face.style.opacity = opacity;
    }
  };

  const applyCamera = () => {
    const { rot, tx, tz } = state.cam;
    corridor.style.transform = `rotateY(${rot}deg) translateX(${tx}px) translateZ(${tz}px)`;
    syncFaceShells();
  };

  const advanceAxis = (axis, vel, target, elapsed) => {
    const distance = axis - target;
    const slope = vel + omega * distance;
    const decay = Math.exp(-omega * elapsed);
    const nextValue = target + (distance + slope * elapsed) * decay;
    const nextVelocity = (slope - omega * (distance + slope * elapsed)) * decay;
    const settled =
      Math.abs(nextValue - target) < 0.05 && Math.abs(nextVelocity) < 0.5;
    return settled
      ? { value: target, velocity: 0 }
      : { value: nextValue, velocity: nextVelocity };
  };

  const tick = (now) => {
    const elapsed = Math.max(0, (now - state.lastTime) / 1000);
    state.lastTime = now;
    let settled = true;
    for (const key of ['rot', 'tx', 'tz']) {
      const next = advanceAxis(state.cam[key], state.vel[key], state.camTarget[key], elapsed);
      state.cam[key] = next.value;
      state.vel[key] = next.velocity;
      if (!settled || next.value !== state.camTarget[key]) settled = settled && next.velocity === 0;
    }
    applyCamera();
    const allSettled = ['rot', 'tx', 'tz'].every(
      (key) => state.cam[key] === state.camTarget[key] && state.vel[key] === 0,
    );
    // 聚焦落定：书脊墙 2D 层接管
    if (state.mode === 'focus' && allSettled && !spineWall.dataset.live) liveSpineWall();
    state.frame = allSettled ? null : requestAnimationFrame(tick);
  };

  const wake = () => {
    if (reduceMotion.matches) {
      for (const key of ['rot', 'tx', 'tz']) {
        state.cam[key] = state.camTarget[key];
        state.vel[key] = 0;
      }
      applyCamera();
      if (state.mode === 'focus' && !spineWall.dataset.live) liveSpineWall();
      return;
    }
    if (state.frame === null) {
      state.lastTime = performance.now();
      state.frame = requestAnimationFrame(tick);
    }
  };

  // ================= 走廊渲染 =================

  const bookHash = (text) => {
    let hash = 0;
    for (let index = 0; index < text.length; index += 1) {
      hash = (hash * 31 + text.charCodeAt(index)) >>> 0;
    }
    return hash;
  };

  // 书脊外观由数据派生：高度与色相来自书名哈希（同书恒定、跨回访稳定）
  const spineStyle = (title) => {
    const hash = bookHash(title || '无题');
    const height = 108 + (hash % 62); // 108..170
    const hue = hash % 360;
    const sat = 26 + (hash % 14); // 26..39
    const light = 24 + (hash % 12); // 24..35
    return `height:${height}px;background:hsl(${hue} ${sat}% ${light}%)`;
  };

  const buildShelfGroup = (shelf, index) => {
    const group = document.createElement('section');
    group.className = 'docs-shelf';
    group.dataset.shelfId = shelf.id;

    const side = document.createElement('div');
    side.className = 'docs-shelf-side';
    const photo = document.createElement('div');
    photo.className = 'docs-shelf-photo';
    if (shelf.photo) {
      const img = document.createElement('img');
      img.alt = '';
      img.loading = 'lazy';
      img.src = `/i/${encodeURIComponent(shelf.photo)}`;
      img.addEventListener('load', () => img.classList.add('is-loaded'));
      img.addEventListener('error', () => img.remove());
      photo.append(img);
    }
    const plate = document.createElement('div');
    plate.className = 'docs-shelf-plate';
    const name = document.createElement('div');
    name.className = 'docs-shelf-name';
    name.textContent = shelf.name || '未命名书架';
    const count = document.createElement('div');
    count.className = 'docs-shelf-count';
    count.textContent = `${shelf.books.length} 册`;
    plate.append(name, count);
    side.append(photo, plate);
    if (state.canEdit) {
      const editBtn = document.createElement('button');
      editBtn.type = 'button';
      editBtn.className = 'docs-shelf-edit';
      editBtn.title = '编辑书架';
      editBtn.innerHTML = `<svg viewBox="0 0 16 16" width="13" height="13" fill="none"
        stroke="currentColor" stroke-width="1.4" aria-hidden="true">
        <path d="M11.3 2.2 13.8 4.7 5.6 12.9 2.5 13.5 3.1 10.4z" stroke-linejoin="round"/></svg>`;
      editBtn.addEventListener('click', (event) => {
        event.stopPropagation();
        openEditor(index);
      });
      side.append(editBtn);
    }

    // 正面壳：走廊态背对不可见（backface-visibility），聚焦过渡里转正；
    // 书脊内容在落定后由 2D 书脊墙接管，这里只当空板
    const faceShell = document.createElement('div');
    faceShell.className = 'docs-shelf-face docs-shelf-face-shell';

    group.append(side, faceShell);
    side.addEventListener('click', () => {
      if (suppressClick || arrangeState.active) return;
      focusShelf(index);
    });
    return group;
  };

  const renderCorridor = () => {
    corridor.textContent = '';
    faceShells = [];
    state.shelves.forEach((shelf, index) => {
      const group = buildShelfGroup(shelf, index);
      corridor.append(group);
      placeShelf(group, index);
      faceShells.push(group.querySelector('.docs-shelf-face-shell'));
    });
    syncFaceShells();
    if (state.canEdit) {
      const slot = document.createElement('div');
      slot.className = 'docs-shelf-add';
      slot.innerHTML = `<div class="docs-shelf-side">新书架</div>`;
      slot.querySelector('.docs-shelf-side').addEventListener('click', () => {
        createShelf();
      });
      corridor.append(slot);
      placeAddSlot(slot);
    }
  };

  // ================= 书脊墙（2D 接管层） =================

  const buildSpine = (book, shelf, indexInShelf) => {
    const spine = document.createElement('div');
    spine.className = 'docs-spine';
    spine.style.cssText = spineStyle(book.title);
    spine.dataset.bookId = book.id;
    const name = document.createElement('div');
    name.className = 'docs-spine-name';
    name.textContent = book.title || '未命名';
    spine.append(name);
    if (book.subtitle) {
      const foot = document.createElement('div');
      foot.className = 'docs-spine-foot';
      foot.textContent = book.subtitle.slice(0, 6);
      spine.append(foot);
    }
    spine.addEventListener('click', () => {
      if (spineDrag.active || suppressClick) return;
      openBook(shelf, book);
    });
    if (state.canEdit) attachSpineDrag(spine, shelf, indexInShelf);
    return spine;
  };

  const renderSpineWall = () => {
    const shelf = state.shelves[state.focusIndex];
    if (!shelf) return;
    spineWall.textContent = '';
    const top = document.createElement('div');
    top.className = 'docs-shelf-face-top';
    const back = document.createElement('button');
    back.type = 'button';
    back.className = 'docs-shelf-back';
    back.title = '返回走廊';
    back.innerHTML = `<svg viewBox="0 0 16 16" width="15" height="15" fill="none"
      stroke="currentColor" stroke-width="1.6" aria-hidden="true">
      <path d="M6 3 2 8l4 5M2 8h12" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    back.addEventListener('click', () => unfocusShelf());
    const title = document.createElement('div');
    title.className = 'docs-shelf-face-title';
    title.textContent = shelf.name || '未命名书架';
    const count = document.createElement('div');
    count.className = 'docs-shelf-face-count';
    count.textContent = `${shelf.books.length} 册`;
    top.append(back, title, count);
    spineWall.append(top);

    const rack = document.createElement('div');
    rack.className = 'docs-spine-rack';
    // 空架空态：层板留着，给一句安静的提示
    if (!shelf.books.length) {
      const empty = document.createElement('div');
      empty.className = 'docs-spine-empty';
      empty.textContent = state.canEdit ? '架上空空，点 ＋ 添一本书' : '架上暂无书';
      rack.append(empty);
    }
    const row = document.createElement('div');
    row.className = 'docs-spine-row';
    rack.append(row);
    shelf.books.forEach((book, indexInShelf) => {
      row.append(buildSpine(book, shelf, indexInShelf));
    });
    if (state.canEdit) {
      const add = document.createElement('div');
      add.className = 'docs-spine-add';
      add.textContent = '＋';
      add.title = '添一本书';
      add.addEventListener('click', () => openBook(shelf, null));
      row.append(add);
    }
    spineWall.append(rack);
  };

  const liveSpineWall = () => {
    renderSpineWall();
    spineWall.style.display = '';
    requestAnimationFrame(() => spineWall.classList.add('is-live'));
    spineWall.dataset.live = '1';
    // 书脊墙有自己的顶带（返回钮+架名），页顶无底标题让位清空防重复
    if (pageTitle) pageTitle.textContent = '';
  };

  const deadSpineWall = () => {
    spineWall.classList.remove('is-live');
    spineWall.dataset.live = '';
    window.setTimeout(() => {
      if (!spineWall.dataset.live) spineWall.style.display = 'none';
    }, 160);
  };

  // ================= 模式切换 =================

  const focusShelf = (index) => {
    if (index < 0 || index >= state.shelves.length) return;
    state.mode = 'focus';
    state.focusIndex = index;
    state.camTarget = focusTarget(index);
    hint.classList.add('is-gone');
    wake();
  };

  const unfocusShelf = () => {
    if (state.mode !== 'focus') return;
    state.mode = 'corridor';
    deadSpineWall();
    state.walk = Math.min(state.focusIndex * G.S, walkMax());
    state.camTarget = corridorTarget();
    if (pageTitle) pageTitle.textContent = '书馆';
    wake();
  };

  const openBook = (shelf, book) => {
    const bridge = window.DocsColumnBridge;
    if (!bridge?.open) return;
    state.mode = 'reading';
    deadSpineWall();
    layoutEl.classList.add('is-reading');
    returnBtn.classList.remove('is-hidden');
    // book 为空 = 添书虚位：boot 装配后直接点亮"添加下一栏目"
    bridge.open({ shelfId: shelf.id, sectionId: book ? book.id : null, create: !book });
  };

  const closeReading = () => {
    if (state.mode !== 'reading') return;
    state.mode = 'corridor';
    layoutEl.classList.remove('is-reading');
    // 卡列重新休眠（翻书时 boot 摘掉了 is-dormant，不补回去会跟走廊叠显）
    document.getElementById('docs-column')?.classList.add('is-dormant');
    returnBtn.classList.add('is-hidden');
    state.walk = Math.min(Math.max(state.focusIndex, 0) * G.S, walkMax());
    state.camTarget = corridorTarget();
    if (pageTitle) pageTitle.textContent = '书馆';
    wake();
  };

  window.DocsLibrary = { close: closeReading };

  // ================= 走廊手势：行进 / 点选 / 长按编排 =================

  let suppressClick = false;
  const arrangeState = { active: false, pointerId: null, index: -1, startY: 0, timer: null };
  const walkDrag = { pointerId: null, lastY: 0, lastT: 0, velocity: 0, moved: false };

  // 行进手势绑全屏的 library 层：走廊里星空空白区也要能拖行进
  //（corridor 是 0×0 盒只有 3D 面片可命中）。聚焦态不进这里（书脊墙
  // 2D 层在其上接管 pointer）
  library.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 || !event.isPrimary) return;
    if (state.mode !== 'corridor') return;
    walkDrag.pointerId = event.pointerId;
    walkDrag.lastY = event.clientY;
    walkDrag.lastT = performance.now();
    walkDrag.velocity = 0;
    walkDrag.moved = false;
    suppressClick = false;
    // 长按编排：按住不动 450ms 且起手在架上 → 进编排态
    const group = event.target.closest('.docs-shelf');
    if (state.canEdit && group) {
      const index = state.shelves.findIndex((shelf) => shelf.id === group.dataset.shelfId);
      if (index >= 0) {
        arrangeState.timer = window.setTimeout(() => beginArrange(index, event.pointerId), 450);
      }
    }
    // 不 setPointerCapture：capture 会把后续事件重定向到 library，吞掉
    // 面片自己的 click（点选聚焦失灵）。library 全屏层，move/up 天然冒泡
  });

  library.addEventListener('pointermove', (event) => {
    if (event.pointerId !== walkDrag.pointerId) return;
    if (arrangeState.active) return; // 编排态锁行进：拖架换位时不许走廊再走
    const dy = event.clientY - walkDrag.lastY;
    if (!walkDrag.moved && Math.abs(event.clientY - walkDrag.lastY) < 4 && arrangeState.timer) return;
    if (!walkDrag.moved) {
      walkDrag.moved = true;
      if (arrangeState.timer) {
        window.clearTimeout(arrangeState.timer);
        arrangeState.timer = null;
      }
    }
    walkDrag.lastY = event.clientY;
    const now = performance.now();
    const dt = Math.max(1, now - walkDrag.lastT) / 1000;
    walkDrag.lastT = now;
    const delta = -dy * (G.vertical ? 1.35 : 1.1);
    state.walk = clampWalk(state.walk + delta);
    walkDrag.velocity = (-dy / dt) * (G.vertical ? 1.35 : 1.1);
    state.camTarget = corridorTarget();
    wake();
    hint.classList.add('is-gone');
  });

  const endWalkDrag = (event) => {
    if (event.pointerId !== walkDrag.pointerId) return;
    if (arrangeState.active) return; // 编排态由 endArrange 收尾
    walkDrag.pointerId = null;
    if (arrangeState.timer) {
      window.clearTimeout(arrangeState.timer);
      arrangeState.timer = null;
      // 长按成编排：交给编排态处理（此处仅起手，拖拽逻辑在 beginArrange）
      return;
    }
    if (!walkDrag.moved) {
      // 轻点：不打断（点选走 click）
      return;
    }
    // 惯性：速度灌进弹簧目标
    const momentum = state.walk + walkDrag.velocity * 0.16;
    state.walk = clampWalk(momentum);
    state.camTarget = corridorTarget();
    wake();
  };

  library.addEventListener('pointerup', endWalkDrag);
  library.addEventListener('pointercancel', endWalkDrag);

  const clampWalk = (value) => Math.min(Math.max(value, 0), walkMax());

  // —— 编排态（管理态长按拖架换位，Z 轴 FLIP） ——
  const beginArrange = (index, pointerId) => {
    arrangeState.timer = null;
    arrangeState.active = true;
    arrangeState.pointerId = pointerId;
    arrangeState.index = index;
    arrangeState.startY = walkDrag.lastY;
    corridor.classList.add('is-arranging');
    const group = corridor.querySelector(`.docs-shelf[data-shelf-id="${state.shelves[index].id}"]`);
    if (group) group.classList.add('is-dragging');
    suppressClick = true;
  };

  library.addEventListener('pointermove', (event) => {
    if (!arrangeState.active || event.pointerId !== arrangeState.pointerId) return;
    const dy = event.clientY - arrangeState.startY;
    // 沿走廊拖动：位移换算成架偏移，跨过邻架即换位
    const shift = Math.round(dy / G.S);
    const targetIndex = arrangeState.index - shift;
    if (targetIndex === arrangeState.index) return;
    const bounded = Math.min(Math.max(targetIndex, 0), state.shelves.length - 1);
    if (bounded === arrangeState.index) return;
    const ids = state.shelves.map((shelf) => shelf.id);
    const [moved] = ids.splice(arrangeState.index, 1);
    ids.splice(bounded, 0, moved);
    const [movedShelf] = state.shelves.splice(arrangeState.index, 1);
    state.shelves.splice(bounded, 0, movedShelf);
    arrangeState.index = bounded;
    renderCorridor();
    const group = corridor.querySelector(`.docs-shelf[data-shelf-id="${movedShelf.id}"]`);
    if (group) group.classList.add('is-dragging');
    corridor.classList.add('is-arranging');
  });

  const endArrange = (event) => {
    if (!arrangeState.active || event.pointerId !== arrangeState.pointerId) return;
    arrangeState.active = false;
    arrangeState.pointerId = null;
    corridor.classList.remove('is-arranging');
    corridor.querySelectorAll('.docs-shelf.is-dragging').forEach((group) => {
      group.classList.remove('is-dragging');
    });
    fetch('/api/docs/shelves/reorder', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ ids: state.shelves.map((shelf) => shelf.id) }),
    }).catch(() => {});
    window.setTimeout(() => {
      suppressClick = false;
    }, 80);
  };

  library.addEventListener('pointerup', endArrange);
  library.addEventListener('pointercancel', endArrange);

  // ================= 书脊手势：拖拽排序 / 长按换架 =================

  const spineDrag = { active: false, spine: null, startX: 0, timer: null, shelfId: null, moved: false };
  let arrangeMenu = null;

  const attachSpineDrag = (spine, shelf, indexInShelf) => {
    spine.addEventListener('pointerdown', (event) => {
      if (event.button !== 0 || !event.isPrimary) return;
      spineDrag.spine = spine;
      spineDrag.shelfId = shelf.id;
      spineDrag.startX = event.clientX;
      spineDrag.moved = false;
      spineDrag.timer = window.setTimeout(() => beginSpineMenu(shelf, bookOf(shelf, indexInShelf), spine), 450);
      spine.setPointerCapture(event.pointerId);
    });
    spine.addEventListener('pointermove', (event) => {
      if (spineDrag.spine !== spine) return;
      const dx = event.clientX - spineDrag.startX;
      if (!spineDrag.active && Math.abs(dx) > 10) {
        if (spineDrag.timer) {
          window.clearTimeout(spineDrag.timer);
          spineDrag.timer = null;
        }
        spineDrag.active = true;
        spineDrag.moved = true;
        spine.classList.add('is-dragging');
        suppressClick = true;
      }
      if (spineDrag.active) {
        // 拖过邻书即换位（视觉即时重排，落库在松手）
        const row = spine.parentElement;
        const spines = [...row.querySelectorAll('.docs-spine')];
        const currentIndex = spines.indexOf(spine);
        const direction = dx > 0 ? 1 : -1;
        const neighbor = spines[currentIndex + direction];
        if (neighbor && Math.abs(dx) > 34) {
          row.insertBefore(direction > 0 ? neighbor : spine, direction > 0 ? spine : neighbor);
          spineDrag.startX = event.clientX;
        }
      }
    });
    const finish = (event) => {
      if (spineDrag.spine !== spine) return;
      if (spineDrag.timer) {
        window.clearTimeout(spineDrag.timer);
        spineDrag.timer = null;
      }
      if (spineDrag.active) {
        spine.classList.remove('is-dragging');
        spineDrag.active = false;
        persistShelfOrder(shelf);
        window.setTimeout(() => {
          suppressClick = false;
        }, 80);
      } else if (event.type === 'pointerup') {
        // capture 吞掉了 click，翻书在 pointerup 里判轻点（无拖拽/无长按菜单）
        if (!suppressClick) openBook(shelf, bookOf(shelf, indexInShelf));
      }
      spineDrag.spine = null;
    };
    spine.addEventListener('pointerup', finish);
    spine.addEventListener('pointercancel', finish);
  };

  const bookOf = (shelf, index) => shelf.books[index];

  // 长按书脊 → 换架菜单（横滚架名单 + 取消）
  const beginSpineMenu = (shelf, book, spine) => {
    spineDrag.timer = null;
    if (!book) return;
    suppressClick = true;
    window.setTimeout(() => {
      suppressClick = false;
    }, 120);
    if (arrangeMenu) arrangeMenu.remove();
    arrangeMenu = document.createElement('div');
    arrangeMenu.className = 'docs-shelf-toast';
    arrangeMenu.style.display = '';
    const label = document.createElement('span');
    label.textContent = `《${book.title || '未命名'}》移到：`;
    arrangeMenu.append(label);
    state.shelves
      .filter((entry) => entry.id !== shelf.id)
      .forEach((entry) => {
        const button = document.createElement('button');
        button.type = 'button';
        button.textContent = entry.name;
        button.addEventListener('click', async () => {
          arrangeMenu.remove();
          arrangeMenu = null;
          await fetch('/api/docs/section/move', {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ id: book.id, shelf_id: entry.id }),
          }).catch(() => {});
          await refresh({ keepMode: true });
        });
        arrangeMenu.append(button);
      });
    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.textContent = '取消';
    cancel.addEventListener('click', () => {
      arrangeMenu.remove();
      arrangeMenu = null;
    });
    arrangeMenu.append(cancel);
    library.append(arrangeMenu);
    requestAnimationFrame(() => arrangeMenu.classList.add('is-up'));
  };

  // 书架内拖完落库：构造全库 ids（各架书序拼接，架内相对序即全局投影序）
  const persistShelfOrder = async (shelf) => {
    const row = spineWall.querySelector('.docs-spine-rack .docs-spine-row');
    if (!row) return;
    const draggedIds = [...row.querySelectorAll('.docs-spine')].map(
      (spine) => spine.dataset.bookId,
    );
    const ids = [];
    for (const entry of state.shelves) {
      if (entry.id === shelf.id) ids.push(...draggedIds);
      else ids.push(...entry.books.map((book) => book.id));
    }
    await fetch('/api/docs/reorder', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ ids }),
    }).catch(() => {});
    // 本地同步书序（不整体刷新，保持滚动位置）
    shelf.books.sort((a, b) => draggedIds.indexOf(a.id) - draggedIds.indexOf(b.id));
  };

  // ================= 书架编辑面板 =================

  const nameInput = editor.querySelector('.docs-shelf-name-input');
  const photosEl = editor.querySelector('.docs-shelf-photos');
  const editing = { id: null, photo: '' };

  // 面板开合：收起时立即隐身（transform 过渡在后台走完），防"卡在屏内"
  // 的残影——过渡被竞态打断时面板会停在半途，visibility 是视觉硬闸
  const openEditor = (index) => {
    const shelf = state.shelves[index];
    if (!shelf) return;
    editor.style.visibility = 'visible';
    editing.id = shelf.id;
    editing.photo = shelf.photo || '';
    nameInput.value = shelf.name || '';
    photosEl.textContent = '';
    // 上传入口：选文件读尺寸直传图床，成功即选中为新相片
    const uploadLabel = document.createElement('label');
    uploadLabel.className = 'docs-shelf-photo-upload';
    uploadLabel.textContent = '＋ 上传相片';
    const fileInput = document.createElement('input');
    fileInput.type = 'file';
    fileInput.accept = 'image/*';
    fileInput.hidden = true;
    uploadLabel.append(fileInput);
    fileInput.addEventListener('change', async () => {
      const file = fileInput.files?.[0];
      if (!file) return;
      uploadLabel.classList.add('is-busy');
      uploadLabel.textContent = '上传中…';
      try {
        const bitmap = await createImageBitmap(file);
        const width = bitmap.width;
        const height = bitmap.height;
        bitmap.close();
        if (!width || !height) throw new Error('size');
        const now = new Date();
        const pad = (value) => String(value).padStart(2, '0');
        const name = `架-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
        const response = await fetch(
          `/api/docs/img?name=${encodeURIComponent(name)}&width=${width}&height=${height}`,
          {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'Content-Type': file.type || 'application/octet-stream' },
            body: file,
          },
        );
        if (!response.ok) throw new Error(String(response.status));
        const data = await response.json();
        const option = document.createElement('button');
        option.type = 'button';
        option.className = 'docs-shelf-photo-option is-picked';
        option.dataset.name = data.name;
        const img = document.createElement('img');
        img.alt = '';
        img.src = `/i/${encodeURIComponent(data.name)}`;
        option.append(img);
        option.addEventListener('click', () => pickPhoto(data.name));
        photosEl.insertBefore(option, none.nextSibling);
        markPicked();
        editing.photo = data.name;
      } catch {
        showToast('上传失败，稍后再试', null);
      } finally {
        uploadLabel.classList.remove('is-busy');
        uploadLabel.textContent = '＋ 上传相片';
        fileInput.value = '';
      }
    });
    photosEl.append(uploadLabel);
    const none = document.createElement('button');
    none.type = 'button';
    none.className = 'docs-shelf-photo-none';
    none.textContent = '无相片';
    none.addEventListener('click', () => pickPhoto(''));
    photosEl.append(none);
    fetch('/api/docs/imgs', { credentials: 'same-origin' })
      .then((response) => (response.ok ? response.json() : { images: [] }))
      .then((data) => {
        for (const image of data.images || []) {
          const option = document.createElement('button');
          option.type = 'button';
          option.className = 'docs-shelf-photo-option';
          option.dataset.name = image.name;
          const img = document.createElement('img');
          img.alt = '';
          img.loading = 'lazy';
          img.src = `/i/${encodeURIComponent(image.name)}`;
          option.append(img);
          if (image.name === editing.photo) option.classList.add('is-picked');
          option.addEventListener('click', () => pickPhoto(image.name));
          photosEl.append(option);
        }
        markPicked();
      })
      .catch(() => {});
    editor.classList.add('is-open');
  };

  const pickPhoto = (name) => {
    editing.photo = name;
    markPicked();
  };

  const markPicked = () => {
    photosEl.querySelectorAll('.docs-shelf-photo-option').forEach((option) => {
      option.classList.toggle('is-picked', option.dataset.name === editing.photo);
    });
  };

  const closeEditorPanel = () => {
    editor.classList.remove('is-open');
    editor.style.visibility = 'hidden';
  };

  editor.querySelector('.docs-shelf-save').addEventListener('click', async () => {
    const name = nameInput.value.trim();
    if (!name) {
      nameInput.focus();
      return;
    }
    const body = { name, photo: editing.photo };
    if (editing.id) body.id = editing.id;
    try {
      const response = await fetch('/api/docs/shelf', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });
      if (!response.ok) throw new Error(String(response.status));
    } catch {
      showToast('保存失败，稍后再试', null);
    }
    closeEditorPanel();
    await refresh({ keepMode: true });
  });

  editor.querySelector('.docs-shelf-cancel').addEventListener('click', () => {
    closeEditorPanel();
  });

  editor.querySelector('.docs-shelf-del').addEventListener('click', async () => {
    if (!editing.id || editing.id === 'default') {
      showToast('默认书架不可归档', null);
      return;
    }
    const shelfName = state.shelves.find((s) => s.id === editing.id)?.name || '书架';
    closeEditorPanel();
    try {
      await fetch('/api/docs/shelf', {
        method: 'DELETE',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id: editing.id }),
      });
    } catch {
      showToast('归档失败，稍后再试', null);
      return;
    }
    await refresh({ keepMode: true });
    // 8 秒后悔药
    showToast(`「${shelfName}」已归档`, async () => {
      await fetch('/api/docs/shelf/restore', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id: editing.id, position: 0 }),
      }).catch(() => {});
      await refresh({ keepMode: true });
    });
  });

  const createShelf = async () => {
    try {
      const response = await fetch('/api/docs/shelf', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ name: '新书架' }),
      });
      if (!response.ok) throw new Error(String(response.status));
      const data = await response.json();
      await refresh({ keepMode: true });
      const index = state.shelves.findIndex((shelf) => shelf.id === data.id);
      if (index >= 0) openEditor(index);
    } catch {
      showToast('新建失败，稍后再试', null);
    }
  };

  let toastTimer = null;
  const showToast = (text, onUndo) => {
    toast.textContent = '';
    const label = document.createElement('span');
    label.textContent = text;
    toast.append(label);
    if (onUndo) {
      const undo = document.createElement('button');
      undo.type = 'button';
      undo.textContent = '撤回';
      undo.addEventListener('click', () => {
        window.clearTimeout(toastTimer);
        toast.classList.remove('is-up');
        onUndo();
      });
      toast.append(undo);
    }
    toast.style.display = '';
    requestAnimationFrame(() => toast.classList.add('is-up'));
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => {
      toast.classList.remove('is-up');
    }, 8000);
  };

  // ================= 数据刷新与启动 =================

  const refresh = async ({ keepMode } = {}) => {
    let data = null;
    try {
      const response = await fetch('/api/docs/library', {
        credentials: 'same-origin',
        signal: AbortSignal.timeout(10000),
      });
      if (response.ok) data = await response.json();
    } catch {
      data = null;
    }
    if (!data || !Array.isArray(data.shelves)) {
      // 拉不到书馆：降级成原卡列（boot 全量兜底）
      const bridge = window.DocsColumnBridge;
      if (bridge?.open) bridge.open({ shelfId: null, sectionId: null });
      return;
    }
    state.shelves = data.shelves;
    state.canEdit = Boolean(data.can_edit);
    measure();
    renderCorridor();
    if (keepMode && state.mode === 'focus') {
      state.focusIndex = Math.min(state.focusIndex, state.shelves.length - 1);
      state.camTarget = focusTarget(state.focusIndex);
      if (spineWall.dataset.live) renderSpineWall();
    } else if (state.mode === 'corridor') {
      state.walk = clampWalk(state.walk);
      state.camTarget = corridorTarget();
    }
    wake();
  };

  measure();
  state.camTarget = corridorTarget();
  applyCamera();
  if (pageTitle) pageTitle.textContent = '书馆';
  window.addEventListener('resize', () => {
    measure();
    corridor.querySelectorAll('.docs-shelf').forEach((group, index) => placeShelf(group, index));
    const slot = corridor.querySelector('.docs-shelf-add');
    if (slot) placeAddSlot(slot);
    if (state.mode === 'focus') state.camTarget = focusTarget(state.focusIndex);
    state.camTarget = state.mode === 'focus' ? state.camTarget : corridorTarget();
    wake();
  });
  reduceMotion.addEventListener?.('change', wake);
  refresh();

  // Esc 回走廊（桌面顺手）
  window.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      if (state.mode === 'reading') closeReading();
      else if (state.mode === 'focus') unfocusShelf();
      else if (editor.classList.contains('is-open')) closeEditorPanel();
    }
  });
})();
