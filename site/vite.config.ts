import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { repositoryGuides } from './scripts/guides.ts';

export default defineConfig({
  plugins: [react(), repositoryGuides()],
  build: { rolldownOptions: { input: ['index.html', 'gallery.html', 'guide.html'] } },
  // Relative assets work on /atelier/, a custom domain, and local previews.
  base: './',
  server: { host: '127.0.0.1' },
  preview: { host: '127.0.0.1' },
});
