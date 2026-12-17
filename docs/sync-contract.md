# 墨阅同步协议契约 v2

> 两个仓库共用。**改协议先改本文件**，再改实现。墨阅仓库侧以 `apps/readest-app/src/pages/api/sync.ts`、`src/types/records.ts`、`src/pages/api/storage/*` 为实现基准（Readest 0.12.8 合并后版本）。
> 状态标记：✅ 已对照源码确认 · ❓ 待核实 · 🆕 需新增（服务端未实现） · ⏳ 待决（交由 Leader 裁决）

---

## 0. 通用契约

1. **服务基址与配置要求**：
   - 默认基址：`https://<server>/api`（墨阅云当前为 `readest.chen-cn.top`）。
   - **Kindle 端配置要求**：API 基址与 Supabase 基址/密钥必须支持在客户端设置中配置（`SYNC-003` 约束），严禁写死。✅
2. **鉴权方式**：
   - 请求头带 `Authorization: Bearer <access_token>`（Supabase GoTrue JWT），服务端由 `validateUserAndToken` (`src/utils/access.ts:240-251`) 校验。✅
3. **时间规范**：
   - 查询参数与游标 `since` 统一为**毫秒时间戳（Unix Epoch ms）** (`sync.ts:289-296`)；
   - 数据库记录内的时间戳字段统一为 **ISO-8601 字符串**（如 `2026-11-05T12:00:00.000Z`，`src/utils/transform.ts:39, 114-117, 220-223`）。✅
4. **书籍标识**：
   - `book_hash`：文件级 partialMD5（`core/src/hash.rs`，与 `src/utils/md5.ts:11-30` 及 KOReader `util.partialMD5` 一致）。✅
   - `meta_hash`：元数据级指纹 `md5(NFC(title|authors|identifiers))` (`src/utils/book.ts:598-610`)，用于跨文件版本关联。✅

---

## 1. 增量拉取 `GET /api/sync` ✅

### 1.1 端点与参数
- **请求方式**：`GET /api/sync?since=<ms>&type=<books|configs|notes|stats>&book=<hash>&meta_hash=<hash>&limit=<n>`
- **参数说明**：
  - `since`（必填）：毫秒时间戳。若缺失或非法（`isNaN`），服务端直接返回 HTTP 400 (`sync.ts:289-296`)。
  - `type`（可选）：`books` | `configs` | `notes` | `stats`。省略时并发拉取所有支持的数据类型 (`sync.ts:411-442`)。
  - `book` / `meta_hash`（可选）：指定单书哈希或元数据哈希进行单书增量过滤 (`sync.ts:328-334`)。
  - `limit`（可选）：客户端分页大小。仅对 `type=books` (`fetchPagedBooks`, `sync.ts:370-409`) 与 `type=stats` (`fetchPagedPages`, `sync.ts:481-514`) 生效；`configs` 与 `notes` 不受 `limit` 约束，服务端内部按 1000 行批次循环读取并一次性完整返回 (`sync.ts:309-355`)。

### 1.2 增量游标规则 (`sync.ts:314-320`)
- **`books` 书库游标**：
  - 过滤条件：`synced_at > sinceIso`。
  - 依据：`synced_at` 为服务端数据库触发器 `books_set_synced_at` 在每次写入（含新增、更新、删除墓碑）时打上的服务器时钟，避免客户端时钟偏差；同时字段级更新（如阅读状态更新）时，不改动 `updated_at`（保持阅读时间排序不变），仅推进 `synced_at` 触发对端拉取。
- **`configs` 与 `notes` 游标**：
  - 过滤条件：`updated_at > sinceIso OR deleted_at > sinceIso`。
- **`stats` 统计游标**：
  - 过滤条件：`updated_at > sinceIso`（不带 OR deleted_at，因统计的写入与删除均由服务端打了最新 `updated_at`，`sync.ts:448-455`）。

### 1.3 分页边界同毫秒补齐机制 (`sync.ts:394-407, 493-513`)
- 当 `type=books` 或 `type=stats` 指定了 `limit` 且结果条数刚好等于 `limit` 时，服务端会自动以当前页最后一条记录的末尾时间戳（`synced_at` 或 `updated_at`）做额外查询，将同一毫秒内的所有同刻记录补齐到当前响应中。
- 目的：保证批量写入共享相同时间戳的多行记录不会被分页边界截断，客户端下次以 `> cursor` 拉取时绝不漏行。

### 1.4 空书库初始首拉热修复 (`sync.ts:416-434`)
- 若 `since < 1000` 且用户云端无任何书籍，服务端会注入一条已删除的虚拟书籍记录（`book_hash: "00000000000000000000000000000000"`, `title: "Dummy Book"`, `deleted_at = now`），消除客户端在初始并发拉取时的竞态条件。

### 1.5 响应体形状 (`sync.ts:301, 624-628, 640`)
```json
{
  "books": [ /* DBBook */ ],
  "configs": [ /* DBBookConfig */ ],
  "notes": [ /* DBBookNote */ ],
  "statBooks": [ /* StatBookRecord */ ],
  "statPages": [ /* StatPageRecord */ ]
}
```
- 响应头包含：`Cache-Control: no-store`，`Pragma: no-cache`，无 `ETag`。
- 错误码：400（参数缺失或非法）、403（未认证或 Token 失效）、500（数据库异常）。

---

## 2. 增量推送 `POST /api/sync` ✅

### 2.1 请求体与批次大小
- **端点**：`POST /api/sync` (`sync.ts:652-985`)
- **请求体**：
  ```json
  {
    "books": [ /* DBBook */ ],
    "configs": [ /* DBBookConfig */ ],
    "notes": [ /* DBBookNote */ ],
    "statBooks": [ /* StatBookRecord */ ],
    "statPages": [ /* StatPageRecord */ ]
  }
  ```
- **服务端批处理**：`BATCH_SIZE = 100` (`sync.ts:661`)。

### 2.2 主键定义 (`sync.ts:872-874`)
- `books`: `(user_id, book_hash)`
- `book_configs`: `(user_id, book_hash)`
- `book_notes`: `(user_id, book_hash, id)`

### 2.3 响应体与权威记录覆盖 (`sync.ts:972-979`)
- 成功返回 HTTP 200：
  ```json
  {
    "books": [ /* DBBook 权威行 */ ],
    "configs": [ /* DBBookConfig 权威行 */ ],
    "notes": [ /* DBBookNote 权威行 */ ]
  }
  ```
- 返回的是服务端合并后的最终权威记录（权威行），客户端应用其覆盖本地缓存。

### 2.4 进度连带更新 (Piggyback) (`sync.ts:881-933`)
- 当推送 `configs` 且携带 `progress: [cur, total]` 时，服务端会自动提取该进度，以原子条件 `.lt('updated_at', u.updated_at)` 连带更新对应 `books` 表的 `progress` 与 `updated_at`。
- 客户端无需在阅读翻页时同时显式推送 `books`，书籍列表进度将自动保持同步。

---

## 3. 记录数据结构（精确对齐 `records.ts`）✅

