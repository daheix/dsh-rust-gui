# dsh-rust-gui

**Rust 实现的 DeepSeek Harness 图形客户端** —— 100% 复刻 dsh web UI 全部功能，egui 界面，安全/高性能/低占用。

- SDD：`docs/SDD-计划.md`（M0-M7 里程碑）｜功能清单：`docs/功能清单.md`｜架构：`docs/架构设计.md`
- 宪法：`AGENTS.md`（模块化/函数可控/三层测试/验收矩阵）

## 快速开始

```bash
cargo test                 # 单元测试
cargo run -p dsh-app       # 打开 GUI（M4 起接真实数据）
DSH_URL=http://host:3080 cargo test --test integration_live -- --ignored  # 真实 host 集成
```

## 状态

- M0 ✅ workspace + protocol（6 单测绿）
- M1 🚧 dsh-client HTTP 网关（集成测试已写，验收阶段对真实 host 跑）
- 路线图见 SDD。
