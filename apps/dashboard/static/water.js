// SPDX-License-Identifier: AGPL-3.0-only
/* The water behind the whole page: a sheet of small dots with two streams of colour in it, and the two characters.
   The first screen is a real 3D view of it. Further down you look at it from above, and the characters turn up
   wherever the page has a .slot for them. page.js talks to it through window.water. The dashboard's way-in pages use a
   copy of this file, apps/dashboard/static/water.js, and a test there keeps the two the same. */
'use strict';
if (document.querySelector('#water')) {
  const doc = document.documentElement, canvas = document.querySelector('#water'), hero = document.querySelector('.hero, .gate-hero');
  let calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const scheme = matchMedia('(prefers-color-scheme: dark)');
  const water = window.water = { asleep: false, heads: null, wear() {}, talk() {}, draw() {}, stop() {} };
  const gl = canvas.getContext('webgl2', { antialias: true, alpha: false, powerPreference: 'low-power' });
  const clamp = (v, a = 0, b = 1) => v < a ? a : v > b ? b : v, ease = (a, b, v) => { v = clamp((v - a) / (b - a)); return v * v * (3 - 2 * v); }, mix = (a, b, t) => a + (b - a) * t;
  const rgb = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255), INK = rgb('#0f2a22'), PINK = rgb('#ff7db4'), YELLOW = rgb('#ffd93d');

  /* Small WebGL helpers */
  function program(vertex, fragment) {
    const p = gl.createProgram(), at = {};
    for (const [type, code] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const s = gl.createShader(type);
      gl.shaderSource(s, '#version 300 es\nprecision highp float;precision highp int;precision highp sampler2D;\n' + code); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s));
      gl.attachShader(p, s);
    }
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(p));
    const where = n => at[n] ??= gl.getUniformLocation(p, n);
    return { use: () => gl.useProgram(p), matrix: (n, m) => gl.uniformMatrix4fv(where(n), false, m), unit: (n, i) => gl.uniform1i(where(n), i), list: (n, v) => gl.uniform4fv(where(n), v), set: (n, ...v) => gl['uniform' + v.length + 'f'](where(n), ...v) };
  }
  function mesh(points, index) {
    const a = gl.createVertexArray(); gl.bindVertexArray(a);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(points), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(index), gl.STATIC_DRAW);
    return (n = 1) => { gl.bindVertexArray(a); gl.drawElementsInstanced(gl.TRIANGLES, index.length, gl.UNSIGNED_SHORT, 0, n); };
  }
  function texture(unit, filter) {
    const t = gl.createTexture(); gl.activeTexture(gl.TEXTURE0 + unit); gl.bindTexture(gl.TEXTURE_2D, t);
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, filter);
    for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
  }
  const fill = (unit, w, h, data) => { gl.activeTexture(gl.TEXTURE0 + unit); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, w, h, 0, gl.RGBA, gl.FLOAT, data); };

  const TINT = `vec3 tint(float a,float b){float m=max(a,b)+1e-4;return mix(vec3(1.),vec3(1.,.49,.706),a/m)*mix(vec3(1.),vec3(1.,.851,.239),b/m);}
    vec4 paint(float a,float b,float lit,float dark){float w=smoothstep(.04,.5,max(a,b));return vec4(mix(mix(vec3(.06,.165,.135),vec3(.62,.75,.68),dark),tint(a,b),w),mix(mix(.12,.13,dark)+.4*lit,.95,w));}`;
  const DOT = `in vec2 q;in vec4 c;out vec4 o;void main(){float d=length(q),e=fwidth(d);o=vec4(c.rgb,c.a*(1.-smoothstep(1.-e*1.5,1.,d)));if(o.a<.01)discard;}`;

  function start() {
    const quad = mesh([-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0], [0, 1, 2, 0, 2, 3]);
    const ball = (() => { const p = [], n = [], S = 56, R = 40; for (let r = 0; r <= R; r++) for (let s = 0; s <= S; s++) { const a = s / S * Math.PI * 2, b = r / R * Math.PI; p.push(Math.cos(a) * Math.sin(b), Math.cos(b), Math.sin(a) * Math.sin(b)); if (r < R && s < S) { const i = r * (S + 1) + s, j = i + S + 1; n.push(i, j, i + 1, i + 1, j, j + 1); } } return mesh(p, n); })();
    // The first screen's dots. Their height and colour come from the simulation below.
    const far = program(`layout(location=0)in vec3 p;uniform sampler2D D;uniform mat4 M;uniform vec2 G,Px;uniform float K,Dark;out vec2 q;out vec4 c;${TINT}
      float h(ivec2 a){return texelFetch(D,clamp(a,ivec2(0),ivec2(G)-1),0).x;}
      void main(){q=p.xy;ivec2 i=ivec2(gl_InstanceID%int(G.x),gl_InstanceID/int(G.x));vec4 a=texelFetch(D,i,0);
      gl_Position=M*vec4(float(i.x)-G.x*.5+(i.y%2==0?.25:-.25),a.x,float(i.y)-G.y*.5,1.);
      float slope=h(i+ivec2(1,0))-h(i-ivec2(1,0))+(h(i-ivec2(0,1))-h(i+ivec2(0,1)))*1.2,lit=clamp(.42+slope*.55,0.,1.),w=smoothstep(.04,.5,max(a.y,a.z));
      c=paint(a.y,a.z,lit,Dark);c.a*=smoothstep(0.,.4,float(i.y)/G.y);
      float s=mix(.115+.13*lit,.2+.1*lit,w)*K/gl_Position.w;gl_Position.xy+=p.xy*max(s,.55)*2./Px*gl_Position.w;}`, DOT);
    // The rest of the page, from above, in page pixels. L says where the streams are at each height.
    const near = program(`layout(location=0)in vec3 p;uniform sampler2D L;uniform vec4 View,Page;uniform vec2 Grid;uniform float T,Dark,Px;uniform vec4 Bodies[8],Drops[8];uniform int Near,Wet;out vec2 q;out vec4 c;${TINT}
      float wave(vec2 a){float h=.5*sin(a.x*.0068+T*.55+a.y*.0024)*sin(a.y*.008-T*.4)+.3*sin(a.x*.015-a.y*.0104+T*.7);
        for(int i=0;i<Near;i++){vec4 b=Bodies[i];float d=distance(a,b.xy)-b.z*.86;h+=.5*sin(d*.075-T*1.5)*exp(-max(d,0.)/(b.z*.95+26.));}
        for(int i=0;i<Wet;i++){vec4 r=Drops[i];if(r.w>0.){float d=distance(a,r.xy),f=d-r.z*150.;h+=r.w*sin(f*.1)*exp(-f*f/1500.)*exp(-r.z*1.9);}}return h;}
      void main(){q=p.xy;float g=View.w;vec2 i=vec2(float(gl_InstanceID%int(Grid.x)),float(gl_InstanceID/int(Grid.x))+Grid.y);
      vec2 a=(i+vec2(mod(i.y,2.)<.5?.25:.75,.5))*g;
      float l=clamp(a.y/Page.y,0.,1.)*1023.;vec4 s=mix(texelFetch(L,ivec2(int(l),0),0),texelFetch(L,ivec2(min(int(l)+1,1023),0),0),fract(l));
      float sway=(12.*sin(a.y*.0085-T*.32)+4.*sin(a.y*.021+T*.5))*clamp(View.x/1100.,.3,1.);vec2 away=abs(vec2(a.x)-s.xy-vec2(sway,sway*.7+5.*sin(T*.4))),off=away/max(s.zw,vec2(1.));
      vec2 k=(1.-smoothstep(vec2(.55),vec2(1.08),off))*step(vec2(1.),s.zw);float w=smoothstep(.04,.5,max(k.x,k.y));
      away=max(away-s.zw,0.)+max(18.-s.zw,0.)*30.;float bank=exp(-min(away.x,away.y)/Page.w);for(int j=0;j<Near;j++)bank=max(bank,1.-smoothstep(.9,2.5,distance(a,Bodies[j].xy)/Bodies[j].z));
      float seen=mix(bank,1.,w)*smoothstep(Page.z,Page.z+110.,a.y);
      // Most dots are too far from a stream to see. They stop here, before the waves.
      if(seen<.02){gl_Position=vec4(2.,2.,2.,1.);c=vec4(0.);return;}
      float e=g*.8,h=wave(a),hx=wave(a+vec2(e,0.))-h,hy=wave(a+vec2(0.,e))-h,lit=clamp(.42+(hx-hy)*1.5,0.,1.);c=paint(k.x,k.y,lit,Dark);c.a*=seen;
      float r=mix(.115+.13*lit,.26+.13*lit,w)*g;vec2 v=a+vec2(hx,hy)*g*.75;v.y-=h*g*.3;
      gl_Position=c.a<.012?vec4(2.,2.,2.,1.):vec4((v.x+p.x*r)/View.x*2.-1.,1.-(v.y-View.z+p.y*r)/View.y*2.,0.,1.);}`, DOT);
    const solid = program(`layout(location=0)in vec3 p;uniform mat4 M;uniform float K,S;uniform vec3 At,Sz,C,G;out vec3 n,f;out float y;
      mat3 turn(vec3 g){float a=g.x,b=g.y,c=g.z;return mat3(cos(a),0.,-sin(a),0.,1.,0.,sin(a),0.,cos(a))*mat3(1.,0.,0.,0.,cos(b),sin(b),0.,-sin(b),cos(b))*mat3(cos(c),sin(c),0.,-sin(c),cos(c),0.,0.,0.,1.);}
      void main(){vec3 q=p,m=p;if(K>.5){vec3 a=pow(abs(p),vec3(7.));q=p*pow(a.x+a.y+a.z,-1./7.);m=sign(q)*pow(abs(q),vec3(6.));}f=q;n=turn(G)*normalize(m/Sz);vec3 w=C+turn(G)*(At+q*Sz)*S;y=w.y;gl_Position=M*vec4(w,1.);}`,
      `in vec3 n,f;in float y;uniform vec3 Col;uniform float Soft,Wl,Worn;uniform sampler2D Logo;out vec4 o;void main(){if(y<Wl)discard;vec3 N=normalize(n);float d=.5+.5*dot(N,normalize(vec3(-.45,.85,.5)));
      vec3 c=Col*mix(vec3(1.),mix(vec3(.74,.62,.66),vec3(1.03),smoothstep(.05,.72,d)),Soft);if(Worn>0.&&f.z>.7){vec2 u=vec2(f.x,-f.y)/1.12+.5;if(u==clamp(u,0.,1.))c=mix(c,vec3(.06,.165,.135),texture(Logo,u).a*Worn);}o=vec4(c,1.);}`);
    texture(0, gl.NEAREST); texture(1, gl.NEAREST); texture(2, gl.LINEAR);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
    for (const s of [far, near, solid]) { s.use(); s.unit('D', 0); s.unit('L', 1); s.unit('Logo', 2); }

    let t = 0, tall, NX, NZ, N, R, H, V, P, Y, P2, Y2, W, data, two, page = {}, slots = [], bg = [1, 1, 1], dark = 0, talking = 0, worn = 0, budget = 5e6, asked = null, warm = 0, live = false, over = false, last = 0;
    const mouse = { x: 0, y: 0, on: false, wet: false, force: 0 }, drops = [], home = [{ k: 0 }, { k: 1 }], view = {};

    /* The first screen: a sheet of water that remembers its height, its speed and the colour left in it. */
    function pool(isTall) {
      tall = isTall; NX = tall ? innerWidth < 700 ? 84 : 118 : 230; NZ = tall ? 104 : 116; N = NX * NZ; R = tall ? 5.3 : 8.3; two = home.map(o => ({ k: o.k }));
      [H, V, P, Y, P2, Y2] = Array.from({ length: 6 }, () => new Float32Array(N)); data = new Float32Array(N * 4);
      // Sines along a row, worked out once: sin(a + b) comes from the two halves, which is most of the work saved.
      W = [.055, .085, .19].map(k => [Math.sin, Math.cos].map(f => Float32Array.from({ length: NX }, (_, x) => f(x * k))));
      warm = 110;
    }
    // The streams have to be there already in the first picture: ten seconds of them, then two of waves.
    const heat = () => { warm--; warm < 40 ? flow(1 / 20, true) : flow(1 / 10, true, true); };
    const path = k => {
      const a = t * .42 + (k ? 1.9 : 0), x = NX / 2, z = NZ * (tall ? .6 : .62);
      return tall ? [x + (k ? 7.3 : -6.9) + 1.4 * Math.sin(a), z + (k ? -1 : -10) + 2 * Math.sin(a * 1.3)] : [x + (k ? 31.5 : 14.5) + 1.8 * Math.sin(a), z + (k ? 3 : -13) + 4.5 * Math.sin(a * .9 + .4)];
    };
    const height = (x, z) => H[clamp(Math.round(z), 0, NZ - 1) * NX + clamp(Math.round(x), 0, NX - 1)];
    // Every place on the sheet within `far` of a point, with how far it is.
    const around = (px, pz, far, each) => {
      for (let z = Math.max(1, Math.ceil(pz - far)), down = Math.min(NZ - 2, pz + far); z <= down; z++) for (let x = Math.max(1, Math.ceil(px - far)), end = Math.min(NX - 2, px + far); x <= end; x++) each(z * NX + x, x - px, z - pz, Math.hypot(x - px, z - pz));
    };
    // `early` is the run before the first picture, and `flat` the part of it that only needs the colour.
    function flow(dt, early, flat) {
      if (early) t += dt;
      for (const o of two) { const [x, z] = path(o.k); o.vx = (o.x ? (x - o.x) / dt : 0) + (tall ? 1 : 9); o.vz = (o.x ? (z - o.z) / dt : 0) - (tall ? 6 : 1); o.x = x; o.z = z; o.speed = Math.hypot(o.vx, o.vz) + .01; }
      const drive = !water.asleep || early, hold = early ? .94 : .992, push = dt * hold;
      if (!flat) for (let z = 1; z < NZ - 1; z++) for (let i = z * NX + 1, end = i + NX - 2; i < end; i++) V[i] = V[i] * hold + ((H[i - 1] + H[i + 1] + H[i - NX] + H[i + NX] - 4 * H[i]) * 85 - H[i] * .7) * push;
      for (const o of two) around(o.x, o.z, R * 2, (i, dx, dz, d) => {
        const ink = ease(R * .92, R * .45, d);
        if (!flat) V[i] += ((o.k || drive ? Math.exp(-((d - R) ** 2) / 9) * (dx * o.vx + dz * o.vz) / (d + .1) * 4.2 : 0) - ease(R, R * .5, d) * (H[i] + .7) * 30) * push;
        // Your stream stops while you're away.
        if (o.k) Y[i] = Math.max(Y[i], ink); else if (drive) P[i] = Math.max(P[i], ink);
      });
      if (mouse.wet && !flat) around(mouse.wx, mouse.wz, 7.7, (i, dx, dz, d) => { V[i] -= Math.exp(-d * d / 9) * mouse.force * push; });
      if (!flat) for (let i = 0; i < N; i++) H[i] += V[i] * dt;
      const keep = Math.exp(-dt * (tall ? .075 : .062)), [S0, C0] = W[0];
      for (let z = 1; z < NZ - 1; z++) {
        const u = (tall ? -.4 : -9.5) + (tall ? 4.6 : 1.5) * Math.sin(z * (tall ? .12 : .07) + t * (tall ? .5 : .23)), turn = t * .33 + z * .02, sin = Math.sin(turn), cos = Math.cos(turn), v0 = tall ? 7 : 1.1, v1 = tall ? .6 : 4.2;
        for (let x = 1; x < NX - 1; x++) {
          const v = v0 + v1 * (S0[x] * cos + C0[x] * sin);
          const a = clamp(x - u * dt, .5, NX - 1.6), b = clamp(z - v * dt, .5, NZ - 1.6), X = a | 0, Z = b | 0, f = a - X, g = b - Z, j = Z * NX + X, i = z * NX + x;
          const c0 = (1 - f) * (1 - g) * keep, c1 = f * (1 - g) * keep, c2 = (1 - f) * g * keep, c3 = f * g * keep;
          const p = P[j] * c0 + P[j + 1] * c1 + P[j + NX] * c2 + P[j + NX + 1] * c3, y = Y[j] * c0 + Y[j + 1] * c1 + Y[j + NX] * c2 + Y[j + NX + 1] * c3;
          // Too faint to see is none at all. Numbers next to zero are slow to work with.
          P2[i] = p < 1e-4 ? 0 : p; Y2[i] = y < 1e-4 ? 0 : y;
        }
      }
      [P, P2, Y, Y2] = [P2, P, Y2, Y];
      if (early) return;
      const [, [S1, C1], [S2, C2]] = W;
      for (let z = 0; z < NZ; z++) {
        const a = t * .55 + z * .03, b = t * .7 - z * .13, roll = .5 * Math.sin(z * .1 - t * .4), sa = Math.sin(a) * roll, ca = Math.cos(a) * roll, sb = Math.sin(b) * .28, cb = Math.cos(b) * .28;
        for (let x = 0; x < NX; x++) { const i = z * NX + x, o = i * 4; data[o] = H[i] + S1[x] * ca + C1[x] * sa + S2[x] * cb + C2[x] * sb; data[o + 1] = P[i]; data[o + 2] = Y[i]; }
      }
      // The sheet dips under each of them.
      for (const o of two) { const e = two[1 - o.k]; around(o.x, o.z, R * 2, (i, dx, dz, d) => { if (d < R * 2 && d <= Math.hypot(o.x + dx - e.x, o.z + dz - e.z)) data[i * 4] += H[i] * (ease(R * .9, R * 2, d) - 1) - .35 * ease(R * 1.6, R, d); }); }
      fill(0, NX, NZ, data);
    }
    function camera(eye, at, fov, asp, dy) {
      const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2], unit = a => a.map(v => v / Math.hypot(...a)), cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
      const z = unit(eye.map((v, i) => v - at[i])), x = unit(cross([0, 1, 0], z)), y = cross(z, x), s = 1 / Math.tan(fov / 2), n = 10, f = 700;
      const w = [x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0, -dot(x, eye), -dot(y, eye), -dot(z, eye), 1], p = [s / asp, 0, 0, 0, 0, s, 0, 0, 0, -dy, (f + n) / (n - f), -1, 0, 0, 2 * f * n / (n - f), 0], m = [];
      for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) m.push(p[r] * w[c * 4] + p[4 + r] * w[c * 4 + 1] + p[8 + r] * w[c * 4 + 2] + p[12 + r] * w[c * 4 + 3]);
      return { m, x, y, z, eye, s, asp, dy };
    }

    /* A character: which one, where, how big, which way it faces. */
    const wink = k => { const at = (t + 1 + k * 2.3) % (4.7 + k); return calm ? 1 : Math.max(.1, Math.min(1, Math.abs(at - .1) * 10)); };
    function body(k, m, at, size, turn, { line = -1e9, logo = 0, mouth = 0 } = {}) {
      solid.use(); solid.matrix('M', m); solid.set('C', ...at); solid.set('S', size); solid.set('G', ...turn); solid.set('Wl', line); solid.set('Worn', 0);
      const part = (cube, where, dims, col, soft) => { solid.set('K', cube); solid.set('At', ...where); solid.set('Sz', ...dims); solid.set('Col', ...col); solid.set('Soft', soft); ball(); }, open = !k && water.asleep ? .1 : wink(k);
      if (k) {
        solid.set('Worn', logo); part(1, [0, 0, 0], [.88, .88, .88], YELLOW, 1); solid.set('Worn', 0);
        if (logo) return;
        for (const s of [-1, 1]) part(1, [s * .29, .12, .87], [.085, .13 * open, .03], INK, 0);
        part(1, [0, -.2 - mouth * .03, .87], [.12 - mouth * .02, .028 + mouth * .06, .03], INK, 0);
      } else {
        part(0, [0, 0, 0], [1, 1, 1], PINK, 1);
        for (const s of [-1, 1]) part(0, [s * .29, .14, .935], [.09, .145 * open, .05], INK, 0);
        if (water.asleep) part(0, [0, -.2, .975], [.05, .055, .04], INK, 0);
        else for (let i = 0; i <= 14; i++) { const a = (i / 14 - .5) * 2; part(0, [Math.sin(a) * .17, -.07 - Math.cos(a) * .12, .985], [.03, .03, .03], INK, 0); }
      }
    }

    /* Where things are on the page. Only looked up when something moves them. */
    // How far down the section, then x (of the page's width) and half width (in pixels) for your stream and the agent's.
    const COURSE = {
      wide: { agents: [[0, .02, 40, .1, 0], [.12, .02, 48, .14, 40], [.42, .03, 50, .27, 52], [.68, .02, 50, .455, 52], [.84, .0, 52, .44, 54], [1, -.04, 54, .15, 54]], month: [[.07, -.1, 54, -.1, 54], [.12, -.2, 0, -.2, 0], [.5, 1.1, 0, 1.1, 0], [.9, 1.02, 50, 1.05, 50], [1, .9, 54, .955, 54]], privacy: [[.2, .56, 54, .6, 54], [.42, .485, 52, .515, 52], [.8, .488, 50, .512, 50], [1, .5, 50, .545, 50]], install: [[.35, .62, 50, .68, 50], [.75, .64, 50, .69, 50], [1, .5, 50, .55, 50]], faq: [[.2, .415, 50, .455, 50], [.62, .41, 50, .46, 50], [1, .3, 50, .36, 50]], end: [[.14, .36, 50, .44, 50], [.3, .43, 50, .54, 50], [.42, .45, 0, .55, 0], [1, .45, 0, .55, 0]] },
      tall: { agents: [[0, .1, 0, .9, 0], [.045, 0, 24, 1, 24], [.93, -.01, 24, 1.01, 24], [1, .1, 26, .5, 26]], month: [[.09, -.1, 24, -.1, 24], [.3, -.2, 0, -.2, 0], [.8, 1.2, 0, 1.2, 0], [1, .85, 26, 1, 26]], privacy: [[.09, .98, 22, 1.01, 22], [.95, .98, 22, 1.01, 22], [1, .5, 26, .95, 26]], install: [[.05, .01, 20, 1, 20], [.965, .01, 20, 1, 20], [1, .3, 26, .8, 26]], faq: [[.085, .0, 20, 1, 20], [.93, .0, 20, 1, 20], [1, .2, 26, .8, 26]], end: [[.2, .36, 26, .62, 26], [.36, .4, 0, .6, 0], [1, .4, 0, .6, 0]] },
    };
    function measure() {
      const w = doc.clientWidth, top = scrollY, rect = el => { const b = el.getBoundingClientRect(); return { x: b.left, y: b.top + top, w: b.width, h: b.height }; };
      const full = document.body.scrollHeight, head = rect(hero), lens = view.w === w && Math.abs(view.seen - innerHeight) < 140 ? view.seen : innerHeight;
      Object.assign(view, { w, seen: lens, h: Math.min(full, Math.round(lens * 1.5)) });
      // Soft round dots don't need every pixel of a very large screen.
      view.k = Math.min(devicePixelRatio || 1, 2, Math.sqrt(budget / (w * view.h)));
      canvas.style.height = view.h + 'px';
      const pw = Math.round(w * view.k), ph = Math.round(view.h * view.k);
      if (canvas.width !== pw || canvas.height !== ph) { canvas.width = pw; canvas.height = ph; }
      page = { full, hero: head, words: rect(hero.querySelector('.say')) };
      slots = [...document.querySelectorAll('.slot')].map((el, i) => ({ ...slots[i], ...rect(el), k: +el.classList.contains('agent'), logo: +el.classList.contains('worn'), talks: el.classList.contains('talks') }));
      const isTall = head.w / head.h < .95;
      if (isTall !== tall || !H) pool(isTall);
      if (live) while (warm) heat();
      const bends = [], course = COURSE[w > 1000 ? 'wide' : 'tall'];
      for (const id in course) { const el = document.getElementById(id); if (!el) continue; const b = rect(el); for (const [y, ...c] of course[id]) bends.push([b.y + b.h * y, c[0] * w, c[1], c[2] * w, c[3]]); }
      if (!bends.length) bends.push([0, 0, 0, 0, 0], [full, 0, 0, 0, 0]);
      const line = new Float32Array(4096); let j = 0;
      for (let i = 0; i < 1024; i++) {
        const y = i / 1023 * full; while (j < bends.length - 2 && y > bends[j + 1][0]) j++;
        const a = bends[j], b = bends[j + 1], span = Math.max(1, b[0] - a[0]), at = clamp((y - a[0]) / span), s = at * at * (3 - 2 * at), steep = 6 * at * (1 - at) / span;
        // As wide across as it looks along: a stream that crosses the page doesn't get thinner.
        for (const c of [0, 1]) { line[i * 4 + c] = mix(a[1 + c * 2], b[1 + c * 2], s); line[i * 4 + 2 + c] = mix(a[2 + c * 2], b[2 + c * 2], s) * Math.hypot(1, (b[1 + c * 2] - a[1 + c * 2]) * steep); }
      }
      fill(1, 1024, 1, line);
    }
    function colours() { dark = +(doc.dataset.look ? doc.dataset.look === 'dark' : scheme.matches); bg = rgb(dark ? '#0c1f19' : '#fff9ec'); }

    let odd = false;
    function draw(dt) {
      t += dt; const { w, h, k } = view, top = clamp(scrollY - (h - view.seen) / 2, 0, Math.max(0, page.full - h));
      // The canvas is taller than the screen and moves with the page, so scrolling never pulls the two apart.
      canvas.style.transform = `translateY(${top}px)`;
      gl.viewport(0, 0, canvas.width, canvas.height); gl.clearColor(...bg, 1); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      const deep = page.hero.y + page.hero.h;
      if (deep > top) first(dt, top);
      if (deep < top + h) {
        gl.viewport(0, 0, canvas.width, canvas.height); gl.enable(gl.BLEND); gl.disable(gl.DEPTH_TEST);
        const g = w > 1000 ? 12.5 : 9.5, across = Math.ceil(w / g) + 1, from = Math.floor(Math.max(top, deep) / g), rows = Math.ceil((top + h) / g) - from + 1, list = new Float32Array(32), rain = new Float32Array(32);
        const near_ = slots.filter(s => s.w && s.y < top + h + 200 && s.y + s.h > top - 200).slice(0, 8); near_.forEach((s, i) => list.set([s.x + s.w / 2, s.y + s.h / 2, s.w / 2, 0], i * 4));
        drops.forEach((d, i) => { d.age += dt; rain.set([d.x, d.y, d.age, d.age < 2.4 ? d.force : 0], i * 4); });
        near.use(); near.set('View', w, h, top, g); near.set('Page', w, page.full, deep, w > 1000 ? 120 : 34); near.set('Grid', across, from); near.set('T', t); near.set('Dark', dark); near.unit('Near', near_.length); near.unit('Wet', drops.length); near.list('Bodies', list); near.list('Drops', rain); quad(across * rows);
        gl.disable(gl.BLEND); gl.enable(gl.DEPTH_TEST);
        for (const s of slots) {
          if (!s.w || s.y > top + h || s.y + s.h < top) continue;
          const r = s.w / 2, x = s.x + r, y = s.y + r, D = 900, gaze = mouse.on ? mouse : s.talks && talking > -2 && asked, look = gaze ? [clamp((gaze.x - x) / 700, -1, 1), clamp((gaze.y - y) / 700, -1, 1)] : [.3 * Math.sin(t * .4 + s.k * 2), .1], ease_ = Math.min(1, dt * 5);
          s.lx = mix(s.lx ?? look[0], look[0], ease_); s.ly = mix(s.ly ?? look[1], look[1], ease_);
          const cy = y - 3 * Math.sin(t * 1.3 + s.k * 2) - (s.talks ? r * .09 * Math.sin(clamp((1.1 - talking) / .45) * Math.PI) : 0), m = [2 / w, 0, 0, 0, 0, 2 / h, 0, 0, 0, 0, -1 / D, 0, 2 * x / w - 1, 1 - 2 * (cy - top) / h, 0, 1];
          body(s.k, m, [0, 0, 0], r * (s.k ? 1.04 : .96), [s.lx * (s.logo ? .32 : .6), .12 + s.ly * .3, .05 * Math.sin(t * .9 + s.k * 3)], { logo: s.logo ? worn : 0, mouth: s.talks && talking > 0 ? .5 + .5 * Math.sin(t * 22) : 0 });
        }
      }
      talking -= dt; worn = Math.min(1, worn + dt * 6);
    }
    function first(dt, top) {
      const { w, h, k } = view, box = page.hero, asp = box.w / box.h, dist = tall ? Math.max(138, 63 / asp) : Math.max(140, 228 / asp), aim = [0, 0, tall ? 10 : 12], el = tall ? .5 : .4;
      const see = dy => camera([0, Math.sin(el) * dist, aim[2] + Math.cos(el) * dist], aim, .42, asp, dy), spot = (cam, x, y, z) => { const q = [0, 1, 3].map(r => x * cam.m[r] + y * cam.m[4 + r] + z * cam.m[8 + r] + cam.m[12 + r]); return [(q[0] / q[2] + 1) / 2 * box.w, (1 - q[1] / q[2]) / 2 * box.h]; };
      let cam = see(tall ? -.3 : -.16);
      // On a short phone everything moves down until your timer clears the button.
      if (tall) { const [x, z] = path(0), clash = page.words.y + page.words.h + 62 - spot(cam, x - NX / 2, R * 1.72, z - NZ / 2)[1]; if (clash > 0) cam = see(-.3 - 2 * clash / box.h); }
      const mx = (mouse.x - box.x) / box.w * 2 - 1, my = 1 - (mouse.y - box.y) / box.h * 2; let hit = false;
      if (mouse.on && my > -1) {
        const a = mx / cam.s * asp, b = (my - cam.dy) / cam.s, d = [0, 1, 2].map(i => cam.x[i] * a + cam.y[i] * b - cam.z[i]);
        if (d[1] < -.03) { const far_ = -cam.eye[1] / d[1], x = cam.eye[0] + d[0] * far_ + NX / 2, z = cam.eye[2] + d[2] * far_ + NZ / 2; mouse.force = mix(mouse.force, mouse.wet && dt ? Math.min(15, Math.hypot(x - mouse.wx, z - mouse.wz) / dt * .35) : 0, .5); mouse.wx = x; mouse.wz = z; hit = true; }
      }
      mouse.wet = hit;
      // The water moves 30 times a second, the characters as often as the screen does.
      mouse.owed = (mouse.owed || 0) + dt; if ((mouse.owed > .03 && box.y + box.h > scrollY) || !odd) { flow(clamp(mouse.owed, .008, .05)); mouse.owed = 0; odd = true; }
      gl.viewport(0, Math.round((top + h - box.y - box.h) * k), canvas.width, Math.round(box.h * k)); gl.enable(gl.DEPTH_TEST); gl.disable(gl.BLEND);
      const tags = [];
      for (const o of two) {
        const [x, z] = path(o.k), e = two[1 - o.k], look = hit && !(water.asleep && !o.k) ? [mouse.wx - x, mouse.wz - z + 14] : [(e.x - x) * (.5 + .5 * Math.sin(t * .4 + o.k * 2)), 16], yaw = Math.atan2(look[0], Math.abs(look[1]) + 12) * .75;
        o.yaw = mix(o.yaw ?? yaw, yaw, Math.min(1, dt * 3)); o.hop = Math.max(0, (o.hop || 0) - dt * 1.9);
        const wet = height(x, z), up = R * (o.k ? .5 : .56) + .3 * Math.sin(t * 1.3 + o.k * 2) + wet * .3 + R * .34 * Math.sin(Math.min(1, o.hop) * Math.PI), at = [x - NX / 2, up, z - NZ / 2];
        body(o.k, cam.m, at, R, [o.yaw, -.12 + .04 * Math.sin(t + o.k), -.05 + .05 * Math.sin(t * .9 + o.k * 3)], { line: -.35 + wet * .5 });
        tags.push(spot(cam, at[0], at[1] + R * (o.k ? tall ? 1.24 : 1.14 : 1.16), at[2]));
      }
      water.heads?.(tags);
      gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA); gl.depthMask(false);
      far.use(); far.matrix('M', cam.m); far.set('G', NX, NZ); far.set('Px', box.w * k, box.h * k); far.set('K', cam.s * box.h * k / 2); far.set('Dark', dark); quad(N); gl.depthMask(true); gl.disable(gl.BLEND);
    }

    water.wear = async url => {
      const img = new Image(256, 256); img.src = url; await img.decode();
      const c = Object.assign(document.createElement('canvas'), { width: 256, height: 256 }), x = c.getContext('2d'), s = Math.min(236 / img.naturalWidth, 236 / img.naturalHeight), iw = img.naturalWidth * s, ih = img.naturalHeight * s;
      x.drawImage(img, 128 - iw / 2, 128 - ih / 2, iw, ih);
      if (water.worn !== url) return;
      gl.activeTexture(gl.TEXTURE2); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, c); worn = calm ? 1 : .15; if (calm) draw(0);
    };
    // It hops, looks at what was asked and moves its mouth.
    water.talk = at => { talking = 1.1; asked = at; };
    water.hop = (k, by = 1) => { if (!calm) two[k].hop = by; };
    water.draw = () => draw(0);

    colours(); measure();
    scheme.addEventListener('change', () => { colours(); if (calm) draw(0); });
    // Turning a phone or opening an answer moves everything below it.
    let queued = false; const again = () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; if (!live) return; measure(); if (calm) draw(0); }); } };
    const sizes = new ResizeObserver(again); sizes.observe(document.body); addEventListener('resize', again); document.fonts?.ready.then(again);
    canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); if (!over) doc.classList.add('still'); over = true; live = false; });
    water.stop = () => { over = true; live = false; sizes.disconnect(); removeEventListener('resize', again); gl.getExtension('WEBGL_lose_context')?.loseContext(); };
    // A still picture, drawn again only when the page moves.
    const still = () => { calm = true; draw(0); addEventListener('scroll', () => requestAnimationFrame(() => { if (live) draw(0); }), { passive: true }); };
    // The words come first. The water is worked out a little at a time after them, and then fades in.
    canvas.style.cssText += 'opacity:0;transition:opacity .5s';
    const begin = () => {
      if (over) return;
      for (const end = performance.now() + 10; warm && performance.now() < end;) heat();
      if (warm) return setTimeout(begin);
      live = true; measure(); if (water.worn) water.wear(water.worn); draw(0); canvas.style.opacity = 1;
      calm ? still() : move();
    };
    requestAnimationFrame(() => setTimeout(begin));
    function move() {
      const aim = e => { mouse.x = e.pageX; mouse.y = e.pageY; mouse.on = e.pointerType === 'mouse'; };
      const drip = (x, y, force) => { if (drops.length > 7) drops.shift(); drops.push({ x, y, age: 0, force }); };
      addEventListener('pointermove', e => { if (e.clientX || e.clientY) aim(e); }, { passive: true });
      addEventListener('pointerdown', e => drip(e.pageX, e.pageY, 1.5), { passive: true });
      doc.addEventListener('pointerleave', () => { mouse.on = false; });
      // Twelve slow frames in a row mean this computer has no graphics chip to spare. A hidden tab's long gap isn't one.
      // Before that, two dozen lagging ones make the picture coarser.
      let slow = 0, lag = 0;
      requestAnimationFrame(function frame(now) {
        if (!live) return;
        // A very fast screen gets every other frame, which looks the same here.
        const gap = now - last; if (gap < 10) return requestAnimationFrame(frame);
        last = now; slow = gap > 1000 ? 0 : gap > 100 ? slow + 1 : 0; lag = gap > 1000 ? 0 : gap > 28 ? lag + 1 : 0;
        if (slow > 11) return still();
        if (lag > 23 && budget > 2e6) { budget = 1.6e6; measure(); }
        draw(clamp(gap / 1000, 0, .05)); requestAnimationFrame(frame);
      });
    }
  }
  try { if (!gl) throw Error('No WebGL 2'); start(); } catch (e) { console.warn(e); doc.classList.add('still'); }
}