### 3.1 `DBBook` 书籍记录 (`src/types/records.ts:1-25`, `src/utils/transform.ts:68-118`)

| 字段名 | 类型 | 说明 | Kindle 端处理策略 | 出处 |
|---|---|---|:---:|---|
| `user_id` | `string` | 用户 ID | 忽略（由 Token 决定） | `records.ts:2` |
| `book_hash` | `string` | 文件 partialMD5 主键 | **读 / 写** | `records.ts:3` |
| `meta_hash` | `string?` | 元数据哈希，辅助跨文件关联 | **读 / 写** | `records.ts:4` |
| `format` | `string` | 格式：`EPUB`, `TXT`, `MOBI`, `PDF` 等 | **读 / 写** | `records.ts:5` |
| `title` | `string` | 书名 | **读 / 写** | `records.ts:6` |
| `source_title` | `string?` | 原始文件名/来源书名 | 读 / 忽略（透传） | `records.ts:7` |
| `author` | `string` | 作者 | **读 / 写** | `records.ts:8` |
| `group_id` | `string?` | 书架分组 ID | **读 / 写**（字段级 LWW） | `records.ts:9` |
| `group_name` | `string?` | 书架分组名称 | **读 / 写**（字段级 LWW） | `records.ts:10` |
| `group_updated_at` | `string?` | 分组更新时间（ISO-8601） | **读 / 写** | `records.ts:11` |
| `tags` | `string[]?` | 书籍标签数组 | **读 / 写**（属 metadata 组） | `records.ts:12` |
| `progress` | `[number, number]?` | `[当前页, 总页数]` | **读 / 写** | `records.ts:13` |
| `reading_status` | `string?` | 阅读状态：`unread`, `reading`, `finished` 等 | **读 / 写**（字段级 LWW） | `records.ts:14` |
| `reading_status_updated_at` | `string?` | 阅读状态更新时间（ISO-8601） | **读 / 写** | `records.ts:15` |
| `cover_hash` | `string?` | 封面图片摘要 | **读 / 写**（字段级 LWW） | `records.ts:16` |
| `cover_updated_at` | `string?` | 封面更新时间（ISO-8601） | **读 / 写** | `records.ts:17` |
| `metadata` | `string?` | 扩展元数据（JSON 字符串） | **读 / 写**（属 metadata 组） | `records.ts:19` |
| `metadata_updated_at` | `string?` | 元数据更新时间（ISO-8601） | **读 / 写** | `records.ts:20` |
| `created_at` | `string?` | 创建时间（ISO-8601） | **读 / 写** | `records.ts:21` |
| `updated_at` | `string?` | 整行更新时间（ISO-8601） | **读 / 写** | `records.ts:22` |
| `deleted_at` | `string?` | 删除墓碑时间（ISO-8601） | **读 / 写** | `records.ts:23` |
| `uploaded_at` | `string?` | 云端文件上传时间 | 忽略（由 storage 上传触发） | `records.ts:24` |

> ⚠️ **核对订正**：源码中不存在 `page_count` 字段，已更正 S-4 报告。

### 3.2 `DBBookConfig` 阅读配置与进度 (`src/types/records.ts:27-41`, `src/utils/transform.ts:16-41`)

| 字段名 | 类型 | 说明 | Kindle 端处理策略 | 出处 |
|---|---|---|:---:|---|
| `user_id` | `string` | 用户 ID | 忽略 | `records.ts:28` |
| `book_hash` | `string` | 书籍哈希主键 | **读 / 写** | `records.ts:29` |
| `meta_hash` | `string?` | 元数据哈希 | **读 / 写** | `records.ts:30` |
| `location` | `string?` | EPUB CFI 位置字符串（Readest 原生） | 读 / 忽略（无 CFI 时写空） | `records.ts:31` |
| `xpointer` | `string?` | crengine XPointer 位置字符串 | **读 / 写**（Kindle 端原生写） | `records.ts:32` |
| `progress` | `string?` | 进度 JSON 字符串（如 `"[10, 150]"`） | **读 / 写** | `records.ts:33` |
| `rsvp_position` | `string?` | RSVP 速读位置（JSON 字符串） | 忽略（墨水屏不用） | `records.ts:34` |
| `search_config` | `string?` | 搜索状态配置（JSON 字符串） | 忽略 | `records.ts:35` |
| `view_settings` | `string?` | 视图排版设置（JSON 字符串） | 忽略（墨水屏独立排版） | `records.ts:36` |
| `created_at` | `string?` | 创建时间 | **读 / 写** | `records.ts:38` |
| `updated_at` | `string?` | 整行更新时间 | **读 / 写** | `records.ts:39` |
| `deleted_at` | `string?` | 删除时间 | **读 / 写** | `records.ts:40` |

> ⚠️ **核对订正**：源码中不存在 `tts_packs` 字段，已更正 S-4 报告。

### 3.3 `DBBookNote` 标注、划线与书签 (`src/types/records.ts:43-62`, `src/utils/transform.ts:185-224`)

| 字段名 | 类型 | 说明 | Kindle 端处理策略 | 出处 |
|---|---|---|:---:|---|
| `user_id` | `string` | 用户 ID | 忽略 | `records.ts:44` |
| `book_hash` | `string` | 书籍哈希 | **读 / 写** | `records.ts:45` |
| `meta_hash` | `string?` | 元数据哈希 | **读 / 写** | `records.ts:46` |
| `id` | `string` | 笔记唯一 ID | **读 / 写** | `records.ts:47` |
| `type` | `string` | 笔记类型：`annotation` (划线), `bookmark` (书签) | **读 / 写** | `records.ts:48` |
| `cfi` | `string?` | 标注范围 CFI | 读 / 忽略（无 CFI 时留空） | `records.ts:49` |
| `xpointer0` | `string?` | 起点 XPointer | **读 / 写** | `records.ts:50` |
| `xpointer1` | `string?` | 终点 XPointer（书签为空） | **读 / 写** | `records.ts:51` |
| `page` | `number?` | 创建标注时的物理页码 | 读 / 写（仅作参考） | `records.ts:52` |
| `text` | `string?` | 选中的原文文本 | **读 / 写** | `records.ts:53` |
| `style` | `string?` | 划线样式（`highlight`, `underline` 等） | **读 / 写** | `records.ts:54` |
| `color` | `string?` | 高亮颜色代码（`yellow`, `green` 等） | **读 / 写**（墨水屏灰度展示） | `records.ts:55` |
| `note` | `string` | 批注内容 | **读 / 写** | `records.ts:56` |
| `global` | `boolean?` | 是否全书通用批注 | **读 / 写** | `records.ts:57` |
| `created_at` | `string?` | 创建时间 | **读 / 写** | `records.ts:59` |
| `updated_at` | `string?` | 更新时间 | **读 / 写** | `records.ts:60` |
| `deleted_at` | `string?` | 删除时间（墓碑） | **读 / 写** | `records.ts:61` |

> ⚠️ **核对订正**：源码中不存在 `ink` 字段，已更正 S-4 报告。

