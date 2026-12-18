import {lessonCopy, techniqueCopy} from './catalog-zh';
import {lessons} from './content';
import {galleryGroups} from './gallery';
import {smallExamples} from './home-films';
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
  const title = (en: string, zh: string) => (language === 'zh' ? zh : en);
  const starterExamples = smallExamples(language).filter(x => !techniques.some(t => t.file === x.id));
  const byDomain = new Map(galleryGroups(language).map(group => [group.id, group]));
  const domainChoices = (id: 'physics' | 'math' | 'spatial' | 'interactive'): SceneChoice[] =>
    (byDomain.get(id)?.entries ?? []).map(entry => ({id: entry.id, title: entry.title}));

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
      id: 'physics',
      label: byDomain.get('physics')!.label,
      scenes: domainChoices('physics'),
    },
    {
      id: 'math',
      label: byDomain.get('math')!.label,
      scenes: [
        ...domainChoices('math'),
        {id: insertionId, title: title('Insertion sort', '插入排序')},
      ],
    },
    {
      id: 'spatial',
      label: byDomain.get('spatial')!.label,
      scenes: [
        ...domainChoices('spatial'),
        {id: 'sideways-circle', title: title('A circle seen sideways', '从侧面看圆')},
        {id: 'space3d', title: title('Orbiting a signal lamp', '环视信号灯')},
        {id: 'spatial-plot', title: title('A circle, rising', '盘旋上升')},
        {id: 'spatial-surface', title: title('A saddle surface', '鞍面')},
        {id: 'particle-lifecycle', title: title('One leaf, two clocks', '一片叶子的四秒')},
        {id: 'give-it-a-beat', title: title('Give it a beat.', '给画面一点节奏')},
      ],
    },
    {
      id: 'interactive',
      label: title('Interactive & techniques', '交互与技巧'),
      scenes: [
        ...domainChoices('interactive'),
        ...techniques.map(x => ({id: x.file, title: title(x.title, techniqueCopy[x.id].title)})),
      ],
    },
  ];
}

export function playgroundScenes(language: Language): SceneChoice[] {
  return playgroundSceneGroups(language).flatMap(group => group.scenes);
}
