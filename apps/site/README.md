# Landing page source

`site/` is built from here. Edit these files, then run:

```sh
node apps/site/build.js
```

It writes `site/index.html`, `site/styles.css`, `site/app.js`, `site/assets/favicon.svg`, `site/assets/favicon-away.svg` and
`site/assets/mark.svg`. Commit them with the source: the Nest bundle ships `site/` as it is in the repository.

| File | Holds |
| --- | --- |
| `page.html` | The page, its CSS and its script, with `{{NAME}}` slots that `build.js` fills |
| `build.js` | The slots: the Tandem mark and its morph (`mark(t, z)`), the week chart, the counting charts, the pen notes |
| `pen.js` | A seeded ballpoint pen: the hand-drawn strokes stay the same on every build |
| `github-icon.svg` | Inlined into the nav and footer |

Fonts, agent logos and the Hack Club mark are read from `site/assets/` and not rewritten. `favicon.ico`,
`apple-touch-icon.png`, `assets/icon-192.png`, `assets/icon-512.png` and `share.jpg` are rendered from
`site/assets/favicon.svg` and the page fonts; redo them by hand if the mark changes.

The Desktop download links name a release (`v3.0.0-beta.10`). When a release bumps them, change `build.js` and rebuild;
a `sed` on `site/index.html` alone is lost on the next build.
