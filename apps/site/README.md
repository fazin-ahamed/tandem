# Landing page source

`site/` is built from here. Edit these files, then run:

```sh
node apps/site/build.js
```

It writes `site/index.html`, `site/styles.css`, `site/app.js`, `site/assets/favicon.svg`, `site/assets/favicon-away.svg` and
`site/assets/mark.svg`. Commit them with the source: the Nest bundle ships `site/` as it is in the repository.

| File | Holds |
| --- | --- |
| `page.html` | Page markup, styles, clock motion, floating navigation and installer tabs |
| `build.js` | Fills the `{{NAME}}` slots with the clock face, stars, Tandem mark, charts, agent logos and downloads |
| `pen.js` | A seeded ballpoint pen: the hand-drawn strokes stay the same on every build |
| `github-icon.svg` | Inlined into the top GitHub link |

Fonts, agent logos, the Hack Club mark are read from `site/assets/` and not rewritten. `favicon.ico`,
`apple-touch-icon.png`, `assets/icon-192.png`, `assets/icon-512.png` and `share.jpg` are rendered from
`site/assets/favicon.svg` and the page fonts; redo them by hand if the mark changes.

`site/test-page/` is a hand-edited trial of a new landing page, served at `/test-page/` and kept out of search. `build.js` does
not touch it.

The Desktop download links name a release (`v3.0.0-beta.10`). When a release bumps them, change `build.js` and rebuild;
a `sed` on `site/index.html` alone is lost on the next build.
