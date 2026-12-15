// Pulse Tunnel: rings rush toward you, pushed by the bass.
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    float r = length(uv);
    float a = atan(uv.y, uv.x);
    float bass = texture(iChannel0, vec2(0.03, 0.25)).x;
    float z = 0.35 / max(r, 0.02) + iTime * (1.2 + 2.5 * gleamBass);
    float rings = 0.5 + 0.5 * sin(z * 6.2831 + gleamBeat * 3.0);
    float spokes = 0.5 + 0.5 * cos(a * 8.0 + iTime * 0.6);
    float wave = texture(iChannel0, vec2(fract(a / 6.2831 + 0.5), 0.75)).x;
    vec3 col = mix(vec3(0.05, 0.1, 0.35), vec3(1.0, 0.45, 0.15), rings * spokes);
    col += vec3(0.6, 0.3, 1.0) * smoothstep(0.02, 0.0, abs(r - 0.25 - 0.2 * wave));
    col *= smoothstep(0.0, 0.25, r) * (0.6 + bass);
    fragColor = vec4(col, 1.0);
}
