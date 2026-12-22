import type {Language} from './language';

export type ComparisonEcosystem = 'manim' | 'remotion' | 'cavalry' | 'jitter';
export type ComparisonCodeLang = 'python' | 'tsx' | 'js' | 'css';

export interface BilingualText {
  readonly en: string;
  readonly zh: string;
}

export interface ComparisonEntry {
  readonly id: string;
  readonly ecosystem: ComparisonEcosystem;
  readonly competitor: string;
  readonly upstreamName: string;
  readonly upstreamUrl: string;
  readonly accentColor: string;
  readonly width: number;
  readonly height: number;
  readonly aspect: string;
  readonly duration: number;
  readonly posterPath: string;
  readonly title: BilingualText;
  readonly summary: BilingualText;
  readonly tag: BilingualText;
  readonly stackNote: BilingualText;
  readonly highlights: readonly BilingualText[];
  readonly tryEdit: {
    readonly code: string;
    readonly en: string;
    readonly zh: string;
  };
  readonly upstreamLang: ComparisonCodeLang;
  readonly upstreamCodeLabel: BilingualText;
  readonly upstreamCode: string;
}

export interface ComparisonGroup {
  readonly id: ComparisonEcosystem;
  readonly label: BilingualText;
  readonly lead: BilingualText;
  readonly entries: readonly ComparisonEntry[];
}

