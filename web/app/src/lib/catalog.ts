export type CatalogCategoryId = 'primitives' | 'motion' | 'effects' | 'transitions';

export interface BilingualText {
  readonly en: string;
  readonly zh: string;
}

export interface CatalogCategory {
  readonly id: CatalogCategoryId;
  readonly label: BilingualText;
}

export interface CatalogSpecimen {
  readonly id: string;
  readonly category: CatalogCategoryId;
  readonly file: string;
  readonly syntax: string;
  readonly title: BilingualText;
  readonly description: BilingualText;
}

export const catalogCategories: readonly CatalogCategory[] = [
  {id: 'primitives', label: {en: 'Primitives & Diagrams', zh: '图元与图解组件'}},
  {id: 'motion', label: {en: 'Entrances & Morphing', zh: '入场、退场与形变'}},
  {id: 'effects', label: {en: 'Filters & Post-Processing', zh: '滤镜与后处理'}},
  {id: 'transitions', label: {en: 'Transitions & Easing', zh: '转场与缓动'}},
];

export const catalogSpecimens: readonly CatalogSpecimen[] = [
  {
    id: 'shapes-and-text',
    category: 'primitives',
    file: 'shapes-and-text.amx',
    syntax: 'Rect · Circle · Line · Text',
    title: {en: 'Shapes & Typography', zh: '几何与排版'},
    description: {
      en: 'Core vector primitives and literal Unicode text animated via timed property assignments.',
      zh: '基础矢量图元与排版文本，通过时间轴属性赋值同步驱动变化。',
    },
  },
  {
    id: 'math-and-code',
    category: 'primitives',
    file: 'math-and-code.amx',
    syntax: 'Math · Code · Counter',
    title: {en: 'Math, Code & Counter', zh: '公式、代码与计数器'},
    description: {
      en: 'Term-matched AsciiMath morphing paired with highlighted source code and a rolling counter.',
      zh: '具名项对齐的公式形变，结合语法高亮代码与滚动数值计数器。',
    },
  },
  {
    id: 'plot-and-plane',
    category: 'primitives',
    file: 'plot-and-plane.amx',
    syntax: 'NumberPlane · Graph · PlotCurve',
    title: {en: 'Coordinate Plot', zh: '坐标系与曲线'},
    description: {
      en: 'Cartesian grid axes hosting a live PlotCurve that blends smoothly between functions.',
      zh: '直角坐标网格与函数曲线组合，在两个数学表达式之间平滑过渡。',
    },
  },
  {
    id: 'data-chart',
    category: 'primitives',
    file: 'data-chart.amx',
    syntax: 'BarChart',
    title: {en: 'Bar Chart & Data', zh: '柱状图与数据更新'},
    description: {
      en: 'Standalone BarChart interpolating bar heights by key across a timed dataset update.',
      zh: '独立柱状图组件，按数据键名对柱高进行平滑插值更新。',
    },
  },
  {
    id: 'entrance-fade-wipe',
    category: 'motion',
    file: 'entrance-fade-wipe.amx',
    syntax: 'fade_in · wipe_in · fade_out',
    title: {en: 'Fade & Directional Wipe', zh: '淡入、擦除与淡出'},
    description: {
      en: 'Layered opacity fades and directional edge wipes staged across explicit time markers.',
      zh: '以显式时间标记编排透明度淡入、定向擦除揭示与干净退场。',
    },
  },
  {
    id: 'entrance-draw-reveal',
    category: 'motion',
    file: 'entrance-draw-reveal.amx',
    syntax: 'draw_in · reveal_in',
    title: {en: 'Stroke Draw & Word Reveal', zh: '描边绘制与逐词显现'},
    description: {
      en: 'Vector stroke tracing followed by staggered word-level text reveals.',
      zh: '先沿路径绘制矢量线条，再按词组交错显现说明文本。',
    },
  },
  {
    id: 'emphasis-motion',
    category: 'motion',
    file: 'emphasis-motion.amx',
    syntax: 'pulse · shake · bounce',
    title: {en: 'Emphasis Callables', zh: '强调动作'},
    description: {
      en: 'Built-in scale pulse, horizontal shake, and decaying bounce cues sequenced on three actors.',
      zh: '在三个对象上依次触发缩放脉冲、水平抖动与衰减弹跳强调。',
    },
  },
  {
    id: 'morph-redeclare',
    category: 'motion',
    file: 'morph-redeclare.amx',
    syntax: 'Rect -> Circle -> Rect',
    title: {en: 'Re-declaration Morphing', zh: '同名重声明形变'},
    description: {
      en: 'Re-declaring the same label at later keyframes morphs outlines with matched bearing alignment.',
      zh: '在后续关键帧重声明同名图元，并以角度对齐策略完成轮廓形变。',
    },
  },
  {
    id: 'effect-blur',
    category: 'effects',
    file: 'effect-blur.amx',
    syntax: 'Filter · Blur',
    title: {en: 'Rack Focus Blur', zh: '景深高斯模糊'},
    description: {
      en: 'Scoped Gaussian Blur stage animating its radius from soft defocus down to sharp zero.',
      zh: '作用域高斯模糊滤镜，将模糊半径从虚化平滑收敛至清晰零值。',
    },
  },
  {
    id: 'effect-bloom',
    category: 'effects',
    file: 'effect-bloom.amx',
    syntax: 'Filter · Blur · Bloom',
    title: {en: 'Bloom Glow Chain', zh: '辉光滤镜链'},
    description: {
      en: 'Ordered Blur and Bloom passes lifting luminous highlights back onto the pre-chain frame.',
      zh: '串联模糊与辉光通道，将高光溢出叠加回原始渲染画面。',
    },
  },
  {
    id: 'effect-duotone',
    category: 'effects',
    file: 'effect-duotone.amx',
    syntax: 'Filter · Duotone',
    title: {en: 'Duotone Luminance Ramp', zh: '双色调映射'},
    description: {
      en: 'Luminance-mapped shadow and highlight ramp animated smoothly from zero to full blend.',
      zh: '将画面亮度映射到暗部与高光双色阶，并平滑过渡混合强度。',
    },
  },
  {
    id: 'effect-backdrop',
    category: 'effects',
    file: 'effect-backdrop.amx',
    syntax: 'Filter · BackdropBlur',
    title: {en: 'Frosted Backdrop Blur', zh: '毛玻璃背景模糊'},
    description: {
      en: 'Clipped BackdropBlur pane sampling live motion underneath while foreground text stays crisp.',
      zh: '圆角裁剪的背景模糊面板实时折射底层运动，前景文字保持锐利。',
    },
  },
  {
    id: 'ease-compare',
    category: 'transitions',
    file: 'ease-compare.amx',
    syntax: 'linear · in_out · expo_out · back',
    title: {en: 'Easing Curve Comparison', zh: '缓动曲线对比'},
    description: {
      en: 'Four identical displacements running in parallel to contrast pacing and overshoot curves.',
      zh: '四段等距位移并行播放，直观对比匀速、缓入缓出与过冲节奏。',
    },
  },
  {
    id: 'stagger-rhythm',
    category: 'transitions',
    file: 'stagger-rhythm.amx',
    syntax: 'Row · tabulate · stagger_each',
    title: {en: 'Staggered Sequence Rhythm', zh: '交错序列节拍'},
    description: {
      en: 'Loop-generated Row bars revealed at fixed 140 ms offsets via stagger_each.',
      zh: '以循环生成行内柱体，并通过 stagger_each 按 140 ms 固定间隔依次显现。',
    },
  },
  {
    id: 'scene-fade-transition',
    category: 'transitions',
    file: 'scene-fade-transition.amx',
    syntax: 'play Outro [fade, 600ms]',
    title: {en: 'Scene Cross-Fade', zh: '多场景淡入淡出转场'},
    description: {
      en: 'Two named scenes joined by an overlapping 600 ms dual-pass fade transition.',
      zh: '两个命名场景通过 600 ms 重叠双通道淡入淡出完成切换。',
    },
  },
  {
    id: 'scene-wipe-transition',
    category: 'transitions',
    file: 'scene-wipe-transition.amx',
    syntax: 'play After [wipe_left, 650ms]',
    title: {en: 'Scene Wipe Transition', zh: '多场景擦除转场'},
    description: {
      en: 'Before and after scenes bridged by a directional wipe_left compositor pass.',
      zh: '前后双场景通过定向向左擦除合成通道完成视觉切换。',
    },
  },
];
