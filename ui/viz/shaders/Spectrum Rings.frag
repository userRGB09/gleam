// Spectrum Rings: every ring is a band of the spectrum, low in the middle.
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    float r = length(uv) * 1.6;
    float band = clamp(r, 0.0, 1.0);
    float level = texture(iChannel0, vec2(band * band, 0.25)).x;
    float ring = fract(r * 24.0);
    float on = step(ring, 0.6) * step(fract(atan(uv.y, uv.x) / 6.2831 * 64.0 + iTime * 0.05), level);
    vec3 hue = 0.5 + 0.5 * cos(6.2831 * (band + vec3(0.0, 0.33, 0.67)) + iTime * 0.3);
    vec3 col = hue * on * (0.4 + level) + hue * 0.06 * level;
    col += vec3(1.0) * gleamBeat * 0.08 * smoothstep(0.3, 0.0, r);
    fragColor = vec4(col, 1.0);
}
