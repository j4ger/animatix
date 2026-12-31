# Animatix 局部三维空间与实体

一个 `Space3D` 给一组模型提供共同的正交或透视视角。它本身仍是画布上的二维 actor，因此可以把两个视角并排放在同一帧，再叠上字幕。下面这只信号灯的铭牌、散热孔和底盖都是二维美术，随壳体转动。镜头来到底部时，底盖完全遮住琥珀色球罩。

[![信号灯开场实渲](assets/space3d-orbit.png)](assets/space3d-orbit.mp4)

[观看 6 秒样片](assets/space3d-orbit.mp4) · [打开 AMX 源文件](../examples/reference/space3d.amx) · [语言参考](spec.md#local-model-spaces)

## 放置和分组

```animatix
#0s
  bench: Space3D, at:(320,200), view:iso {
    device: Group {
      block: Box3D, at:(0,0,20), size:(80,60,40) {
        @front {
          badge: Text, text:"A-07", font_size:10
        }
      }
      lens: Sphere, at:(0,0,40), radius:18
    }
  }
#1s
  device.xyz = (0,0,12) [1s]
  bench.view = ortho(azimuth:75,pitch:20) [1s]
```

盒底在 Z=0，盒顶和球心都在 Z=40，因此半个球露在外面。移动 `device` 会一起移动铭牌、盒子和球。旋转 `bench.view` 会改变能看到的面，物件间的距离保持恒定。

| 放置位置 | 定位方式 | 可以放什么 |
|---|---|---|
| 画布或二维布局 | `at:(x,y)` | 二维 actor，包括 Space3D |
| Space3D 或其下的 Group | `at:(x,y,z)`、`rotate:(x,y,z)` | Group、Plane、Box3D、Cylinder、Sphere、Torus、Extrude、Lathe、Sweep、Loft、Boolean、Mesh3D、Line、Arrow、PlotCurve、SurfacePlot、Tube、Anchor |
| Plane、盒面、圆柱端盖或 Extrude/Lathe/Sweep/Loft 默认插槽 | 普通二维坐标（Loft 子截面支持 3D `at`/`rotate`/`scale`） | 路径、二维形状、二维 Boolean、文字、二维布局或组件；原点在安装面/轮廓中心 |

`Group` 继承放置位置的维度，空组也一样。外层 Group 可负责画面排版，内层 Group 可作为整套模型的枢轴。旋转铰链时，把枢轴放在转轴上，让子部件相对转轴偏移，再动画化组的 `rotate`。从画布根节点引用面内文字的 `.center` 可以放置保持直立的标注。源码中的二维铭牌仍可以直接在画布中复用。组件也可以在端面内放一个不绘制的语义挂点，例如在圆柱的 `@top` 原点声明 `tip: Anchor, at:(0,0)`。调用方通过 `gauge.tip.center` 得到画布坐标，挂点随轴和相机移动，与端面是否可见无关。[伸缩轴示例](../examples/reference/cylinder-tip.amx)

用 `Plane, at:(x,y,z), rotate:(rx,ry,rz)` 安装需要参与深度遮挡的标注平面。画布上的文字可以用来放需要始终可见的字幕。

`@front { … }` 使用已有的**命名插槽填充**语法。Box3D 预先提供六个插槽，盒体尺寸关键帧也为面内百分比排版和文字换行提供新尺寸。逐帧用 always 写 size 会改变实体投影及裁剪，面内排版仍取已计算的关键帧尺寸。单独安装的绘图面写成 `panel: Plane, at:(0,24,32), rotate:(90deg,0,0) { … }`。把已有二维组件放在面或槽中，就可以用 `at` 完成面内布局。

### 在编辑器里检查坐标域

打开卷轴示例，拖到 1.75 秒看顶盖，拖到 5.35 秒看底盖。左侧的 `letter_a`
和 `letter_b` 是画布上的 `Text`，右侧的 `top_mark` 和 `bottom_mark` 则随端盖
投影。四个文字 actor 都用二维 `at`，端盖中的坐标原点位于端盖中心。
[卷轴 AMX 源码](../examples/reference/cylinder-reel.amx)

- 在 `rig: Space3D` 的模型内容中声明 actor，补全会列出 `Cylinder`。
  在 `top_flange` 的 `@top` 内声明 actor，补全会列出 `Text`。
- 给 `reel: Group` 增加属性时，补全会提供 `at`（三维模型坐标）和 `rotate`。在画布上
  声明 `Group` 时，`at` 接受二维画布坐标。如果手动给模型组写二维 `at`，
  诊断会指出它需要三维模型坐标。
- 一次声明中的端盖插槽各填一次。在已有的 `@top` 之后键入 `@`，
  插槽补全会提供尚未填写的 `bottom`。

各 actor 的放置和插槽规则列在组件参考中。
[坐标域参考](primitives.md#coordinate-domains)

## 相机和安装方向

模型以 +Z 向上。方位角从 +Y 向 +X 量取，俯仰角从地平面向上量取。角度单位为度。数字方位角可以跨多圈；以命名视图作为关键帧终点时，取最近的等价方位角。俯仰角范围为 −90° 到 90°，极点保留方位角决定画面朝向。

| 视图 | 方位角 | 俯仰角 |
|---|---:|---:|
| front | 0° | 0° |
| right | 90° | 0° |
| back | 180° | 0° |
| left | −90° | 0° |
| top | 0° | 90° |
| bottom | 0° | −90° |
| iso（默认） | 45° | 35.26439° |

![正交方向的数值参考图](assets/space3d-views.png)

令 a 为方位角、p 为俯仰角。相机的屏幕右轴为 (cos a, −sin a, 0)，屏幕下轴为 (sin a·sin p, cos a·sin p, −cos p)，朝向观察者的轴为 (sin a·cos p, cos a·cos p, sin p)。用模型坐标点分别点乘三个轴可得到画面坐标与深度。计算先在模型空间完成，最后一次应用外层二维变换。

| 安装面 | 美术的右方 | 美术的下方 | 正面朝向 |
|---|---|---|---|
| top | +X | +Y | +Z |
| bottom | +X | −Y | −Z |
| front | +X | −Z | +Y |
| back | −X | −Z | −Y |
| right | −Y | −Z | +X |
| left | +Y | −Z | −X |

局部刚体矩阵为 T(xyz) × Rz × Ry × Rx。变换依次乘上父模型矩阵。安装面中心及两个局部轴的投影给出文字、曲线与其他美术的二维仿射变换。独立 Plane 默认双面绘制，可用 `double_sided:false` 隐藏背面。盒面插槽随可见外表面绘制并裁剪到面边缘。正好侧视时，绘图面面积为零。

## 深度、材质与接触点

各空间拥有独立的深度域，始终按深度顺序渲染。画布按外层二维图层顺序合成多个空间。不透明实体显示射线上最近的表面，透明闭合实体的前后表面分别参与合成。相交的球和盒可能在同一轮廓内交替可见。面内文字、线条和透明留白随所属面的深度显示。

![解析求交的数值对照](assets/space3d-solid-depth.png)

盒与球默认采用 `shade:matte`。空间根支持容器级 `lighting` 预设枚举（`default | studio_pbr | cyber_rim | matte_draft | none`，裸标识符；同时接受短别名 `studio | cyber | matte | dark`），为空间提供回退 `light_dir` 以及可被子实体继承的 `metallic`、`roughness`、`rim` 默认值；显式覆盖始终优先。设为 `lighting: none`（暗房模式）时，关闭默认方向光、环境光、补光、轮廓光与方向光阴影，仅由声明式 `Light`（默认全向点光源，设置 `cone > 0` 即为聚光灯；每空间最多 4 盏，可挂入 `Group` 随层级旋转位移）及 `emissive` 自发光材质照亮场景；空间根另支持指数/线性深度雾（`fog_color`、`fog_density`、`fog_near`、`fog_far`）。空间根的 `light_dir` 指向模型空间中的光源。方向光阴影默认开启（`shadows: true | false`，默认 `true`，`lighting: none` 下自动跳过），可用 `shadow_bias`（默认 `0.0015`，钳制到 `[0.0, 0.05]`）在阴影粉刺与悬浮（peter-panning）之间权衡。设为 `shade:flat` 时，实体表面使用原色，并只投射阴影而不接收阴影。盒面插槽中的油墨随所属盒面一起受光。独立 Plane 保留二维美术的原色。[暗房聚光示例](../examples/reference/spatial-darkroom.amx) · [浅色纸面哑光示例](../examples/reference/spatial-paper-light.amx)

`always { pin.at = block.faces.front.center }` 用投影后的 Vec2 定位画布上的标记。
`block.faces.top` 指向随盒移动的顶面；名称由表达式决定时用 `block.face(name)`。
水平朝上的盒面、圆柱端盖或水平 Plane 内的形状都可接收阴影；指定接收面，可用 `contact(receiver:…, footprint:(宽,深), fade_height:高度)` 建立接触阴影。引擎按世界 Z 计算间隙，把脚印放到接收面内并参与遮挡。球默认用最低点作为接触点，组合体可通过三元 `point` 指定局部联系点。空间外的二维 caster 仍使用二维 `elevation` 和局部二维 `point`。

## 三维绘图与剖切

把螺旋的参数函数写成 `(u)=>(x,y,z)`，就能用同一个参数驱动曲线、空间里的运动点和二维示意图。描线进度按已采样的模型空间弧长计算。曲线转到柱后时，深度测试会遮住对应线段。[螺旋样片](assets/spatial-plot.mp4) · [AMX 源码](../examples/reference/spatial-plot.amx)

用 `SurfacePlot` 绘制 `z=f(x,y)`。规则网格在模型中生成，每个网格单元最多两个三角形。相机转动可以复用这批顶点，依赖时间或随帧变化的参数则会重新采样。分辨率控制采样成本，画面占用面积也影响逐像素深度测试的成本。[鞍面样片](assets/spatial-surface.mp4) · [AMX 源码](../examples/reference/spatial-surface.amx)

同一条参数曲线也可以用 `Tube` 画成立体管。半径以模型单位计量，`stroke_progress` 沿中心线弧长推进。要画环面或折回自身上方的曲面，可以让 `SurfacePlot.func` 返回三维点。两个参数仍分别采用 `x_domain` 和 `y_domain`。[立体管](../examples/learn/orbit-a-coil.amx) · [参数曲面](../examples/reference/parametric-surface.amx)

在模型组上声明 `section_normal:(1,0,0)`，再动画化 `section_offset`，会依次切去局部 X 坐标小于偏移的部分。这样可以剖开外壳，同时保留同级的内部零件。需要在工程图上标出被外壳遮挡的线段时，在模型线条上设置 `hidden_stroke`，提供隐藏段的虚线颜色。[局部剖切](../examples/labs/micro-section.amx) · [隐藏线](../examples/reference/hidden-line.amx) · [伸缩轴示例](../examples/reference/cylinder-tip.amx)

## 程序化建模与布尔运算（CSG）

除基础解析实体外，`Space3D` 内置了纯 Rust 水密流形网格内核，支持以下参数化与组合建模能力（均支持标准 `matte`/`flat` 材质、`metallic`/`roughness`/`rim`/`emissive`/`surface_pattern`、剖切面与关键帧动画）：

- **`Cylinder` 可选 `top_radius`**：省略时默认等于底面 `radius`（直圆柱）；设为 `0` 时退化为圆锥（单顶点扇面，无退化顶盖三角形），设为 `0 < top_radius < radius` 时生成圆台（Frustum），并支持在圆柱、圆台与圆锥之间平滑插值动画。
- **`Torus`**：位于局部 XY 平面、绕 Z 轴对称的闭合环面，使用主半径 `radius`、管截面半径 `tube_radius` 与分段数 `segments`（默认 `48`）控制形状与细腻度。
- **`Extrude`**：将默认子块中的二维轮廓沿局部 Z 轴对称拉伸为三维实体，通过 `depth` 控制厚度、`bevel` 控制端面斜边倒角。子轮廓可使用 `Rect`、`Ellipse`/`Circle`、`Polygon`、`Path` 以及嵌套的二维 `Boolean`（支持多轮廓与内孔）。
- **`Lathe`**：将默认子块中的二维 `(r, z)` 轮廓绕局部 Z 轴旋转生成回转体，通过 `sweep`（`(0, 360]`）和 `segments` 控制扫掠角与分段数。当 `sweep < 360` 时，自动对截面多边形三角剖分并在起始（`0°`）和终止（`sweep`）平面生成水密封口。
- **`Sweep`**：将默认子块中的闭合二维轮廓沿三维脊线 `spine`（支持参数函数 `(t) => (x, y, z)` 或三维点列 `{(x, y, z), ...}`）使用无扭转最小旋转标架（RMF / double-reflection parallel transport）扫掠为水密实体。支持 `domain`、`segments`、`twist`（弧度）、`taper`（末端缩放比）、`closed` 与 `caps`。[扫掠与放样示例](../examples/reference/sweep-and-loft.amx)
- **`Loft`**：沿两个及以上具有独立三维姿态（`at`、`rotate`、`scale`）的有序二维截面放样生成水密实体。通过等弧长重采样与最小扭转循环对齐防止蝴蝶结畸变，支持 `segments`、`interpolation`（`linear` 或 `smooth` Catmull-Rom）、`closed` 与 `caps`。[扫掠与放样示例](../examples/reference/sweep-and-loft.amx)
- **域自适应 `Boolean`**：容器属性 `op: Enum(union, subtract, intersect)` 接受裸标识符（如 `op: subtract`），并随所在坐标域自动切换语义：
  - **二维域（Canvas / Surface）**：对子路径执行二维布尔合并、相减或相交，可直接绘制或作为 `Extrude`/`Lathe` 的带孔输入轮廓。
  - **三维域（`Space3D` / 模型 `Group`）**：对子实体执行三维水密流形 CSG 运算，内部使用 BVH 加速三角形求交与裁剪，按折痕角（crease-aware）拆分锐边交线与平滑曲面法线，并保留按操作数分组的材质/颜色批次（per-operand color batches，例如钻孔内壁可继承工具体的 `color`）。结果由 `BooleanMeshCache` 缓存，相机旋转或静态重渲时直接通过 `Arc::ptr_eq` 命中 GPU `MeshCache` 复用顶点缓冲。[斜顶切口与钻孔布尔示例](../examples/reference/boolean-roof-cut.amx)

```animatix
#0s
  stage: Space3D, at: (480, 285), view: ortho(azimuth: 36, pitch: 26) {
    roof_cut: Boolean, op: subtract, at: (-120, 0, 0), color: #5aa9e6 {
      body: Cylinder, radius: 52, height: 110
      slope: Box3D, size: (160, 140, 110), at: (0, 36, 56), rotate: (35, 0, 0), color: #f5b700
    }
    ring: Torus, at: (120, 0, 0), radius: 42, tube_radius: 12, segments: 48, color: #70c1b3
  }
```

## 帧求值、GPU 深度通道与拾取

空间实体沿用现有 EntityId、层级、时间轴与缓动。局部位置、角度、相机以及实体尺寸直接采样指定时刻的轨道。模型 Group 自身不增加绘制层，后代在同一深度域内相交。具体存储见 [ECS 文档](ecs.md#orthographic-model-evaluation)。

Web 播放、Studio 预览以及原生图片和视频导出共用同一条 WGPU 深度路径，同时保留引擎端参考光栅路径：

- **GPU 深度提交**：盒体、正交与透视球体、圆柱/圆台/圆锥（含端盖插槽）、`Torus`、`Extrude`、`Lathe`、三维 `Boolean`（按操作数颜色分批提交，命中 `BooleanMeshCache` 时经 `Arc::ptr_eq` 复用 GPU `MeshCache` 顶点缓冲）、线段/曲线（`Line`/`Arrow`/`PlotCurve`，含 GPU `hidden_stroke` 隐藏虚线通道）、`SurfacePlot`、带 UV 的 `Mesh3D`、`Tube` 以及独立安装 `Plane`/盒面插槽作为一个空间层提交，共用深度附件。空间四边形每实例上传 96 字节，顶点着色器展开为两个三角形；相互穿插的独立平面由 BSP 切分后排序提交；临时颜色和深度附件按 64 纹素对齐复用。
- **预算与分块**：每个空间最多提交 65,536 个绘制单元，每轴 2× 子样本；超过 64 个独立平面时切换为 GPU 画家顺序提交（`ExactOrder::NeedsPainters`）而不回退 CPU；局部宽高超过 4096 像素时在 GPU 上按比例钳制到 4096 输出像素，超过 1024 像素分块渲染后合并回原尺寸纹理。
- **参考光栅与 CPU 路径**：超出 GPU 预算或显式请求 `SpatialDepthMode::Reference`（参考黄金像素对照）的空间走 CPU 参考光栅路径；像素级精确拾取（`SpatialHitMode::Pixel`）同样在 CPU 侧执行。
- **透视与剖切**：正交与透视共用同一套相机基向量（透视齐次分量 `w = 1 - z / distance`，近平面裁剪 `w >= 1/1024`）。GPU 路径原生支持最多 4 个半空间剖切（盒体与圆柱生成封口参与深度测试），超过 4 个剖切面时线条采用解析段裁剪；管体（`Tube`）描线推进时复用稳定中心线与未变化三角缓冲。
- **按需拾取**：Studio 在预览帧记录投影包围框；点击、菜单和悬停查询按当前已显示帧的像素做深度求交，安装面的透明空洞、剖切边界和前后遮挡均参与命中；框选在松手后计算完整覆盖。

颜色轮廓使用子像素覆盖，拾取以像素中心的可见交点判断。历史跨后端一致性检查与 WebGL2/原生测量基线见[性能评估](performance_evaluation.md)。

## 从固定俯角原型迁移

| 原型写法 | 现行写法 |
|---|---|
| `g: Group, pitch:25` | `g: Space3D, view:ortho(azimuth:0,pitch:25)` |
| `lid: Group, plane_z:h` | `lid: Plane, at:(0,0,h)`，里面继续写二维美术 |
| 模型中的 `project(x,y,z)` | 把绘图面或组放在 `at:(x,y,z)`，画布标注跟随命名 actor 的 `.origin` 或 `.center` |
| 整套模型的升降 | 给模型 Group 的 `at` 做关键帧 |
| 角度不同的嵌套 pitch | 将两个 Space3D 放在外层二维布局里，各设自己的 view |

## 导入 CAD 模型：`animatix convert`

核心引擎与 WASM 不包含任何 B-Rep/STEP 依赖；在 CLI 侧使用 `animatix convert` 将 `.stl`（原生零外部依赖，支持二进制与 ASCII STL）或 `.step`/`.stp`（可插拔 `StepConverter` 后端：自动探测 `freecadcmd` 或 `python3` + `OCP` / `cadquery-ocp`）转换为自包含的 GLB 2.0，并可同步生成引用该 `.glb` 的标准 `.amx` 脚手架：

```bash
animatix convert bracket.stl -o assets/bracket.glb --emit-amx
animatix convert valve.step --tolerance 0.05 --unit-scale 100 --emit-amx scene.amx
animatix convert housing.stp --backend ocp --json
```

常用参数：`--tolerance <f64>`（STEP 线性偏差，默认 `0.1` mm）、`--unit-scale <f64>`（写入 `--emit-amx` 的 `Mesh3D unit_scale`，默认 `1.0`）、`--backend auto|freecad|ocp`、`--emit-amx [<path.amx>]`、`--json`。