---

## 4. 合并与冲突解决规则 ✅

### 4.1 整行 LWW 判定 (`sync.ts:729-738`)
- 判定公式：
  ```ts
  const clientIsNewer =
    clientDeletedAt > serverDeletedAt || clientUpdatedAt > serverUpdatedAt;
  ```
- **核心结论**：
  1. **`deleted_at` 明确参与整行 LWW 判定**；
  2. 当 `clientDeletedAt === serverDeletedAt` 且 `clientUpdatedAt === serverUpdatedAt` 时，`clientIsNewer` 判定为 `false`，即**整行同刻平局服务端（remote）胜**；
  3. 服务端若尚无该行，服务端直接插入并强制打上 `updated_at = new Date().toISOString()` (`sync.ts:726-727`)。

### 4.2 `books` 字段级独立 LWW (`sync.ts:51-243, 769-825`)
为防止翻页阅读刷新整行 `updated_at` 冲掉用户在另一端编辑的阅读状态、封面、元数据或分组，`books` 表对下列 4 个字段组做独立时钟合并：

1. **阅读状态组** (`reading_status`, `reading_status_updated_at`)：
   - 规则：`ms(client.reading_status_updated_at) >= ms(server.reading_status_updated_at)` (`sync.ts:55`)。
   - **平局处理**：时间戳相等时**客户端胜出**。
2. **封面组** (`cover_hash`, `cover_updated_at`)：
   - 规则：`ms(client.cover_updated_at) >= ms(server.cover_updated_at)` (`sync.ts:100`)。
   - **平局处理**：时间戳相等时**客户端胜出**。
3. **元数据组** (`title`, `author`, `tags`, `metadata`, `metadata_updated_at`)：
   - 规则：`clientMs > serverMs ? client : server`；平局时（含未打戳的 `0 === 0`）**跟随整行胜者** (`sync.ts:136`)。
   - **空值保全防护**：`fields.metadata = fields.metadata ?? loser.metadata` (`sync.ts:147`)。胜者若携带空的 `metadata`（null/undefined），严禁覆盖输家已有的详细简介，避免整库简介被空字段冲掉（issue #5912）。
4. **分组组** (`group_id`, `group_name`, `group_updated_at`)：
   - 规则：时间戳不同时新者胜 (`sync.ts:197`)。
   - **平局处理**：时间戳相等时，**有分组的一侧胜出** (`hasGroup(client) !== hasGroup(server)` 则有值者胜，`sync.ts:198-200`)；两侧均有分组或均无分组时才跟随整行胜者。用户主动移出分组操作携带更新的 `group_updated_at` 仍能正常胜出。

### 4.3 字段嫁接与触发器更新 (`sync.ts:769-821`)
- **客户端赢得整行**：将更新的 status/cover/metadata/group 字段嫁接到客户端行中提交写入。
- **服务端赢得整行但字段更新**：将较新的字段嫁接到服务端行中写入，**保留服务端原来的 `updated_at`**；数据库触发器 `books_set_synced_at` 自动推进 `synced_at = now()`，以便其他设备拉取更新，且不会打乱用户本地书库按阅读时间的排序。

### 4.4 笔记去重、排序与墓碑 (`sync.ts:224-254, 440, 874`)
- 去重键：拉取去重键为 `id`，数据库主键为 `(user_id, book_hash, id)`。
- 排序依据：取 `latestChangeMs(rec) = Math.max(ms(rec.updated_at), ms(rec.deleted_at))`。
- **同刻墓碑决胜**：当最新时间戳相同时（`at === best.at`），**墓碑记录胜出**（`!!rec.deleted_at && !best.rec.deleted_at`，`sync.ts:246`），彻底杜绝已删笔记在弱网并发下被意外复活。

---

## 5. 进度同步与 XPointer / CFI 规范 ✅

### 5.1 Kindle 端写入要求
- **格式规范**：Kindle 端基于 crengine 排版，**原生写入 `config.xpointer`**。
- **互通性保证**：依据 `SYNC-005` 交叉验证实测，墨阅 crengine 与 KOReader 的 XPointer 在三本书、132 个单点和 48 个选区的用例中未发现不一致，可直接互通，**暂不需要转换层**（未覆盖竖排、ruby、复杂表格、MathML）。
- **CFI 写入**：Kindle 端无 foliate-js 引擎时，`location` 保持留空（null/undefined），严禁写入猜测或错误的值。

### 5.2 Kindle 端读取要求
- **解析优先级**：
  1. 优先读取并使用 `xpointer`（crengine 原生跳转）；
  2. 仅当无 `xpointer` 时，才尝试解析 `location`（CFI）。
- **彻底废除 progress 比例兜底**：
  - 源码核查证据：`src/app/reader/hooks/useProgressSync.ts:328-338`。
  - 结论：**源码中未实现 progress 比例兜底，且官方注释明确因跨引擎页码不一致（#5980）拒绝采用**。若 XPointer 无法解析且无有效 CFI，客户端保持原位并提示同步失败，**严禁按页码比例盲跳**。

### 5.3 待决事项：纯 CFI 记录处理 ⏳
- 当远端（如旧版 iPhone 客户端）仅推送了 CFI `location` 且未提供 `xpointer` 时：
  - **当前策略**：Kindle 端保持原位，不做不可靠跳转；
  - **待决**：是否后续由墨阅服务端增加 CFI 转换接口，或由 Kindle 端引入简易映射，交 Leader 决定。

---

## 6. 高亮与批注选区规范 ✅

1. **端点表示**：
   - 数据结构：`Annotation.position = (xpointer0, xpointer1)`，分别对应 `DBBookNote.xpointer0` 和 `DBBookNote.xpointer1`。
   - 书签记录：`xpointer0` 记录书签锚点，`xpointer1` 置为 null。
2. **跨文本节点选区处理**：
   - 同步协议只负责字符串无损透传；
   - 依据 `SYNC-005 §6.4` 结论，Kindle 客户端渲染划线与选区取字时，应在 C3 阶段直接调用 crengine 的 `ldomXRange::getRangeText()` 与 `getSegmentRects()` 接口，避免前端词切分器退回页首/页尾。

---

## 7. 阅读统计同步契约 ✅

1. **云端接口支持** (`sync.ts:442-629, 935-970`)：
   - 墨阅服务端支持统计云端同步：
     - 拉取：`GET /api/sync?since=<ms>&type=stats&limit=1000`；
     - 推送：`POST /api/sync`，Body 携带 `statBooks` 与 `statPages`。
2. **服务端合并规则**：
   - 写入调用 Supabase RPC `upsert_stat_pages`，主键为 `(user_id, book_hash, page, start_time)`；
   - 规则：**最长阅读时间胜（longer-duration-wins）**，仅当新记录的 duration 严格大于现有记录时才更新。
