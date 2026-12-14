// @name Battery
// @author Seventh
// @description A zooming feedback tunnel: each frame falls into the next.
gleam.visualizer({
  setup(f) {
    this.ctx = f.canvas.getContext("2d");
    this.buf = document.createElement("canvas");
    this.buf.width = f.canvas.width; this.buf.height = f.canvas.height;
    this.b = this.buf.getContext("2d");
    this.rot = 0; this.hue = 0; this.zoomBeat = 0;
  },
  resize(f) { this.setup(f); },
  draw(f) {
    const c = this.ctx, w = f.canvas.width, h = f.canvas.height, d = f.dpr;
    if (this.buf.width !== w || this.buf.height !== h) this.setup(f);
    // feed the last frame back in, slightly zoomed and turned
    this.b.drawImage(f.canvas, 0, 0);
    this.zoomBeat = f.beat ? 0.06 : this.zoomBeat * 0.9;
    this.rot += 0.004 + f.level * 0.02;
    const z = 1.025 + f.level * 0.03 + this.zoomBeat;
    c.fillStyle = "rgba(0,0,0,0.12)";
    c.fillRect(0, 0, w, h);
    c.save();
    c.translate(w / 2, h / 2);
    c.rotate(Math.sin(this.rot) * 0.03);
    c.scale(z, z);
    c.globalAlpha = 0.92;
    c.drawImage(this.buf, -w / 2, -h / 2);
    c.restore();
    c.globalAlpha = 1;
    // a waveform ring at the centre
    this.hue = (this.hue + 1.2 + (f.beat ? 40 : 0)) % 360;
    const R = Math.min(w, h) * (0.12 + f.level * 0.1);
    c.beginPath();
    for (let i = 0; i <= 128; i++) {
      const a = (i / 128) * Math.PI * 2;
      const v = f.wave[Math.floor((i % 128) * (f.wave.length / 128))] || 0;
      const r = R * (1 + v * 0.6);
      const x = w / 2 + Math.cos(a) * r, y = h / 2 + Math.sin(a) * r;
      i ? c.lineTo(x, y) : c.moveTo(x, y);
    }
    c.strokeStyle = `hsl(${this.hue}, 100%, 65%)`;
    c.lineWidth = 2.5 * d;
    c.stroke();
  },
});
