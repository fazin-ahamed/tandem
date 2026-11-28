# Weft Phase 0 prototype

Serve the repository root over HTTP, then open `web/`. The session imports JSON evidence locally, separates verified human time, agent runtime, unseen time, and contradictions, and creates deterministic local audit requests. The Label D1 workspace keeps two annotation passes blind and exports counts-only sidecars. `web/review.html` exercises real owner and reviewer audit API workflows without storing bearer tokens.

All fonts, icons, styles, and runtime assets are local. The session pages make no external requests. The live audit page connects only to the configured service origin.

## Checks

```sh
node --test web/test_model.cjs web/test_review_model.cjs
CHROME_PATH=/path/to/chrome PLY_PUPPETEER=/path/to/puppeteer-core node --test web/test_browser.cjs
CHROME_PATH=/path/to/chrome PLY_PUPPETEER=/path/to/puppeteer-core node --test web/test_review_browser.cjs
node /home/fazinahamed/.agents/skills/design-taste-frontend/scripts/moments.mjs check web/index.html --page software --effects grain-gradient
```

The audit browser test expects the synthetic service on `127.0.0.1:18987`, the static site on `127.0.0.1:8765`, and the binary at `ply/target/debug/ply`. Use disposable PostgreSQL and the synthetic bootstrap and administrator tokens documented in `ply/README.md` and the test file. `PLY_API_URL` and `PLY_REVIEW_URL` override the defaults. Set `TASTE_FAST=1` for the design skill's CPU-only checks. The Hallmark screenshots remain under `.hallmark/shots/`.