3. **Kindle 端对应关系**：
   - Kindle 本地存储：`stats-YYYY-MM.jsonl`（`aristotle/crates/aristotle/src/stats.rs:56-67`）；
   - 字段映射：`PageStay` 字段与 `StatPageRecord` 字段 1:1 精确对应：
     - `book_hash` -> `book_hash: string`
     - `page` -> `page: number`
     - `start_time` -> `start_time: number`（Unix 秒）
     - `duration` -> `duration: number`（秒）
     - `total_pages` -> `total_pages: number`
4. **C3 节点范围**：
   - Kindle 端 C3 优先保证本地统计可靠写入 `stats-YYYY-MM.jsonl`，同步模块可直接复用该文件行向云端推送。

---

## 8. TXT 格式同步机制 ✅

1. **排版与定位**：
   - UI 任务 TXT-001 后，Kindle 端 TXT 文件走 crengine（转为缓存 EPUB 排版），进度字段同样为 `xpointer`。
2. **Readest 源码实现差异** (`src/services/bookService.ts:531-534, 610`)：
   - Readest 在导入 TXT 时，会首先调用 `TxtToEpubConverter.convert` 在内存生成 EPUB，之后**对转换后的 EPUB 计算 `partialMD5`**，格式被标识为 `EPUB`；
   - 若 Kindle 端直接对原始 TXT 文件计算 partialMD5，将产生不同的 `book_hash`，导致两端无法通过 `book_hash` 关联。
3. **决定（Leader，2026-11-05，暂定）**：
   - TXT 的 `xpointer`/`location` 不上云：Kindle 端 TXT 的 XPointer 指向转换后缓存 EPUB 的 `DocFragment[N]`，与 KOReader/Readest 的 TXT DOM 不可互通；
   - TXT 的高亮/笔记 v2 不上云，只存本地；
   - TXT 的进度比例同步依赖 `book_hash` 能两端关联；但 Readest 对转换后的 EPUB 计算哈希，Kindle 的转换器产物字节不同，哈希大概率对不上。因此 **v2 的 TXT 云端进度同步暂不做**（本地保存即可），是否经 `meta_hash` 关联另议；
   - 旧 TXT 进度为 MuPDF 页码（`Locator::Page`），由 UI 线按 `fraction` 恢复，与云同步无关。

---

## 9. 书籍文件存储 `/api/storage/*` ✅

### 9.1 端点清单

| 端点 | 方法 | 鉴权 | 说明 |
|---|---|---|---|
| `/api/storage/upload` | POST | Bearer | 申请预签名上传 URL，检查用户存储配额 |
| `/api/storage/download` | GET / POST | Bearer | 申请预签名下载 URL（单文件 GET，批量 POST） |
| `/api/storage/list` | GET | Bearer | 分页列出云端文件列表（支持按 `bookHash` 过滤） |
| `/api/storage/delete` | DELETE | Bearer | 删除云端存储文件及 `files` 记录（不删除 `books` 行） |

### 9.2 下载流程（Kindle C3 唯一必需端点）
- **请求**：`GET /api/storage/download?fileKey=<fileKey>`
- **权限**：校验 Bearer Token，必须属于当前登录用户 (`download.ts:15-18`)。
- **响应**：HTTP 200 `{ "downloadUrl": "https://..." }`。
- **签名有效期**：**1800 秒（30 分钟）** (`download.ts:147`)。
- **Kindle C3 约束**：Kindle 端 C3 范围**只需实现下载流程**，无需在墨水屏端实现大文件上传。

### 9.3 配额与上传控制 (`upload.ts:92-101`)
- 配额由服务端 `getUserPlanData(user.id)` 强制校验，超出 `quota + STORAGE_QUOTA_GRACE_BYTES` 时返回 HTTP 403 `{ error: "Insufficient storage quota" }`。
- 文件存储 Key 规范：`{user_id}/Readest/Books/{book_hash}/{book_hash}.{ext}`。

---

## 10. 设备配对与认证 🆕

### 10.1 配对接口状态核实
- **源码核对结果**：经全面检索 `apps/readest-app` 源码，**当前服务端未实现任何 `/api/crosspoint/device/*` 或 `/api/device/pair/*` 路由**。
- **契约定义**：**保留为 🆕 设计，明确标注为“服务端未实现，需墨阅仓库实现，不可当作现有接口”**。

### 10.2 建议的设备配对规范（ADR-005，待墨阅仓库实现）
```
POST /api/device/pair/start      (无鉴权)
  body: { device_name, device_model }
  → { pair_code: "ABCD-1234", poll_token, expires_in: 600 }

POST /api/device/pair/confirm    (Bearer，已登录用户在手机/网页端调用)
  body: { pair_code }
  → { ok: true }

POST /api/device/pair/poll       (无鉴权)
  body: { poll_token }
  → 202 { status: "pending" } | 200 { access_token, refresh_token, user: { id, email } } | 410 过期
```
- 配对码：Crockford Base32 编码（8 字符），有效期 10 分钟，一次性有效。

### 10.3 现有认证（Supabase GoTrue API）✅
在墨阅仓库实现上述配对接口前，Kindle 端使用标准的 Supabase GoTrue 认证接口：
1. **密码登录**：
   - `POST <supabase_url>/auth/v1/token?grant_type=password`
   - Headers: `apikey: <supabase_anon_key>`, `Content-Type: application/json`
   - Body: `{ "email": "...", "password": "..." }`
   - 返回：`{ access_token, refresh_token, expires_in, user }`
2. **Token 刷新**：
   - `POST <supabase_url>/auth/v1/token?grant_type=refresh_token`
   - Headers: `apikey: <supabase_anon_key>`, `Content-Type: application/json`
   - Body: `{ "refresh_token": "..." }`
   - 返回：`{ access_token, refresh_token, expires_in, user }`
3. **设置项配置要求**：
   - Kindle 客户端设置中允许用户自定义 API 基址、Supabase 基址和 Supabase Anon Key。
   - API 默认基址为 `https://web.readest.com/api`。
   - Supabase 默认基址为 `https://auth-cf.readest.com`，用于上述密码登录和续期请求。该地址为 Readest 官方认证中转，项目仍使用官方 Readest 的公开 Anon Key。
   - 全新设置、旧配置缺省与恢复默认均采用该默认认证地址；用户显式配置的自建地址按原有设置生效。

