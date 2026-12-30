#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
uniform sampler2D field;
uniform sampler2D blur;
// All geometry is in launcher units (one ninth of the screen height).
uniform vec4 box;
uniform float shift;
uniform vec4 material; // mode: button (1), power (2), clock (3), tab (4), list (5); focus; light x/y
#include "panel-lenses-core.glsl"

void main() {
    vec2 pos = box.xy + uv * box.zw;
    float mode = material.x;
    bool clockFace = mode == 3.;
    vec2 local;
    vec2 normal;
    float d;
    evalPanelLensShape(uv, box, mode, local, normal, d);
    float aa = max(fwidth(d), 0.006);
    float coverage = smoothstep(-aa * .63, aa * .63, d);
    if (coverage <= 0. && !clockFace) discard;

    if (!clockFace) {
        color = evalPanelLensColor(pos, box, material, normal, d, coverage);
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
