#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
uniform sampler2D field;
uniform sampler2D blur;
// All geometry is in launcher units (one ninth of the screen height).
uniform vec4 box;
uniform float shift;
uniform vec4 material; // mode: button (1), power (2), clock (3), list (5); focus; light x/y
#include "liquid-glass.glsl"
const vec2 extent = vec2(5.6, 6.4);

void main() {
    vec2 pos = box.xy + uv * box.zw;
    float mode = material.x;
    bool clockFace = mode == 3.;
    bool power = mode == 2.;
    vec2 halfSize = box.zw * 0.5;
    float radius = halfSize.y * (power ? 0.60 : 1.);
    vec2 local = (uv - 0.5) * box.zw;
    vec2 q = abs(local) - (halfSize - radius);
    vec2 v = max(q, 0.);
    float dist = length(v);
    vec2 normal = v / max(dist, 0.00001);
    if (power && dist > 0.) {
        vec2 g = pow(v / radius, vec2(1.45));
        dist = radius * pow(dot(g, v / radius), 1. / 2.45);
        normal = normalize(g);
    }
    normal *= sign(local);
    float d = radius - dist - min(max(q.x, q.y), 0.);
    float aa = max(fwidth(d), 0.006);
    float coverage = smoothstep(-aa * .63, aa * .63, d);
    if (coverage <= 0. && !clockFace) discard;

    if (!clockFace) {
        float distanceRatio = max(d, 0.) / box.w;
        float slope = glassSlope(distanceRatio);
        float bend = slope * slope;
        vec2 p = pos - normal * box.w * glassOffset(slope);
        vec2 pUv = clamp(p / extent, vec2(0.), vec2(1.));
        vec3 soft = texture(blur, pUv).rgb * (1.0 / 0.92);
        vec3 crisp = textureLod(field, pUv, 0.45 * (1. - slope)).rgb;
        vec3 transmitted = mix(soft, crisp, slope * 0.46);
        vec3 glass = transmitted * 0.88 + vec3(0.036, 0.042, 0.049);
        if (slope > 0.) {
            float dx = (material.z - pos.x) / extent.x;
            float focusGlow = exp2(-86. * dx * dx) * material.y;
            vec2 inward = -normal;
            vec2 lightDir = normalize(vec2(dx + 0.34, 0.52 + 0.18 * (box.y / 9.)));
            float facing = dot(inward, lightDir);
            float spec = facing * facing;
            float rim = 1. - smoothstep(0.002, 0.015, distanceRatio);
            glass += bend * (0.046 + 0.040 * facing + 0.062 * focusGlow);
            glass += rim * (0.16 + 0.30 * spec * spec + 0.18 * focusGlow) * (0.80 + 0.20 * facing);
        }
        color = vec4(clamp(glass, 0., 1.), coverage * (0.76 + 0.24 * slope));
        return;
    }

    // The standalone home clock retains its existing appearance.
    float depth = min(.125, box.w * .17);
    float bevel = 1. - smoothstep(0., depth, d);
    float lip = 1. - smoothstep(.002, max(.021, aa * 1.65), d);
    float focus = material.y;
    vec2 point = pos + vec2(shift, 0.);
    vec2 bent = point - local * .044 - normal * bevel * min(.102, depth) * (.9 + .1 * focus);
    float lod = 1. - bevel;
    vec3 transmitted = textureLod(field, bent / extent, lod).rgb;
    float luma = dot(transmitted, vec3(.213, .715, .072));
    vec3 c = mix(vec3(luma), transmitted, .92) * (.80 - .40 * smoothstep(.15, .83, luma));
    c += vec3(.105, .116, .13) + .026 * (.5 - uv.y);
    if (bevel > 0. || lip > 0.) {
        vec2 incident = normalize(vec2(-0.56, -0.87) + 0.085 * (material.zw - pos));
        float light = dot(normal, incident);
        c += bevel * (light * .056 + .033 + .02 * focus);
        float square = light * light;
        float glint = square * square * abs(light);
        if (lip > 0.) {
            vec3 reflection = textureLod(field, (pos + vec2(shift, 0.) + normal * depth * 0.65) / extent, 0.7).rgb;
            c += lip * ((.10 + .32 * glint) * (.78 + .36 * light) + reflection * .18);
        }
        c += (1. - lip) * bevel * glint * .054;
    }
    c = mix(c, vec3(0.985), focus * .89);
    color = vec4(clamp(c, 0., 1.), coverage);
}
