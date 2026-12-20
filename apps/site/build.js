// SPDX-License-Identifier: AGPL-3.0-only
// Builds the landing page into site/: index.html, styles.css, app.js, the favicons and assets/mark.svg.
//   node apps/site/build.js [outDir]      (outDir defaults to site/)
// Fonts, agent logos and the Hack Club mark are read in place from site/assets/ and are not rewritten.
const fs = require('fs'), path = require('path');
const { createHash } = require('node:crypto');
const Pen = require('./pen.js');
const here = p => path.join(__dirname, p);
const siteDir = path.resolve(process.argv[2] || here('../../site'));
const asset = p => { const f = here('../../site/assets/' + p); if (!fs.existsSync(f)) throw new Error('missing site/assets/' + p); return 'assets/' + p; };
const out = {};   // files to write, path -> contents
let s = fs.readFileSync(here('page.html'), 'utf8');
s = s.replace(/url\(f\/([\w.-]+)\)/g, (_, f) => `url(${asset('fonts/' + f)})`);

// Standard and away favicon variants share the same outline.
const n2 = v => +v.toFixed(3);
function mark(t, z = 0) {
  const k = 1.4 * t, ry = n2(2.3 - 1.75 * z);
  const P = (x, y) => `${n2(x)} ${n2(y)}`, A = (x, y) => P(x, y - k), B = (x, y) => P(x, y + k);
  const eye = (x, y) => `M${P(x, y)}a2.3 ${ry} 0 1 0 4.6 0a2.3 ${ry} 0 1 0-4.6 0Z`;
  return `M${A(14.5, 2)}L${A(17.5, 2)}A5.5 5.5 0 0 1 ${A(17.5, 13)}L${A(16, 13)}A1 1 0 0 0 ${A(15, 14)}`
    + `L${B(15, 16.5)}A5.5 5.5 0 0 1 ${B(9.5, 22)}L${B(6.5, 22)}A5.5 5.5 0 0 1 ${B(6.5, 11)}L${B(8, 11)}A1 1 0 0 0 ${B(9, 10)}`
    + `L${A(9, 7.5)}A5.5 5.5 0 0 1 ${A(14.5, 2)}Z` + eye(15.2, 7.5 - k) + eye(4.2, 16.5 + k);
}
const M0 = mark(0), M1 = mark(1, 1);
const markSvg = `<svg viewBox="0 0 24 24" aria-hidden="true"><path fill-rule="evenodd" d="${M0}"/></svg>`;
const tileSvg = (bg, d) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="6" fill="${bg}"/><path transform="translate(3.6 3.6) scale(.7)" fill="#131313" fill-rule="evenodd" d="${d}"/></svg>`;

// Clock numerals use the same paths on every platform.
const letters = {
  I: [12, 'M0 0H12V.9C8 .9 8 1.6 8 4V26C8 28.6 8 29.1 12 29.1V30H0V29.1C4 29.1 4 28.6 4 26V4C4 1.6 4 .9 0 .9Z'],
  V: [29, 'M0 0H12V.9Q7.8 .9 9 4L17 24L24 4Q25 .9 21 .9V0H30V.9Q27 .9 25.8 4L15.6 30.5H14.7L4 4Q2.8 .9 0 .9Z'],
  X: [27, 'M0 0H12V.9Q7.6 .9 9.6 4L14.7 12.1L20.2 4Q22.4 1 18.2 .9V0H27V.9Q24.2 .9 21.9 4.1L15.5 13.5L23.3 25.9Q25 29 28 29.1V30H15V29.1Q19.7 29.1 17.8 26L12.5 17.4L6.5 26Q4.4 29 9.1 29.1V30H0V29.1Q2.2 29 4.7 26L11.7 16.1L4.1 4Q2.4 1 0 .9Z']
};
const hours = ['XII', 'I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII', 'IX', 'X', 'XI'].map((hour, i) => {
  const glyphs = [...hour].map(letter => letters[letter]);
  let x = -glyphs.reduce((sum, [width]) => sum + width + 1, 0) / 2;
  const paths = glyphs.map(([width, d]) => {
    const at = x;
    x += width + 1;
    return `<path transform="translate(${at} -15)" d="${d}"/>`;
  }).join('');
  return `<g class="hour" transform="rotate(${i * 30}) translate(0 -216) scale(.91) rotate(${i > 3 && i < 9 ? 180 : 0})">${paths}</g>`;
}).join('');
const ticks = Array.from({ length: 60 }, (_, i) => {
  const tick = i % 15 === 0 ? '<path d="M0-275L3.5-259L0-242L-3.5-259Z"/>' :
    i % 5 === 0 ? '<path d="M0-266L2.2-257L0-246L-2.2-257Z"/>' :
    '<path stroke="currentColor" stroke-width="1.6" stroke-linecap="round" opacity=".55" d="M0 -260v6"/>';
  return `<g transform="rotate(${i * 6})">${tick}</g>`;
}).join('');
const dial = `<svg class="dial" viewBox="-300 -300 600 600" aria-hidden="true" fill="currentColor">
  <g id="face">
    <g id="rim">${ticks}</g>
    <g id="hours">${hours}</g>
    <g id="moon" transform="translate(0 -112)">
      <path d="M3-18A18.5 18.5 0 1 0 18 6A17 17 0 0 1 3-18Z"/>
      <path d="M13-16Q13-9 19-9Q13-9 13-2Q13-9 7-9Q13-9 13-16Z"/>
      <circle cx="-34" cy="6" r="1.4"/><circle cx="34" cy="6" r="1.4"/>
    </g>
  </g>
  <g id="hands">
    <g id="short" transform="rotate(-55)"><path fill-rule="evenodd" d="M-2.5 -45L-3 -78L-7 -105L0 -145L7 -105L3 -78L2.5 -45ZM0 -91L-3.5 -105L0 -129L3.5 -105Z"/></g>
    <g id="long" transform="rotate(55)"><path fill-rule="evenodd" d="M-2 -45L-2 -126L-5 -145L0 -188L5 -145L2 -126L2 -45ZM0 -134L-2.5 -145L0 -171L2.5 -145Z"/></g>
    <g id="second" transform="rotate(155)" fill="var(--green)"><g>
      <path d="M-1.5 -45L-.95 -193H.95L1.5 -45Z"/><circle cy="-193" r="3.5"/>
    </g></g>
  </g>
