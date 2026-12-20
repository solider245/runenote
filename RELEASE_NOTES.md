# RuneNote v0.3.7

小批：真实语料 bench + sync 软链接安全 + 粘贴反馈。

- 新增真实语料 bench 脚本和独立 bench 目录（`~/AlmaProjects/runenote-bench`，8314 篇硬链接，本地 Hub 首推 57s / 无变更 1.07s，免费模型 AI 冒烟 200）。
- `sync.rs` 软链接规则对齐 vault #85：外部/坏链不读不同步，内部链跟随去重防环；新增 9 个测试。
- 粘贴图片 toast 提示 `assets/...` + 预览快捷键；editor/draft/disk 三处同步，焦点/光标合理；预览模式不切编辑。
- 验证：682 passed / 4 ignored；cargo check 0 warnings；acceptance 全绿（235 秒）。
