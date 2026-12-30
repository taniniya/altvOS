#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D source;
uniform vec4 step_dir; // (dx, dy, 0, pass: 0 horizontal, 1 vertical+mask)
uniform vec4 mask;     // (left_inner, bottom_inner, feather_x, feather_y) in launcher units
#define texture texture2D
#include "panel-blur-core.glsl"

void main() {
    gl_FragColor = evalPanelBlur();
}
