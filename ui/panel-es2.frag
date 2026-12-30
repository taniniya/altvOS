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
#define texture texture2D
#include "panel-lenses-core.glsl"

void main() {
    vec2 pos = rect.xy + uv * rect.zw;
    vec2 local;
    vec2 normal;
    float d;
    evalPanelLensShape(uv, rect, material.x, local, normal, d);
    const float aa = 0.0085;
    float coverage = smoothstep(-aa * 0.65, aa * 0.65, d);
    if (coverage <= 0.0) discard;
    gl_FragColor = evalPanelLensColor(pos, rect, material, normal, d, coverage);
}
