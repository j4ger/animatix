# 视觉审计与度量

`animatix audit` 基于渲染帧和布局几何校验排版、文字可读性与时序连续性。工具只输出事实与候选警告，人或 Agent 仍需先看 PNG 截图再决定是否加豁免标记；作者只需写 `.amx`，不写外挂断言文件，也不手调采样时间和像素阈值。

> *"Look at the PNGs before tuning automated warnings: your eye catches what the auditor misses, and the auditor catches what the eye misses."*
> — Hyperframes ([DeepWiki](https://deepwiki.com/heygen-com/hyperframes/2.5-diagnostics-validation-and-check-gate))

| 使用者 | 关注点 |
|---|---|
| **LLM Agent** | 看图循环 + `audit --delta` 只处理新增变更 |
| **人类作者** | `storyboard` 接触表 + Diff 对比图 + 修复硬错误 |
| **CI 门禁** | 硬错误拦截 + Budget 预算 + PNG 基线回归 |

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

## 审计相关命令

| 命令 | 职责 | 关键 Flags |
|---|---|---|
| `audit [INPUT]` | 事实、缺陷与有界 anchors（默认不创建 `.animatix-runs/`） | `--format text\|brief\|json\|facts`, `--no-gpu`, `--deep`, `--at`, `--scene`, `--full`, `--run-dir`, `--verify-frames`, `--policy`, `--candidates`, `--evidence`, `--fail-on` |
| `storyboard [INPUT]` | 节拍接触表 / 交互式 HTML 审片 / 章节剪切与改版对照 | `--mode beats\|plan\|animatic\|interactive\|cuts`, `--at`, `--cols`, `--max-frames`, `--compare`, `--scene`, `--fps`, `--hold` |
| `cargo xtask baseline` | PNG 回归基线 | `--update`, `--threshold` |

其他通用 CLI 命令（`init`、`eject`、`doctor`、`fmt`、`check`、`render`、`narration`）见 `animatix --help`。

### 退出码
- `0`: Clean (或 baseline 匹配)。
- `1`: 检测到符合 `--fail-on` 阈值的问题 (或 baseline 不匹配)。
- `2`: 运行失败 (构建错误、输入无效、`--verify-frames` 采集失败或基线缺失)。

## audit 选项

- `--policy default|site|shorts`: 验证策略。`site` 追加静止构图约束；`shorts` 启用竖屏短视频平台 UI 安全区检查 `layout.platform-safe-area`（`default` 不包含平台硬编码安全区）。
- `--candidates`: 包含 Info 级观察候选（默认过滤）。
- `--evidence <dir>`: 产出 per-finding 裁切 `<code>_<idx>_<t>s.png` 与标注图（全帧 + 2px 红框）。
- `--delta <FILE>`: 比较上一次 `audit --format json` 输出，保留完整 `findings` 并为每条标注 `baseline_state: "new" | "unchanged"`（`delta` 字段汇总 `new`/`resolved`/`unchanged`/`new_errors`/`new_warnings`）；`--fail-on` 仅评估新增 finding。
- `--budget <FILE>` / `--update-budget`: 棘轮预算，统计 Error+Warning。超限则 exit 1。
- `--fail-on error|warning|never`: Exit 1 判定阈值。
- `--no-gpu` / `--deep`: 默认自动 fail-fast（先跑结构规则，有错误直接退出；通过后再跑一次 GPU 视觉渲染）。`--no-gpu` 跳过 GPU 仅跑静态结构规则；`--deep` 在视觉渲染基础上追加显隐/遮挡 paint probe 复核。无 GPU 时自动降级为 `fast`，相关 evidence 为 `unavailable`。
- `--format text|brief|json|facts`: 输出格式；`facts` 只输出测得事实，不评估审计规则；`brief` 输出紧凑 anchors 摘要（`kind: "audit.brief"`）。
- `--run-dir <DIR>`: 可选。仅在需要持久化多轮快照/receipt 时指定；省略时**默认不创建** `.animatix-runs/` 目录。
- `--verify-frames <PLAN_JSON>`: 按计划采集并校验精确帧，结果写入 `<run-dir>/round-<N>/verify-frames/`。

## Schema v5

`audit` 与 `audit.brief` 输出使用 `schema_version: 5`，其中 `target.canvas_size` 是逻辑画布。

`target.camera_shots` 按全片时间列出跟拍和群组取景区间，单位为毫秒。单主体跟拍帧提供 `camera_follow_anchor`、`camera_follow_aim` 和 `camera_follow_actual`，单位为画布像素。三者分别表示基础锚点、完整锁定时的预期位置和主体点的实际位置。参见[运镜审片指南](camera.md#inspect-a-scene)。

`cargo xtask baseline` 输出仍使用 `schema_version: 3`，快照清单的 `resolution` 记录实际像素。

### 输出要点

- 完整 JSON 结构以 `animatix audit <file> --format json` 实际输出为准，核心分组为 `target`、`frames`、`findings`（含 `anchor` 裁切图、`fix` 建议与 `--delta` 下的 `baseline_state`）、`summary` 和可选 `run` / `delta` / `budget` / `verify_frames`。
- `--format brief`（`kind: "audit.brief"`）用按严重度→时间→code 排序的 `anchors`（默认最多 10 条）取代完整 `findings`，并用 `omitted` 记录截断数量。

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
| **Info** | `entrance.fade-only-scene` | 是 | fast |
| **Info** | `entrance.hard-cut-mid-scene` | 是 | fast |
| **Info** | `audio.tail-buffer` | 是 | fast |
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
`audit --format facts` 和 `--no-gpu` 不做这些额外渲染。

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

- **Gate**: `scene-audit` 门禁以 `--no-gpu --policy default --fail-on warning` 对公开场景语料库强制执行零错误、零警告。
- **Delta / Budget**: 如需在局部重构期间做增量比对或临时基线控制，可直接使用 `animatix audit --delta <baseline.json>` 或 `animatix audit --budget <file.json>`。

`audit` 的 `frames[].actors[].path_segments` 记录路径命令中的线段和曲线段数，
单位为段，采集于裁切和光栅化之前。值为 `0` 表示发出了路径命令但没有线段，
`null` 表示该采样没有可测量的路径命令。`audit --candidates` 的
`plot.empty-path` 会标记同一图表在两次有几何输出的采样之间出现空路径的情况。
曲线移出可见区或定义域暂时为空时，也可能出现这种情况。

## 小屏审阅、剪切检查与改版对照

- **小屏文字尺度**：`audit --display-width 360 --candidates` 按目标展示宽度等比缩放文字盒，标记低于阈值（默认 8 px，`note` 为 6 px）的 `text.small-at-display` 候选；`--format facts` 输出 `text_at_display`。
- **章节剪切与跨幕重影**：`animatix storyboard film.amx --mode cuts --fps 24 -o cuts.png` 并排输出相邻章节的末帧与首帧（含转场混合与 `--hold` 停留）；加 `--scene <Name>` 仅检查指定出幕的过渡三格。
- **改版并排对照**：`animatix storyboard after.amx --compare before.amx --tile-width 360` 并排渲染新旧版本（可加 `--scene <Name>` 对齐同名章节）。

## 已知局限

- **机器判定边界**：工具不判断重叠或裁切是否刻意，只输出事实与观察候选。
- **细线探针精度**：细描边或小字号的 ink 探针不可靠，以引擎 draw commands 为准。
- **选帧依赖渲染器**：无 GPU 时接触表退化为采样区间中点。

## 审查局部三维场景

对 `Space3D` 结合正视、掠射角与背面视角审阅：先用 `audit --format facts` 看实体投影范围，再用 `audit --deep` 检查合成后的文字遮挡与单面插槽可见性。参见[信号灯样片和坐标参考](space3d-design.md)。
