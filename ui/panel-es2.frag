#version 100
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying mediump vec2 uv;
uniform sampler2D field;
uniform sampler2D blur;
uniform vec4 rect;     // (x, y, w, h) in launcher units within the 5.6 x 6.4 crop
uniform vec4 material; // (mode: 1 button, 2 power, 4 tab, 5 list; focus; light_x; light_y)
const vec2 extent = vec2(5.6, 6.4);

void main() {
    vec2 pos = rect.xy + uv * rect.zw;
    bool power = material.x > 1.5 && material.x < 2.5;
    bool tab = material.x > 3.5 && material.x < 4.5;
    vec2 halfSize = rect.zw * 0.5;
    float radius = halfSize.y * (power ? 0.60 : 1.0);
    vec2 local = (uv - 0.5) * rect.zw;
    vec2 q = abs(local) - (halfSize - radius);
    vec2 v = max(q, 0.0);
    float dist = length(v);
    vec2 normal = dist > 0.0001 ? v / dist : step(q.yx, q.xy);
    if (power && dist > 0.001) {
        vec2 g = pow(v / radius, vec2(1.45));
        dist = radius * pow(dot(g, v / radius), 1.0 / 2.45);
        normal = g / max(length(g), 0.0001);
    }
    normal *= sign(local);
    float d = radius - dist - min(max(q.x, q.y), 0.0);
    const float aa = 0.0085;
    float coverage = smoothstep(-aa * 0.65, aa * 0.65, d);
    if (coverage <= 0.0) discard;

    float distanceRatio = max(d, 0.0) / rect.w;
    float slope = clamp(1.0 - distanceRatio / 0.145, 0.0, 1.0);
    float bend = slope * slope;
    vec2 p = pos - normal * rect.w * (0.183 * bend);
    vec2 pUv = clamp(p / extent, vec2(0.0), vec2(1.0));
    vec3 soft = texture2D(blur, pUv).rgb * (1.0 / 0.92);
    vec3 crisp = texture2D(field, pUv, 0.45 * (1.0 - slope)).rgb;
    vec3 transmitted = mix(soft, crisp, slope * (tab ? 0.80 : 0.46));

    // Unified tvOS 27 Liquid Glass body over the blurred backdrop.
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
    gl_FragColor = vec4(clamp(glass, 0.0, 1.0), coverage * (0.76 + 0.24 * slope));
}
