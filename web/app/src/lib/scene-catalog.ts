import {catalogSpecimens} from './catalog';
import {lessonCopy, techniqueCopy} from './catalog-zh';
import {comparisons} from './comparisons';
import {lessons} from './content';
import {galleryGroups, galleryInteractive, smallExamples} from './gallery';
import {insertionId} from './insertion-steps';
import {techniques} from './techniques';
import type {Language} from './language';

export const noiseCancellation = {id: 'quiet-carriage', page: 'journey/'};
export const firstSceneId = lessons[0].file;

export interface SceneChoice {
  id: string;
  title: string;
  sourcePath?: string;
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
  const domainChoices = (id: 'physics' | 'math' | 'spatial'): SceneChoice[] =>
    (byDomain.get(id)?.entries ?? []).map(entry => ({id: entry.id, title: entry.title}));

  return [
    {
      id: 'interactive',
      label: title('Interactive sliders', '交互调参'),
      scenes: galleryInteractive(language).map(lab => ({id: lab.id, title: lab.title})),
    },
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
      scenes: [
        ...domainChoices('physics'),
        {id: noiseCancellation.id, title: title('Active noise cancellation', '主动降噪车厢')},
      ],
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
        {id: 'particle-lifecycle', title: title('One leaf, two clocks', '一片叶子的四秒')},
      ],
    },
    {
      id: 'techniques',
      label: title('Techniques', '技巧示例'),
      scenes: techniques.map(x => ({id: x.file, title: title(x.title, techniqueCopy[x.id].title)})),
    },
    {
      id: 'comparisons',
      label: title('Comparisons', '效果对比'),
      scenes: comparisons.map(entry => ({id: entry.id, title: entry.title[language]})),
    },
    {
      id: 'catalog',
      label: title('Visual catalog', '图元与动效目录'),
      scenes: catalogSpecimens.map(s => ({
        id: s.id,
        title: s.title[language],
        sourcePath: `content/catalog/${s.file}`,
      })),
    },
  ];
}

export function playgroundScenes(language: Language): SceneChoice[] {
  return playgroundSceneGroups(language).flatMap(group => group.scenes);
}