</svg>`;

// A single repeatable tile keeps the stars still while the hands move.
const stars = Array.from({ length: 123 }, (_, i) => {
  const x = Math.round(490 + 489 * Math.sin(110 * i + 2)), y = Math.round(405 + 404 * Math.cos(327 * i + 5));
  return `<circle cx="${x}" cy="${y}" r="${[.45, .6, .5, .9, .7][i % 5]}" opacity="${[.29, .44, .19, .35, .55, .22, .71][i % 7]}"/>`;
}).join('');
const sky = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="980" height="810" fill="#f6f3db">${stars}</svg>`).toString('base64');

const ARTDEFS = 'class="art" fill="none" aria-hidden="true"';

/* the week: the dashboard's dot columns, 1 dot ≈ 15 minutes */
function week() {
  // minutes: counted, of it with the agent, agent alone
  const days = [['Mon', 150, 60, 30], ['Tue', 225, 90, 15], ['Wed', 120, 45, 150], ['Thu', 285, 135, 0], ['Fri', 195, 75, 30], ['Sat', 200, 70, 39], ['Sun', 0, 0, 0]];
  const dots = m => (m > 0 ? Math.max(1, Math.round(m / 15)) : 0);
  const dur = m => !m ? '' : (m >= 60 ? `${m / 60 | 0}h` + (m % 60 ? ` ${m % 60}m` : '') : `${m}m`);
  const cols = days.map(([d, c, w, a]) => {
    const counted = dots(c), yours = Math.min(counted, dots(c - w)), hollow = dots(a);
    const kinds = Array.from({ length: 30 }, (_, k) => k < yours ? 'is-you' : k < counted ? 'is-tandem' : k < counted + hollow ? 'is-solo' : '');
    return `<div class="day${d === 'Sat' ? ' is-today' : ''}"><span class="stack" aria-hidden="true">${kinds.map(k => `<i class="dot ${k}"></i>`).join('')}</span><span class="day-time"><span class="long">${dur(c) || '0m'}</span><span class="short">${Math.floor(c / 60)}:${String(c % 60).padStart(2, '0')}</span></span><span class="day-solo">${dur(a)}</span><span class="day-label">${d}</span></div>`;
  }).join('');
  return `<div class="wk"><div class="wk-head"><div><b>19h 35m counted</b><p>4h 24m of solo agent time</p></div><div class="legend"><span class="key">Your time</span><span class="key key--with">With your agent</span><span class="key key--alone">Agent without you</span><span>1 dot ≈ 15 min</span></div></div><div class="chart" role="img" aria-label="This week: 19 hours 35 minutes counted, 4 hours 24 minutes of agent time without you, not counted">${cols}</div></div>`;
}

