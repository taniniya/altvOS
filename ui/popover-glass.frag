#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
uniform sampler2D blurTex;
uniform sampler2D rawTex;
// Normalized top-down screen rect of the live unfurling capsule: (x, y, w, h) in 0..1.
uniform vec4 rect;
// (aspect = w_px/h_px, radius_norm = r_px/h_px, is_light, 0.0)
uniform vec4 params;

void main() {
    float aspect = max(params.x, 0.1);
    float radius = min(params.y, min(aspect * 0.5, 0.5));
    float isLight = params.z;

    vec2 halfSize = vec2(aspect * 0.5, 0.5);
    vec2 local = (uv - 0.5) * vec2(aspect, 1.0);
    vec2 q = abs(local) - (halfSize - radius);
    vec2 v = max(q, 0.0);
    float dist = length(v);
    vec2 outward = dist > 1e-6 ? v / dist : (q.x > q.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
    outward *= mix(vec2(-1.0), vec2(1.0), step(vec2(0.0), local));
    float d = radius - dist - min(max(q.x, q.y), 0.0);

    float aa = max(fwidth(d), 0.002);
    float coverage = smoothstep(-0.5 * aa, 0.5 * aa, d);
    if (coverage <= 0.0) {
        color = vec4(0.0);
        return;
    }

    // Bevel spans the ~17px outer glass gutter around the white focus pill.
    float bevel = radius * 0.34;
    float slope = clamp(1.0 - max(d, 0.0) / max(bevel, 1e-4), 0.0, 1.0);
    vec2 baseScreen = rect.xy + uv * rect.zw;
    vec2 refractedScreen = baseScreen;
    if (slope > 0.0) {
        float u = clamp(1.0 - slope, 0.0, 1.0);
        float wave = u * (slope * slope) * 6.75;
        vec2 scale = rect.zw / vec2(aspect, 1.0);
        vec2 inward = -outward;
        refractedScreen += inward * scale * (radius * 0.16 * wave);
    }

    // Captured textures use GL bottom-up orientation -> flip Y once here.
    vec2 softUv = clamp(vec2(refractedScreen.x, 1.0 - refractedScreen.y), vec2(0.002), vec2(0.998));
    vec3 soft = texture(blurTex, softUv).rgb;
    vec3 base = soft;
    if (slope > 0.0) {
        // Blend sharper refracted edge detail along the curved meniscus (like tvOS 27).
        vec3 crisp = texture(rawTex, softUv).rgb;
        base = mix(soft, crisp, pow(slope, 1.35) * 0.52);
    }

    float luma = dot(base, vec3(0.299, 0.587, 0.114));
    // Tame bright tiles and saturated artwork while preserving the color
    // of the wallpaper. The source was captured before dimming the grid.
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
        // Crisp 1px tinted optical glass lip (no thick chalky white CSS border).
        vec3 rimTint = mix(vec3(0.86, 0.91, 1.0), clamp(vivid * 1.55 + 0.12, 0.0, 1.30), 0.56);
        col += rimTint * (bend * (0.012 + 0.050 * luma + 0.022 * topBias + 0.016 * sideBias));
        float rimStrength = (0.11 + 0.15 * topBias + 0.16 * cornerSpec + 0.08 * luma);
        col += mix(rimTint, vec3(1.0), isLight * 0.6) * (rim * mix(rimStrength, 0.38, isLight));
    }

    color = vec4(clamp(col, 0.0, 1.0), coverage);
}
