#version 300 es
precision mediump float;
in vec2 uv;
out vec4 color;
uniform sampler2D source;
uniform vec2 step_dir;
#include "menu-blur-core.glsl"

void main() {
    color = evalMenuBlur();
}
