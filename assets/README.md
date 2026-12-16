# Atelier logo

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="logo-wordmark-dark.png">
  <img src="logo-wordmark.png" width="400" alt="Atelier">
</picture>

The [wordmark](logo.json) is a 100 × 32 Atelier editing pass. Its four layers hold the easel, sunset, lettering and glint. The [favicon](favicon.json) has its own 16 × 16 drawing to keep the frame and the mountain distinct in a browser tab.

From the repository root, open a copy in an isolated library with a local build of Atelier.

```sh
cargo build --locked -p atelier
./target/debug/atelier apply assets/logo.json --home target/logo-store
./target/debug/atelier preview Atelier --home target/logo-store --out target/atelier-preview.png
```

| Export | Source | Scale |
| --- | --- | --- |
| [Dark backgrounds](logo-wordmark-dark.png) | Original cream lettering | 8× |
| [Light backgrounds](logo-wordmark.png) | Change the last palette entry to `#201d35` before applying the pass | 8× |
| [Website header](../site/public/wordmark.png) | Original cream lettering | 3× |
| [Square mark](logo-mark.png) | Place the first two layers at (6, 4) on a 40 × 40 canvas | 16× |
| [Browser icon](../site/public/favicon.png) | Favicon pass | 4× |

Each PNG is a single-frame sheet exported with `doc_export`. The [social card](../site/public/og-card.png) uses the website header at its full 300 × 96 size. The [desktop](../docs/images/atelier-header-desktop.png) and [phone](../docs/images/atelier-header-phone.png) headers both display it at 100 × 32 so the artwork aligns with the pixel grid.
