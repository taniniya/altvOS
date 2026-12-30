#version 300 es
precision mediump float;
in vec2 uv;
out vec4 color;
uniform sampler2D source;
uniform vec4 step_dir; // (dx, dy, 0, pass: 0 horizontal, 1 vertical+mask)
uniform vec4 mask;     // (left_inner, bottom_inner, feather_x, feather_y) in launcher units
#include "panel-blur-core.glsl"

void main() {
    color = evalPanelBlur();
}
