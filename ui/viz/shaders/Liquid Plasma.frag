// Liquid Plasma: slow colour that swirls faster as the music gets louder.
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy * 3.0;
    float t = iTime * (0.25 + 0.8 * gleamLevel);
    for (int i = 1; i < 6; i++) {
        float fi = float(i);
        uv.x += 0.6 / fi * sin(fi * uv.y + t + 0.3 * fi) + gleamMid * 0.2;
        uv.y += 0.6 / fi * cos(fi * uv.x + t + 0.5 * fi);
    }
    vec3 col = 0.5 + 0.5 * cos(vec3(0.0, 2.0, 4.0) + uv.xyx + t);
    col = mix(col, vec3(1.0, 0.85, 0.6), gleamTreble * 0.35);
    fragColor = vec4(col * (0.55 + 0.6 * gleamLevel), 1.0);
}
