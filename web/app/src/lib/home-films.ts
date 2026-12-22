import type {Language} from './language';
export {
  featuredGalleryFilms as featuredFilms,
  galleryFilms as homeFilms,
  galleryInteractive as microScenes,
  type FilmEntry,
  type MicroControl,
  type MicroSceneEntry,
} from './gallery';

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
