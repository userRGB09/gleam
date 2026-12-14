// @name Ambience
// @author Seventh
// @description Slow, glowing currents that breathe with the music.
gleam.visualizer({
  setup(f) { this.ctx = f.canvas.getContext("2d"); this.p = 0; this.smooth = 0; },
  draw(f) {
    const c = this.ctx, w = f.canvas.width, h = f.canvas.height, d = f.dpr;
    this.smooth += (f.level - this.smooth) * 0.05;
    this.p += 0.004 + this.smooth * 0.02;
    c.fillStyle = "rgba(4,6,16,0.18)";
    c.fillRect(0, 0, w, h);
    c.globalCompositeOperation = "lighter";
    const layers = 7;
    for (let k = 0; k < layers; k++) {
      const hue = (200 + k * 22 + this.p * 40) % 360;
      const band = f.bands[4 + k * 7] || 0;
      c.beginPath();
      for (let x = 0; x <= w; x += 8 * d) {
        const u = x / w;
        const y = h * (0.3 + k * 0.07) +
          Math.sin(u * 6 + this.p * (1 + k * 0.3) + k) * h * (0.06 + band * 0.12) +
          Math.sin(u * 13 - this.p * 2 + k * 2) * h * 0.02;
        x ? c.lineTo(x, y) : c.moveTo(x, y);
      }
      c.strokeStyle = `hsla(${hue}, 80%, ${40 + band * 30}%, ${0.18 + band * 0.4})`;
      c.lineWidth = (10 + band * 30) * d;
      c.stroke();
    }
    c.globalCompositeOperation = "source-over";
  },
});
