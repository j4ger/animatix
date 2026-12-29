# Audit and Measurement

Animatix provides a unified validation and measurement framework designed for both human authors and LLM agents. It verifies layout geometry, visual appearance, typography, and temporal continuity, using a "visual-first" deterministic pipeline.

**Core principle:** Facts are derived from the scene by the tool, verdicts are produced by rules, visual review provides intent, and regression is carried by PNG baselines. Authors and agents write `.amx` only — they never write assertion files, guess sample times, or tune ink thresholds.

## 三类使用者与判定权

在排版与动画视觉质量的验证中，不用想着把所有问题都由机器规则自动兜住，主要依然依靠开发者目视审阅。这与 Hyperframes 的设计哲学深度对齐：

> *"Look at the PNGs before tuning automated warnings: your eye catches what the auditor misses, and the auditor catches what the eye misses."*
> — Hyperframes ([DeepWiki](https://deepwiki.com/heygen-com/hyperframes/2.5-diagnostics-validation-and-check-gate))

| User | Workflow Focus |
|---|---|
| **LLM Agent** | 视觉循环 + `audit --delta` 自动感知新增变更 |
| **Human Author** | 视觉接触表 (Storyboard) + Diff 图片审阅 + 硬错误修复 |
| **CI Gate** | 硬错误检测 + Budget 预算控制 + Baseline 回归防护 |

Animatix 采用「视觉优先」的设计，将 Remotion `still` / Manim MCP 的经验内化为工作流：`storyboard` 返回信息量最大的节拍/区间，`audit` 提供硬事实（Error）、像素度量以及基于视觉的候选警告（Warning/Info）。

## 五步视觉工作流

1. **编写场景**：编写 `.amx` 源码。禁止写外挂断言文件或手写时间采样表。
2. **先看图（一等步骤）**：运行 `animatix storyboard <file>` 先生成接触表；或者运行 `animatix audit <file> --evidence <dir>` 渲染每帧与 per-finding 证据裁切图。**先直接看 PNG 图片**——你的眼睛能一眼发现重叠是否破坏可读性、过渡是否自然、静止帧是否完整。
3. **审阅 Findings（事实与候选）**：查看 `animatix audit <file> --format brief` 输出。
    - **硬事实**（如 `build.error`、`frame.blank`、`build.never-revealed`）：属于确定性缺陷，必须修复。
    - **观察候选**（如 `overlap.undeclared`、`actor.clipped`、`text.overflow`）：结合证据裁切图 (`crop_path`) 与源码位置定位。
4. **意图声明（源码标记）**：只有在**开发者目视确认某处重叠或溢出是刻意设计**之后，才在对应的 actor 声明前添加 `// layout: allow-* - <原因>`。
    - **标记的作用是「让下次报告更干净」，绝不是「为了让门禁满意而猜标记」。**
5. **基线回归与增量审计**：使用 `cargo xtask baseline <file>` 防护。在人工确认变更符合意图后执行 `cargo xtask baseline <file> --update`。通过 `--delta` 模式，在审计时只关注新增的问题。

### 修改已有场景

先保留修改前的完整报告，再用增量审计定位新问题；报告和预览放在本地输出目录。

```bash
mkdir -p target/review
animatix audit scene.amx --format json > target/review/before.json
# Edit scene.amx, then inspect the rendered images.
animatix storyboard scene.amx -o target/review/storyboard.png
animatix audit scene.amx --delta target/review/before.json --evidence target/review/evidence --format brief
```

退出码仍应检查；不要把无法运行的报告当作有效基线。需要放大时用
`animatix render scene.amx --at <t> -o target/review/frame.png`。

### 常见源码问题

- 数组元素通过 `for item, i in list` 和 `name[i]: Type` 生成。关键帧赋值可用
  `bars[*].opacity = 1 [0.4s]` 或 `bars[0..=2].scale = 0.95` 广播到已声明元素
  （区间必须写包含端点的 `..=`；`always` 内仍使用单个动态索引）；时间线调用使用
  具体索引（例如 `fade_in(target: bars[0], duration: 300ms)`）或 actor 列表。
- 第一个关键帧前声明且未显式设置 `opacity` 的 actor 默认不可见，需要入口调用
  或显式 opacity；在关键帧内声明则默认可见。
- `camera.zoom` 以场景中心缩放，可能把边缘元素推离画布。结合证据图判断裁切是否刻意。

完整语法见 [语言规范](spec.md)。保持场景结构完整，不要为了消除诊断批量添加豁免标记。

## 命令面

| 命令 | 职责 | 关键 Flags |
|---|---|---|
| `init [DIR]` | 从内置模板或 Markdown 脚本创建新项目（默认 `minimal`，直接导入 `std/*` 模块） | `--template minimal\|article\|explainer\|algorithm\|architecture\|code\|derivation\|metrics\|mechanism-3d\|shorts\|square\|narrated\|launch`, `--from <SCRIPT.md>`, `--theme`, `--appearance` |
| `eject` | 将内置 `std/*` 标准库模块导出到项目以便本地定制 | `-o/--output` |
| `doctor` | 诊断 GPU、字体、音频混流、视频编码器并管理托管 FFmpeg sidecar | `--format text\|json`, `--install`, `--reinstall`, `--remove`, `-y/--yes` |
| `fmt [PATHS...]` | 原地格式化 `.amx` 源码（固定 2 空格缩进） | `--check` |
| `check [PATHS...]` | 解析/构建诊断与静态 lint（自动向上查找 `animatix.toml` `[lint]`） | `--format text\|json`, `--config`, `--deny-warnings`, `--lint-only` |
| `audit [INPUT]` | 事实 + 缺陷 + 有界 anchors（默认不创建 `.animatix-runs/`） | `--format text\|brief\|json\|facts`, `--full`, `--at`, `--scene`, `--tier`, `--run-dir`, `--verify-frames`, `--policy`, `--anchors`, `--candidates`, `--evidence`, `--delta`, `--budget`, `--fail-on` |
| `storyboard [INPUT]` | 节拍感知 contact sheet / 动画脚本 / 交互式 HTML 审片 | `--mode beats\|plan\|animatic\|interactive\|cuts`, `--at`, `--cols`, `--max-frames`, `--compare`, `--scene`, `--fps`, `--hold` |
| `render [INPUT] [-o OUT]` | 统一扁平导出命令（按 `--format` 或 `-o` 后缀/目录自动路由：MP4/WebM/MOV/PNG/WebP/JPG/GIF/HTML/SRT/VTT/M4A/frames） | `--at`, `--fps`, `--duration`, `--hold`, `--set`, `--theme`, `--appearance`, `--preset`, `--encode-speed`, `--incremental[=auto\|always\|never]` |
| `narration` | 配音合成、试听、重录与转录规范化（字幕与音频导出已并入 `render`） | `build`, `voices`, `audition`, `retake`, `normalize` |
| `cargo xtask baseline` | PNG 回归防护 | `--update`, `--threshold` |

### 退出码
- `0`: Clean (或 baseline 匹配)。
- `1`: 检测到符合 `--fail-on` 阈值的问题 (或 baseline 不匹配)。
- `2`: 运行失败 (构建错误、输入无效、`--verify-frames` 采集失败或基线缺失)。

## audit 选项

- `--policy default|site|shorts`: 验证策略。`site` 追加静止构图约束；`shorts` 启用竖屏短视频平台 UI 安全区检查 `layout.platform-safe-area`（`default` 不包含平台硬编码安全区）。
- `--anchors <N>`: `--format brief` 模式下显示的 anchors 数量（默认 10）。
- `--candidates`: 包含 Info 级观察候选（默认过滤）。
- `--evidence <dir>`: 产出 per-finding 裁切 `<code>_<idx>_<t>s.png` 与标注图（全帧 + 2px 红框）。
- `--delta <FILE>`: 比较上一次 `audit --format json` 输出，保留完整 `findings` 并为每条标注 `baseline_state: "new" | "unchanged"`（`delta` 字段汇总 `new`/`resolved`/`unchanged`/`new_errors`/`new_warnings`）；`--fail-on` 仅评估新增 finding。
- `--budget <FILE>` / `--update-budget`: 棘轮预算，统计 Error+Warning。超限则 exit 1。
- `--fail-on error|warning|never`: Exit 1 判定阈值。
- `--tier fast|visual|deep`: 成本档位。`fast` 只求值结构事实；`visual` 增加一次 GPU 渲染；`deep` 再加显隐/遮挡复核。无 GPU 时 `visual`/`deep` 自动降级为 `fast`，相关 evidence 为 `unavailable`。
- `--format text|brief|json|facts`: 输出格式；`facts` 只输出测得事实，不评估审计规则；`brief` 输出紧凑 anchors 摘要（`kind: "audit.brief"`）。
- `--run-dir <DIR>`: 可选。仅在需要持久化多轮快照/receipt 时指定；省略时**默认不创建** `.animatix-runs/` 目录。
- `--verify-frames <PLAN_JSON>`: 按计划采集并校验精确帧，结果写入 `<run-dir>/round-<N>/verify-frames/`。

## Schema v5

`audit` 与 `audit.brief` 输出使用 `schema_version: 5`，其中 `target.canvas_size` 是逻辑画布。

`target.camera_shots` 按全片时间列出跟拍和群组取景区间，单位为毫秒。单主体跟拍帧提供 `camera_follow_anchor`、`camera_follow_aim` 和 `camera_follow_actual`，单位为画布像素。三者分别表示基础锚点、完整锁定时的预期位置和主体点的实际位置。参见[运镜审片指南](camera.md#inspect-a-scene)。

`cargo xtask baseline` 输出仍使用 `schema_version: 3`，快照清单的 `resolution` 记录实际像素。

### 核心结构
- **Top-level (`audit`)**: `schema_version, kind, input, passed, failed_stage, next_action, target, render, pipeline, sample_times_s, frames, coverage, source_sha256, imports_sha256, run, storyboard, findings, summary, suppressed`。可选 `delta`, `budget`, `verify_frames`。
- **`run` / `best_round`**: `run{run_dir, receipt_path, round, best_round}`，其中 `best_round{round, errors, warnings, source_snapshot}`；`source_snapshot` 为目录路径 `round-<N>/source_snapshot/`（按相对路径保存源码快照）。
- **`summary`**: `errors, warnings, infos, candidates, skipped, waived, suppressed, new_since_prev`。
- **`verify_frames`**: `status`, `receipt_path`, `output_dir`, `fps`, `frame_count`, `plan_sha256`, `frames[]`, `error`（仅失败时）。
- **Finding 新增**: `anchor{time_s,frame_path,crop_path,annotated_path}`, `fix{kind,target,source_line,snippet,marker,applicability}`, `baseline_state` (`"new" | "unchanged"`，仅 `--delta` 时)。
- **`--format brief` (`kind: "audit.brief"`)**: `schema_version, kind, passed, failed_stage, tier, requested_tier, gpu_unavailable, pipeline, round, run_dir, receipt_path, source_sha256, imports_sha256, best_round, summary, storyboard, anchors, omitted, next_action, suppressed_count, suppressed`（可选 `delta`, `budget`, `verify_frames`）。用 `anchors` 取代 `findings`，默认最多 10 条（优先显示有证据图的），按 severity→时间→code 排序；`omitted` 为被截断数。

## 规则目录

严重级别、成本档位和豁免资格由
`crates/animatix-cli/src/review/rule_meta.rs` 的 `RULE_META` 单一维护；本节由测试对照，禁止只改一侧。

| Severity | Code | 可豁免 | 档位 |
|---|---|---|---|
| **Error** | `build.error` | 否（gate） | - |
| **Error** | `scene.duration` | 否 | fast |
| **Error** | `actor.draw-missing` | 否 | fast |
| **Error** | `actor.ink-missing` | 否 | deep |
| **Error** | `baseline.mismatch` | 否（gate） | - |
| **Warning** | `build.never-revealed` | 否 | fast |
| **Warning** | `build.occluded-by-backdrop` | 否 | fast |
| **Warning** | `actor.opacity-never-positive` | 是 | fast |
| **Warning** | `actor.never-on-frame` | 是 | fast |
| **Warning** | `transition.overlap` | 是 | fast |
| **Warning** | `text.overflow` | 是 | fast |
| **Warning** | `text.raw-math-syntax` | 是 | fast |
| **Warning** | `entrance.not-visible` | 是 | fast |
| **Info** | `beat.static-structural` | 否 | fast |
| **Info** | `spatial.clearance` | 是 | fast |
| **Warning** | `layout.marker-invalid` | 否 | fast |
| **Warning** | `layout.marker-abuse` | 否 | fast |
| **Warning** | `frame.blank` | 否 | visual |
| **Warning** | `transition.endpoint` | 否 | visual |
| **Warning** | `rest.ink-floor` | 否 | visual（site） |
| **Warning** | `rest.cast-erased` | 否 | visual（site） |
| **Warning** | `layout.platform-safe-area` | 是 | fast（shorts） |
| **Warning** | `layout.alignment-drift` | 是 | fast |
| **Warning** | `actor.reveal-missing` | 是 | deep |
| **Warning** | `text.occluded` | 是 | deep |
| **Warning** | `text.occluded-full` | 否 | deep |
| **Info** | `text.small-at-display` | 是 | fast |
| **Info** | `entrance.orphan-text` | 是 | fast |
| **Info** | `text.low-opacity` | 是 | fast |
| **Info** | `connector.border-clearance` | 是 | fast |
| **Info** | `plot.empty-path` | 是 | fast |
| **Info** | `actor.clipped` | 是 | fast |
| **Info** | `overlap.undeclared` | 是 | fast |
| **Info** | `overlap.cluster` | 否 | fast |
| **Info** | `overlap.explained` | 是 | fast |
| **Info** | `keyframe.redundant` | 是 | fast |
| **Info** | `beat.static` | 否 | visual |
| **Info** | `layout.marker-unused` | 否 | fast |

`fast` 只依赖求值后的结构事实；`visual` 需要一次有效渲染；`deep` 还需要省略对象重绘的显隐/遮挡复核。

*动态级别：`actor.clipped` 对文本/Plot 仍为 Warning，其余保持 Info；`text.overflow` 在 `overflow: visible` 时为 Warning，其余 Info；`spatial.clearance` 对 2D caption 覆盖 3D 轮廓（`overlay-silhouette`）为 Warning，3D 实体穿插/共面深度（`solid-penetration` / `coplanar-depth`）保持 Info。任何 finding 被 waiver 命中后都会降为 Info。`text.small-at-display` 默认按 960px 显示宽度评估并保持 Info。*

*注意：`actor.opacity-never-positive` / `actor.reveal-missing` / `actor.never-on-frame` 会跳过背景层与 `for` 循环生成的子 actor（label 含 `__`）；`actor.opacity-never-positive` 还会跳过 `Graph`/`PlotCurve` 生成的刻度/网格/柱标等内部子 actor。*

*`beat.static-structural` 按平台合并：同一场景内连续等状态采样只报一条，尾部静止的 held frame（嵌入循环的 resting composition）不报；相邻 cue 间 ≤0.3s 的间隙视为刻意节奏。*

### 源码声明式断言（可选）

除上述 `RULE_META` 自动规则外，`crates/animatix-cli/src/review/rule_meta.rs` 中的 `ASSERTION_RULE_META` 还提供可选的源码声明式断言（在源码中通过 `// audit: assert-*` 注释启用，默认 `Error`、`fast` 档位、不可豁免）：

- `assert.instance-count`：断言指定目标或循环展开后的实例数量。
- `assert.min-gap`：断言指定元素之间的最小间距。

### 根因抑制

以下根因会抑制同一 actor 的下游 finding，避免一次结构错误刷出多行：

- `build.never-revealed` / `actor.draw-missing` → 同 actor 的 `actor.opacity-never-positive`、`actor.never-on-frame`、`entrance.not-visible`、`actor.ink-missing`、`actor.reveal-missing`。
- `frame.blank`（所有渲染采样都空白）→ `actor.ink-missing`。

抑制发生在 waiver 与 persistence 计算之前，被抑制项不进入 `findings` / `anchors`。

显隐和文字遮挡只有在渲染档才会做像素复核。审查保持同一采样时刻与
场景属性不变，只省略指定对象的绘制，再走原有的合成路径。带 `shared_id`
的共享绘制在复核时仍是一份。文字覆盖率以移开候选遮挡层后实际找回的字形
像素为准，和遮挡层的颜色无关；如果只验证了多个候选层的整体影响，就不指定
单个遮挡者。显隐复核选用隐去之后独立场景里不透明度最高的采样点，避免拿淡入
刚开始的微弱画面下结论。每次审查最多额外渲染 96 帧，达到上限或复核渲染
失败时，报告的 `render.reason` 会注明未得出结论的复核次数。
`audit --format facts` 和 `--tier fast` 不做这些额外渲染。

## 源码豁免标记

```animatix
// layout: allow-overlap - <reason>
badge: Rect(size: (40, 40))
```
- **原则**: 标记传播至子树；应用至最小元素（禁止场景根节点标记）。
- **绑定**: 标记绑定到最近的 actor 声明，只能豁免带 actor 的 findings；场景级或无 actor 的 findings（`overlap.cluster`、`beat.static`、`beat.static-structural`、`transition.endpoint`、`rest.*` 等）不接受 audit 豁免。
- **旧语法**: 已移除 `rest-check: exempt` 与 `layout: allow-rest`；`rest.*` 由 `--policy site` 门禁报告，不能通过源码标记豁免。
- **卫生**: `layout.marker-unused` 会在标记不再匹配任何问题时生成 Info 提示。

## CI 门禁与增量

- **Gate**: `scene-audit` 门禁以 `--tier fast --policy default --fail-on warning` 对公开场景语料库强制执行零错误、零警告。
- **Delta / Budget**: 如需在局部重构期间做增量比对或临时基线控制，可直接使用 `animatix audit --delta <baseline.json>` 或 `animatix audit --budget <file.json>`。

`audit` 的 `frames[].actors[].path_segments` 记录路径命令中的线段和曲线段数，
单位为段，采集于裁切和光栅化之前。值为 `0` 表示发出了路径命令但没有线段，
`null` 表示该采样没有可测量的路径命令。`audit --candidates` 的
`plot.empty-path` 会标记同一图表在两次有几何输出的采样之间出现空路径的情况。
曲线移出可见区或定义域暂时为空时，也可能出现这种情况。

## 小屏审阅与改版对照

`audit --format facts --tier fast --display-width 360` 为有可见文字边界的对象输出
`text_at_display`，包含展示宽度 `width_px` 和按原画布同比例缩放的
边界高度 `bounds_height_px`，以及声明了角色时的 `role`。它使用逐帧求值后的文字盒，适用于包括
`--tier fast` 在内的采样方式。

`audit --display-width 360 --candidates` 把低于参考阈值的文本列为
`text.small-at-display` 候选。默认阈值为 8 px，`note` 为 6 px。
`--min-text-height` 可为本次审阅统一指定阈值。
每个对象取边界高度最小的采样点。提供 `--evidence` 并成功渲染后，
`evidence.display_frame_path` 指向实际缩放后的全帧。
多行文字和复杂公式的整体边界可能比个别字形高。

对于只在 `#0s` 设置状态、之后连续运动的场景，默认接触表会保留开场、运动中段和静止结尾。相邻采样画面相同时只保留一格。用 `--max-frames` 限制图块数。

完整检查章节剪切时，运行 `animatix storyboard film.amx --mode cuts --fps 24 -o cuts.png`，将帧率设为交付视频的帧率（默认 30）。与视频导出一致，接触表默认在片尾停留一秒。用 `--hold` 指定交付时长中的片尾停留秒数，或用 `--hold 0` 在编排时长处结束。每行左侧是上一章的末帧，右侧是下一章的首帧，包括当时的实际转场混合。下方按播放顺序列出各章的中间帧。每个图块按原画布比例缩放，必要时留边。标题给出章名、全局时间和从零开始的帧号。在该帧率下没有输出帧的章节会跳过。

检查跨幕重影时，运行 `animatix storyboard film.amx --mode cuts --scene Intro -o handoff.png`，将 `Intro` 换成出场的幕名。三格依次显示重叠前、中点和结束时的实际合成画面。零时长切换只取前后两格。用 `--at` 可以另外检查文字交接、运动经过刻度等具体时刻。

`animatix storyboard after.amx --compare before.amx --tile-width 360`
把每个采样时刻的原版和新版并排渲染。可加 `--scene Cosine` 对齐两份
多场景文件中的同名章节，此时 `--at` 使用章节内时间。图像以各自的
原始画布渲染，再按原比例缩放到图块。

### 低不透明度文字与连线边界间距

`audit --candidates` 的 `text.low-opacity` 会标记在连续稳态采样或结尾静止帧中停留在低不透明度区间（`0.01 < opacity < 0.45`）的文本对象，并自动忽略正常的淡入/淡出过渡斜坡。

`connector.border-clearance` 会标记可见的 `Arrow`/`Connector` 显著侵入非祖先、非同栈兄弟图形或面板边界（超过 4px，忽略 1px 端点贴合）的情况，提示为端点增加留白或缩短连线。

## Known Limitations

- **机器判定边界**: 机器无法判断刻意与否，仅输出事实与观察。
- **精度依赖**: 细描边/小字号的 ink 探针不可靠，以引擎 draw commands 为准。
- **选帧**: 接触表选帧依赖渲染器；无 GPU 时退化为采样区间中点。


## 审查局部三维场景

对 `Space3D` 检查正视、掠射角和背面。使用 `audit --format facts` 查看实体的投影范围，
再用 `audit --tier deep` 检查最终画面的文字和遮挡。审查会在同一空间中
比较实际合成的像素，因此声明较早的实体也可能挡住面上的文字。背向相机的
单面插槽会随模型转动而隐去。结合相邻帧判断这是否符合镜头意图。
[信号灯样片和坐标参考](space3d-design.md)
