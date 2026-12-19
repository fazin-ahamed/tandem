// SPDX-License-Identifier: AGPL-3.0-only
// Builds the landing page into site/: index.html, styles.css, app.js, the favicons and assets/mark.svg.
//   node apps/site/build.js [outDir]      (outDir defaults to site/)
// Fonts, agent logos and the Hack Club mark are read in place from site/assets/ and are not rewritten.
const fs = require('fs'), path = require('path');
const Pen = require('./pen.js');
const here = p => path.join(__dirname, p);
const siteDir = path.resolve(process.argv[2] || here('../../site'));
const asset = p => { const f = here('../../site/assets/' + p); if (!fs.existsSync(f)) throw new Error('missing site/assets/' + p); return 'assets/' + p; };
const out = {};   // files to write, path -> contents
let s = fs.readFileSync(here('page.html'), 'utf8');
s = s.replace(/url\(f\/([\w.-]+)\)/g, (_, f) => `url(${asset('fonts/' + f)})`);

/* The Tandem mark as one path that can morph. mark(0, 0) is exactly site/assets/mark.svg. `t` pulls the rings
   apart vertically (the neck just grows longer); `z` squints the two holes shut, like sleepy eyes. Every value has
   the same commands, so CSS morphs between any two with `d`. */
const n2 = v => +v.toFixed(3);
function mark(t, z = 0) {
  const k = 1.4 * t, ry = n2(2.3 - 1.75 * z);
  const P = (x, y) => `${n2(x)} ${n2(y)}`, A = (x, y) => P(x, y - k), B = (x, y) => P(x, y + k);
  const eye = (x, y) => `M${P(x, y)}a2.3 ${ry} 0 1 0 4.6 0a2.3 ${ry} 0 1 0-4.6 0Z`;
  return `M${A(14.5, 2)}L${A(17.5, 2)}A5.5 5.5 0 0 1 ${A(17.5, 13)}L${A(16, 13)}A1 1 0 0 0 ${A(15, 14)}`
    + `L${B(15, 16.5)}A5.5 5.5 0 0 1 ${B(9.5, 22)}L${B(6.5, 22)}A5.5 5.5 0 0 1 ${B(6.5, 11)}L${B(8, 11)}A1 1 0 0 0 ${B(9, 10)}`
    + `L${A(9, 7.5)}A5.5 5.5 0 0 1 ${A(14.5, 2)}Z` + eye(15.2, 7.5 - k) + eye(4.2, 16.5 + k);
}
const M0 = mark(0), M1 = mark(1, 1), MW = mark(.3);
const MK = cls => `<svg viewBox="0 0 24 24" aria-hidden="true" style="overflow:visible"><path class="mk${cls ? ' ' + cls : ''}" fill-rule="evenodd" d="${M0}"/></svg>`;
const tileSvg = (bg, d) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="6" fill="${bg}"/><path transform="translate(3.6 3.6) scale(.7)" fill="#131313" fill-rule="evenodd" d="${d}"/></svg>`;
const MK_CSS = `.mk{d:path("${M0}");transition:d 680ms cubic-bezier(.3,1.5,.55,1)}
.away .mk.live{d:path("${M1}");transition:d 1100ms cubic-bezier(.65,0,.25,1)}
.word .mk{d:path("${M1}")}
.closing:has(.btn:hover,.btn:focus-visible) .word .mk{d:path("${M0}")}
@keyframes mkjoin{from{d:path("${M1}")}to{d:path("${M0}")}}
@keyframes mkwork{from{d:path("${M0}")}to{d:path("${MW}")}}`;

const ARTDEFS = 'class="art" fill="none" aria-hidden="true"';

/* hero: the mark drawn in hairlines behind everything, and one pen note */
function heroBg() {
  return `<svg class="hero-bg" viewBox="0 0 24 24" aria-hidden="true"><path class="mk live" fill-rule="evenodd" d="${M0}"/></svg>`;
}
function heroNote() {
  const p = Pen(11);
  return `<svg viewBox="0 0 300 175" ${ARTDEFS}><text x="96" y="26" id="note" style="font-size:21px">that’s you. right now.</text><g class="arr">` + p.arrow(112, 40, 28, 158, { bend: .28 }) + `</g></svg>`;
}

/* the dashboard's timeline for today, with a note in the margin */
function timeline() {
  const p = Pen(23), X = m => 90 + m * 2.47, f = n => +n.toFixed(1);
  const bar = (a, b, y, fill, extra = '') => `<rect x="${f(X(a))}" y="${y}" width="${f(X(b) - X(a) - 2)}" height="24" rx="6" fill="${fill}" ${extra}/>`;
  let g = `<text class="lbl" x="0" y="55">You</text><text class="lbl" x="0" y="95">Agent</text><g class="bars">`;
  [[40, 95], [120, 200], [235, 300]].forEach(([a, b]) => g += bar(a, b, 38, '#e7e7e4'));
  [[60, 95], [140, 190], [250, 300]].forEach(([a, b]) => g += bar(a, b, 78, '#4ade80'));
  g += `<rect x="${f(X(300) + 1)}" y="79" width="${f(X(339) - X(300) - 4)}" height="22" rx="5.5" stroke="#4ade80" stroke-width="2"/></g>`;
  g += `<g class="ph" style="--run:${f(X(339) - X(0))}px"><line x1="${f(X(0))}" x2="${f(X(0))}" y1="28" y2="112" stroke="#4ade80" stroke-width="2"/><circle cx="${f(X(0))}" cy="28" r="4" fill="#4ade80"/></g>`;
  ['7 AM', '8 AM', '9 AM', '10 AM', '11 AM', '12 PM', '1 PM'].forEach((t, i) => g += `<text class="ax" x="${f(X(i * 60))}" y="138" text-anchor="${i === 6 ? 'end' : i ? 'middle' : 'start'}">${t}</text>`);
  g += p.loop(879, 90, 70, 27, { tilt: -.05 }) + `<text x="842" y="186" text-anchor="end">lunch. it kept going, you didn’t: not counted</text>` + p.arrow(852, 176, 872, 124, { bend: -.3 });
  return `<svg viewBox="0 0 1000 200" ${ARTDEFS}><style>.lbl,.ax{font:400 14px Allo,system-ui!important;fill:#8f8f8c!important}</style>${g}</svg>`;
}

