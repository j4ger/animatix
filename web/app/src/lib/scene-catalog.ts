import {homeFilms, smallExamples} from './home-films';
import {lessonCopy, techniqueCopy, workCopy} from './catalog-zh';
import {lessons, works} from './content';
import {insertionId} from './insertion-steps';
import {techniques} from './techniques';
import type {Language} from './language';

export const noiseCancellation = {id: 'quiet-carriage', page: 'journey/'};
export const firstSceneId = lessons[0].file;

export function playgroundScenes(language: Language) {
  const title = (en: string, zh: string) => language === 'zh' ? zh : en;
  return [
    {id: insertionId, title: title('Insertion sort', '插入排序')},
    ...homeFilms(language).map(({id, title}) => ({id, title})),
    ...lessons.map(x => ({id: x.file, title: title(x.title, lessonCopy[x.id].title)})),
    ...works.map(x => ({id: x.id, title: title(x.title, workCopy[x.id].title)})),
    ...techniques.map(x => ({id: x.file, title: title(x.title, techniqueCopy[x.id].title)})),
    {id: 'space3d', title: title('Orbiting a signal lamp', '环视信号灯')},
    {id: 'spatial-plot', title: title('A circle, rising', '盘旋上升')},
    {id: 'spatial-surface', title: title('A saddle surface', '鞍面')},
    {id: 'universe-in-halves', title: title('The universe in 615 cuts', '把宇宙对半切 615 次')},
    {id: 'particle-lifecycle', title: title('One leaf, two clocks', '一片叶子的四秒')},
    ...smallExamples(language).filter(x => !techniques.some(t => t.file === x.id)),
    {id: 'give-it-a-beat', title: title('Give it a beat.', '给画面一点节奏')},
  ];
}
