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
#include "popover-glass-core.glsl"

void main() {
    color = evalPopoverGlass(uv, rect, vec4(0.0, 0.0, 1.0, 1.0), params);
}