/* three mini timelines, You / Agent / Counted */
function mini(k) {
  const p = Pen(40 + k), X = u => 74 + u * 4.6, f = n => +n.toFixed(1);
  const rows = { you: 40, ag: 72, ct: 104 };
  const bar = (a, b, y, fill, extra = '') => `<rect x="${f(X(a))}" y="${y}" width="${f(X(b) - X(a) - 2)}" height="16" rx="4" fill="${fill}" ${extra}/>`;
  const hollow = (a, b, y) => `<rect x="${f(X(a) + 1)}" y="${y + 1}" width="${f(X(b) - X(a) - 4)}" height="14" rx="3.5" stroke="#16a34a" stroke-width="2"/>`;
  let g = `<text class="lbl" x="0" y="${rows.you + 12}">You</text><text class="lbl" x="0" y="${rows.ag + 12}">Agent</text><text class="lbl" x="0" y="${rows.ct + 12}">Counted</text>`;
  if (k === 1) {
    [[2, 20], [26, 56]].forEach(([a, b]) => g += bar(a, b, rows.you, '#131313'));
    g += bar(8, 50, rows.ag, '#4ade80') + bar(2, 56, rows.ct, '#0a5c43');
  }
  if (k === 2) {
    g += bar(2, 18, rows.you, '#131313') + bar(40, 56, rows.you, '#131313');
    g += `<rect x="${f(X(18))}" y="${rows.you}" width="${f(X(28) - X(18) - 2)}" height="16" rx="4" fill="#13131333"/>`;
    g += bar(6, 18, rows.ag, '#4ade80') + bar(2, 28, rows.ct, '#0a5c43') + bar(40, 56, rows.ct, '#0a5c43');
    // a brace over the reading, and the word
    const x0 = X(18), x1 = X(28) - 2, m = (x0 + x1) / 2;
    g += p.line(x0, 32, x0 + 3, 27, { n: 2, j: .3 }) + p.line(x0 + 3, 27, m - 3, 27, { n: 3, j: .4 }) + p.line(m - 3, 27, m, 22, { n: 2, j: .3 }) +
      p.line(m, 22, m + 3, 27, { n: 2, j: .3 }) + p.line(m + 3, 27, x1 - 3, 27, { n: 3, j: .4 }) + p.line(x1 - 3, 27, x1, 32, { n: 2, j: .3 });
    g += `<text x="${f(m)}" y="14" text-anchor="middle">reading</text>`;
  }
  if (k === 3) {
    g += bar(2, 14, rows.you, '#131313') + bar(8, 14, rows.ag, '#4ade80') + hollow(14, 56, rows.ag) + bar(2, 14, rows.ct, '#0a5c43');
    // a cup of coffee, drawn quickly
    const cx = 300, cy = 20;
    g += p.line(cx - 15, cy + 2, cx - 12, cy + 26, { n: 4, j: .5 }) + p.line(cx - 12, cy + 26, cx + 12, cy + 26, { n: 4, j: .5 }) + p.line(cx + 12, cy + 26, cx + 15, cy + 2, { n: 4, j: .5 }) +
      p.line(cx - 16, cy + 2, cx + 16, cy + 2, { n: 4, j: .4 }) + p.loop(cx + 19, cy + 12, 6, 7, { over: .2, tilt: 0, w: 1.8 }) +
      p.line(cx - 5, cy - 4, cx - 3, cy - 14, { bow: .2, n: 3, j: .6, w: 1.6 }) + p.line(cx + 4, cy - 3, cx + 6, cy - 13, { bow: .2, n: 3, j: .6, w: 1.6 });
    g += `<text x="270" y="${rows.you + 13}" text-anchor="end">out for coffee</text>`;
  }
  return `<svg viewBox="0 0 360 124" ${ARTDEFS}><style>.lbl{font:400 12px Allo,system-ui!important;fill:#5f615b!important}</style><g style="font-size:15px">${g.replace(/<text x/g, '<text style="font-size:15px" x')}</g></svg>`;
}


