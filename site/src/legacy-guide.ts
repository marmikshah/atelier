// Static hosts serve the same guide.html for every query. Old shared links
// select their destination from the navigation already present in the page.
const query = new URLSearchParams(location.search);
const id = query.get('doc');
if (id !== null) {
  const links = document.querySelectorAll<HTMLAnchorElement>('a[data-guide]');
  const link = Array.from(links).find((candidate) => candidate.dataset.guide === id);
  if (link) {
    const target = new URL(link.href);
    query.delete('doc');
    target.search = query.toString();
    target.hash = location.hash;
    location.replace(target);
  } else {
    document.title = 'Guide unavailable · Atelier';
    const heading = document.createElement('h1');
    heading.textContent = 'Guide unavailable';
    document
      .querySelector('article')
      ?.replaceChildren(heading, 'Choose a guide from the navigation.');
    document.querySelector('.source-link')?.remove();
    document.querySelector('.guide-nav [aria-current]')?.removeAttribute('aria-current');
  }
}
