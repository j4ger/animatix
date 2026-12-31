import type {APIRoute} from 'astro';
import {lessons, pageUrl, works} from '../lib/content';
import {comparisons} from '../lib/comparisons';
import {galleryFilms as homeFilms} from '../lib/gallery';
import {techniques} from '../lib/techniques';

const staticRoutes = [
  '',
  'journey/',
  'playground/',
  'showcase/',
  'learn/',
  'learn/techniques/',
  'comparisons/',
  'docs/',
  'docs/quickstart/',
  'docs/catalog/',
  'docs/reference/',
  'docs/web-sdk/',
  'docs/mcp/',
];

function escapeXml(value: string): string {
  return value
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;');
}

export const GET: APIRoute = ({site}) => {
  const origin = site ?? new URL('https://amx.j4ger.dev');
  const routes = [
    ...staticRoutes,
    ...works.map(work => `showcase/${work.id}/`),
    ...homeFilms('en').map(film => `films/${film.id}/`),
    ...lessons.map(lesson => `learn/${lesson.id}/`),
    ...techniques.map(technique => `learn/techniques/${technique.id}/`),
    ...comparisons.map(item => `comparisons/${item.id}/`),
  ];

  const entries = routes.flatMap(route => {
    const enHref = new URL(pageUrl('en', route), origin).href;
    const zhHref = new URL(pageUrl('zh', route), origin).href;
    const alternates = [
      `    <xhtml:link rel="alternate" hreflang="en" href="${escapeXml(enHref)}"/>`,
      `    <xhtml:link rel="alternate" hreflang="zh-Hans" href="${escapeXml(zhHref)}"/>`,
      `    <xhtml:link rel="alternate" hreflang="x-default" href="${escapeXml(enHref)}"/>`,
    ].join('\n');
    return [enHref, zhHref].map(loc =>
      `  <url>\n    <loc>${escapeXml(loc)}</loc>\n${alternates}\n  </url>`,
    );
  });

  const body = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">',
    ...entries,
    '</urlset>',
    '',
  ].join('\n');

  return new Response(body, {
    headers: {'Content-Type': 'application/xml; charset=utf-8'},
  });
};