/* the logo, sketched: two pills, the overlap hatched */
function sketch() {
  const p = Pen(77), S = 15, T = (x, y) => [20 + x * S, 6 + y * S];
  const [ax, ay] = T(9, 2), [ax2, ay2] = T(23, 13), [yx, yy] = T(1, 11), [yx2, yy2] = T(15, 22);
  const aw = ax2 - ax, ah = ay2 - ay, yw = yx2 - yx, yh = yy2 - yy, r = ah / 2;
  const defs = `<defs><clipPath id="skA"><rect x="${ax}" y="${ay}" width="${aw}" height="${ah}" rx="${r}"/></clipPath><clipPath id="skY"><rect x="${yx}" y="${yy}" width="${yw}" height="${yh}" rx="${r}"/></clipPath></defs>`;
  const wash = `<rect x="${ax + 6}" y="${ay + 5}" width="${aw}" height="${ah}" rx="${r}" fill="#4ade80" opacity=".55"/>`;
  const hatch = `<g clip-path="url(#skY)">${p.hatch('skA', ax, yy, yx2 - ax, ay2 - yy, { gap: 6, w: 1.7 })}</g>`;
  const outl = p.roundRect(ax, ay, aw, ah, r, { sw: 2.2 }) + p.roundRect(yx, yy, yw, yh, r, { sw: 2.2 }) +
    p.loop(T(17.5, 7.5)[0], T(17.5, 7.5)[1], 2.3 * S, 2.3 * S, { over: .3, tilt: 0, w: 2 }) + p.loop(T(6.5, 16.5)[0], T(6.5, 16.5)[1], 2.3 * S, 2.3 * S, { over: .3, tilt: 0, w: 2 });
  const labels = `<text x="250" y="26">your agent</text>` + p.arrow(318, 34, 300, 56, { bend: .3, head: 9 }) +
    `<text x="276" y="276">the bit that counts</text>` + p.arrow(290, 258, 232, 214, { bend: -.3, head: 9 }) +
    `<text x="22" y="372">you</text>` + p.arrow(56, 364, 82, 344, { bend: -.3, head: 9 });
  return `<svg viewBox="0 0 440 384" ${ARTDEFS}>${defs}${wash}${hatch}${outl}<g style="font-size:19px">${labels.replace(/<text /g, '<text style="font-size:19px" ')}</g></svg>`;
}

/* agents: real logos where the maker publishes one, letters otherwise */
const logos = { 'Claude Code': 'claude-code', Codex: 'codex', Cursor: 'cursor', 'GitHub Copilot': 'github-copilot', 'Gemini CLI': 'gemini', 'Grok Build': 'grok', 'DeepSeek Harness': 'deepseek', 'Snowflake Cortex Code': 'snowflake', 'VS Code': 'visual-studio-code' };
const list = Object.keys(logos);
const rest = ['Qoder', 'Kimi Code', 'Devin', 'Antigravity', 'fx', 'Hermes', 'pi', 'oh-my-pi', 'opencode', 'Amp'];
const logoSrc = f => asset(`agents/${f}.svg`);
const agents = list.map(n => `<li class="cell"><img src="${logoSrc(logos[n])}" alt="" width="30" height="30" loading="lazy"><span>${n}</span></li>`).join('');
const agentsMore = `Also works with ${rest.join(', ')}, and editors that support WakaTime.`;

const gh = fs.readFileSync(here('github-icon.svg'), 'utf8').replace(/<\?xml[^>]*>/, '').replace('<svg', '<svg aria-hidden="true" fill="currentColor"');
const hc = `<img src="${asset('hackclub.svg')}" alt="" width="22" height="22">`;
const release = 'v3.0.0-beta.10';
const assetBase = `https://github.com/fazin-ahamed/tandem/releases/download/${release}/tandem-recorder-`;
const downloads = (...files) => files.map(([label, file]) =>
  `<a id="download-${file.split('.')[0]}" class="btn" href="${assetBase}${file}">${label}</a>`).join('');