2026-11-11，Kindle 直连原 Supabase 主机发生连接重置，改用该官方中转后现有会话续期与云端书单读取成功，产品负责人确认测试 OK 并要求纳入默认安装包。官方客户端按路径转发密码登录与 refresh_token 请求，中转 Worker 使用相同 GoTrue 路径与请求体。[官方客户端实现](https://github.com/readest/readest/blob/main/apps/readest-app/src/utils/supabase.ts) [官方认证中转实现](https://github.com/readest/readest/blob/main/apps/readest-app/workers/auth-proxy/src/index.ts)

---

## 11. KOSync 兼容与文件型同步 ✅

### 11.1 KOSync 兼容接口 (`src/pages/api/kosync.ts`)
- 墨阅服务端的 `/api/kosync` 仅为供前端/Web 绕过 CORS 的代理端点，白名单支持：`/users/create`、`/users/auth`、`/syncs/progress[/<hash>]`。
- **Kindle 端策略**：Kindle 原生客户端直接通过标准 HTTP(S) 协议直连用户自建的 KOSync 服务或官方服务器，无需通过 `/api/kosync` 代理。

### 11.2 文件型同步（WebDAV 等）
- 目录布局与合并规则见 `docs/readest-sync-notes.md` 第 4 节，已在 `core/src/merge.rs` 完整实现。

---

## 12. 测试用例（Fixtures）✅

- 路径：`tests/fixtures/sync/*.json`。
- 清单：
  - `lww_basic.json`: 整行 LWW 基础用例（本地新 vs 远端新）；
  - `lww_ties.json`: 同毫秒平局处理（整行平局服务端胜、阅读状态平局客户端胜、元数据平局随行胜者、分组平局有值者胜）；
  - `tombstones.json`: `deleted_at` 墓碑参与整行胜负、同刻墓碑优先、合法复活已删书籍；
  - `field_level_lww.json`: 翻页整行更新不冲掉阅读状态/封面/元数据/分组，空 metadata 不覆盖有效值；
  - `notes_merge.json`: 笔记按 `id` 去重合并，比较 `max(updated_at, deleted_at)`，同刻墓碑胜；
  - `pagination_boundary.json`: 分页边界同毫秒补齐查询与 dummy book 热修复。

---

## 13. 附录：待决清单与差异说明

### 13.1 待决事项清单（Pending Decisions for Leader）
1. **⏳ 纯 CFI 记录定位策略**：
   - 当手机端推送仅包含 CFI（无 `xpointer`）时，Kindle 客户端无 foliate-js 转换层，此时是维持原位不跳转并提示失败（与 KOReader 一致），还是未来增加服务端/本地转换器？
2. **TXT 同步粒度**：已暂定，见 §8。遗留：是否经 `meta_hash` 关联 TXT 书籍实现比例同步，待 C4 再议。
3. **⏳ 设备配对端点落地计划**：
   - 墨阅仓库后续是否按 §10.2 实现 `/api/device/pair/*` 端点？在此之前 Kindle 客户端以输入邮箱密码直连 Supabase 为准。

### 13.2 与 S-4 调研报告的冲突澄清
1. **`page_count`**：S-4 报告称 `sync.ts:112-119` 存在 `page_count` 字段级合并。经核对当前墨阅源码，`sync.ts` 无此代码，`records.ts` 无此字段。以当前源码为准，予以移除。
2. **`tts_packs`**：S-4 报告称 `sync.ts:884-905` 存在 `tts_packs` 并集合并。经核对当前墨阅源码无此字段与合并，以当前源码为准，予以移除。
3. **`ink` 字段**：S-4 报告称 `DBBookNote` 包含 `ink` 字段。经核对当前 `records.ts:43-62`，无 `ink` 字段。以当前源码为准。
4. **`/api/crosspoint/device/*`**：S-4 报告称存在 crosspoint 设备扫码接口。经核实墨阅当前仓库未合入该接口，按任务约束保留为 🆕 待实现设计。

### 13.3 与 v1 草案的差异对照
1. **整行 LWW 规则**：v1 仅注明按 `updated_at`；v2 补全了 `deleted_at` 参与比较及同刻平局服务端胜（`sync.ts:737-738`）。
2. **字段级 LWW 规则**：v2 详述了 status/cover（平局客户端胜）、metadata（平局随行，空值保全不覆盖）、group（平局有值者胜）的确切逻辑。
3. **废除 progress 兜底**：彻底删除了 v1 中“都失败时用 progress 比例兜底”的虚构描述，依据源码标记为“明确不采用”。
4. **补全书籍文件存储**：v1 第 5 节为 ❓ 草案；v2 补齐了 `/api/storage/*` 完整契约、1800 秒签名期与配额机制，标明 Kindle 端只需下载。
5. **补齐阅读统计云端契约**：补齐了 `type=stats` 拉取与推送及 `upsert_stat_pages` 服务端 RPC 契约，明确了与 Kindle `PageStay` 的 1:1 映射。

---

## 14. 微信读书（WeRead）通道契约 v1 🆕

> 依据 WR-000 真账号实测（`tasks/WR-000/api-audit.md`，2026-11-18/19），基线为微信读书墨水屏客户端 API（E-Ink 2.1.2）。
> **本节与 §1–§12（Readest 通道）互相独立**：微信读书是外部权威端，同步语义是“与微信读书云对齐”，**不进入 §4 的 LWW 合并体系**。

### 14.1 通道与凭证
| 通道 | 网关 | 用途 | 凭证 |
|---|---|---|---|
| E-Ink（主） | `https://i.weread.qq.com` | 登录、书架、进度读、目录、章节下载、时长上报 | `vid + accessToken` 两个平文请求头；`refreshToken` 经 `POST /login` 轮转 |
| Web（写） | `https://weread.qq.com/web/*` | **精确进度写入**（`/web/book/read`，`rt=0`）、划线写入 | cookie `wr_vid/wr_skey/wr_rt`（WR-004 细化） |

**Web 凭证获取（WR-004 用，MiuRead auth.lua 对照）**：
1. `GET https://weread.qq.com/r/weread-skills`（无鉴权，落地页面会话 cookie 组，含稳定组 `ptcz/RK`）；
2. `GET https://weread.qq.com/api/auth/getLoginUid` → `{uid}`，生成登录二维码（二维码内容 = `https://weread.qq.com/web/confirm?uid=<uid>`）；
3. 轮询 `GET https://weread.qq.com/api/auth/getLoginInfo?uid=<uid>&otp=<otp>`（无鉴权；`otp` 为微信确认弹出的四位验证码，可为空）→ 响应 `Set-Cookie` 落地 `wr_vid/wr_skey/wr_rt`；
4. 续期：`wr_skey` 过期可经官方 Skill 凭证刷新（MiuRead `api_web.lua` 的 `skills_refreshed` 恢复模式），刷新端点形状 ❓ 留 WR-004 mini-spike 实测；兜底为重新扫码。

- 凭证存储复用 `SessionStore` 模式：0700 目录、0600 文件，禁止进入 Debug 日志与仓库。
- E-Ink 与 Web 凭证独立存储、独立过期处理。
- **官方 Agent Skill 网关（只读，合规优选）**：`POST https://i.weread.qq.com/api/agent/gateway`，`Authorization: Bearer <官方 API Key>`（App「我→设置→微信读书 Skill」获取，绑定 vid）；操作按官方 Skill 集合（书架/搜索/详情/笔记划线/统计/推荐/进度读 `/book/getprogress`）。MiuRead 用它作精确同步的独立读源与 Web 读源双观测（`api_web.lua progress_sources`）。墨阅接入时机：WR-002 后评估（需要用户手动输入 API Key，换取最合规的读通道）。

### 14.2 E-Ink 登录流（WR-000 实测）
1. `GET /wxticket?nonceStr=weread` → `{signature, timeStamp}`；
2. `GET https://open.weixin.qq.com/connect/sdk/qrconnect?appid=wxab9b71ad2b90ff34&noncestr=weread&timestamp=<ts>&scope=snsapi_userinfo,snsapi_timeline,snsapi_friend&signature=<sig>` → `{errcode:0, uuid}`；
3. 二维码内容 `https://open.weixin.qq.com/connect/confirm?uuid=<uuid>`；
4. 长轮询 `GET https://long.open.weixin.qq.com/connect/l/qrconnect?f=json&uuid=<uuid>&last=<code>`：404=已扫、405=确认（`wx_code`）、402=过期、403=拒绝、408=继续；
5. `POST /login`：`signature = sha256(timestamp + deviceId + random)`，`deviceType=3`，`installId=eink31+26位数字` → `{vid, accessToken, refreshToken}`。

### 14.3 端点契约（E-Ink 主通道）
| 端点 | 要点 |
|---|---|
| `GET /shelf/sync` | **始终返回全量书架**（MiuRead #17 实证：5 万本书每次刷新仍全量下发）；`synckey` 为服务端变更判定游标，客户端用于「游标未变则跳过应用」，不做差量合并；响应行含 `bookId/title/format/finished/secret/progress(0-100)/readingTime/archive`。大书架（>万本）的过滤策略（MiuRead #17 书单过滤）留后续版本，v1 目标机不做 |
| `GET /book/getProgress?bookId=` | 坐标模型 `(chapterUid, chapterIdx, chapterOffset)` + `progress%/readingTime/summary/appId/bookVersion`；另含 `tts` 子记录 |
| `POST /book/chapterInfos` | **请求体**：`{"bookIds":[<bookId>],"synckeys":[0],"updateTimes":[0],"maxfreeIdx":[0]}`；目录：每章 `chapterUid/chapterIdx/title/wordCount/price/paid/tar?/files[]` |
| `GET /book/bookmarklist?bookId=&synckey=` | 划线差量（自请求 synckey 起）：行含 `bookmarkId`（增量合并键）、`chapterUid`、`chapterIdx?`、`range="start-end"`；`synckey` 为版本游标（下次请求回传） |
| `GET /review/list?bookId=&synckey=` | 想法/点评差量：`reviewId`、`chapterUid?`、内容与可见性字段；`synckey` 语义同上（差量游标，非页码） |
| `GET /book/chapterdownload` | 参数串：`bookId&chapters=0,<uid>&bookType=epub&bookVersion=<v>&pf=wechat_wx-2001-android-100-weread&pfkey=pfKey&zoneId=1&quote=&release=1&stopAutoPayWhenBNE=1&preload=2&preview=0&offline=1`；**bookVersion 取值链**：`getProgress.book.bookVersion` → TOC（`chapterInfos`）的 `book.version`/`synckey`（WR-000 实测：TOC synckey == bookVersion；MiuRead 同款兜底）——三条全缺才报 `MissingBookVersion`；EPUB 首次必含公共资源章 0；TXT 用 `bookVersion=0`；响应头 `encryptkey`(base64) + ZIP 体 |
| `POST /book/batchUploadProgress` | 见 14.5 签名；返回 `{"succ":1}` 且**回执才算成功**（HTTP 200 不等于成功） |

**`bookVersion` 取值链**（WR-004a 返工裁定，2026-11-19）：`getProgress.book.bookVersion` → `chapterInfos` 的 `book.version` → `chapterInfos` 的 `synckey`（十进制字符串）→ 三者皆缺才报 `MissingBookVersion`。不得猜版本，也不得把 TXT 专用的 `0` 当作缺失兜底。

**章节包解密**：`material = vid 的 UTF-8 字节重复至 32 字节`；`AES-CBC(key=material[0:16], iv=material[16:32])` 解 base64 信封 → PKCS7 去垫片 → ZIP 密码；ZIP 内 `Text/*.xhtml`（明文）+ `Images/ + Styles/ + info.txt`（章节清单）。

**下载资格红线**：仅当 TOC 标注 `price<=0 或 paid>0` 才可请求；客户端在请求前强制校验，不满足即拒绝（无 Web 回退时不下载）。

### 14.4 进度写入规则（WR-000 负结果固化）
1. E-Ink `POST /book/read` 为心跳/时长通道：签名可通但**不动云端位置/百分比**，且会以发送值覆盖记录的 `appId/summary`——因此心跳**必须先读云端再原样回显**（appId、summary、chapterUid/chapterIdx/chapterOffset 均回显自刚读到的 `getProgress`，不用本地推算覆盖）；
   **心跳规格**：body = 14.5 时间态 DTO + 回显坐标字段；内层签名 parts 与 §14.5 相同的 8 元列表（vid, deviceId, appId, bookId, risk, timeZone, readingTime, "0"），**无 hours、无外层 config_token 签名**（单书直发）；回执语义同 §14.3（仅 `succ:1`）。
2. **精确进度写 = Web `POST https://weread.qq.com/web/book/read`**（JSON 表单，cookie 鉴权，`Referer: https://weread.qq.com/web/reader/<e(bookId)>k<e(chapterUid)>`），协议 v1（weread.koplugin protocol.lua 对照）：
   - 混淆函数 `e(v)`：`h=md5hex(v)`；纯数字串 → 每 9 位转 hex 分块，否则字节 hex；输出 `h[0:3] + type_flag(数字"3"/其他"4") + "2" + h[-2:]`，各分块前置 2 位 hex 长度、以 `"g"` 相连，不足 20 位用 `h` 前缀补足，末尾追加 `md5hex(输出)[0:3]`；
   - 请求字段：`appId=web_app_id(UA)`、`b=e(bookId)`、`c=e(chapterUid)`、`ci`(chapterIdx)、`co`(章内偏移)、`sm`(summary 的 UTF-8 安全截断 ≤20 码位)、`pr`(0-100)、`ct`(秒)、`ps`(psvts)、`pc`(pclts 或 `e(ct)`；为空/0 时重算)、`rt`(本次时长秒)、`ts`(毫秒+0-999)、`rn`(0-999)、`sg=sha256hex(ts+rn+token)`（`token` 默认 `"3c5c8717f3daf09iop3423zafeqoi"`）、`s=sign(sorted_query(params))`；
   - `web_app_id(UA)`：取 UA 空格分词前 ≤12 个词的 `len%10` 连成数字前缀，再叠 `hash=0x83*hash+byte(i)`（mask 0x7fffffff），输出 `"wb"+前缀+"h"+hash`；
   - `sign(q)`：`a=b=0x15051505`，自尾部两两一组倒序：`a ^= byte(i)<<((len-i+1)%30)`、`b ^= byte(i-1)<<((i-1)%30)`（均 mask 0x7fffffff），结果 `(a+b)` 小写 hex；
   - `sorted_query`：键排序（排除 `s`）后以 `&` 连接 `k=<percent_encode>`；`percent_encode` 保留集 = `A-Za-z0-9-._~`（其余一律 `%XX`，含 `!'()*`——与参考实现 weread.koplugin protocol.lua 的 `gsub("([^%w%-_%.~])")` 一致，非 JS `encodeURIComponent` 字面语义）；布尔/null 用 JS 字面量；
   - **enter 载荷**（会话首报）= 上述字段去掉 `rt/ts/rn/sg`；**period 载荷** = 全字段（`ts` = Unix 毫秒取整）。写请求一律不自动重试；**「不重发」语义 = 绝不盲重发**——重读云端确认未落库后允许在新裁决下再写（2026-11-19 Leader 裁定，WR-004b L1 Sugg-1）；
   - 服务端回执 `{"succ":1}`（或 `true`）才算成功。
3. 仲裁语义（MiuRead 同款）：开书后台核对云端 → `LOCAL_NEWER / REMOTE_NEWER / ALIGNED / CONFLICT`；`REMOTE_NEWER/CONFLICT` 时**禁止自动写回**（write fence）。

### 14.5 时长上报签名（WR-000 实测 `succ:1`）
- 内层（每本书）`sign([guest_token, random, now, parts.join("_")])`：
  - `sign`：前缀 `"5a6f1"`（原文）+ 各 part 逐字节过 `REMAP` → 结果数组按字节序升序 → `sha256hex(rotate(sha256hex(rotate(join))))`；`rotate(v)` = 全字节 XOR 校验 `%11` 再 `%len` 的循环右移；sha256 输出 hex；
  - `parts = [vid, deviceId, appId, bookId, risk, timeZone, totalSeconds, "0", …每桶 "startOfHour_zone_readingTime_ttsTime"]`；
  - 时段按 **GMT+8 小时桶**切分；`guest_token` 取 `GET /feature` 的 `feature.guest_token`，无覆盖时用客户端默认 `"5ecdcfd7f"`；
- 外层：`sha256hex(String(timestamp_ms) + config_token + String(outer_random))`；`config_token` = `GET /config?token=1` 响应的 `token` 字段；
- 时间态 DTO（BaseBookReadPostBody）：刻意不带章节坐标。

`REMAP`（256 字节，十进制，索引=原字节值）：
```
52,202,85,64,29,182,147,198,49,48,41,53,50,167,184,17,194,181,22,250,139,177,36,164,16,144,4,233,8,248,59,138,
156,140,68,249,188,92,105,226,161,218,210,211,117,137,247,30,45,80,86,215,114,83,191,34,251,32,15,1,46,69,135,110,
102,72,242,224,205,254,103,169,67,244,148,81,206,165,74,238,19,38,142,204,170,51,20,93,14,57,187,207,145,43,129,77,
234,153,236,26,44,133,197,217,54,116,75,24,225,241,61,157,65,159,180,23,13,214,76,190,220,175,151,40,119,240,98,255,
113,193,200,39,143,108,104,168,155,230,89,28,27,18,9,152,78,63,6,55,0,186,31,10,25,47,201,213,208,87,73,111,
253,37,228,97,12,66,203,150,100,95,219,173,96,35,141,154,109,195,196,94,62,185,146,106,189,91,7,127,118,149,237,79,
171,132,122,128,231,120,199,229,235,115,131,107,252,56,70,125,71,101,179,82,99,58,5,209,239,163,166,222,158,60,2,174,
178,123,160,246,243,42,192,172,134,3,90,84,11,245,130,212,126,227,223,176,216,221,33,232,124,136,162,121,88,112,183,21
```

### 14.6 数据映射
- `bookId ↔ book_hash`：下载重建的 EPUB 以产物 `partialMD5` 入库，本地另存 `bookId↔book_hash` 映射表（WeRead 书不参与 Readest `meta_hash` 关联）；
- 坐标换算：下载时保留章节映射表（WeRead `chapterUid/chapterIdx` ↔ EPUB spine 序），XPointer → 章内字符偏移 → WeRead 坐标；反向同；**章内字符偏移基准 = Unicode scalar（Unicode 码位，等价 crengine `lString32` 与 `text().N` 的字符单位）**，纯空白文本节点视为格式、不推进偏移；XPointer 文本节点索引越界时钳制到节点末字符（不得越过一位）；真账号双向校准在 WR-004b 验收，实测偏差则回写本条；超长文本锚点需校验/救援策略（MiuRead #114 教训）；
- 划线/想法区间：`range="start-end"` 为**半开区间**（start 含、end 不含，字符基准同上条 Unicode scalar；分隔符 `-` 或 `,`）；映射不到的条目降级章节级并计数披露，不得静默丢弃（WR-006 L1 Must-1/2 裁定，2026-11-19）；`bookmarkId`/`reviewId` 为增量合并键；
- 时长片段：`stats-*.jsonl` 的 `PageStay{start_time,duration}` → 14.5 小时桶；上报队列独立存储，**无明确成功回执不清理、不重发**；上传后检测云端位置变更即暂停补传。
  - 上传语义（WR-005 L1 裁定，2026-11-19）：每批上传前读一次 `getProgress` 记录位置、成功回执后再读一次核对——位置被他人端改动则暂停补传待手动恢复；`unconfirmed` 片段单调累积、只在明确回执后清理；限频冷却 15 分钟跨重启保留；开关关闭仅停新采集，**旧队列保留待重新开启**；`batchUploadProgress` body 的 `bookVersion` 缺失时取 `0`；队列文件版本不识别时**改名隔离**（不得静默清空）；enter 载荷**每阅读会话仅一次**（会话首写时发，后续 period 不重发）。

### 14.7 错误码与风控
`-2012`（伴随 HTTP 401）= **accessToken 过期**：仅对幂等/只读请求允许刷新凭证后重试**一次**，写请求一律不重试（写可能已被提交）；`-2011` = 凭证失效（终态，引导重新扫码）；`-2041` = 需人工验证（**禁止自动绕过**，提示用户去官方 App 完成后重试）；`-10102/-2014` = 限频（立即停止、冷却）；`res.weread.qq.com` 直链需 `vid/accessToken` 头，无头返回 401 JSON。（裁定记录：WR-001 L1 Must-1/2，2026-11-19，依据 WR-000 实测与 weread-omni TokenManager 语义）

---

## 15. 坚果云（Jianguoyun / Nutstore）WebDAV 通道契约 v1 🆕

> **与 §1–§12（Readest 通道）及 §14（微信读书通道）互相独立**：坚果云作为第四书库源（`BookSource::Jianguoyun`）与独立多端进度/笔记同步通道，基于标准 WebDAV（RFC 4918）适配坚果云官方接口，无专有封闭依赖，所有设备只要连接同一坚果云 WebDAV 目录即可实现跨端书库与阅读进度/高亮互通。

### 15.1 端点与认证
| 项目 | 规范 |
|---|---|
| 默认服务地址 | `https://dav.jianguoyun.com/dav/`（支持用户自定义子目录或兼容 WebDAV 地址，允许 `http://` 仅限 loopback / 私网 IPv4，复用 `aristotle_net::endpoint::is_allowed`） |
| 鉴权方式 | HTTP Basic Auth（`Authorization: Basic base64(email:app_password)`），使用坚果云「安全选项 → 第三方应用管理」生成的**应用密码**（非登录密码）。HTTPS 下采用预发送 Basic 头，避免每次 WebDAV 请求多耗一次 401 往返（节省坚果云免费版 30 分钟请求配额） |
| 凭证存储 | 写入 `/var/local/aristotle/accounts.json`（0700/000 目录、0600 文件，复用 `aristotle_net::store`）；支持 `jianguoyun.json` 导入后自动擦除明文密码；所有 `Debug`/`Display` 必须对密码与 `Authorization` 头脱敏 `[REDACTED]` |
| 防火墙放行 | `accounts.allow_entries()` 自动将 WebDAV `host:port` 登记为 `# aristotle:jianguoyun`；受限防火墙模式（`scoped`）下自动放行 |

### 15.2 目录浏览与书籍发现（`PROPFIND`）
- **请求**：`PROPFIND <dir_url>`，`Depth: 1`，`Content-Type: application/xml; charset=utf-8`，请求体查询 `displayname`、`resourcetype`、`getcontentlength`、`getlastmodified`、`getetag`、`getcontenttype`。
- **路径编码**：相对路径按 `/` 分段后逐段 UTF-8 percent-encode（保留 `A-Za-z0-9-._~`），确保中文书名/目录名在坚果云正常访问；禁止 `..` 路径穿越。
- **XML 解析**：兼容任意命名空间前缀（`D:`、`d:`、`DAV:` 或默认命名空间），以元素 local name 匹配 `multistatus`/`response`/`href`/`propstat`/`prop`/`resourcetype`/`collection`/`displayname`/`getcontentlength`/`getlastmodified`/`getetag`/`getcontenttype`。
- **条目过滤与排序**：
  - 自动跳过当前被查询的目录自身条目（比较归一化后不含尾 `/` 的 decoded path）；
  - 隐藏点文件与同步元数据目录（名称以 `.` 开头，如 `.moyue`、`.DS_Store`，以及 `*.sdr`）；
  - 文件夹优先按名称不区分大小写升序排列；文件仅保留受支持的电子书格式（`epub`、`pdf`、`txt`、`mobi`、`azw3`、`fb2`、`cbz`、`djvu`，不区分大小写），按名称升序排列。

### 15.3 书籍下载与本地归属
- **下载**：`GET <file_url>` 流式写入 `<library_root>/jianguoyun/<safe_name>.<ext>`，先写隐藏 `.part` 临时文件，校验非空与大小上限（`MAX_BOOK` 与剩余空间 `KEEP_FREE`），完成后原子重命名并计算 `partialMD5` 入库。
- **取消与清理**：取消下载或任一环节失败时必须立即删除 `.part` 临时文件。
- **渠道标记**：下载入库后将 `partialMD5` 写入 `<data_dir>/jianguoyun-channel.json`；本地书库封面与阅读器通过 `jianguoyun-channel.json` + 路径 `jianguoyun/` 识别 `BookSource::Jianguoyun`。

### 15.4 进度与笔记多端同步文件布局（`/.moyue/sync/`）
- **存储路径**：`<base_url>/.moyue/sync/<book_hash>.json`（每本书独立单文件，`<book_hash>` 为 32 位小写十六进制 `partialMD5`，拒绝含 `/`、`..` 或非十六进制字符的哈希）。
- **目录创建**：首次 `PUT` 或收到 `404`/`409` 时，自动依次 `MKCOL <base_url>/.moyue/` 与 `MKCOL <base_url>/.moyue/sync/`（`201`/`200`/`405`/`301` 均视为目录已存在），然后重试 `PUT` 一次。
- **JSON 载荷（`JianguoyunBookSync`，camelCase，schema `version = 1`）**：
  ```json
  {
    "version": 1,
    "bookHash": "0123456789abcdef0123456789abcdef",
    "title": "三体",
    "author": "刘慈欣",
    "remotePath": "/Books/三体.epub",
    "progress": {
      "xpointer": "/body/DocFragment[5]/body/p[12]/text().34",
      "cfi": null,
      "fraction": 0.425,
      "page": 85,
      "totalPages": 200,
      "chapterTitle": "第五章",
      "updatedAtMs": 1763865600000,
      "deviceId": "KINDLE-OASIS-2"
    },
    "notes": [
      {
        "id": "note-uuid-1",
        "kind": "highlight",
        "xpointer0": "/body/DocFragment[5]/body/p[12]/text().0",
        "xpointer1": "/body/DocFragment[5]/body/p[12]/text().20",
        "text": "给岁月以文明",
        "note": "名句",
        "color": "yellow",
        "createdAtMs": 1763865500000,
        "updatedAtMs": 1763865600000,
        "deletedAtMs": null
      }
    ]
  }
  ```
- **合并与冲突仲裁规则**：
  - **进度合并（LWW）**：比较 `progress.updatedAtMs`，时间更新者胜；同毫秒时优先 `fraction` 较大者，仍相等时以远端为准（保证确定性）。远端不存在（HTTP 404）返回 `None` 而非错误。
  - **笔记/高亮合并（按 `id` 级 LWW）**：有效时间戳 `eff = max(updatedAtMs, deletedAtMs.unwrap_or(0))`；有效时间戳大者胜；**同毫秒时墓碑（`deletedAtMs.is_some()`）胜**（与 §4.2 一致），同毫秒且删除态相同时以远端为准（保证跨设备单轮收敛，不产生乒乓回写）；保留墓碑记录以便删除跨端传播。
  - **同步时机**：支持阅读菜单手动「坚果云拉取」「坚果云推送」，以及开书自动拉取（仅远端更新时前进跳转）与关书/休眠自动推送（可配置 `auto_push` 开关，失败入 `pending_queue` 待下次重传）。

### 15.5 坚果云错误码与限流语义
| HTTP 状态 | 语义 | 客户端行为 |
|---|---|---|
| `200` / `201` / `204` / `207` | 成功（`207 Multi-Status` 为 `PROPFIND` 正常响应） | 解析结果 |
| `401` | 账号或应用密码错误 | 返回 `AuthFailed`，提示检查邮箱与应用密码 |
| `403` | 未开启 WebDAV 权限或被拒绝 | 返回 `Forbidden`，提示在坚果云网页端开启第三方应用密码 |
| `404` | 远端路径/同步文件不存在 | 同步拉取返回 `Ok(None)`；目录浏览返回 `NotFound` |
| `405` | `MKCOL` 目录已存在 | 视为目录就绪，继续后续操作 |
| `409` | `PUT`/`MKCOL` 父目录不存在 | 自动补建父目录（`.moyue` / `.moyue/sync`）后重试一次 |
| `429` / `503` | 坚果云 API 频次限制（免费版 30 分钟配额） | 返回 `RateLimited { retry_after_secs }`，**不盲目重发**，界面提示稍后重试 |
| 其它 5xx / 网络错误 | 临时网络或服务端异常 | 返回 `Server` / `Network` / `Timeout`；自动推送失败入 `pending_queue` |
