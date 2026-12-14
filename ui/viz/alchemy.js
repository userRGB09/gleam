// @name Alchemy
// @author Seventh
// @description Mirrored ribbons of light that swirl and change color with the music.
gleam.visualizer({
  setup(f) { this.ctx = f.canvas.getContext("2d"); this.t = 0; this.hue = Math.random() * 360; this.mode = 0; this.modeT = 0; },
  draw(f) {
    const c = this.ctx, w = f.canvas.width, h = f.canvas.height, d = f.dpr;
    c.fillStyle = "rgba(0,0,0,0.08)";
    c.fillRect(0, 0, w, h);
    const lvl = f.level, bass = (f.bands[1] + f.bands[2] + f.bands[3]) / 3;
    this.t += 0.006 + lvl * 0.03;
    this.hue = (this.hue + 0.3 + (f.beat ? 25 : 0)) % 360;
    if (f.time - this.modeT > 14) { this.mode = (this.mode + 1) % 3; this.modeT = f.time; }
    const arms = [6, 8, 5][this.mode];
    c.save();
    c.translate(w / 2, h / 2);
    c.globalCompositeOperation = "lighter";
    for (let a = 0; a < arms; a++) {
      c.rotate((Math.PI * 2) / arms);
      for (const mirror of [1, -1]) {
        c.beginPath();
        for (let i = 0; i < 64; i++) {
          const b = f.bands[i] || 0;
          const r = (i / 64) * Math.min(w, h) * (0.45 + bass * 0.25);
          const ang = mirror * (Math.sin(this.t * 2 + i * 0.12) * (0.5 + b) + i * 0.02 * Math.cos(this.t));
          const x = Math.cos(ang) * r, y = Math.sin(ang) * r;
          i ? c.lineTo(x, y) : c.moveTo(x, y);
        }
        c.strokeStyle = `hsla(${(this.hue + a * 18) % 360}, 90%, ${45 + lvl * 30}%, 0.55)`;
        c.lineWidth = (1 + lvl * 4) * d;
        c.stroke();
      }
    }
    c.restore();
    if (f.beat) {
      c.fillStyle = `hsla(${this.hue}, 100%, 70%, 0.08)`;
      c.fillRect(0, 0, w, h);
    }
  },
});
