import type {Language} from './language';

export interface FilmEntry {
  id: string;
  title: string;
  summary?: string;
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
      id: 'camera-lens',
      title: copy('How a lens focuses light', '镜头成像与对焦原理'),
      width: 1280,
      height: 720,
      duration: 24,
      featured: true,
    },
    {
      id: 'double-pendulum',
      title: copy('Chaotic double pendulum divergence', '双初值混沌双摆分岔'),
      width: 1280,
      height: 720,
      duration: 12,
      featured: true,
    },
    {
      id: 'sci-color-field',
      title: copy('Two-source wave interference field', '双波源干涉与科学色标'),
      width: 1280,
      height: 720,
      duration: 16,
      featured: true,
    },
    {
      id: 'wagon-wheel',
      title: copy('Why a spinning wheel looks backward', '车轮倒转与采样频率'),
      width: 800,
      height: 450,
      duration: 25,
      localized: true,
      featured: true,
    },
    {
      id: 'rain-umbrella',
      title: copy('Tilting an umbrella while running', '奔跑中的相对风向与雨滴'),
      width: 1280,
      height: 720,
      duration: 20,
      localized: true,
      featured: true,
    },
    {
      id: 'three-shadows',
      title: copy('One solid with three different shadows', '一个几何体的三面投影'),
      width: 1280,
      height: 720,
      duration: 16.5,
      featured: true,
    },
    {
      id: 'torn-ticket',
      title: copy('How a torn QR code still scans', '缺角二维码的纠错原理'),
      width: 800,
      height: 450,
      duration: 17,
      featured: true,
    },
    {
      id: 'quiet-carriage',
      title: copy('Active noise cancellation on a train', '主动降噪耳机的声波抵消'),
      width: 960,
      height: 560,
      duration: 16,
      featured: true,
    },
    {
      id: 'piston-stroke',
      title: copy('Inside a piston stroke', '活塞连杆的往复与旋转'),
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
      id: 'micro-physics',
      tab: copy('Physics', '推演'),
      title: copy('Stateful bouncing ball driven by evolve', 'evolve 驱动的弹跳与阻尼推演'),
      duration: 5,
      controls: [
        {name: 'damping', label: copy('Air drag', '空气阻尼'), min: 0.0, max: 1.5, step: 0.05, defaultValue: 0.35},
        {name: 'restitution', label: copy('Restitution', '弹性系数'), min: 0.3, max: 0.98, step: 0.02, defaultValue: 0.82},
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
      title: copy('GPU Bloom & BackdropBlur glass', 'GPU 辉光与毛玻璃'),
      duration: 5,
      controls: [
        {name: 'glow', label: copy('Bloom intensity', '辉光强度'), min: 0.2, max: 1.6, step: 0.2, defaultValue: 0.75},
        {name: 'frost', label: copy('Glass blur', '模糊半径'), min: 0, max: 18, step: 2, defaultValue: 8, unit: 'px'},
      ],
    },
    {
      id: 'micro-formula',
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

export function smallExamples(language: Language) {
  const title = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {id: 'first-beat', edit: '(3.5, 2.5)', title: title('Move the ripple’s origin', '移动涟漪的起点')},
    {id: 'rolling-counter', edit: '12', title: title('Roll the counter to 12', '让数字滚到 12')},
    {id: 'technique-labels', edit: '(260, 60)', title: title('Move a label with its subject', '让标签跟着物体走')},
    {id: 'sunlight-travel', edit: '1.000', title: title('Change Earth’s distance from the Sun', '改变地球与太阳的距离')},
    {id: 'orbit-a-coil', edit: '90', title: title('Angle where a coil projects as a circle', '把螺旋旋转到正圆视角')},
    {id: 'trace-a-route', edit: '2s', title: title('Set the pace of a route', '改变路线的描绘速度')},
  ];
}
