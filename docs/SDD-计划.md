# dsh-rust-gui SDD 计划（规格驱动开发，2026-12-19，egui 架构）

## 1. 目标与约束

- 100% 复刻 dsh web UI 0.3.0-rc.3 全部功能（docs/功能清单.md 六域约 120 条）。
- UI 框架：**egui/eframe**（即时模式 GUI，GPU 渲染，纯 Rust，跨平台单二进制）。
- 硬约束：安全（无 unsafe/秘密不落日志/输入净化）、高性能（事件驱动、增量渲染）、
  低占用（常驻 RSS ≤150MB，对照 web host ≈3GB）。

## 2. Crate 架构（模块化，依赖单向）

```
dsh-rust-gui/
├── crates/
│   ├── dsh-protocol/   # typert gateway 信封/方法/事件类型（serde，零 IO，零依赖 except serde）
│   ├── dsh-client/     # HTTP 网关(reqwest+cookie) + WS remote.mux 流(tokio-tungstenite) + 会话 cookie 管理
│   ├── dsh-core/       # 会话状态机/事件折叠/投影/裁剪（纯逻辑，零 IO，可测）
│   ├── dsh-plugins/    # 插件面板框架：RPC 可用性探测 + 通用面板注册（自动接入）
│   └── dsh-app/        # eframe/egui 界面（web 同构布局）+ bin 入口
└── docs/
```

依赖方向：app → plugins → core → protocol；client → protocol。禁止循环。
每个 crate 一个职责；公开 API 文档注释；`#![deny(clippy::unwrap_used)]`（见 AGENTS.md）。

## 3. 里程碑（每期一个分支 + 验收证据）

| 期 | 内容 | 验收 |
|---|---|---|
| M0 | workspace 骨架 + protocol 类型（信封/方法枚举/事件） + 单测 | cargo test 绿 |
| M1 | dsh-client：HTTP 网关（cookie 会话 + session/list/create/events 真实调用） | 集成测试连真实 host 全绿（#[ignore]，验收跑） |
| M2 | mux WS 流（remote.mux open/item/error + follow 流） + 重连 | 集成：实时收 assistant-stream chunk |
| M3 | dsh-core 折叠/投影/裁剪（0.3 事件→视图模型） + 单测 | fold 契约测试绿 |
| M4 | dsh-app：eframe 三栏骨架（左会话/中对话流+流式/右状态） + 输入行 + HUD | 窗口可开、真实对话可发可收 |
| M5 | goal/workspace/审批/提问/skills/jobs 面板 + `/sessions` 切换 | 功能清单会话+目标+工作区域全勾 |
| M6 | 插件自动接入框架（dsh-plugins：探测→面板注册） + 系统域面板 | 插件清单域全勾 |
| M7 | 验收：验收矩阵全勾 + 性能基准（RSS/帧时间） + 发布 v0.1.0 | 矩阵 100% |

## 4. 风险与对策

- egui 系统依赖（Linux X11/Wayland dev libs）→ M4 前装齐并记录 CI 步骤。
- mux WS 鉴权（cookie HttpOnly）→ client 层 cookie jar（reqwest cookie store）+ WS 握手带 Cookie 头。
- typert descriptor 字段差异（request/_request/扁平）→ protocol 层按方法表封装（已实测的形态）。
- 长会话内存 → core 折叠上限 + 分页（对照 web host 3GB 教训）。

## 5. 验收

- `docs/验收矩阵.md`：功能清单 120 条 ↔ 用例 ID ↔ 状态。
- 发布门禁：cargo fmt/clippy/test 全绿 + 集成测试真实 host 全跑 + 矩阵 100% + 性能基准达标。
