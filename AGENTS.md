# AGENTS.md — 墨阅 Kindle 原生客户端

所有 AI 开发者（主力：`codex` / `agy`；辅助：`qodercli` / `dsh` / `mcode`）进入本仓库先读本文件，再读 `docs/PLAN.md` 的「当前节点」和自己的任务包 `docs/tasks/<任务号>.md`。流程与模型路由见 `docs/WORKFLOW.md`。

## 项目
- 墨阅 = 开源全端阅读器。本仓库是 **越狱 Kindle 原生客户端**（Rust），以 Aristotle 为底座、crengine 排版、对接 Readest 同步（路线 C，ADR-011）；手机/桌面端在另一个仓库（墨阅，Readest fork）。
- 许可证 AGPL-3.0-or-later。新增依赖必须与 AGPL 兼容（MIT/Apache/BSD/GPLv2+/GPLv3/AGPL 可以；GPLv2-only、专有不行）。
- 同步数据格式必须与 Readest / KOReader 兼容，以 `docs/sync-contract.md` 为准。

## 结构
| 目录 | 内容 |
|---|---|
| `core/` | 平台无关：书籍哈希、数据模型、合并规则、书库与进度、（C3）Readest 同步客户端 |
| `engine/` | 排版引擎 FFI：crengine-ng（EPUB/FB2/TXT），依赖 `platform` 的 `GrayBuffer` |
| `platform/` | 只保留 `GrayBuffer` 等基础类型（ADR-011） |
| `aristotle/` | Kindle 客户端底座：Aristotle 的 subtree 导入（HAL、UI、书库、app），内含 Plato 子模块；目录内沿用上游代码风格（ADR-012） |
| `eink/`、`simulator/` | 旧路线占位，停止开发，待删除（ADR-011） |
| `kual/` | 设备探测 KUAL 扩展 |
| `docs/` | 方案、计划、决策、协议 |

## 必须遵守
1. **只做任务包里写明的事。** 发现需要超出范围的改动 → 停下，在任务里说明原因并标 blocked，不要自己扩张。
2. 每次提交前必须通过：
   ```
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
   等价于运行 `scripts/check.sh`。
3. `unsafe` 只允许出现在 FFI 模块，每处配 `// SAFETY:` 注释说明前提。
4. 不提交注释掉的代码、调试打印、TODO 无主项（TODO 必须写任务号，如 `TODO(CORE-012)`）。
5. 公共 API 写 `///` 文档注释；注释密度与周边代码一致，不写废话注释。
6. 提交信息用 Conventional Commits：`feat(core): ...`、`fix(eink): ...`，subject 英文，body 可中文。
7. **禁止 `git stash`**（并行 worktree 共享 stash），禁止 `git push`，禁止改写已有历史。
8. 不要修改 `docs/PLAN.md` 的节点表和 `docs/DECISIONS.md`——这两份由 Leader 维护。过程记录写在 `docs/tasks/<任务号>/notes.md`。
9. 协议相关改动：先确认 `docs/sync-contract.md` 已覆盖，否则标 blocked 请 Leader 更新契约。
10. 不在仓库里放密钥、账号、设备序列号。

## 分层验收
- Leader 在任务包预先定义 AC 编号、L0 命令、L1 清单和风险等级，执行方式见 `docs/WORKFLOW.md` 与本机 agent-team 技能。
- 低风险任务可由 L0 + 独立 L1 自动登记验收完成。L0 失败直接退回；高风险、争议、无法验证或连续两轮返工失败升级 Codex。
- 报告绑定源码内容及验收标准版本，改动后重新验收。数据、协议、安全、FFI、线程、OTA、HAL 及 UI 视觉按工作流升级，真机体验由 Human 验证。
- 提交、合并、发布仍按用户授权执行。

## 测试约定
- 纯逻辑放 `core`，必须有单元测试。
- UI/排版改动：在 `simulator` 用无头模式出图，与 `tests/golden/` 黄金图比对；黄金图更新必须在提交说明里写理由。
- 真机测试由 Human 执行，你只需在任务结果里写清「真机需要验证什么」。

## 交付格式（任务结束时的最终回复）
```
完成：<一句话>
改动文件：<列表>
验证：<跑了哪些命令，结果>
真机待验：<无 / 列表>
遗留：<无 / 列表>
```