export const comparisons: readonly ComparisonEntry[] = [
  {
    id: 'manim-streamlines-field',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'ContinuousMotion (StreamLines)',
    upstreamUrl: 'https://docs.manim.community/en/stable/reference/manim.mobject.vector_field.StreamLines.html',
    accentColor: '#58c4dd',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 6,
    posterPath: 'content/posters/manim-streamlines-field.webp',
    title: {
      en: 'Continuous vector-field streamlines',
      zh: '连续矢量场流线',
    },
    summary: {
      en: '60 integral curves with magnitude-mapped colour, Bloom glow, and stateless phase advection.',
      zh: '60 条矢量场流线，颜色随流速变化，叠加发光效果并支持任意时间点拖拽。',
    },
    tag: {en: 'Vector field', zh: '矢量场'},
    stackNote: {
      en: 'Python + Cairo + NumPy + FFmpeg',
      zh: 'Python + Cairo + NumPy + FFmpeg',
    },
    highlights: [
      {
        en: 'Flow phase is evaluated directly from time t rather than accumulating per-frame state, so scrubbing backward or jumping to any timestamp is deterministic.',
        zh: '流动相位直接由时间 t 算出，不依赖逐帧累加状态，前后拖拽或跳到任意时间点画面都完全一致。',
      },
      {
        en: 'The formula overlay renders natively from AsciiMath alongside the live Bloom pass—no external LaTeX toolchain needed. (Animatix currently unrolls the Euler integration steps inline rather than calling a built-in StreamLines helper.)',
        zh: '矢量公式直接用内置 AsciiMath 渲染并与发光效果同帧合成，无需安装 LaTeX。（注：Animatix 目前尚未内置 StreamLines 组件，流线积分点直接在场景里展开计算。）',
      },
    ],
    tryEdit: {
      code: 'glow: Bloom, intensity: 0.45, threshold: 0.35',
      en: 'Raise intensity to 1.1 or change dash_pattern to {60, 90} to thicken the glowing advection pulses.',
      zh: '把 intensity 调到 1.1 或将 dash_pattern 改为 {60, 90}，观察流线光脉冲的拖尾变化。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class ContinuousMotion(Scene):
    def construct(self):
        func = lambda pos: np.sin(pos[0] / 2) * UR + np.cos(pos[1] / 2) * LEFT
        stream_lines = StreamLines(func, stroke_width=3, max_anchors_per_line=30)
        self.add(stream_lines)
        stream_lines.start_animation(warm_up=False, flow_speed=1.5)
        self.wait(stream_lines.virtual_time / stream_lines.flow_speed)`,
  },
  {
    id: 'manim-equation-derivation',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'MatchingEquationParts (TransformMatchingTex)',
    upstreamUrl: 'https://docs.manim.community/en/stable/reference/manim.animation.transform_matching_parts.TransformMatchingTex.html',
    accentColor: '#f7d96f',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 7.6,
    posterPath: 'content/posters/manim-equation-derivation.webp',
    title: {
      en: 'Term-matched equation derivation',
      zh: '按项追踪的公式推导',
    },
    summary: {
      en: 'Named @term{} spans track variables across substitution, rearrangement, and factoring with zero LaTeX.',
      zh: '用 @term{} 标记公式中的变量，在代换、移项与因式分解之间平滑追踪移动，无需安装 LaTeX。',
    },
    tag: {en: 'Math morph', zh: '公式变形'},
    stackNote: {
      en: 'Python + Cairo + LaTeX + FFmpeg',
      zh: 'Python + Cairo + LaTeX + FFmpeg',
    },
    highlights: [
      {
        en: 'Math formulas render directly from AsciiMath using bundled Fira Math fonts—no external TeX or dvisvgm installation.',
        zh: '公式直接由内置 AsciiMath 与 Fira Math 字体渲染，省去本地安装 TeX/dvisvgm 的配置。',
      },
      {
        en: 'Named spans (@a, @b, @c) drive both highlight animations and cross-step symbol morphing without brittle substring indexing.',
        zh: '用 @a、@b、@c 给变量命名后，既能直接高亮也能跨步骤自动追踪移项，无需手动拆分子串。',
      },
    ],
    tryEdit: {
      code: 'eq.text = "@a{color(#58C4DD, a)}^2 = @c{color(#83C167, c)}^2 - @b{color(#F7D96F, b)}^2" [850ms, in_out]',
      en: 'Change 850ms to 1600ms to watch each matched term glide across the equals sign in slow motion.',
      zh: '把 850ms 改成 1600ms，慢放观察每个匹配词项跨过等号滑入新位置的过程。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class MatchingEquationParts(Scene):
    def construct(self):
        variables = VGroup(MathTex("a"), MathTex("b"), MathTex("c")).arrange_submobjects().shift(UP)

        eq1 = MathTex("{{x}}^2", "+", "{{y}}^2", "=", "{{z}}^2")
        eq2 = MathTex("{{a}}^2", "+", "{{b}}^2", "=", "{{c}}^2")
        eq3 = MathTex("{{a}}^2", "=", "{{c}}^2", "-", "{{b}}^2")

        self.add(eq1)
        self.wait(0.5)
        self.play(TransformMatchingTex(Group(eq1, variables), eq2))
        self.wait(0.5)
        self.play(TransformMatchingTex(eq2, eq3))
        self.wait(0.5)`,
  },
  {
    id: 'manim-sine-curve-unit-circle',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'SineCurveUnitCircle',
    upstreamUrl: 'https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/docs/source/examples.rst#L762',
    accentColor: '#ffd27a',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 9.5,
    posterPath: 'content/posters/manim-sine-curve-unit-circle.webp',
    title: {
      en: 'Sine curve and unit circle',
      zh: '单位圆与正弦曲线联动',
    },
    summary: {
      en: 'A revolving point on the unit circle projects horizontally to trace a growing sine wave in lockstep.',
      zh: '单位圆上的动点同步向右投影并绘出正弦曲线，支持任意拖拽回放。',
    },
    tag: {en: 'Parametric', zh: '参数曲线'},
    stackNote: {
      en: 'Python + Cairo + NumPy + LaTeX + FFmpeg',
      zh: 'Python + Cairo + NumPy + LaTeX + FFmpeg',
    },
    highlights: [
      {
        en: 'Uses a clamped analytic domain instead of an imperative dt updater, so the trace reaches the exact endpoint and scrubs cleanly.',
        zh: '曲线和动点都直接由当前时间 t 计算，不依赖逐帧累加 dt，终点精确且可任意来回拖拽。',
      },
      {
        en: 'Already-drawn ink remains rock-steady as the curve grows without per-frame polyline jitter.',
        zh: '曲线延伸时已绘制的笔画保持稳定，无逐帧重采样抖动。',
      },
    ],
    tryEdit: {
      code: 'stroke_width: 2.7, tolerance: 0.15',
      en: 'Adjust stroke_width or the angular rate to inspect how the connector stays locked to the wave tip.',
      zh: '调整线宽或角速度，观察水平连接线如何始终锁定在正弦曲线端点。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class SineCurveUnitCircle(Scene):
    def construct(self):
        self.show_axis()
        self.show_circle()
        self.move_dot_and_draw_curve()
        self.wait()

    def show_axis(self):
        x_axis = Line(np.array([-6, 0, 0]), np.array([6, 0, 0]))
        y_axis = Line(np.array([-4, -2, 0]), np.array([-4, 2, 0]))
        self.add(x_axis, y_axis)
        self.origin_point = np.array([-4, 0, 0])
        self.curve_start = np.array([-3, 0, 0])

    def show_circle(self):
        circle = Circle(radius=1).move_to(self.origin_point)
        self.add(circle)
        self.circle = circle

    def move_dot_and_draw_curve(self):
        orbit, origin_point = self.circle, self.origin_point
        dot = Dot(radius=0.08, color=YELLOW).move_to(orbit.point_from_proportion(0))
        self.t_offset, rate = 0, 0.25

        def go_around_circle(mob, dt):
            self.t_offset += (dt * rate)
            mob.move_to(orbit.point_from_proportion(self.t_offset % 1))

        self.curve = VGroup(Line(self.curve_start, self.curve_start))
        def get_curve():
            x = self.curve_start[0] + self.t_offset * 4
            self.curve.add(Line(self.curve[-1].get_end(), np.array([x, dot.get_center()[1], 0]), color=YELLOW_D))
            return self.curve

        dot.add_updater(go_around_circle)
        self.add(dot, orbit, always_redraw(lambda: Line(origin_point, dot.get_center(), color=BLUE)))
        self.add(always_redraw(get_curve))
        self.wait(8.5)`,
  },
  {
    id: 'manim-warp-square',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'WarpSquare',
    upstreamUrl: 'https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/example_scenes/basic.py#L87',
    accentColor: '#a78bfa',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 4,
    posterPath: 'content/posters/manim-warp-square.webp',
    title: {
      en: 'Complex exponential square warp',
      zh: '复指数映射方形扭曲',
    },
    summary: {
      en: 'Pointwise complex map z ↦ e^z deforms all four square edges while transporting Bézier handles.',
      zh: '用复指数映射 z ↦ e^z 逐点变形正方形四边，同时变换贝塞尔曲线切向控制柄。',
    },
    tag: {en: 'Path map', zh: '路径映射'},
    stackNote: {
      en: 'Python + Cairo + NumPy + FFmpeg',
      zh: 'Python + Cairo + NumPy + FFmpeg',
    },
    highlights: [
      {
        en: 'path_map transports Bézier handles alongside endpoints; across 24 sampled frames, max outline distance vs Manim is 1 px at 960×540.',
        zh: 'path_map 会把端点和贝塞尔控制柄一起映射；24 帧对比中与 Manim 原版轮廓最大偏差仅 1 像素。',
      },
      {
        en: 'A faint dashed ghost square stays anchored at the origin so the viewer can read the exact nonlinear distortion.',
        zh: '原点处保留淡虚线参考框，直观对照非线性形变前后的几何差异。',
      },
    ],
    tryEdit: {
      code: 'let complex_exp = (p) => (exp(p.x) * cos(p.y), exp(p.x) * sin(p.y))',
      en: 'Replace complex_exp with (p.x^2 - p.y^2, 2 * p.x * p.y) to test z ↦ z² instead of e^z.',
      zh: '把 complex_exp 换成 (p.x^2 - p.y^2, 2 * p.x * p.y)，立刻切换为 z ↦ z² 复映射。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class WarpSquare(Scene):
    def construct(self):
        square = Square()
        self.play(
            ApplyPointwiseFunction(
                lambda point: complex_to_R3(np.exp(R3_to_complex(point))),
                square,
            ),
        )
        self.wait()`,
  },
  {
    id: 'manim-moving-camera-on-graph',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'MovingCameraOnGraph',
    upstreamUrl: 'https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/scene/moving_camera_scene.py#L48',
    accentColor: '#34d399',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 12,
    posterPath: 'content/posters/manim-moving-camera-on-graph.webp',
    title: {
      en: 'Moving camera tracking a sine curve',
      zh: '相机沿正弦曲线推拉追踪',
    },
    summary: {
      en: 'Zoom 2× into the first zero crossing, pan cleanly along sin(x) to 3π, then pull back to the overview.',
      zh: '镜头先 2 倍推近起点，再沿 sin(x) 曲线平移到 3π，最后拉回全景。',
    },
    tag: {en: 'Camera rig', zh: '镜头推拉'},
    stackNote: {
      en: 'Python + Cairo + NumPy + FFmpeg',
      zh: 'Python + Cairo + NumPy + FFmpeg',
    },
    highlights: [
      {
        en: 'Nested PlotCurve inherits the host Graph coordinate space automatically, so zooming never desyncs axes and curves.',
        zh: '嵌套在 Graph 里的 PlotCurve 自动共享同一坐标系，推近放大时坐标轴与曲线不会错位。',
      },
      {
        en: 'Ring markers highlight both rising and falling crossings across a readable 12-second camera beat.',
        zh: '环形标记清晰标出上升与下降零点，方便对照镜头运动与函数斜率。',
      },
    ],
    tryEdit: {
      code: 'let magnification = 2',
      en: 'Increase camera.zoom from 2 to 3.2 to inspect vector crispness under deep magnification.',
      zh: '把 camera.zoom 从 2 调到 3.2，测试高倍率放大下的矢量锐度。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class MovingCameraOnGraph(MovingCameraScene):
    def construct(self) -> None:
        self.camera.frame.save_state()

        ax = Axes(x_range=[-1, 10], y_range=[-1, 10])
        graph = ax.plot(lambda x: np.sin(x), color=WHITE, x_range=[0, 3 * PI])

        dot_1 = Dot(ax.i2gp(graph.t_min, graph))
        dot_2 = Dot(ax.i2gp(graph.t_max, graph))
        self.add(ax, graph, dot_1, dot_2)

        self.play(self.camera.frame.animate.scale(0.5).move_to(dot_1))
        self.play(self.camera.frame.animate.move_to(dot_2))
        self.play(Restore(self.camera.frame))
        self.wait()`,
  },
  {
    id: 'manim-rotating-different-axis',
    ecosystem: 'manim',
    competitor: 'Manim Community',
    upstreamName: 'RotatingDifferentAxis',
    upstreamUrl: 'https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/animation/rotation.py#L68',
    accentColor: '#38bdf8',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 5,
    posterPath: 'content/posters/manim-rotating-different-axis.webp',
    title: {
      en: '3D cube rotating about three world axes',
      zh: '3D 透明立方体三轴顺序旋转',
    },
    summary: {
      en: 'A translucent 3D cube and face-mounted arrow execute sequential half-turns with true depth tinting.',
      zh: '半透明 3D 立方体与表面箭头依次绕三根坐标轴旋转 180°，背面遮挡自然透色。',
    },
    tag: {en: 'Space3D', zh: '3D 深度'},
    stackNote: {
      en: 'Python + Cairo + NumPy + FFmpeg',
      zh: 'Python + Cairo + NumPy + FFmpeg',
    },
    highlights: [
      {
        en: 'When the gold arrow swings behind the cube, Animatix tints it through the glass faces—whereas Manim Cairo paints it on top.',
        zh: '当金色箭头转到立方体背面时，Animatix 会正确穿过玻璃面混合着色，而 Manim Cairo 会错误覆盖在最顶层。',
      },
      {
        en: 'Nested 3D groups compose world-axis half-turns cleanly inside a shared perspective Space3D camera.',
        zh: '嵌套 3D 分组把三次世界坐标轴的 180° 旋转清晰拆开，共用同一个透视镜头。',
      },
    ],
    tryEdit: {
      code: 'view: perspective(130, 50, 20 * unit)',
      en: 'Adjust the camera azimuth or elevation to inspect translucent face sorting from a steeper angle.',
      zh: '调整相机方位角或俯仰角，从不同视角观察半透明面的深度排序表现。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'Manim Community · Python', zh: 'Manim Community · Python'},
    upstreamCode: `from manim import *

class RotatingDifferentAxis(ThreeDScene):
    def construct(self):
        axes = ThreeDAxes()
        cube = Cube()
        arrow2d = Arrow(start=[0, -1.2, 1], end=[0, 1.2, 1], color=YELLOW_E)
        cube_group = VGroup(cube, arrow2d)
        self.set_camera_orientation(gamma=0, phi=40 * DEGREES, theta=40 * DEGREES)
        self.add(axes, cube_group)
        play_kw = {"run_time": 1.5}
        self.play(Rotating(cube_group, PI), **play_kw)
        self.play(Rotating(cube_group, PI, axis=UP), **play_kw)
        self.play(Rotating(cube_group, 180 * DEGREES, axis=RIGHT), **play_kw)
        self.wait(0.5)`,
  },
  {
    id: 'manim-tex-and-numbers',
    ecosystem: 'manim',
    competitor: 'ManimGL (3b1b)',
    upstreamName: 'TexAndNumbersExample',
    upstreamUrl: 'https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L503',
    accentColor: '#f58282',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 7.5,
    posterPath: 'content/posters/manim-tex-and-numbers.webp',
    title: {
      en: 'Live numbers bound to an implicit curve',
      zh: '公式数值与隐函数曲线实时联动',
    },
    summary: {
      en: 'Squared radius updates live as the circle shrinks, then morphs into the quartic |x|^p + |y|^p = 4.',
      zh: '公式里的半径平方随圆缩放实时更新，随后曲线平滑变为四次超椭圆 |x|^p + |y|^p = 4。',
    },
    tag: {en: 'Implicit plot', zh: '隐函数'},
    stackNote: {
      en: 'Python + ModernGL/OpenGL + LaTeX + FFmpeg',
      zh: 'Python + ModernGL/OpenGL + LaTeX + FFmpeg',
    },
    highlights: [
      {
        en: 'Implicit PlotCurve updates continuously as exponent p glides from 2 to 4 while keeping the original circle as a reference.',
        zh: '隐函数曲线随指数 p 从 2 平滑过渡到 4，同时保留淡色原圆作为参照。',
      },
      {
        en: 'Named @px and @py math spans accept independent red highlight outlines right inside the formula layout.',
        zh: '公式里的指数 @px 和 @py 可以直接按名字单独高亮描边。',
      },
    ],
    tryEdit: {
      code: 'exponent = 2 + 2 * phase(t, 5.2, 6.2)',
      en: 'Change 2 * phase(...) to 6 * phase(...) to watch the curve sharpen toward an L8 superellipse.',
      zh: '把 2 * phase(...) 改成 6 * phase(...)，观察曲线进一步趋近 L8 超椭圆方形。',
    },
    upstreamLang: 'python',
    upstreamCodeLabel: {en: 'ManimGL (3b1b) · Python', zh: 'ManimGL (3b1b) · Python'},
    upstreamCode: `from manimlib import *

class TexAndNumbersExample(Scene):
    def construct(self):
        axes = Axes((-3, 3), (-3, 3), unit_size=1)
        axes.to_edge(DOWN)
        circle = Circle(radius=2).set_stroke(YELLOW, 3).move_to(axes.get_origin())
        self.add(axes, circle)

        tex = Tex("x^2 + y^2 = 4.00")
        tex.next_to(axes, UP, buff=0.5)
        value = tex.make_number_changeable("4.00")
        value.add_updater(lambda v: v.set_value(circle.get_radius()**2))
        self.add(tex)

        self.play(circle.animate.set_height(2.0), run_time=4, rate_func=there_and_back)

        exponents = tex.make_number_changeable("2", replace_all=True)
        self.play(
            LaggedStart(*(FlashAround(exp, buff=0.1, color=RED) for exp in exponents), lag_ratio=0.2),
            exponents.animate.set_color(RED),
        )

        new_curve = ImplicitFunction(
            lambda x, y: axes.point_to_coords(np.array([x, y, 0]))[0]**4
                       + axes.point_to_coords(np.array([x, y, 0]))[1]**4 - 4
        ).match_style(circle)
        value.clear_updaters()
        self.play(
            *(ChangeDecimalToValue(exp, 4) for exp in exponents),
            ReplacementTransform(circle.copy(), new_curve),
            circle.animate.set_stroke(width=1, opacity=0.5),
        )`,
  },
  {
    id: 'remotion-bar-chart-race',
    ecosystem: 'remotion',
    competitor: 'Remotion',
    upstreamName: 'BarChartKeyFrames',
    upstreamUrl: 'https://github.com/hylarucoder/remotion-bar-race-chart',
    accentColor: '#fb923c',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 8,
    posterPath: 'content/posters/remotion-bar-chart-race.webp',
    title: {
      en: 'Rank-overtaking bar chart race',
      zh: '动态超车条形图竞赛',
    },
    summary: {
      en: 'Seven series overtake smoothly along a soft-rank curve while the x-axis rescales and a Counter rolls the year.',
      zh: '7 组数据平滑互相超车，横轴刻度实时缩放，右下角同步滚动年份。',
    },
    tag: {en: 'Data race', zh: '数据竞速'},
    stackNote: {
      en: 'React + TypeScript + D3 + Headless Chromium + FFmpeg',
      zh: 'React + TypeScript + D3 + 无头 Chromium + FFmpeg',
    },
    highlights: [
      {
        en: 'Everything lives in one self-contained .amx file with no headless Chromium, React, or D3 pipeline. (Series rows are declared inline here; Remotion reads dynamic JSON arrays.)',
        zh: '所有动画逻辑都在单个 .amx 文件里完成，无需浏览器截帧、React 或 D3。（注：本例 7 组数据直接写在脚本中，Remotion 版本支持动态传入 JSON 数组。）',
      },
      {
        en: 'A logistic soft-rank helper glides overtaking bars smoothly past each other without frame-to-frame row snapping.',
        zh: '用平滑排名曲线让超车柱条自然交错滑过，避免生硬的逐帧跳行。',
      },
    ],
    tryEdit: {
      code: 'let soft_gt = (a, b) => 1 / (1 + exp(-(a - b) * 0.45))',
      en: 'Change 0.45 to 0.18 for gentler cross-faded overtakes, or 1.2 for snappier rank swaps.',
      zh: '把 0.45 改成 0.18 可获得更柔和的超车过渡，改成 1.2 则让换位更干脆利落。',
    },
    upstreamLang: 'tsx',
    upstreamCodeLabel: {en: 'Remotion · TSX', zh: 'Remotion · TSX'},
    upstreamCode: `import React from "react";
import { Easing, interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import * as d3 from "d3";

type Item = { name: string; value: number; rank: number };
type Keyframe = [Date, Item[]];

export const BarChartKeyFrames: React.FC<{
  colorByName: Map<string, string>;
  keyframes: Keyframe[];
}> = ({ colorByName, keyframes }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const idx = Math.floor((frame / fps) * 10);
  const prevItems = (keyframes[idx] ?? keyframes[keyframes.length - 1])[1];
  const nextItems = (keyframes[idx + 1] ?? keyframes[keyframes.length - 1])[1];

  const progress = interpolate(frame % fps, [0, fps], [0, 1], {
    extrapolateLeft: "clamp", extrapolateRight: "clamp", easing: Easing.linear,
  });
  const slide = interpolate(frame % fps, [0, fps], [0, 1], {
    extrapolateLeft: "clamp", extrapolateRight: "clamp", easing: Easing.cubic,
  });

  const maxValue = Math.max(...prevItems.map((x) => x.value), ...nextItems.map((x) => x.value));
  const xScale = d3.scaleLinear().domain([0, maxValue]).range([0, 1000]);

  return (
    <svg viewBox="0,0,1000,600">
      {prevItems.slice(0, 12).map((prev) => {
        const next = nextItems.find((item) => item.name === prev.name) ?? prev;
        const val = prev.value + (next.value - prev.value) * progress;
        const width = xScale(val);
        const y = 21 + 48 * (prev.rank + (next.rank - prev.rank) * slide);
        return (
          <g key={prev.name}>
            <rect fill={colorByName.get(prev.name)} x={0} y={y} width={width} height={44} />
            <text x={width - 6} y={y + 26} textAnchor="end" fontSize={12}>
              {prev.name} — {Math.floor(val).toLocaleString()}
            </text>
          </g>
        );
      })}
    </svg>
  );
};`,
  },
  {
    id: 'remotion-karaoke-captions',
    ecosystem: 'remotion',
    competitor: 'Remotion',
    upstreamName: 'CaptionedVideo (template-tiktok)',
    upstreamUrl: 'https://github.com/remotion-dev/template-tiktok',
    accentColor: '#39e508',
    width: 540,
    height: 960,
    aspect: '9:16',
    duration: 6.4,
    posterPath: 'content/posters/remotion-karaoke-captions.webp',
    title: {
      en: '9:16 word-by-word karaoke captions',
      zh: '9:16 竖屏逐词卡拉 OK 字幕',
    },
    summary: {
      en: 'Portrait Shorts layout with a gliding highlight pill and transform-only word pop with zero sibling reflow.',
      zh: '竖屏短视频字幕，高亮底块随当前词平滑移动，字词弹跳放大而不晃动同行排版。',
    },
    tag: {en: '9:16 Captions', zh: '竖屏字幕'},
    stackNote: {
      en: 'React + TypeScript + @remotion/captions + Headless Chromium',
      zh: 'React + TypeScript + @remotion/captions + 无头 Chromium',
    },
    highlights: [
      {
        en: 'Active-word emphasis changes only transform scale and colour, avoiding CSS inline-box reflow jitter. (Word timings are scripted inline here rather than parsed from Whisper JSON.)',
        zh: '高亮词只做缩放和变色，不会触发网页排版那样的左右晃动。（注：本例词级时间轴直接写在脚本内，Remotion 模板可接入 Whisper 字幕 JSON。）',
      },
      {
        en: 'Native 540×960 portrait canvas pairs timed caption pills with an animated waveform and progress track.',
        zh: '在 540×960 竖屏画布里，高亮底块、声波条和底部进度条共用同一条时间轴。',
      },
    ],
    tryEdit: {
      code: 'let pill_fill = #39E508',
      en: 'Swap #39E508 for #fbbf24 or #38bdf8 to re-theme both the active word pill and the bottom progress bar.',
      zh: '把 #39E508 换成 #fbbf24 或 #38bdf8，同步更换高亮药丸与进度条配色。',
    },
    upstreamLang: 'tsx',
    upstreamCodeLabel: {en: 'Remotion · TSX', zh: 'Remotion · TSX'},
    upstreamCode: `import React, { useMemo } from "react";
import { Caption, TikTokPage, createTikTokStyleCaptions } from "@remotion/captions";
import { fitText } from "@remotion/layout-utils";
import { AbsoluteFill, Sequence, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";

const SWITCH_MS = 1200;

const CaptionPage: React.FC<{ page: TikTokPage }> = ({ page }) => {
  const frame = useCurrentFrame();
  const { width, fps } = useVideoConfig();
  const timeInMs = (frame / fps) * 1000;
  const enter = spring({ frame, fps, config: { damping: 200 }, durationInFrames: 5 });
  const { fontSize } = fitText({ fontFamily: "TheBoldFont", text: page.text, withinWidth: width * 0.9 });

  return (
    <AbsoluteFill style={{ justifyContent: "center", alignItems: "center", bottom: 350 }}>
      <div style={{ fontSize: Math.min(120, fontSize), transform: \`scale(\${interpolate(enter, [0, 1], [0.8, 1])})\` }}>
        {page.tokens.map((t, i) => {
          const active = t.fromMs - page.startMs <= timeInMs && t.toMs - page.startMs > timeInMs;
          return (
            <span key={\`\${t.fromMs}-\${i}\`} style={{ whiteSpace: "pre", color: active ? "#39E508" : "white" }}>
              {t.text}
            </span>
          );
        })}
      </div>
    </AbsoluteFill>
  );
};

export const CaptionedVideo: React.FC<{ subtitles: Caption[] }> = ({ subtitles }) => {
  const { fps } = useVideoConfig();
  const { pages } = useMemo(
    () => createTikTokStyleCaptions({ combineTokensWithinMilliseconds: SWITCH_MS, captions: subtitles }),
    [subtitles],
  );
  return (
    <AbsoluteFill>
      {pages.map((page, i) => {
        const from = (page.startMs / 1000) * fps;
        const end = Math.min(pages[i + 1] ? (pages[i + 1].startMs / 1000) * fps : Infinity, from + (SWITCH_MS / 1000) * fps);
        return end > from ? <Sequence key={i} from={from} durationInFrames={end - from}><CaptionPage page={page} /></Sequence> : null;
      })}
    </AbsoluteFill>
  );
};`,
  },
  {
    id: 'cavalry-falloff-duplicator',
    ecosystem: 'cavalry',
    competitor: 'Cavalry',
    upstreamName: 'Duplicator + Radial Falloff',
    upstreamUrl: 'https://cavalry.studio/docs/nodes/shapes/duplicator/',
    accentColor: '#fb923c',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 6.4,
    posterPath: 'content/posters/cavalry-falloff-duplicator.webp',
    title: {
      en: 'Falloff-driven 180-instance duplicator grid',
      zh: '衰减场驱动的 180 图形阵列',
    },
    summary: {
      en: 'One orbiting radial distance field modulates scale, orientation, opacity, and colour across 180 capsules.',
      zh: '一个环绕移动的径向衰减场，实时控制 180 个胶囊图形的缩放、朝向、透明度与颜色。',
    },
    tag: {en: 'Procedural grid', zh: '程序化阵列'},
    stackNote: {
      en: 'Cavalry GUI node graph (.cv binary) or JavaScript Editor API',
      zh: 'Cavalry 桌面节点图（.cv 专有格式）或内置 JavaScript API',
    },
    highlights: [
      {
        en: 'Replaces a proprietary .cv node graph with plain-text, Git-diffable math expressions that preview directly in the browser.',
        zh: '用纯文本、可做 Git 对比的数学表达式替代专有 .cv 节点工程，直接在浏览器里实时预览。',
      },
      {
        en: 'All 180 vector capsules update scale, rotation, opacity, and colour together every frame while keeping timeline scrubbing smooth.',
        zh: '180 个矢量胶囊每帧同步更新缩放、旋转、透明度与颜色，拖拽时间轴依然顺滑。',
      },
    ],
    tryEdit: {
      code: 'let field_radius = 152',
      en: 'Change field_radius to 320 or swap atan2(dy, dx) for atan2(dx, -dy) to turn the radial burst into a vortex.',
      zh: '把 field_radius 调大到 320，或把 atan2(dy, dx) 改成 atan2(dx, -dy)，立刻把放射场变成漩涡场。',
    },
    upstreamLang: 'js',
    upstreamCodeLabel: {en: 'Cavalry JavaScript API', zh: 'Cavalry JavaScript API'},
    upstreamCode: `// Cavalry JavaScript Editor script (Window > JavaScript Editor)
// 1. Create the base shape and Duplicator
var ellipseId = api.primitive("ellipse", "Cell Ellipse");
var duplicatorId = api.create("duplicator", "Duplicator");
api.connect(ellipseId, "id", duplicatorId, "shapes");

// 2. Configure grid distribution (set Distribution to Grid in UI)
api.set(duplicatorId, {
  "generator.count": 10
});

// 3. Create a radial Falloff (Circle: 1 at center -> 0 at edge)
var falloffId = api.create("falloff", "Radial Falloff");
api.set(falloffId, { "strength": 1.0 });

// 4. Create a Value Behaviour driven by the Falloff
var valueId = api.create("value", "Scale Value");
api.set(valueId, { "value": 1.5, "offset": 0.5 });

// 5. Wire Falloff -> Behaviour -> Duplicator shapeScale
api.connect(falloffId, "id", valueId, "falloffs");
api.connect(valueId, "id", duplicatorId, "shapeScale.x");
api.connect(valueId, "id", duplicatorId, "shapeScale.y");`,
  },
  {
    id: 'jitter-kinetic-mask-reveal',
    ecosystem: 'jitter',
    competitor: 'Jitter',
    upstreamName: "Drop It Like It's Hot: Mask + Glitch 01",
    upstreamUrl: 'https://jitter.video/template/drop-it-like-it-s-hot-mask/',
    accentColor: '#fb7185',
    width: 960,
    height: 540,
    aspect: '16:9',
    duration: 5.4,
    posterPath: 'content/posters/jitter-kinetic-mask-reveal.webp',
    title: {
      en: 'Kinetic mask-split & RGB glitch reveal',
      zh: '矢量遮罩切分与 RGB 故障字效',
    },
    summary: {
      en: 'Three display lines slice out of tight vector Mask apertures, punctuated by transient ChromaticAberration bursts.',
      zh: '三行大字从矢量遮罩窗口错峰滑出，穿插短促的 RGB 色差故障闪烁。',
    },
    tag: {en: 'Kinetic type', zh: '动态排版'},
    stackNote: {
      en: 'Jitter browser GUI (MP4/Lottie export) · CSS equivalent shown',
      zh: 'Jitter 网页端 GUI 模板（导出 MP4/Lottie）· 右侧为等价 CSS 实现',
    },
    highlights: [
      {
        en: 'Vector masks and chromatic-aberration bursts render in the same pipeline, avoiding Lottie export effect-drop surprises. (Jitter itself is a visual GUI tool; the CSS beside it is an equivalent web implementation.)',
        zh: '矢量遮罩与色差故障跑在同一套渲染流程里，不会像导出 Lottie 那样丢失滤镜。（注：Jitter 本身是可视化界面工具，右侧展示等价的 CSS 实现。）',
      },
      {
        en: 'When offset returns to 0 after each glitch burst, the filter pass is automatically skipped on held frames.',
        zh: '每次故障闪烁结束、offset 归零后，静止帧会自动跳过滤镜渲染，减少额外开销。',
      },
    ],
    tryEdit: {
      code: 'stage.rgb.offset = 10 [70ms, linear]',
      en: 'Bump offset to 18 or duplicate the burst block at #4.0s to intensify the chromatic split.',
      zh: '把 offset 调大到 18，或在 #4.0s 再复制一段脉冲，强化色差分离冲击感。',
    },
    upstreamLang: 'css',
    upstreamCodeLabel: {en: 'CSS Equivalent (Jitter mask + glitch)', zh: '等价 CSS 实现（Jitter 遮罩与故障字效）'},
    upstreamCode: `/* Equivalent of Jitter GUI layer stack:
   - Masked group (last layer = clipping mask)
   - Staggered text lines sliding up 1 line height
   - Digital RGB chromatic split burst */
.jitter-mask-line {
  overflow: hidden;
  display: block;
}

.jitter-reveal-text {
  display: inline-block;
  clip-path: inset(0 0 100% 0);
  transform: translateY(100%);
  animation:
    mask-slide-in 0.65s cubic-bezier(0.22, 1, 0.36, 1) forwards,
    glitch-rgb 0.45s steps(2, end) 0.35s 2;
}

.jitter-mask-line:nth-child(2) .jitter-reveal-text { animation-delay: 0.08s, 0.43s; }
.jitter-mask-line:nth-child(3) .jitter-reveal-text { animation-delay: 0.16s, 0.51s; }

@keyframes mask-slide-in {
  0%   { clip-path: inset(0 0 100% 0); transform: translateY(100%); opacity: 0; }
  100% { clip-path: inset(0 0 0 0);    transform: translateY(0);    opacity: 1; }
}

@keyframes glitch-rgb {
  0%   { text-shadow: -3px 0 #ff2d55,  3px 0 #00f0ff; transform: translateX(0); }
  25%  { text-shadow:  4px 0 #ff2d55, -4px 0 #00f0ff; transform: translateX(-2px); }
  50%  { text-shadow: -2px 0 #ff2d55,  2px 0 #00f0ff; transform: translateX(2px); }
  100% { text-shadow: none;                           transform: translateX(0); }
}`,
  },
];

export const comparisonById: ReadonlyMap<string, ComparisonEntry> = new Map(
  comparisons.map(item => [item.id, item]),
);

const groupMeta: readonly {
  readonly id: ComparisonEcosystem;
  readonly label: BilingualText;
  readonly lead: BilingualText;
}[] = [
  {
    id: 'manim',
    label: {en: 'Manim & 3Blue1Brown', zh: 'Manim 与 3Blue1Brown'},
    lead: {
      en: 'Mathematical plots, term-matched formulas, vector fields, and 3D depth sorting.',
      zh: '数学曲线、按项追踪公式、矢量场与 3D 半透明遮挡。',
    },
  },
  {
    id: 'remotion',
    label: {en: 'Remotion', zh: 'Remotion'},
    lead: {
      en: 'Programmatic data races and 9:16 portrait captions without headless Chrome.',
      zh: '无需浏览器的动态条形图竞赛与 9:16 竖屏逐词字幕。',
    },
  },
  {
    id: 'cavalry',
    label: {en: 'Cavalry', zh: 'Cavalry'},
    lead: {
      en: 'Field-driven procedural grids authored as plain-text Git-diffable code.',
      zh: '用纯文本代码实现的衰减场驱动程序化图形阵列。',
    },
  },
  {
    id: 'jitter',
    label: {en: 'Jitter', zh: 'Jitter'},
    lead: {
      en: 'Mask-split kinetic typography and GPU chromatic glitch effects.',
      zh: '矢量遮罩切分字效与短促的 RGB 色差故障。',
    },
  },
];

export function comparisonGroups(): readonly ComparisonGroup[] {
  return groupMeta.map(meta => ({
    ...meta,
    entries: comparisons.filter(c => c.ecosystem === meta.id),
  }));
}

export function pickText(language: Language, text: BilingualText): string {
  return language === 'zh' ? text.zh : text.en;
}
