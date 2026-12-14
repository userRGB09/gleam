// @name Bars & Waves
// @author Seventh
// @description A classic spectrum with falling peaks, over a live waveform.
gleam.visualizer({
  setup(f) { this.ctx = f.canvas.getContext("2d"); this.peaks = new Array(64).fill(0); this.vel = new Array(64).fill(0); },
  draw(f) {
    const c = this.ctx, w = f.canvas.width, h = f.canvas.height, d = f.dpr;
    const g = c.createLinearGradient(0, 0, 0, h);
    g.addColorStop(0, "#05070d"); g.addColorStop(1, "#0d1424");
    c.fillStyle = g; c.fillRect(0, 0, w, h);
    const n = 48, gap = 3 * d, bw = (w - gap * (n + 1)) / n, base = h * 0.72;
    for (let i = 0; i < n; i++) {
      const v = Math.min(1, (f.bands[Math.floor((i * 64) / n)] || 0) * 1.15);
      const bh = v * base * 0.95;
      const x = gap + i * (bw + gap);
      const grad = c.createLinearGradient(0, base - bh, 0, base);
      grad.addColorStop(0, f.colors.light || "#ffd39a");
      grad.addColorStop(1, f.colors.accent || "#f7931e");
      c.fillStyle = grad;
      // segmented, like an old graphic equalizer
      const seg = 6 * d;
      for (let y = base - seg; y > base - bh; y -= seg + 2 * d) c.fillRect(x, y, bw, seg);
      if (bh > this.peaks[i]) { this.peaks[i] = bh; this.vel[i] = 0; }
      else { this.vel[i] += 0.35 * d; this.peaks[i] = Math.max(0, this.peaks[i] - this.vel[i]); }
      c.fillStyle = "#fff";
      c.fillRect(x, base - this.peaks[i] - 3 * d, bw, 2 * d);
      // reflection
      c.fillStyle = "rgba(255,255,255,0.06)";
      c.fillRect(x, base + 2 * d, bw, bh * 0.25);
    }
    c.beginPath();
    const wv = f.wave, mid = h * 0.86, amp = h * 0.1;
    for (let i = 0; i < wv.length; i++) {
      const x = (i / (wv.length - 1)) * w, y = mid + wv[i] * amp;
      i ? c.lineTo(x, y) : c.moveTo(x, y);
    }
    c.strokeStyle = "rgba(140,220,255,0.85)";
    c.lineWidth = 1.5 * d;
    c.shadowColor = "rgba(140,220,255,0.8)"; c.shadowBlur = 8 * d;
    c.stroke();
    c.shadowBlur = 0;
  },
});
