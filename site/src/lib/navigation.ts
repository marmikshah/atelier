export const repository = 'https://github.com/marmikshah/atelier';
export const guideFile = (id: string) =>
  id === 'getting-started' ? 'guide.html' : `guides/${id}.html`;
export const guideURL = (id: string, base = './') =>
  base + guideFile(id).split('/').map(encodeURIComponent).join('/');

/** The repository paths that the site also publishes as guides. */
export function guideId(path: string): string | undefined {
  if (path === 'CONTRIBUTING.md') return 'contributing';
  if (path === 'showcase/README.md') return 'artwork';
  const project = /^showcase\/projects\/([^/]+)\/README\.md$/.exec(path);
  if (project) return `projects/${project[1]}`;
  return /^docs\/([^/]+)\.md$/.exec(path)?.[1];
}

export const comparisonParameters = [
  'families',
  'efforts',
  'models',
  'task',
  'q',
  'view',
  'zoom',
  'background',
  'stats',
  'sort',
  'direction',
] as const;

/** Shared gallery links used to point to the site root. Keep their filters and fragments. */
export function legacyGalleryURL(href: string): URL | undefined {
  const old = new URL(href);
  if (
    old.hash !== '#gallery' &&
    old.hash !== '#about' &&
    !comparisonParameters.some((key) => old.searchParams.has(key))
  )
    return;
  const next = new URL('./gallery.html', old);
  next.search = old.search;
  next.hash = old.hash;
  return next;
}
