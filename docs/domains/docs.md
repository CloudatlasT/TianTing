# docs 域：中枢台（栏目 + 图片）

一域一库 `data/docs.db`，两个切面同库同 URL 空间（不假分离）：
`store.rs` 栏目 + `images.rs` 图床记录 + `picgo.rs` 图床客户端。

## 栏目

- 一个栏目 = `documents` 表一行（标题/副标题/正文/排序位）。删除是**归档**
  （archived=1 留底），可走 restore 解档原位找回。
- 端点：`GET/POST /api/docs/content`（公开读，附 `can_edit` 指示）、
  `POST /api/docs/reorder`、`DELETE /api/docs/section`、
  `POST /api/docs/section/restore`。写全部 Admin 提取器门槛。
- 错误契约已对齐：裸 rusqlite 错误一律翻译成 500（`storage_error`），
  不再有 `unwrap_or_default` 静默吞错。
- 前端：`docs.html` + `docs-boot.js`（渲染/编辑模式）+ `docs-live-preview.js`
  （编辑器，懒加载 `/assets/docs/vendor/cm-core.js`——手搓单文件 CM6 内核）。

## 图片（⟦img:名字⟧ 标记）

- 上传 `POST /api/docs/img`：仅管理员，8MB 上限、魔数校验（png/jpeg/gif/webp，
  不信 Content-Type 自报）、sha256 内容指纹去重（同图 N 粘只有第一次真上传）、
  服务端转传 picgo.net/Chevereto（key 只在服务端，浏览器永不直连图床）。
- 中转 `GET /i/{名字}`：302 到图床直链，指路不搬字节。三道门全 404（不泄存在性）：
  地址栏直开（Sec-Fetch-Dest: document）、未登录、记录非 active。
- 元数据 `GET /api/docs/img/meta/{名字}`：登录即可读，宽高给占位容器撑住用。

## 手搓 CM6 内核与选区实验的遗产（详见 归档/选区经验.md）

- 内核是 7 个 PART 拼接的单文件（node_modules 源码拼接而成），`docs-live-preview.js`
  静态 import。
- CSP 拦运行时注入的 `<style>`：手搓内核的基础主题实际没生效——缺的关键样式手动
  补进外部 CSS；合法的运行时样式通道是 CSSOM（`el.style.xxx`）。
- `transactionFilter` 返回数组时按事务前旧文档坐标解析——追加矫正事务会全错位，
  在内核里走不通。
- 枯笔选区实验（三代方案）最终整体拆除，复盘留档在 归档/选区经验.md。
