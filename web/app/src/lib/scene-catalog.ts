import {homeFilms, microScenes, smallExamples} from './home-films';
import {lessonCopy, techniqueCopy, workCopy} from './catalog-zh';
import {lessons, works} from './content';
import {insertionId} from './insertion-steps';
import {techniques} from './techniques';
import type {Language} from './language';

export const noiseCancellation = {id: 'quiet-carriage', page: 'journey/'};
export const firstSceneId = lessons[0].file;

export interface SceneChoice {
  id: string;
  title: string;
}

export interface SceneGroup {
  id: string;
  label: string;
  scenes: SceneChoice[];
}

export function playgroundSceneGroups(language: Language): SceneGroup[] {
  const title = (en: string, zh: string) => language === 'zh' ? zh : en;
  const starterExamples = smallExamples(language).filter(x => !techniques.some(t => t.file === x.id));
  return [
    {
      id: 'getting-started',
      label: title('Getting started', '入门'),
      scenes: [
        ...lessons.map(x => ({id: x.file, title: title(x.title, lessonCopy[x.id].title)})),
        ...starterExamples.map(({id, title: itemTitle}) => ({id, title: itemTitle})),
      ],
    },
    {
      id: 'featured-films',
      label: title('Featured films & works', '精选影片与作品'),
      scenes: [
        ...homeFilms(language).map(({id, title: itemTitle}) => ({id, title: itemTitle})),
        ...works.map(x => ({id: x.id, title: title(x.title, workCopy[x.id].title)})),
      ],
    },
    {
      id: 'interactive-techniques',
      label: title('Interactive & techniques', '交互与技巧'),
      scenes: [
        ...microScenes(language).map(({id, title: itemTitle}) => ({id, title: itemTitle})),
        ...techniques.map(x => ({id: x.file, title: title(x.title, techniqueCopy[x.id].title)})),
        {id: insertionId, title: title('Insertion sort', '插入排序')},
        {id: 'give-it-a-beat', title: title('Give it a beat.', '给画面一点节奏')},
      ],
    },
    {
      id: 'spatial-and-simulation',
      label: title('3D & simulation', '3D 与物理仿真'),
      scenes: [
        {id: 'sideways-circle', title: title('A circle seen sideways', '从侧面看圆')},
        {id: 'space3d', title: title('Orbiting a signal lamp', '环视信号灯')},
        {id: 'spatial-plot', title: title('A circle, rising', '盘旋上升')},
        {id: 'spatial-surface', title: title('A saddle surface', '鞍面')},
        {id: 'particle-lifecycle', title: title('One leaf, two clocks', '一片叶子的四秒')},
      ],
    },
  ];
}

export function playgroundScenes(language: Language): SceneChoice[] {
  return playgroundSceneGroups(language).flatMap(group => group.scenes);
}
