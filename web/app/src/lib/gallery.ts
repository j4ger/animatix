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
      id: 'watch-escapement',
      domain: 'spatial',
      title: copy('Inside a Swiss lever watch escapement', '瑞士杠杆擒纵机构的机械心跳'),
      summary: copy(
        '3D PBR horology macro: 15-tooth escape wheel, ruby pallet fork, and breathing hairspring.',
        '三维微距制表结构：15 齿擒纵轮、红宝石擒纵叉与 3D 游丝脉冲联动。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
      featured: true,
      featuredOrder: 1,
      heroLabel: copy('3D · Horology', '3D 制表擒纵'),
    },
    {
      id: 'pin-tumbler-lock',
      domain: 'physics',
      title: copy('How a pin-tumbler lock opens', '弹子锁的剪切线与开锁原理'),
      summary: copy(
        '3D CAD cutaway with Extrude key profile, Lathe conical pins, and live cam-follower physics.',
        '三维 CAD 剖切：拉伸钥匙齿形、车削锥形弹子与实时凸轮运动学。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
      featured: true,
      featuredOrder: 2,
      heroLabel: copy('3D · Mechanism', '3D 弹子锁'),
    },
    {
      id: 'phased-array',
      domain: 'physics',
      title: copy('Steering a radio beam with phase alone', '相控阵雷达：只靠相位偏转波束'),
      summary: copy(
        'Industrial RF blueprint showing 8 antennas steering a constructive wave front without moving parts.',
        '工业射频蓝图：8 阵元通过逐级相位延迟，无需机械转动即可偏转主波束。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
      featured: true,
      featuredOrder: 3,
      heroLabel: copy('RF · Blueprint', '相控阵蓝图'),
    },
    {
      id: 'bezier-casteljau',
      domain: 'math',
      title: copy('Folding a Bézier curve with De Casteljau', '德卡斯特里奥手绘折纸贝塞尔曲线'),
      summary: copy(
        'Sketchbook ink geometric interpolation from three chords to a live-sculpted cubic curve.',
        '纸本手绘几何插值：三级弦线递归折叠并实时拉动控制点塑形。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
      featured: true,
      featuredOrder: 4,
      heroLabel: copy('Sketch · Bézier', '手绘贝塞尔'),
    },
    {
      id: 'double-pendulum-chaos',
      domain: 'physics',
      title: copy('Deterministic chaos in a double pendulum', '双初值混沌双摆与相空间分岔'),
      summary: copy(
        'Two RK4 pendulums launched 0.01 rad apart stay locked together, then tear apart in phase space.',
        '仅差 0.01 rad 的两具 RK4 双摆从完全重合到指数级分岔的精密观测图。',
      ),
      width: 1280,
      height: 720,
      duration: 20,
    },
    {
      id: 'rolling-shutter',
      domain: 'physics',
      title: copy('Why rolling shutter bends a propeller', '卷帘快门为何会把螺旋桨拍弯'),
      summary: copy(
        'Row-by-row CMOS scanout turns a straight spinning blade into a curved artifact.',
        'CMOS 逐行扫描曝光与高速旋转叶片叠加，直观拆解果冻效应成因。',
      ),
      width: 1280,
      height: 720,
      duration: 18,
    },
    {
      id: 'oled-subpixels',
      domain: 'spatial',
      title: copy('There is no yellow pixel on an OLED screen', 'OLED 屏幕上其实没有黄色像素'),
      summary: copy(
        'Macro PenTile RGBG subpixel matrix revealing how red and green diodes fuse into yellow.',
        '微距放大 PenTile RGBG 子像素阵列，揭示红绿发光如何合成纯黄视觉。',
      ),
      width: 1280,
      height: 720,
      duration: 18,
    },
    {
      id: 'self-attention',
      domain: 'math',
      title: copy('How Transformer self-attention routes context', 'Transformer 自注意力如何分配上下文权重'),
      summary: copy(
        'Query-Key dot products, softmax weights, and attention arcs resolving pronoun reference live.',
        'QKV 点积、Softmax 权重矩阵与注意力连线，直观呈现代词消歧机制。',
      ),
      width: 1280,
      height: 720,
      duration: 24,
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
