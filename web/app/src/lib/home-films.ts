import type {Language} from './language';

export function homeFilms(language: Language) {
  const title = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {id: 'wagon-wheel', title: title('Why does the wheel spin backward?', '车轮为什么看起来在倒转？'), color: '#e8b075', width: 800, height: 450, duration: 29, localized: true, featured: true},
    {id: 'rain-umbrella', title: title('Why tilt your umbrella when you speed up?', '风没变，伞为什么要换边？'), color: '#78a8ad', width: 1280, height: 720, duration: 20, localized: true, featured: true},
    {id: 'three-shadows', title: title('How can one solid look round, triangular and square?', '同一个零件，为什么从三面看是圆、三角和方形？'), color: '#df9876', width: 800, height: 450, duration: 18, featured: true},
    {id: 'torn-ticket', title: title('Can you scan a torn ticket?', '撕掉一角的二维码，还能扫出来吗？'), color: '#ebc3a2', width: 800, height: 450, duration: 17},
    {id: 'quiet-carriage', title: title('How do headphones quiet a train?', '耳机怎样压低列车的轰鸣？'), color: '#86c3c4', width: 960, height: 560, duration: 16, featured: true},
    {id: 'piston-stroke', title: title('Push the rod. What moves inside?', '推下活塞杆，里面什么在动？'), color: '#edbc71', width: 800, height: 450, duration: 16},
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
