import {diagnosticSelection, type PlayerDiagnostic, type SourceLocation} from './errors.ts';
import type {Translate} from './fluent';

type Severity = NonNullable<PlayerDiagnostic['severity']>;
type Phase = NonNullable<PlayerDiagnostic['phase']>;
export type SourceProblem = {diagnostic: PlayerDiagnostic; phase?: Phase; scene?: string | null};
const severityOrder: readonly Severity[] = ['error', 'warning', 'info', 'hint'];

function severity(problem: SourceProblem): Severity {
  return problem.diagnostic.severity ?? 'error';
}

export function orderProblems(problems: readonly SourceProblem[]) {
  return [...problems].sort((a, b) =>
    severityOrder.indexOf(severity(a)) - severityOrder.indexOf(severity(b)) ||
    (a.diagnostic.line ?? Infinity) - (b.diagnostic.line ?? Infinity) ||
    (a.diagnostic.column ?? Infinity) - (b.diagnostic.column ?? Infinity));
}

export function sourceProblemLine(lineCount: number, {diagnostic, scene}: SourceProblem) {
  if (scene || diagnostic.file || !diagnostic.line || !Number.isInteger(diagnostic.line)) return;
  return diagnostic.line > 0 && diagnostic.line <= lineCount ? diagnostic.line : undefined;
}

export function bindEditorDiagnostics(
  panel: HTMLDetailsElement,
  t: Translate,
  readSource: () => string,
  selectLine: (line: number, from?: number, length?: number) => void,
  markLines: (lines: ReadonlyMap<number, Severity>) => void,
) {
  const summary = panel.querySelector<HTMLElement>('.diagnostic-counts')!;
  const list = panel.querySelector<HTMLOListElement>('ol')!;

  return function showProblems(problems: readonly SourceProblem[], revealErrors = false) {
    const source = readSource();
    const lineCount = source.split('\n').length;
    const ordered = orderProblems(problems);
    const lines = new Map<number, Severity>();
    const counts = new Map<Severity, number>();
    const nodes = ordered.map(({diagnostic, phase, scene}) => {
      const item = document.createElement('li');
      const level = diagnostic.severity ?? 'error';
      counts.set(level, (counts.get(level) ?? 0) + 1);
      const line = sourceProblemLine(lineCount, {diagnostic, scene});
      if (line && !lines.has(line)) lines.set(line, level);

      const row = document.createElement(line ? 'button' : 'div');
      row.className = 'diagnostic';
      row.dataset.severity = level;
      const category = phase ?? diagnostic.phase ??
        (diagnostic.code === 'parse-error' ? 'parse' : 'build');
      const meta = document.createElement('span');
      meta.className = 'diagnostic-meta';
      const describe = (location: SourceLocation) => location.line
        ? t(location.column ? 'web-client-diagnostic-line-col' : 'web-client-line',
          {line: location.line, column: location.column ?? 1})
        : '';
      meta.textContent = [
        t(`web-client-diagnostic-${level}`),
        t(`web-client-diagnostic-${category}`),
        scene ?? diagnostic.scene, diagnostic.file, describe(diagnostic),
      ].filter(Boolean).join(' · ');
      const message = document.createElement('span');
      message.className = 'diagnostic-message';
      message.textContent = diagnostic.localized?.find(entry => entry.locale === document.documentElement.lang)?.message
        ?? diagnostic.message ?? diagnostic.code ?? '';
      row.append(meta, message);
      const bindLocation = (node: HTMLElement, location: PlayerDiagnostic, sourceLine?: number) => {
        if (!(node instanceof HTMLButtonElement) || !sourceLine) return;
        node.type = 'button';
        node.addEventListener('click', () => {
          if (readSource() !== source) return;
          const range = diagnosticSelection(source, location);
          selectLine(sourceLine, range?.from, range?.length);
        });
      };
      bindLocation(row, diagnostic, line);
      item.append(row);
      const previous = diagnostic.previous_declaration;
      if (previous) {
        const previousLine = sourceProblemLine(lineCount, {diagnostic: previous, scene});
        const link = document.createElement(previousLine ? 'button' : 'div');
        link.className = 'diagnostic diagnostic-meta';
        link.textContent = [t('web-client-previous-declaration'), previous.file, describe(previous)]
          .filter(Boolean).join(' · ');
        bindLocation(link, previous, previousLine);
        item.append(link);
      }
      return item;
    });
    summary.textContent = severityOrder.flatMap(level => {
      const count = counts.get(level);
      return count ? [t(`web-client-diagnostic-count-${level}`, {count})] : [];
    }).join(' · ') || t('web-client-diagnostics-clear');
    list.replaceChildren(...nodes);

    if (revealErrors && counts.has('error')) panel.open = true;
    markLines(lines);
  };
}
