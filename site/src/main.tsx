import { StrictMode, lazy, Suspense } from 'react';
import { createRoot } from 'react-dom/client';
import { legacyGalleryURL } from './lib/navigation.ts';
import './base.css';
import './site.css';

const page = document.body.dataset.page;
const redirect = page === 'home' && legacyGalleryURL(window.location.href);
if (redirect) {
  window.location.replace(redirect);
} else {
  const Page =
    page === 'gallery'
      ? lazy(() => import('./pages/Gallery.tsx'))
      : page === 'guide'
        ? lazy(() => import('./pages/Guide.tsx'))
        : lazy(() => import('./pages/Home.tsx'));
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <Suspense
        fallback={
          <p className="loading-page" role="status">
            Loading Atelier…
          </p>
        }
      >
        <Page />
      </Suspense>
    </StrictMode>,
  );
}
