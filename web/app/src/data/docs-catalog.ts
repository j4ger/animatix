import {readFileSync} from 'node:fs';
import {catalogCategories, catalogSpecimens} from '../lib/catalog';
import {pageUrl, url} from '../lib/content';
import {choose, type Language} from '../lib/language';
import {ui} from '../lib/ui';

export interface CatalogItem {
  index: string;
  id: string;
  category: string;
  categoryLabel: string;
  file: string;
  syntax: string;
  title: string;
  description: string;
  sourceUrl: string;
  source: string;
}

export interface CatalogCategoryTab {
  id: string;
  label: string;
  count: number;
}

const catalogDir = new URL('../../../../../examples/reference/', import.meta.url);

export function buildDocsCatalogData(language: Language) {
  const labels = ui(language);
  const categoryLabelMap = new Map(
    catalogCategories.map(cat => [cat.id, choose(language, cat.label.en, cat.label.zh)]),
  );

  const items: CatalogItem[] = catalogSpecimens.map((specimen, index) => {
    const source = readFileSync(new URL(specimen.file, catalogDir), 'utf8').trimEnd();
    return {
      index: String(index + 1).padStart(2, '0'),
      id: specimen.id,
      category: specimen.category,
      categoryLabel: categoryLabelMap.get(specimen.category) ?? specimen.category,
      file: specimen.file,
      syntax: specimen.syntax,
      title: choose(language, specimen.title.en, specimen.title.zh),
      description: choose(language, specimen.description.en, specimen.description.zh),
      sourceUrl: url(`content/catalog/${specimen.file}`),
      source,
    };
  });

  const categories: CatalogCategoryTab[] = catalogCategories.map(category => ({
    id: category.id,
    label: choose(language, category.label.en, category.label.zh),
    count: items.filter(item => item.category === category.id).length,
  }));

  return {
    labels,
    items,
    initial: items[0],
    categories,
    pageTitle: choose(language, 'Syntax & Motion Catalog', '语法与动效目录'),
    pageDescription: choose(
      language,
      '16 standalone AMX specimens for primitives, motion, filters, and transitions.',
      '16 个独立 AMX 示例，覆盖图元、入场形变、滤镜与转场。',
    ),
    copyLabel: choose(language, 'Copy AMX', '复制代码'),
    copiedLabel: choose(language, 'Copied', '已复制'),
    replayLabel: choose(language, 'Replay', '重播'),
    playLabel: labels.play,
    pauseLabel: labels.pause,
    playgroundHref: pageUrl(language, 'playground/'),
    openPlaygroundLabel: choose(language, 'Open in Playground', '在编辑器中打开'),
    allLabel: choose(language, 'All', '全部'),
    stageLoadingLabel: choose(language, 'Initializing WebGPU stage…', '正在初始化画布…'),
    stageAriaLabel: choose(language, 'Shared live preview stage', '共享实时预览舞台'),
    scrubberAriaLabel: choose(language, 'Timeline position in seconds', '时间轴进度（秒）'),
    sourceAriaLabel: choose(language, 'Selected specimen source', '当前标本源码'),
    browserAriaLabel: choose(language, 'Specimen index', '标本索引'),
    filterAriaLabel: choose(language, 'Filter by category', '按分类筛选'),
  };
}
