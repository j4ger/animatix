import {workCopy} from './catalog-zh';
import type {Language} from './language';

export type GalleryDomain = 'physics' | 'math' | 'spatial' | 'interactive';
export type ShowcaseDomain = Exclude<GalleryDomain, 'interactive'>;
export type GalleryKind = 'film' | 'work' | 'interactive';

export interface FilmEntry {
  id: string;
  domain: ShowcaseDomain;
  title: string;
  summary?: string;
  width: number;
  height: number;
  duration: number;
  localized?: boolean;
  featured?: boolean;
  featuredOrder?: number;
  heroLabel?: string;
}

export interface MicroControl {
  name: string;
  label: string;
  min: number;
  max: number;
  step: number;
  defaultValue: number;
  unit?: string;
}

export interface MicroSceneEntry {
  id: string;
  domain: 'interactive';
  tab: string;
  title: string;
  duration: number;
  controls: readonly [MicroControl, MicroControl];
}

export interface WorkEntry {
  id: string;
  domain: ShowcaseDomain;
  title: string;
  question: string;
  category: string;
  color: string;
  description: string;
  insight: string;
  controls: string;
  note: string;
}

export interface GalleryEntry {
  id: string;
  kind: GalleryKind;
  domain: GalleryDomain;
  title: string;
  summary: string;
  route: string;
  posterPath: string;
  aspect: string;
  meta: string;
  tag: string;
  featured: boolean;
}

export interface GalleryGroup {
  id: ShowcaseDomain;
  label: string;
  entries: GalleryEntry[];
}

export const works: WorkEntry[] = [
  {
    id: 'move-the-basis',
    domain: 'math',
    title: 'Move the basis.',
    question: 'What changes when every point follows the same rule?',
    category: 'Mathematics',
    color: '#74ded5',
    description: 'A horizontal shear moves a lattice, two basis vectors and one sample point together. Fixed grey axes let you compare the original space with the transformed one.',
    insight: 'The matrix moves the basis. Every other point follows.',
    controls: '',
    note: 'The determinant is one, so area stays fixed. Lengths and angles do not. Both axes use the same scale.',
  },
  {
    id: 'make-room',
    domain: 'math',
    title: 'Make room.',
    question: 'How do you insert a value without losing its neighbours?',
    category: 'Algorithms',
    color: '#ffd27a',
    description: 'Watch insertion sort build a sorted prefix, one key at a time. Compare the key with its neighbour, shift larger values, then fill the gap. Two equal values keep their original order.',
    insight: 'Sorting is a sequence of decisions, not a race between coloured bars.',
    controls: '',
    note: 'One fixed five-item input. Counters report key comparisons and rightward shifts, not execution time or swaps. The animation is not a benchmark.',
  },
  {
    id: 'ripple-and-cascade',
    domain: 'spatial',
    title: 'Ripple and Cascade',
    question: 'Two ways to stagger the same grid of tiles.',
    category: 'Visual rhythm',
    color: '#c6a1ff',
    description: 'In the ripple, each tile waits according to its distance from the center. In the cascade, the delay is based on its row plus its column, so the pulse moves diagonally from one corner to the other.',
    insight: 'Same pulse, two delay patterns',
    controls: 'start_pattern',
    note: 'The selection sets which pattern plays first. The grid switches to the other pattern at 10 seconds.',
  },
  {
    id: 'when-waves-meet',
    domain: 'math',
    title: 'When waves meet.',
    question: 'Two waves. More motion, or none at all?',
    category: 'Mathematics',
    color: '#ffa594',
    description: 'Follow one point before following a whole curve. Two equal waves add their displacements: in phase they reinforce, half a cycle apart they cancel.',
    insight: 'Add displacement, not brightness: the output is the point-by-point sum of the two inputs.',
    controls: 'phase_degrees',
    note: 'Equal amplitude and frequency. Initial phase sets the starting relationship; the scene then moves through a full cycle. The scale stays fixed.',
  },
  {
    id: 'words-keep-time',
    domain: 'spatial',
    title: 'A maintenance notice at a glance',
    question: 'Can I edit during maintenance?',
    category: 'Typography',
    color: '#f1aeca',
    description: 'Turn a maintenance announcement into three lines: what changes, when it happens, and what remains available.',
    insight: 'Give each reader question its own line.',
    controls: '',
    note: 'The service notice in this example is fictional.',
  },
];

