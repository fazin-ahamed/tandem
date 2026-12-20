/* SPDX-License-Identifier: AGPL-3.0-only */
// The hero: the Tandem mark in green glass.
// Step away and it does what the favicon does: the rings pull apart and the holes squint shut. Come back, it springs together.
// Loaded as a module from the page head; three.js is vendored under assets/three/ (MIT, r184).
const stage = document.querySelector('.stage'), hero = document.querySelector('.hero'), slot = document.querySelector('.mark-slot');
const probe = stage && document.createElement('canvas').getContext('webgl2');
if (probe) start().catch(() => {});

async function start() {
  const T = await import('./assets/three/three.module.min.js');
  const { RoomEnvironment } = await import('./assets/three/RoomEnvironment.js');
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const fine = matchMedia('(hover: hover) and (pointer: fine)').matches;

  const renderer = new T.WebGLRenderer({ antialias: true, powerPreference: 'high-performance' });
  renderer.setPixelRatio(Math.min(devicePixelRatio || 1, fine ? 2 : 1.5));
  renderer.toneMapping = T.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.3;
  const cv = renderer.domElement;
  stage.appendChild(cv);

  const scene = new T.Scene(), BG = new T.Color('#070707');
  scene.background = BG;
  const pmrem = new T.PMREMGenerator(renderer);
  scene.environment = pmrem.fromScene(new RoomEnvironment(), .04).texture;
  scene.environmentRotation.set(.3, 2.2, 0);   // keep the room's bright panel from sitting behind the camera
  const camera = new T.PerspectiveCamera(28, 1, .1, 100);
  camera.position.set(0, 0, 14);

  // behind the glass: a hairline grid for it to bend
  const paint = document.createElement('canvas');
  paint.width = 2048; paint.height = 1280;
  const g = paint.getContext('2d');
  g.fillStyle = '#070707'; g.fillRect(0, 0, 2048, 1280);
  g.strokeStyle = 'rgba(255,255,255,.045)'; g.lineWidth = 2;
  for (let x = 0; x <= 2048; x += 64) { g.beginPath(); g.moveTo(x, 0); g.lineTo(x, 1280); g.stroke(); }
  for (let y = 0; y <= 1280; y += 64) { g.beginPath(); g.moveTo(0, y); g.lineTo(2048, y); g.stroke(); }
  const fade = g.createRadialGradient(1024, 640, 120, 1024, 640, 980);
  fade.addColorStop(0, 'rgba(7,7,7,0)'); fade.addColorStop(1, 'rgba(7,7,7,1)');
  g.fillStyle = fade; g.fillRect(0, 0, 2048, 1280);
  const tex = new T.CanvasTexture(paint);
  tex.colorSpace = T.SRGBColorSpace;
  const back = new T.Mesh(new T.PlaneGeometry(1, 1), new T.MeshBasicMaterial({ map: tex, toneMapped: false }));
  scene.add(back);

  // the mark, built from the same lines and arcs as site/assets/mark.svg (y flipped); k pulls the rings apart, z squints
  const shape = (k, z) => {
    const s = new T.Shape(), up = k, dn = -k;
    s.moveTo(14.5, -2 + up); s.lineTo(17.5, -2 + up);
    s.absarc(17.5, -7.5 + up, 5.5, Math.PI / 2, -Math.PI / 2, true);
    s.lineTo(16, -13 + up); s.absarc(16, -14 + up, 1, Math.PI / 2, Math.PI, false);
    s.lineTo(15, -16.5 + dn); s.absarc(9.5, -16.5 + dn, 5.5, 0, -Math.PI / 2, true);
    s.lineTo(6.5, -22 + dn); s.absarc(6.5, -16.5 + dn, 5.5, -Math.PI / 2, Math.PI / 2, true);
    s.lineTo(8, -11 + dn); s.absarc(8, -10 + dn, 1, -Math.PI / 2, 0, false);
    s.lineTo(9, -7.5 + up); s.absarc(14.5, -7.5 + up, 5.5, Math.PI, Math.PI / 2, true);
    const ry = 2.3 - 1.75 * z;
    [[17.5, -7.5 + up], [6.5, -16.5 + dn]].forEach(([x, y]) => { const h = new T.Path(); h.absellipse(x, y, 2.3, ry, 0, Math.PI * 2, true); s.holes.push(h); });
    return s;
  };
  const build = (k, z) => {
    const geo = new T.ExtrudeGeometry(shape(k, z), { depth: 2.4, curveSegments: 40, bevelEnabled: true, bevelThickness: .9, bevelSize: .7, bevelSegments: 10 });
    geo.translate(-12, 12, -1.2);
    return geo;
  };
  const glass = new T.MeshPhysicalMaterial({
    color: '#ffffff', transmission: 1, thickness: 1.3, roughness: .18, ior: 1.45, dispersion: .4,
    attenuationColor: '#7dffb5', attenuationDistance: 11, clearcoat: 1, clearcoatRoughness: .05, specularIntensity: 1, envMapIntensity: 1.4,
    iridescence: .35, iridescenceIOR: 1.3, emissive: '#2fcf79', emissiveIntensity: .5,
  });
  const mark = new T.Mesh(build(0, 0), glass);
  const rig = new T.Group(); rig.add(mark); scene.add(rig);
  const key = new T.DirectionalLight('#ffffff', 1.6); key.position.set(-4, 6, 8); scene.add(key);
  const rim = new T.PointLight('#4ade80', 60, 30); rim.position.set(3, -2, -4); scene.add(rim);
  const spec = new T.SpotLight('#ffffff', 90, 40, .5, .6); spec.position.set(6, 9, 6); scene.add(spec);

  // fit: the mark fills its column
  let W = 1, H = 1, size = 1;
  const layout = () => {
    const hr = hero.getBoundingClientRect(), sr = slot.getBoundingClientRect();
    const px = Math.max(180, Math.min(500, sr.width * .82, sr.height * .9));
    const cx = sr.left - hr.left + sr.width / 2, cy = sr.top - hr.top + sr.height / 2;
    W = hr.width; H = hr.height;
    renderer.setSize(W, H, false);
    camera.aspect = W / H; camera.updateProjectionMatrix();
    const per = 2 * Math.tan(T.MathUtils.degToRad(camera.fov / 2)) * camera.position.z / H;   // world units per px at z = 0
    size = px * per / 24;
    rig.scale.setScalar(size);
    rig.position.set((cx - W / 2) * per, (H / 2 - cy) * per, 0);
    const span = Math.max(W, H * 1.6) * per * 1.25 * (camera.position.z + 6) / camera.position.z;
    back.scale.set(span, span * 1280 / 2048, 1);
    back.position.set(rig.position.x * 1.4, rig.position.y * 1.4, -6);
  };

  // away: the page script toggles body.away after three idle seconds
  let warm = 3, k = 0, v = 0, kBuilt = 0, px = 0, py = 0, ex = 0, ey = 0, last = performance.now(), run = false, raf = 0, shown = false;
  if (fine) addEventListener('pointermove', e => { px = e.clientX / innerWidth - .5; py = e.clientY / innerHeight - .5; }, { passive: true });
  const frame = now => {
    raf = 0;
    const dt = Math.min(.05, (now - last) / 1000); last = now;
    const away = document.body.classList.contains('away'), target = away ? 1 : 0;
    if (reduce) k = target;
    else { const [stiff, damp] = away ? [26, 10] : [190, 13]; v += ((target - k) * stiff - v * damp) * dt; k += v * dt; }
    if (Math.abs(k - kBuilt) > .004) { mark.geometry.dispose(); mark.geometry = build(1.4 * k, Math.min(1, Math.max(0, k))); kBuilt = k; }
    const t = reduce ? 0 : now / 1000;
    ex += (px - ex) * .04; ey += (py - ey) * .04;
    rig.rotation.set(-.2 + Math.sin(t * .5) * .05 + ey * .25, .38 + Math.sin(t * .32) * .3 + ex * .4, .08 + Math.sin(t * .27) * .03);
    rig.position.z = Math.sin(t * .6) * .15;
    glass.attenuationDistance = 7 + k * 8;
    renderer.render(scene, camera);
    if (!shown) { shown = true; stage.classList.add('on'); hero.classList.add('gl'); }
    if (run && (!reduce || warm-- > 0 || Math.abs(target - k) > .001)) raf = requestAnimationFrame(frame);
  };
  const kick = () => { if (!raf) { last = performance.now(); raf = requestAnimationFrame(frame); } };
  new ResizeObserver(() => { layout(); kick(); }).observe(hero);
  new IntersectionObserver(([e]) => { run = e.isIntersecting; if (run) kick(); }).observe(hero);
  if (reduce) new MutationObserver(() => { warm = 2; kick(); }).observe(document.body, { attributes: true, attributeFilter: ['class'] });
  cv.addEventListener('webglcontextlost', e => { e.preventDefault(); run = false; stage.classList.remove('on'); hero.classList.remove('gl'); });
  layout();
}
