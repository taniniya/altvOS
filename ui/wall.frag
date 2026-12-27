#version 300 es
precision highp float;
uniform sampler2D artwork;
uniform sampler2D softArtwork;
// Sharp and soft contributions, plus the strength of the dimming colour.
// The weights are constant across the whole screen.
uniform vec3 layer;
uniform vec3 dimColor;
in vec2 uv;
out vec4 color;

void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec3 rgb = dimColor * layer.z;
    if (layer.x > 0.) rgb += texture(artwork, p).rgb * layer.x;
    if (layer.y > 0.) rgb += texture(softArtwork, p).rgb * layer.y;
    color = vec4(rgb, 1.);
}