const R = {
  FAV: 'assets/favicon.svg', MARK_STATIC: markSvg, DIAL: dial, STARS: sky,
  GH: gh, HC: hc,
  LINUX: downloads(['Linux x64', 'x86_64-unknown-linux-gnu.tar.gz'], ['Linux ARM64', 'aarch64-unknown-linux-gnu.tar.gz']),
  WIN: downloads(['Download Windows x64 (.exe)', 'x86_64-pc-windows-msvc-setup.exe']),
  MAC: downloads(['Apple silicon', 'aarch64-apple-darwin.dmg'], ['Intel Mac', 'x86_64-apple-darwin.dmg']),
  WEEK: week(), ART_K1: mini(1), ART_K2: mini(2), ART_K3: mini(3),
  ART_SKETCH: sketch(), AGENTS: agents, AGENTS_MORE: agentsMore,
};
s = s.replace(/\{\{(\w+)\}\}/g, (m, k) => { if (!(k in R)) throw new Error('missing ' + k); return R[k]; });
// The scroll tracker and installer tabs resolve these targets at startup.
const ids = new Set([...s.matchAll(/\sid="([^"]+)"/g)].map(m => m[1]));
for (const [, id] of s.matchAll(/\s(?:href="#|aria-controls=")([^"]+)"/g)) {
  if (!ids.has(id)) throw new Error('Missing landing page target #' + id);
}
{
  const SPDX = '/* SPDX-License-Identifier: AGPL-3.0-only */\n';
  // Never pair new markup with a browser's cached CSS or JS from an older release.
  function versioned(file, content) {
    out[file] = SPDX + content;
    const version = createHash('sha256').update(out[file]).digest('hex').slice(0, 12);
    return `${file}?v=${version}`;
  }
  const css = s.match(/<style>\n([\s\S]*?)<\/style>/)[1];
  const js = s.match(/<script>\n?([\s\S]*?)<\/script>\s*<\/body>/)[1];
  s = s.replace(/<style>\n[\s\S]*?<\/style>/, `<link rel="stylesheet" href="${versioned('styles.css', css)}">`);
  s = s.replace(/<script>\n?[\s\S]*?<\/script>(\s*<\/body>)/, `<script src="${versioned('app.js', js)}" defer></script>$1`);
  const desc = 'Tandem counts the time you build with Claude Code, Codex, Cursor and 16 more agents, and leaves out the runs you walk away from. Free, for Hack Club.';
  const head = `<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>Tandem · Time tracking for coding with AI</title>
<meta name="description" content="${desc}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Tandem">
<meta property="og:locale" content="en_US">
<meta property="og:url" content="https://tandem.fazin.surf/">
<meta property="og:title" content="Tandem: time tracking for building with AI agents">
<meta property="og:description" content="${desc}">
<meta property="og:image" content="https://tandem.fazin.surf/share.jpg">
<meta property="og:image:type" content="image/jpeg">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="Tandem: time tracking for building with AI agents, beside the Tandem mark">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:image:alt" content="Tandem: time tracking for building with AI agents, beside the Tandem mark">
<meta name="theme-color" content="#111311">
<link rel="canonical" href="https://tandem.fazin.surf/">
<link rel="icon" href="favicon.ico" sizes="48x48">
<link id="fav" rel="icon" href="assets/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="apple-touch-icon.png">
<link rel="manifest" href="site.webmanifest">
<link rel="preload" href="assets/fonts/allo.woff2" as="font" type="font/woff2" crossorigin>
<script type="application/ld+json">{"@context":"https://schema.org","@type":"SoftwareApplication","name":"Tandem","applicationCategory":"DeveloperApplication","operatingSystem":"Linux, macOS, Windows","description":"${desc}","url":"https://tandem.fazin.surf/","image":"https://tandem.fazin.surf/share.jpg","offers":{"@type":"Offer","price":"0","priceCurrency":"USD"},"license":"https://www.gnu.org/licenses/agpl-3.0.html","sameAs":"https://github.com/fazin-ahamed/tandem"}</script>`;
  s = s.replace(/<head>\n[\s\S]*?<link id="fav" rel="icon" href="[^"]*">/, `<head>\n${head}`);
  out['index.html'] = s;
  out['assets/favicon.svg'] = tileSvg('#4ade80', M0) + '\n';
  out['assets/favicon-away.svg'] = tileSvg('#8f8f8c', M1) + '\n';
  out['assets/mark.svg'] = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><title>Tandem</title><path fill="#131313" fill-rule="evenodd" d="${M0}"/></svg>\n`;
  for (const [f, c] of Object.entries(out)) { fs.mkdirSync(path.dirname(path.join(siteDir, f)), { recursive: true }); fs.writeFileSync(path.join(siteDir, f), c); }
  console.log('site:', Object.keys(out).length, 'files ->', siteDir);
}
