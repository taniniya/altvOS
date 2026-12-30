#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D source;
uniform vec2 step_dir;
#define texture texture2D
#include "menu-blur-core.glsl"

void main() {
    gl_FragColor = evalMenuBlur();
}
