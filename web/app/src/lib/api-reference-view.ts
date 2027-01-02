import {
  apiReference,
  formatActorSnippet,
  formatCallableSignature,
  formatPositionalSignature,
  totalPropertyRows,
} from './api-reference';
import {tokenizeAmx} from './amx-static-highlight';
import {choose, type Language} from './language';

const placementZh: Record<string, string> = {
  Canvas: '画布',
  Model: '模型',
  Surface: '曲面',
  Plot: '图表',
  Container: '容器',
};

const propertyGroupZh: Record<string, string> = {
  'legend-participation': '图例参与',
  'legend-primitive': '图例图元',
  geometry: '几何与布局',
  style: '样式与外观',
  filter: '滤镜',
  'shape-specific': '图形专属',
  'text-math-code': '文本、数学与代码',
  'split-text': '拆分文本',
  'captions-and-cues': '字幕与提示',
  counter: '计数器',
  'math-highlights': '数学高亮',
  'text-metrics-internal': '文本度量（内部）',
  'retired-descriptors': '已弃用描述符',
  media: '媒体与快照',
  particles: '粒子',
  plotting: '图表与曲线',
  containers: '容器与舞台',
  scene: '场景与 3D',
};

const callableCategoryZh: Record<string, string> = {
  Calculation: '计算',
  Curves: '曲线',
  Effects: '特效',
  Entrance: '入场',
  Exit: '退场',
  Motion: '运动',
  Persistence: '持久化',
  Physics: '物理',
  Reorder: '重排',
  Statistics: '统计',
};

const phaseZh: Record<string, string> = {
  build: '构建期',
  frame: '逐帧',
};

export function buildApiReferenceView(language: Language) {
  const actorCategories = [
    {id: 'all', label: choose(language, 'All', '全部')},
    {id: 'shape', label: choose(language, 'Shapes', '图形')},
    {id: 'text', label: choose(language, 'Text', '文本')},
    {id: 'media', label: choose(language, 'Media', '媒体')},
    {id: 'plot', label: choose(language, 'Plots', '图表')},
    {id: 'container', label: choose(language, 'Containers', '容器')},
    {id: 'annotation', label: choose(language, 'Annotations', '标注')},
    {id: 'alias', label: choose(language, 'Aliases', '别名')},
  ];

  const callableCategories = [
    'All',
    ...Array.from(new Set(apiReference.callables.map((c) => c.category))).sort(),
  ];

  const categoryLabelById = new Map(actorCategories.map((c) => [c.id, c.label]));
  const formatPlacement = (domains: string[]) =>
    domains.map((d) => (language === 'zh' ? (placementZh[d] ?? d) : d)).join(' · ');
  const formatPropertyGroup = (id: string, fallback: string) =>
    language === 'zh' ? (propertyGroupZh[id] ?? fallback) : fallback;
  const formatCallableCategory = (category: string) =>
    language === 'zh' ? (callableCategoryZh[category] ?? category) : category;
  const formatPhase = (phase: string) =>
    language === 'zh' ? (phaseZh[phase] ?? phase) : phase;

  const actorCards = [
    ...apiReference.actors.map((actor) => {
      const snippet = formatActorSnippet(actor.type_name, actor.default_stub);
      return {
        key: actor.type_name,
        name: actor.type_name,
        category: actor.category,
        badge: categoryLabelById.get(actor.category) ?? actor.category_label,
        aliasTarget: null as string | null,
        doc: actor.doc,
        positional: formatPositionalSignature(actor.type_name, actor.positional_keys),
        valueProp: actor.value_prop,
        placement: formatPlacement(actor.placement),
        children: actor.children !== '—' ? actor.children : null,
        snippetTokens: tokenizeAmx(snippet),
        searchText: [
          actor.type_name,
          actor.display_name,
          actor.category_label,
          categoryLabelById.get(actor.category) ?? '',
          actor.doc,
          ...actor.positional_keys,
          ...actor.own_properties,
        ]
          .join(' ')
          .toLowerCase(),
      };
    }),
    ...apiReference.aliases.map((alias) => {
      const snippet = formatActorSnippet(alias.alias_name, alias.default_stub);
      return {
        key: `alias-${alias.alias_name}`,
        name: alias.alias_name,
        category: 'alias',
        badge: `→ ${alias.target_type}`,
        aliasTarget: alias.target_type,
        doc: alias.doc,
        positional: formatPositionalSignature(alias.alias_name, alias.positional_keys),
        valueProp: alias.value_prop,
        placement: '',
        children: null as string | null,
        snippetTokens: tokenizeAmx(snippet),
        searchText: [
          alias.alias_name,
          alias.target_type,
          'alias',
          alias.doc,
          ...alias.positional_keys,
        ]
          .join(' ')
          .toLowerCase(),
      };
    }),
  ];

  return {
    apiReference,
    actorCategories,
    callableCategories,
    actorCards,
    actorCount: actorCards.length,
    totalPropertyRows,
    callableCount: apiReference.callables.length,
    effectCount: apiReference.effects.length,
    formatCallableSignature,
    formatPropertyGroup,
    formatCallableCategory,
    formatPhase,
  };
}