/* the week: the dashboard's dot columns, 1 dot = 15 minutes */
function week() {
  // minutes: counted, of it with the agent, agent alone
  const days = [['Mon', 150, 60, 30], ['Tue', 225, 90, 15], ['Wed', 120, 45, 150], ['Thu', 285, 135, 0], ['Fri', 195, 75, 30], ['Sat', 200, 70, 39], ['Sun', 0, 0, 0]];
  const dots = m => (m > 0 ? Math.max(1, Math.round(m / 15)) : 0);
  const dur = m => !m ? '' : (m >= 60 ? `${m / 60 | 0}h` + (m % 60 ? ` ${m % 60}m` : '') : `${m}m`);
  const cols = days.map(([d, c, w, a], i) => {
    const counted = dots(c), yours = Math.min(counted, dots(c - w)), hollow = dots(a);
    const kinds = Array.from({ length: 30 }, (_, k) => k < yours ? 'is-you' : k < counted ? 'is-tandem' : k < counted + hollow ? 'is-solo' : '');
    return `<div class="day${d === 'Sat' ? ' is-today' : ''}" style="--i:${i}"><span class="stack" aria-hidden="true">${kinds.map(k => `<i class="dot ${k}"></i>`).join('')}</span><span class="day-time">${dur(c) || '0m'}</span><span class="day-solo">${dur(a)}</span><span class="day-label">${d}</span></div>`;
  }).join('');
  const p = Pen(31);
  const note = `<svg viewBox="0 0 260 110" ${ARTDEFS}><text x="10" y="22" style="font-size:19px">ran all night. not counted.</text>` + p.arrow(18, 34, -40, 72, { bend: -.3, head: 8 }) + `</svg>`;
  return `<div class="wk"><div class="wk-head"><div><b>Time by day</b><p>Solid counts. Hollow doesn’t.</p></div><div class="legend"><span class="key">Your time</span><span class="key key--with">With your agent</span><span class="key key--alone">Agent without you</span><span>1 dot = 15 min</span></div></div><div class="chart" role="img" aria-label="This week: 19 hours 35 minutes counted, 4 hours 24 minutes of agent time without you, not counted">${cols}<div class="wk-note inked" style="--d:500ms">${note}</div></div></div>`;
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

function hop(seed) { const p = Pen(seed); return `<svg viewBox="0 0 120 40" ${ARTDEFS} style="color:#cfcfcb">${p.arrow(8, 24, 110, 18, { bend: .18, head: 10 })}</svg>`; }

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
const agents = list.map(n => `<li class="cell"><img src="${logoSrc(logos[n])}" alt="" width="30" height="30" loading="lazy"><span>${n}</span></li>`).join('')
  + `<li class="cell plus" title="${rest.join(', ')}"><b>+${rest.length}</b><span>more agents</span></li>`;
const agentsMore = `Also ${rest.join(', ')}, and any editor with a WakaTime plugin.`;

const gh = fs.readFileSync(here('github-icon.svg'), 'utf8').replace(/<\?xml[^>]*>/, '').replace('<svg', '<svg aria-hidden="true" fill="currentColor"');
const hc = `<img src="${asset('hackclub.svg')}" alt="" width="22" height="22">`;
const icon = (c, d) => `<svg class="${c}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;

const unix = 'curl -fsSL https://app.tandem.fazin.surf/install.sh | sh';
const win = 'irm https://app.tandem.fazin.surf/windows.txt | iex';
const prompt = `Install the Tandem time tracker for me. Run: ${unix} (on Windows: ${win}). Show me the changes it lists. If I agree, run the installed tandem with setup --yes, and I’ll approve this computer in my browser.`;
const safe = t => t.replace(/&/g, '&amp;').replace(/</g, '&lt;');
const js = JSON.stringify;

const R = {
  FAV: 'assets/favicon.svg', FAV_JS: '"assets/favicon.svg"', FAV_AWAY_JS: '"assets/favicon-away.svg"',
  MARK_TILE: MK('live'), MARK_STATIC: MK(''), MARK_WORD: MK('word-mk'), MK_CSS,
  FAV_FILE: tileSvg('#4ade80', M0),
  GH: gh, HC: hc,
  GLYPH: MK('live'),
  I_COPY: icon('cp', '<rect x="5.5" y="5.5" width="8" height="8" rx="2"/><path d="M10.5 3.5v-.5a1.5 1.5 0 0 0-1.5-1.5H4A1.5 1.5 0 0 0 2.5 3v5A1.5 1.5 0 0 0 4 9.5h.5"/>'),
  I_OK: icon('ok', '<path d="m3 8.5 3 3 7-7"/>'),
  CMD_UNIX: safe(unix), CMD_WIN: safe(win), CMD_UNIX_JS: js(unix), CMD_WIN_JS: js(win), PROMPT_JS: js(prompt),
  ART_BG: heroBg(), ART_NOTE: heroNote(), WEEK: week(), ART_K1: mini(1), ART_K2: mini(2), ART_K3: mini(3),
  ART_HOP1: hop(5), ART_HOP2: hop(9), ART_SKETCH: sketch(), AGENTS: agents, AGENTS_MORE: agentsMore,
};
s = s.replace(/\{\{(\w+)\}\}/g, (m, k) => { if (!(k in R)) throw new Error('missing ' + k); return R[k]; });
// the prompt tab shows the real prompt
s = s.replace(/(<div class="cmdbox" id="ip-prompt"[^>]*><code>)[\s\S]*?(<\/code>)/, (_, a, b) => a + safe(prompt) + b);
s = s.replace('Today</b><span>2h 30m counted', 'Today</b><span>3h 20m counted');
{
  const SPDX = '/* SPDX-License-Identifier: AGPL-3.0-only */\n';
  const css = s.match(/<style>\n([\s\S]*?)<\/style>/)[1];
  const js = s.match(/<script>\n?([\s\S]*?)<\/script>\s*<\/body>/)[1];
  s = s.replace(/<style>\n[\s\S]*?<\/style>/, '<link rel="stylesheet" href="styles.css">');
  s = s.replace(/<script>\n?[\s\S]*?<\/script>(\s*<\/body>)/, '<script src="app.js" defer></script>$1');
  const desc = 'Tandem counts the time you build with Claude Code, Codex, Cursor and 16 more agents, and leaves out the runs you walk away from. Free, for Hack Club.';
  const head = `<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>Tandem: time tracking for building with AI agents</title>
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
<meta name="theme-color" content="#070707">
<link rel="canonical" href="https://tandem.fazin.surf/">
<link rel="icon" href="favicon.ico" sizes="48x48">
<link id="fav" rel="icon" href="assets/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="apple-touch-icon.png">
<link rel="manifest" href="site.webmanifest">
<link rel="preload" href="assets/fonts/allo.woff2" as="font" type="font/woff2" crossorigin>
<script type="application/ld+json">{"@context":"https://schema.org","@type":"SoftwareApplication","name":"Tandem","applicationCategory":"DeveloperApplication","operatingSystem":"Linux, macOS, Windows","description":"${desc}","url":"https://tandem.fazin.surf/","image":"https://tandem.fazin.surf/share.jpg","offers":{"@type":"Offer","price":"0","priceCurrency":"USD"},"license":"https://www.gnu.org/licenses/agpl-3.0.html","sameAs":"https://github.com/fazin-ahamed/tandem"}</script>`;
  s = s.replace(/<head>\n[\s\S]*?<link id="fav" rel="icon" href="[^"]*">/, `<head>\n${head}`);
  out['index.html'] = s; out['styles.css'] = SPDX + css; out['app.js'] = SPDX + js;
  out['assets/favicon.svg'] = tileSvg('#4ade80', M0) + '\n';
  out['assets/favicon-away.svg'] = tileSvg('#8f8f8c', M1) + '\n';
  out['assets/mark.svg'] = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><title>Tandem</title><path fill="#131313" fill-rule="evenodd" d="${M0}"/></svg>\n`;
  for (const [f, c] of Object.entries(out)) { fs.mkdirSync(path.dirname(path.join(siteDir, f)), { recursive: true }); fs.writeFileSync(path.join(siteDir, f), c); }
  console.log('site:', Object.keys(out).length, 'files ->', siteDir);
}
