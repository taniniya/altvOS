// Shared Liquid Glass floating capsule shader core for ES 3 and ES 2.
// Callers supply `blurTex`, `rawTex`, and define `texture` on ES 2.
vec4 evalPopoverGlass(vec2 uv, vec4 rect, vec4 patchRect, vec4 params) {
    float aspect = max(params.x, 0.1);
    float radius = min(params.y, min(aspect * 0.5, 0.5));
    float isLight = params.z;

    vec2 halfSize = vec2(aspect * 0.5, 0.5);
    vec2 local = (uv - 0.5) * vec2(aspect, 1.0);
    vec2 q = abs(local) - (halfSize - radius);
    vec2 v = max(q, 0.0);
    float dist = length(v);
#if __VERSION__ >= 300
    vec2 outward = dist > 1e-6 ? v / dist : (q.x > q.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
#else
    vec2 outward = dist > 0.0001 ? v / dist : (q.x > q.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
#endif
    outward *= mix(vec2(-1.0), vec2(1.0), step(vec2(0.0), local));
    float d = radius - dist - min(max(q.x, q.y), 0.0);

#if __VERSION__ >= 300
    float aa = max(fwidth(d), 0.002);
#else
    float aa = max(params.w * 1.35, 0.002);
#endif
    float coverage = smoothstep(-0.5 * aa, 0.5 * aa, d);
    if (coverage <= 0.0) {
        return vec4(0.0);
    }

    // Bevel spans the ~17px outer glass gutter around the white focus pill.
    float bevel = radius * 0.34;
    float slope = clamp(1.0 - max(d, 0.0) / max(bevel, 0.0001), 0.0, 1.0);
    vec2 screenP = rect.xy + uv * rect.zw;
    if (slope > 0.0) {
        float u = clamp(1.0 - slope, 0.0, 1.0);
        float wave = u * (slope * slope) * 6.75;
        vec2 scale = rect.zw / vec2(aspect, 1.0);
        vec2 inward = -outward;
        screenP += inward * scale * (radius * 0.16 * wave);
    }

    // Map top-down screenP into the captured GL bottom-up texture (or patch).
#if __VERSION__ >= 300
    vec2 texUv = clamp(vec2(screenP.x, 1.0 - screenP.y), vec2(0.002), vec2(0.998));
#else
    vec2 patchUv = (screenP - patchRect.xy) / max(patchRect.zw, vec2(0.0001));
    vec2 texUv = clamp(vec2(patchUv.x, 1.0 - patchUv.y), vec2(0.008), vec2(0.992));
#endif
    vec3 soft = texture(blurTex, texUv).rgb;
    vec3 base = soft;
    if (slope > 0.0) {
        vec3 crisp = texture(rawTex, texUv).rgb;
        base = mix(soft, crisp, pow(slope, 1.35) * 0.52);
    }

    float luma = dot(base, vec3(0.299, 0.587, 0.114));
    // Tame bright tiles and saturated artwork while preserving wallpaper color.
    vec3 vivid = mix(vec3(luma), base, 1.10);
    float peak = max(max(base.r, base.g), base.b);
    float gain = mix(0.68, 0.34, smoothstep(0.10, 0.94, mix(luma, peak, 0.50)));
    vec3 darkGlass = clamp(vivid * gain + vec3(0.008, 0.011, 0.018), 0.0, 1.0);
    vec3 lightGlass = mix(vivid, vec3(0.94, 0.95, 0.98), 0.44);
    vec3 col = mix(darkGlass, lightGlass, isLight);

    if (slope > 0.0) {
        float bend = slope * slope;
        float topBias = clamp(-outward.y * 0.5 + 0.5, 0.0, 1.0);
        float sideBias = abs(outward.x);
        float cornerSpec = pow(abs(dot(outward, normalize(vec2(0.64, 0.77)))), 2.0);
        float rim = 1.0 - smoothstep(0.0, 0.048 * radius, d);
        vec3 rimTint = mix(vec3(0.86, 0.91, 1.0), clamp(vivid * 1.55 + 0.12, 0.0, 1.30), 0.56);
        col += rimTint * (bend * (0.012 + 0.050 * luma + 0.022 * topBias + 0.016 * sideBias));
        float rimStrength = (0.11 + 0.15 * topBias + 0.16 * cornerSpec + 0.08 * luma);
        col += mix(rimTint, vec3(1.0), isLight * 0.6) * (rim * mix(rimStrength, 0.38, isLight));
    }

    return vec4(clamp(col, 0.0, 1.0), coverage);
}