export function galleryFilms(language: Language): FilmEntry[] {
  const copy = (en: string, zh: string) => (language === 'zh' ? zh : en);
  return [
    {
      id: 'camera-lens',
      domain: 'physics',
      title: copy('How a lens focuses light', '镜头成像与对焦原理'),
      summary: copy(
        'Aperture, focal distance, and depth of field rendered live from editable AMX optics.',
        '光圈、对焦距离与景深变化，由可编辑 AMX 脚本实时渲染。',
      ),
      width: 1280,
      height: 720,
      duration: 24,
      featured: true,
      featuredOrder: 1,
      heroLabel: copy('Optics', '镜头光学'),
    },
    {
      id: 'double-pendulum',
      domain: 'physics',
      title: copy('Chaotic double pendulum divergence', '双初值混沌双摆分岔'),
      summary: copy(
        'Two coupled pendulums released 0.01° apart diverge under live RK4 integration.',
        '两个初始角度仅差 0.01° 的双摆，在实时 RK4 积分下迅速走向混沌分岔。',
      ),
      width: 1280,
      height: 720,
      duration: 12,
      featured: true,
      featuredOrder: 2,
      heroLabel: copy('Chaos · Pendulum', '混沌双摆'),
    },
    {
      id: 'fourier-sketchbook',
      domain: 'math',
      title: copy('Building a square wave from circles', '手绘傅里叶级数与谐波合成'),
      summary: copy(
        'Hand-drawn epicycles, hachure plates, curved text-on-path, and data-space Graph markers.',
        '手绘风本轮、斜线阴影、路径文字与原生数据坐标锚点联动。',
      ),
      width: 1280,
      height: 720,
      duration: 12,
      featured: true,
      featuredOrder: 3,
      heroLabel: copy('Sketch · Fourier', '手绘傅里叶'),
    },
    {
      id: 'sideways-circle',
      domain: 'spatial',
      title: copy('A circle seen sideways', '从侧面看圆：简谐投影'),
      summary: copy(
        'Uniform circular motion projected sideways into a sine wave with live phase linkage.',
        '匀速圆周运动向侧面投影为正弦波，实时呈现相位联动。',
      ),
      width: 1280,
      height: 720,
      duration: 14,
      localized: true,
      featured: true,
      featuredOrder: 4,
      heroLabel: copy('Harmonic', '简谐投影'),
    },
    {
      id: 'valve-cutaway',
      domain: 'spatial',
      title: copy('Exploded 3D valve cutaway', '三维机械阀门爆炸剖切'),
      summary: copy(
        'Procedural 3D valve assembly with live section-plane slicing and 2D Callout leaders.',
        '程序化三维阀门装配实时剖切与爆炸拆解，搭配二维引线标注。',
      ),
      width: 1280,
      height: 720,
      duration: 12,
    },
    {
      id: 'responsive-story',
      domain: 'spatial',
      title: copy('Responsive framing & mask reveals', '响应式排版与动态遮罩'),
      summary: copy(
        'Responsive framing, animated mask wipes, and word-synced captions.',
        '结合响应式画框、动态遮罩转场与逐词同步字幕。',
      ),
      width: 1280,
      height: 720,
      duration: 12,
    },
    {
      id: 'sci-color-field',
      domain: 'physics',
      title: copy('Two-source wave interference field', '双波源干涉与科学色标'),
      summary: copy(
        'Diverging heatmap, nodal contours, and a live colorbar locked to one scale.',
        '用发散热力图、零值等高线与联动色标呈现双波干涉场。',
      ),
      width: 1280,
      height: 720,
      duration: 16,
    },
    {
      id: 'wagon-wheel',
      domain: 'physics',
      title: copy('Why a spinning wheel looks backward', '车轮倒转与采样频率'),
      summary: copy(
        'Temporal aliasing explained across bilingual scenes: when shutter rate meets spoke symmetry.',
        '双语多幕拆解车轮效应：当快门采样率遇上辐条对称性，正向旋转为何看似倒转。',
      ),
      width: 800,
      height: 450,
      duration: 25,
      localized: true,
    },
    {
      id: 'rain-umbrella',
      domain: 'physics',
      title: copy('Tilting an umbrella while running', '奔跑中的相对风向与雨滴'),
      summary: copy(
        'Relative velocity vectors show why faster walking tilts vertical rain toward your face.',
        '用相对速度矢量解释为何走得越快，垂直下落的雨滴越需要向前倾斜雨伞。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
      localized: true,
    },
    {
      id: 'three-shadows',
      domain: 'spatial',
      title: copy('One solid with three different shadows', '一个几何体的三面投影'),
      summary: copy(
        'A single carved 3D solid casts a circle, a square, and a triangle along three orthogonal axes.',
        '同一个三维实体沿三个正交方向投射出圆、正方形与三角形三种截然不同的影子。',
      ),
      width: 1280,
      height: 720,
      duration: 16.5,
    },
    {
      id: 'torn-ticket',
      domain: 'math',
      title: copy('How a torn QR code still scans', '缺角二维码的纠错原理'),
      summary: copy(
        'Reed-Solomon error correction recovers missing QR modules even after part of the ticket is torn away.',
        '用里德-所罗门纠错编码展示缺角二维码如何从冗余块中还原完整信息。',
      ),
      width: 800,
      height: 450,
      duration: 17,
    },
    {
      id: 'quiet-carriage',
      domain: 'physics',
      title: copy('Active noise cancellation on a train', '主动降噪耳机的声波抵消'),
      summary: copy(
        'An inverted anti-noise wave cancels cabin rumble at the ear through destructive interference.',
        '耳机生成反相声波与车厢低频噪声叠加，在耳道处实现相消干涉。',
      ),
      width: 960,
      height: 560,
      duration: 16,
    },
    {
      id: 'piston-stroke',
      domain: 'physics',
      title: copy('Inside a piston stroke', '活塞连杆的往复与旋转'),
      summary: copy(
        'Crank-slider kinematics turning rotary shaft motion into smooth linear compression.',
        '曲柄连杆机构如何把旋转运动转化为连续的往复直线压缩行程。',
      ),
      width: 800,
      height: 450,
      duration: 16,
    },
  ];
}

export function featuredGalleryFilms(language: Language): FilmEntry[] {
  return galleryFilms(language)
    .filter(film => film.featured)
    .sort((a, b) => (a.featuredOrder ?? 999) - (b.featuredOrder ?? 999));
}

export function galleryInteractive(language: Language): MicroSceneEntry[] {
  const copy = (en: string, zh: string) => (language === 'zh' ? zh : en);
  return [
    {
      id: 'micro-physics',
      domain: 'interactive',
      tab: copy('Physics', '物理'),
      title: copy('Stateful bouncing ball with drag', '带空气阻尼的弹跳模拟'),
      duration: 5,
      controls: [
        {name: 'damping', label: copy('Air drag', '空气阻尼'), min: 0.0, max: 1.5, step: 0.05, defaultValue: 0.35},
        {name: 'restitution', label: copy('Restitution', '弹性系数'), min: 0.3, max: 0.98, step: 0.02, defaultValue: 0.82},
      ],
    },
    {
      id: 'micro-section',
      domain: 'interactive',
      tab: copy('Space', '空间'),
      title: copy('Live 3D cross-section plane', '实时三维剖切平面'),
      duration: 5,
      controls: [
        {name: 'cut', label: copy('Section depth', '剖切深度'), min: -40, max: 40, step: 10, defaultValue: 0},
        {name: 'pitch', label: copy('Camera pitch', '镜头俯仰'), min: 10, max: 45, step: 5, defaultValue: 24, unit: '°'},
      ],
    },
    {
      id: 'micro-sketch',
      domain: 'interactive',
      tab: copy('Styles', '风格'),
      title: copy('Built-in render styles: sketch, risograph, ink & chalk', '内置画面风格：手绘、孔版印刷、水墨与粉笔'),
      duration: 6,
      controls: [
        {name: 'roughness', label: copy('Roughness', '抖动强度'), min: 0.0, max: 4.0, step: 0.2, defaultValue: 1.6},
        {name: 'boil', label: copy('Line boil', '手绘抖动帧率'), min: 0, max: 16, step: 2, defaultValue: 6, unit: 'fps'},
      ],
    },
    {
      id: 'micro-formula',
      domain: 'interactive',
      tab: copy('Math', '公式'),
      title: copy('Math terms linked to plot curves', '公式与函数曲线联动'),
      duration: 5,
      controls: [
        {name: 'freq', label: copy('Frequency k', '频率 k'), min: 1, max: 5, step: 0.5, defaultValue: 2},
        {name: 'amp', label: copy('Amplitude A', '振幅 A'), min: 0.4, max: 2.0, step: 0.2, defaultValue: 1.2},
      ],
    },
  ];
}

export function galleryDomainLabel(domain: GalleryDomain, language: Language): string {
  const copy = (en: string, zh: string) => (language === 'zh' ? zh : en);
  switch (domain) {
    case 'physics':
      return copy('Physics & mechanics', '物理与工程原理');
    case 'math':
      return copy('Math & algorithms', '数学与算法');
    case 'spatial':
      return copy('3D & motion design', '3D 与动效设计');
    case 'interactive':
      return copy('Interactive labs', '交互式微演示');
  }
}

export function galleryEntries(language: Language): GalleryEntry[] {
  const copy = (en: string, zh: string) => (language === 'zh' ? zh : en);
  const filmItems: GalleryEntry[] = galleryFilms(language).map(film => ({
    id: film.id,
    kind: 'film',
    domain: film.domain,
    title: film.title,
    summary: film.summary ?? '',
    route: `films/${film.id}/`,
    posterPath: `content/posters/${film.id}${film.localized && language === 'zh' ? '-zh-Hans' : ''}.webp`,
    aspect: `${film.width}:${film.height}`,
    meta: `${film.duration}s · ${film.width}×${film.height}`,
    tag: film.featured ? copy('Featured', '精选') : copy('Explainer', '讲解动画'),
    featured: Boolean(film.featured),
  }));

  const workItems: GalleryEntry[] = works.map(work => ({
    id: work.id,
    kind: 'work',
    domain: work.domain,
    title: language === 'zh' ? workCopy[work.id].title : work.title,
    summary: language === 'zh' ? workCopy[work.id].insight : work.insight,
    route: `showcase/${work.id}/`,
    posterPath: `content/posters/${work.id}.png`,
    aspect: '1280:720',
    meta: '',
    tag: language === 'zh' ? workCopy[work.id].category : work.category,
    featured: false,
  }));

  return [...filmItems, ...workItems];
}

export function galleryGroups(language: Language): GalleryGroup[] {
  const domains: ShowcaseDomain[] = ['physics', 'math', 'spatial'];
  const all = galleryEntries(language);
  return domains.map(domain => ({
    id: domain,
    label: galleryDomainLabel(domain, language),
    entries: all.filter(entry => entry.domain === domain),
  }));
}

export function smallExamples(language: Language) {
  const title = (en: string, zh: string) => (language === 'zh' ? zh : en);
  return [
    {id: 'first-beat', edit: '(3.5, 2.5)', title: title('Move the ripple’s origin', '移动涟漪的起点')},
    {id: 'technique-sketch', edit: 'calligraphy', title: title('Switch render_style presets & brushes', '切换内置画面风格与笔刷')},
    {id: 'technique-labels', edit: '(260, 60)', title: title('Move a label with its subject', '让标签跟着物体走')},
    {id: 'sunlight-travel', edit: '1.000', title: title('Change Earth’s distance from the Sun', '改变地球与太阳的距离')},
    {id: 'orbit-a-coil', edit: '90', title: title('Angle where a coil projects as a circle', '把螺旋旋转到正圆视角')},
    {id: 'trace-a-route', edit: '2s', title: title('Set the pace of a route', '改变路线的描绘速度')},
  ];
}
