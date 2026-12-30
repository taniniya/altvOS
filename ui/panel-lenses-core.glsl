// Shared Control Center Liquid Glass lens shader core for ES 3 and ES 2.
// Callers supply `field`, `blur`, and define `texture` on ES 2.
#include "liquid-glass.glsl"
const vec2 extent = vec2(5.6, 6.4);

vec4 evalPanelLensShape(vec2 uv, vec4 rect, float mode, out vec2 local, out vec2 normal, out float d) {
    bool power = mode > 1.5 && mode < 2.5;
    vec2 halfSize = rect.zw * 0.5;
    float radius = halfSize.y * (power ? 0.60 : 1.0);
    local = (uv - 0.5) * rect.zw;
    vec2 q = abs(local) - (halfSize - radius);
    vec2 v = max(q, 0.0);
    float dist = length(v);
#if __VERSION__ >= 300
    normal = v / max(dist, 0.00001);
    if (power && dist > 0.0) {
        vec2 g = pow(v / radius, vec2(1.45));
        dist = radius * pow(dot(g, v / radius), 1.0 / 2.45);
        normal = normalize(g);
    }
#else
    normal = dist > 0.0001 ? v / dist : step(q.yx, q.xy);
    if (power && dist > 0.001) {
        vec2 g = pow(v / radius, vec2(1.45));
        dist = radius * pow(dot(g, v / radius), 1.0 / 2.45);
        normal = g / max(length(g), 0.0001);
    }
#endif
    normal *= sign(local);
    d = radius - dist - min(max(q.x, q.y), 0.0);
    return vec4(halfSize, radius, dist);
}

vec4 evalPanelLensColor(vec2 pos, vec4 rect, vec4 material, vec2 normal, float d, float coverage) {
    bool tab = material.x > 3.5 && material.x < 4.5;
    float distanceRatio = max(d, 0.0) / rect.w;
    float slope = glassSlope(distanceRatio);
    float bend = slope * slope;
    vec2 p = pos - normal * rect.w * glassOffset(slope);
    vec2 pUv = clamp(p / extent, vec2(0.0), vec2(1.0));
    vec3 soft = texture(blur, pUv).rgb * (1.0 / 0.92);
#if __VERSION__ >= 300
    vec3 crisp = textureLod(field, pUv, 0.45 * (1.0 - slope)).rgb;
#else
    vec3 crisp = texture(field, pUv, 0.45 * (1.0 - slope)).rgb;
#endif
    vec3 transmitted = mix(soft, crisp, slope * (tab ? 0.80 : 0.46));
    vec3 glass = transmitted * 0.88 + vec3(0.036, 0.042, 0.049);
    if (slope > 0.0) {
        float dx = (material.z - pos.x) / extent.x;
        float focusGlow = exp2(-86.0 * dx * dx) * material.y;
        vec2 inward = -normal;
        vec2 lightDir = normalize(vec2(dx + 0.34, 0.52 + 0.18 * (rect.y / 9.0)));
        float facing = dot(inward, lightDir);
        float spec = facing * facing;
        float rim = 1.0 - smoothstep(0.002, 0.015, distanceRatio);
        glass += bend * (0.046 + 0.040 * facing + 0.062 * focusGlow);
        glass += rim * (0.16 + 0.30 * spec * spec + 0.18 * focusGlow) * (0.80 + 0.20 * facing);
    }
    return vec4(clamp(glass, 0.0, 1.0), coverage * (0.76 + 0.24 * slope));
}
