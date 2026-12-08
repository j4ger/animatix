import type {Language} from './language';

export interface FilmEntry {
  id: string;
  title: string;
  width: number;
  height: number;
  duration: number;
  localized?: boolean;
  featured?: boolean;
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
  tab: string;
  title: string;
  duration: number;
  controls: readonly [MicroControl, MicroControl];
}

export function homeFilms(language: Language): FilmEntry[] {
  const copy = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {
      id: 'sideways-circle',
      title: copy('A wave is a circle seen sideways.', '波，只是侧着看的圆'),
      width: 1280,
      height: 720,
      duration: 14,
      localized: true,
      featured: true,
    },
    {
      id: 'wagon-wheel',
      title: copy('Why does the wheel spin backward?', '车轮为什么看起来在倒转？'),
      width: 800,
      height: 450,
      duration: 29,
      localized: true,
      featured: true,
    },
    {
      id: 'rain-umbrella',
      title: copy('Why tilt your umbrella when you speed up?', '风没变，伞为什么要换边？'),
      width: 1280,
      height: 720,
      duration: 20,
      localized: true,
      featured: true,
    },
    {
      id: 'three-shadows',
      title: copy('How can one solid look round, triangular and square?', '同一个零件，为什么从三面看是圆、三角和方形？'),
      width: 800,
      height: 450,
      duration: 18,
      featured: true,
    },
    {
      id: 'torn-ticket',
      title: copy('Can you scan a torn ticket?', '撕掉一角的二维码，还能扫出来吗？'),
      width: 800,
      height: 450,
      duration: 17,
      featured: true,
    },
    {
      id: 'quiet-carriage',
      title: copy('How do headphones quiet a train?', '耳机怎样压低列车的轰鸣？'),
      width: 960,
      height: 560,
      duration: 16,
      featured: true,
    },
    {
      id: 'piston-stroke',
      title: copy('Push the rod. What moves inside?', '推下活塞杆，里面什么在动？'),
      width: 800,
      height: 450,
      duration: 16,
      featured: true,
    },
  ];
}

export function microScenes(language: Language): MicroSceneEntry[] {
  const copy = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {
      id: 'micro-rhythm',
      tab: copy('Rhythm', '节奏'),
      title: copy('Grid ripple driven by a loop', '循环驱动的网格涟漪'),
      duration: 5,
      controls: [
        {name: 'delay', label: copy('Ripple delay', '波纹延迟'), min: 0.02, max: 0.2, step: 0.02, defaultValue: 0.08, unit: 's'},
        {name: 'spin', label: copy('Tile twist', '旋转角度'), min: 0, max: 90, step: 15, defaultValue: 45, unit: '°'},
      ],
    },
    {
      id: 'micro-section',
      tab: copy('Space', '空间'),
      title: copy('Live 3D cross-section plane', '实时三维剖切平面'),
      duration: 5,
      controls: [
        {name: 'cut', label: copy('Section depth', '剖切深度'), min: -40, max: 40, step: 10, defaultValue: 0},
        {name: 'pitch', label: copy('Camera pitch', '镜头俯仰'), min: 10, max: 45, step: 5, defaultValue: 24, unit: '°'},
      ],
    },
    {
      id: 'micro-optics',
      tab: copy('Optics', '光效'),
      title: copy('GPU Bloom & BackdropBlur glass', 'GPU 辉光粒子与毛玻璃'),
      duration: 5,
      controls: [
        {name: 'glow', label: copy('Bloom intensity', '辉光强度'), min: 0.2, max: 1.6, step: 0.2, defaultValue: 0.75},
        {name: 'frost', label: copy('Glass blur', '毛玻璃半径'), min: 0, max: 18, step: 2, defaultValue: 8, unit: 'px'},
      ],
    },
    {
      id: 'micro-formula',
      tab: copy('Math', '公式'),
      title: copy('Equation terms linked to plot curves', '公式与函数曲线联动'),
      duration: 5,
      controls: [
        {name: 'freq', label: copy('Frequency k', '频率 k'), min: 1, max: 5, step: 0.5, defaultValue: 2},
        {name: 'amp', label: copy('Amplitude A', '振幅 A'), min: 0.4, max: 2.0, step: 0.2, defaultValue: 1.2},
      ],
    },
  ];
}

export function smallExamples(language: Language) {
  const title = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {id: 'first-beat', edit: '(3.5, 2.5)', title: title('Move the ripple’s origin', '移动波纹的起点')},
    {id: 'rolling-counter', edit: '12', title: title('Roll the counter to 12', '让数字滚到 12')},
    {id: 'technique-labels', edit: '(260, 60)', title: title('Move a label with its subject', '让标签跟着物体走')},
    {id: 'sunlight-travel', edit: '1.000', title: title('Change Earth’s distance from the Sun', '改变地球与太阳的距离')},
    {id: 'orbit-a-coil', edit: '90', title: title('From which angle does a coil look circular?', '从哪个角度看，螺旋是圆形的？')},
    {id: 'trace-a-route', edit: '2s', title: title('Set the pace of a route', '改变路线的描绘速度')},
  ];
}
