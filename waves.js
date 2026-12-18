// Port of the setup screen's seeded 3D simplex field.
const reduced = matchMedia("(prefers-reduced-motion: reduce)");
let paused = false;
document.querySelectorAll("canvas").forEach((canvas) => {
  const ctx = canvas.getContext("2d");
  const p = Array.from({ length: 256 }, (_, i) => i);
  let seed = 0x5eedf11cn;
  for (let i = 255; i; i--) {
    seed = BigInt.asUintN(
      64,
      seed * 6364136223846793005n + 1442695040888963407n,
    );
    const j = Number((seed >> 33n) % BigInt(i + 1));
    [p[i], p[j]] = [p[j], p[i]];
  }
  function noise(x, y, z) {
    const s = (x + y + z) / 3,
      i = Math.floor(x + s),
      j = Math.floor(y + s),
      k = Math.floor(z + s),
      t = (i + j + k) / 6;
    x += t - i;
    y += t - j;
    z += t - k;
    function corner(a, b, c) {
      const offset = (a + b + c) / 6,
        X = x - a + offset,
        Y = y - b + offset,
        Z = z - c + offset;
      const r = 0.6 - X * X - Y * Y - Z * Z;
      if (r <= 0) return 0;
      const h = p[(i + a + p[(j + b + p[(k + c) & 255]) & 255]) & 255] % 12;
      return (
        r *
        r *
        r *
        r *
        ((h & 1 ? -1 : 1) * (h < 8 ? X : Y) +
          (h & 2 ? -1 : 1) * (h < 4 ? Y : Z))
      );
    }
    const A = +(x >= y) + +(x >= z),
      B = +(y > x) + +(y >= z),
      C = 3 - A - B;
    return (
      32 *
      (corner(0, 0, 0) +
        corner(+(A === 2), +(B === 2), +(C === 2)) +
        corner(+(A > 0), +(B > 0), +(C > 0)) +
        corner(1, 1, 1))
    );
  }
  let visible = false,
    last = 0,
    time = 12;
  function draw() {
    const w = canvas.clientWidth,
      h = canvas.clientHeight,
      d = Math.min(devicePixelRatio, 2),
      m = Math.min(w, h);
    if (
      canvas.width !== Math.round(w * d) ||
      canvas.height !== Math.round(h * d)
    ) {
      canvas.width = Math.round(w * d);
      canvas.height = Math.round(h * d);
    }
    ctx.setTransform(d, 0, 0, d, 0, 0);
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = "#0b0b0c";
    const t = reduced.matches ? 12 : time;
    for (let x = 4.5; x < w; x += 9) {
      if (Math.abs(x - w / 2) < Math.min(w * 0.4, 320)) continue;
      for (let y = 4.5; y < h; y += 9) {
        const r =
          Math.min(
            1,
            1.6 *
              Math.abs(
                noise((x / m - 0.025 * t) * 1.8, (y / m) * 1.8, t * 0.07),
              ) **
                1.7,
          ) * 4.14;
        if (r < 0.45) continue;
        ctx.globalAlpha = 0.25 + (0.45 * r) / 4.14;
        ctx.beginPath();
        ctx.arc(x, y, r, 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }
  new IntersectionObserver(([e]) => (visible = e.isIntersecting)).observe(
    canvas,
  );
  new ResizeObserver(draw).observe(canvas);
  reduced.addEventListener("change", draw);
  setInterval(() => {
    const now = performance.now();
    if (
      !document.body.classList.contains("stopped") &&
      visible &&
      !document.hidden &&
      !paused &&
      !reduced.matches
    ) {
      time += Math.min(60, now - last) / 1000;
      draw();
    }
    last = now;
  }, 1000 / 24);
});
