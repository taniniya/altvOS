#version 100
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying mediump vec2 uv;
uniform sampler2D artwork;
uniform float wallDim;

#ifdef WALL_CLEAR
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    gl_FragColor = vec4(texture2D(artwork, p).rgb * (1. - wallDim), 1.);
}
#elif defined(WALL_SLIDE_TAIL)
uniform vec2 wallOffset;
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    float x = 1. - abs(1. - abs(p.x - wallOffset.x));
    gl_FragColor = vec4(texture2D(artwork, vec2(x, p.y)).rgb * (1. - wallDim), 1.);
}
#elif defined(WALL_SLIDE_CROSS)
uniform sampler2D prevArtwork;
uniform vec2 prevMix;
uniform vec2 wallOffset;
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    float xCur = 1. - abs(1. - abs(p.x - wallOffset.x));
    float xPrev = 1. - abs(1. - abs(p.x - wallOffset.y));
    vec3 cur = texture2D(artwork, vec2(xCur, p.y)).rgb * (1. - wallDim);
    vec3 prev = texture2D(prevArtwork, vec2(xPrev, p.y)).rgb * (1. - prevMix.y);
    gl_FragColor = vec4(mix(cur, prev, prevMix.x), 1.);
}
#elif defined(WALL_SOFT_ONLY)
uniform sampler2D softArtwork;
uniform vec3 dimColor;
uniform vec2 layer; // x: softness (1.0), y: dimming
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec3 rgb = texture2D(softArtwork, p).rgb * (1. - wallDim);
    float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
    gl_FragColor = vec4(mix(rgb, dimColor, layer.y * veil), 1.);
}
#elif defined(WALL_SOFT_MIX)
uniform sampler2D softArtwork;
uniform vec3 dimColor;
uniform vec2 layer; // x: softness, y: dimming
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec3 sharp = texture2D(artwork, p).rgb;
    vec3 soft = texture2D(softArtwork, p).rgb;
    vec3 rgb = mix(sharp, soft, layer.x) * (1. - wallDim);
    float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
    gl_FragColor = vec4(mix(rgb, dimColor, layer.y * veil), 1.);
}
#else
uniform sampler2D softArtwork;
uniform sampler2D prevArtwork;
uniform sampler2D prevSoftArtwork;
uniform vec2 prevMix;
uniform vec2 wallOffset;
uniform vec3 lower;
uniform float entrance;
uniform vec4 scene;
uniform vec2 layer;
uniform vec3 dimColor;

#define texture texture2D
#include "backdrop-core.frag"

void main() {
    gl_FragColor = vec4(backgroundAt(vec2(uv.x, 1. - uv.y)), 1.);
}
#endif
