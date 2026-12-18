# AGENTS.md — dsh-rust-gui

> 本文件是 dsh-rust-gui 的项目宪法。所有提交者（人或 agent）必须遵守。创建于 2026-12-19。

## 一、项目定位

- **dsh-rust-gui**：Rust 实现的 DeepSeek Harness 终端 GUI，**100% 复刻 dsh web UI 0.3.0-rc.3 的全部功能**。
- 核心目标：**安全、高性能、低占用资源**。对标工业标准（ripgrep/helix/zed 的工程纪律），**不是**快速原型。
- 功能唯一事实来源：`docs/功能清单.md`（六域全量条目）。规格驱动开发（SDD）：规格→设计→实现→验收，每阶段文档落在 `docs/`，与代码同步演进。

## 二、Rust 工程纪律（业界标准，强制）

1. **工具链**：stable Rust，MSRV 记录于 `rust-toolchain.toml`；提交前 `cargo fmt --check` 与 `cargo clippy -- -D warnings` **必须全绿**。
2. **模块化**：
   - 每个 crate 单一职责；依赖方向只允许 `app → 库 crates`、`库 crates → protocol`，**禁止反向/循环依赖**（cargo-deny/tree 校验）。
   - 新增功能先立 crate 或模块的公开 API（文档注释含 `# Examples`），评审通过再实现。
   - 单文件 ≤500 行（超了拆子模块）；单 crate 文件数合理分层 `mod.rs` 只做 re-export。
3. **函数可控**：
   - 单函数 ≤60 行（不易拆的 `match`/状态机除外，须注释原因）。
   - 圈复杂度 ≤10（`clippy::cognitive_complexity` deny）；层级 ≤4。
   - 公开函数必须有文档注释（`//!`/`///`）说明契约、错误与副作用。
4. **错误处理**：
   - 库内用 `thiserror` 定义领域错误类型；禁止 `unwrap()/expect()/panic!()` 出现在非测试代码（`#![deny(clippy::unwrap_used)]` 于 lib crates）。
   - 边界（网络/IO/协议解析）错误必须可视化到 UI（用户可见的降级提示），禁止静默吞错。
5. **安全**：
   - 禁止 `unsafe`（极少数需 FFI 场景须评审 + `SAFETY` 注释 + 独立安全评审）。
   - 任何进入终端的文本必须做控制字符/ANSI 注入净化（包一层 `sanitize`），未知来源数据永不直接 `write` 到 stdout。
   - 秘密（token/cookie/key）禁止进日志、错误链、session dump；`Debug` 派生对有秘密字段的手写实现。
6. **性能/资源纪律**：
   - 内存预算：常驻 RSS ≤ 80MB（对照：dsh web host ≈3GB）；事件流折叠有上限裁剪；大文档分页。
   - 渲染：ratatui 增量渲染，每帧 ≤32k diff cell；无轮询忙循环（事件驱动）。
   - 禁止在渲染路径做网络 IO。

## 三、测试纪律（铁律）

1. **三层测试**：
   - 单测：模块内 `#[cfg(test)]`，无网络；覆盖契约/解析/净化/折叠/视口。
   - 集成测试：`tests/` 下 + `#[ignore]`，连接**运行中的 dsh host**（`DSH_URL` 环境变量），验证协议面。
   - 验收测试：`docs/验收矩阵.md` 逐条对应 100% 复刻清单；每条有可执行判据。
2. **默认 `cargo test` 必须全绿**才可提交；`#[ignore]` 用例须在验收阶段用真实 host 全跑并留证据。
3. 提交前必跑：`cargo fmt --check` + `cargo clippy -- -D warnings` + `cargo test`（三绿）。
4. 覆盖率：库 crates ≥70%（`cargo-llvm-cov`），提交附摘要。

## 四、SDD 流程（规格驱动，不可跳过）

| 阶段 | 产物 | 位置 |
|---|---|---|
| 规格 | `docs/SDD-计划.md` + `docs/功能清单.md` | 先于一切编码 |
| 设计 | `docs/架构设计.md`（crate 图/状态机/数据流/错误模型） | 编码前 |
| 实现 | 代码 + 模块级 doc 注释 | 按 crate 顺序 |
| 验收 | `docs/验收矩阵.md` + 测试证据 | 每个里程碑 |

- 一个里程碑一个分支（`feat/<milestone>`），合入 main 需：评审 + 测试全绿 + 验收证据。
- **发现错误立即修**（禁带病推进）：clippy/test/验收红 = 阻塞，修复并记录根因。

## 五、协作规范

1. **分支**：`feat/*`、`fix/*`、`docs/*`；main 禁直接提交。
2. **Commit**：Conventional Commits（`<type>(<scope>): <中文主题>`）；scope = crate/域。
3. **仓库边界**：本仓独立 git 仓库（非嵌套被跟踪目标）；mydsh 侧以 `.gitignore` 排除本目录。依赖不入库（`Cargo.lock` 除外——二进制/应用仓库必须提交）。
4. **文档与代码同步**：公开 API 变更必须同步 `docs/架构设计.md`；功能清单条目实现状态在验收矩阵勾选。
5. **CI**（GitHub Actions，强制）：fmt/clippy/test/coverage + MSRV 矩阵，红灯禁合并。

## 六、终止性规则

- goal 模式下**禁止向用户提问**；不确定先取证（读源码/实测），裁决写入文档。
- 每个回合结束必须留证据（命令输出/测试结果/文件内容），无证据的声明不被采信。