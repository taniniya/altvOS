#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;

uniform sampler2D artwork;
uniform sampler2D softArtwork;
uniform vec3 lower;
uniform float wallDim;
uniform vec3 dimColor;

#if defined(DOCK_CLEAR) || defined(DOCK_SOFT) || defined(DOCK_LIFT) || defined(DOCK_SLIDE)
const float entrance = 1.;
#else
uniform float entrance;
#endif
#if defined(DOCK_CLEAR) || defined(DOCK_SOFT) || defined(DOCK_LIFT) || defined(DOCK_SLIDE) || defined(DOCK_ENTRANCE)
const vec4 scene = vec4(0., 0., 0., 1.);
#else
uniform vec4 scene;
#endif
#if !defined(DOCK_CLEAR) && !defined(DOCK_SOFT) && !defined(DOCK_LIFT) && !defined(DOCK_ENTRANCE)
uniform sampler2D prevArtwork;
uniform sampler2D prevSoftArtwork;
uniform vec2 prevMix;
uniform vec2 wallOffset;
#endif
#if defined(DOCK_CLEAR) || defined(DOCK_SLIDE) || defined(DOCK_ENTRANCE)
const vec2 layer = vec2(0.);
#else
uniform vec2 layer;
#endif

#include "glass.frag"

void main() {
    color = dockGlass();
}
