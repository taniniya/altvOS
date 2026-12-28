#version 100
#ifdef GL_OES_standard_derivatives
#extension GL_OES_standard_derivatives : enable
#endif
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying mediump vec2 uv;
uniform sampler2D artwork;
uniform sampler2D softArtwork;
uniform vec3 lower;
uniform float wallDim;
uniform vec3 dimColor;

// Fold the unused gradient and entrance paths out of the wallpaper programs.
#if defined(DOCK_CLEAR) || defined(DOCK_SOFT)
const float entrance = 1.;
const vec4 scene = vec4(0., 0., 0., 1.);
#else
uniform float entrance;
uniform vec4 scene;
#endif
#ifdef DOCK_CLEAR
const vec2 layer = vec2(0.);
#else
uniform vec2 layer;
#endif

// GLES 2 borrows the same single-level RGB565 texture as Skia. The shared
// shader widens its four-tap footprint instead of requiring a mip chain.
#define texture texture2D
#define textureLod(s, coord, lod) texture2D(s, coord)
#include "glass.frag"

void main() {
    gl_FragColor = dockGlass();
}
