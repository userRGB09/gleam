// Bass Stars: a starfield that jumps to warp speed on every beat.
float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    vec3 col = vec3(0.0);
    float speed = 0.15 + 1.6 * gleamBass + 1.2 * gleamBeat;
    for (int layer = 0; layer < 4; layer++) {
        float depth = fract(float(layer) * 0.25 + iTime * speed * 0.25);
        float scale = mix(18.0, 0.6, depth);
        vec2 g = uv * scale;
        vec2 id = floor(g);
        vec2 f = fract(g) - 0.5;
        float h = hash(id + float(layer) * 17.0);
        vec2 off = vec2(hash(id + 3.1), hash(id + 7.7)) - 0.5;
        float d = length(f - off * 0.7);
        float star = smoothstep(0.08, 0.0, d) * step(0.75, h);
        col += star * depth * mix(vec3(0.7, 0.8, 1.0), vec3(1.0, 0.6, 0.3), h);
    }
    col += vec3(0.25, 0.1, 0.4) * gleamBeat * 0.3 * (1.0 - length(uv));
    fragColor = vec4(col, 1.0);
}
