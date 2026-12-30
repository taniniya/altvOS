#version 100
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying mediump vec2 uv;
uniform sampler2D blurTex;
uniform sampler2D rawTex;
// Normalized top-down screen rect of the live unfurling capsule: (x, y, w, h) in 0..1.
uniform vec4 rect;
// Normalized top-down screen rect of the captured 512x512 patch: (x, y, w, h) in 0..1.
uniform vec4 patchRect;
// (aspect = w_px/h_px, radius_norm = r_px/h_px, is_light, 1.0/glass_h_px)
uniform vec4 params;
#define texture texture2D
#include "popover-glass-core.glsl"

void main() {
    gl_FragColor = evalPopoverGlass(uv, rect, patchRect, params);
}
