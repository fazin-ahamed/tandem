import { defineConfig } from 'wxt';
import { buildManifest } from './src/manifest';

export default defineConfig({
  srcDir: 'src',
  manifestVersion: 3,
  manifest: ({ browser }) => buildManifest(browser === 'firefox' ? 'firefox' : 'chromium'),
});
