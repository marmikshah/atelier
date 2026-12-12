import { relative, resolve, sep } from 'node:path';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { writeGuidePages } from './scripts/guide-pages.tsx';
import { root } from './scripts/guides.ts';
import { guideId } from './src/lib/navigation.ts';

export default defineConfig(() => ({
  plugins: [
    react(),
    {
      name: 'watch-repository-guides',
      configureServer(server) {
        server.watcher.add(
          ['CONTRIBUTING.md', 'docs', 'showcase/README.md', 'showcase/projects'].map((path) =>
            resolve(root, path),
          ),
        );
        server.watcher.on('all', (event, path) => {
          if (
            ['add', 'change', 'unlink'].includes(event) &&
            guideId(relative(root, path).split(sep).join('/'))
          ) {
            try {
              writeGuidePages();
              server.ws.send({ type: 'full-reload' });
            } catch (error) {
              server.config.logger.error(String(error));
            }
          }
        });
      },
    },
  ],
  build: {
    rolldownOptions: { input: ['index.html', 'gallery.html', 'remix.html', ...writeGuidePages()] },
  },
  base: './',
  server: { host: '127.0.0.1' },
  preview: { host: '127.0.0.1' },
}));
