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

// Fold the unused gradient, entrance and transition paths out of the static programs.
#if defined(DOCK_LIFT) || defined(DOCK_SLIDE) || defined(DOCK_ENTRANCE)
#define DOCK_SINGLE_TAP
#endif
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

// Use the original RGB565 wallpaper and the existing 64x36 soft texture.
#define texture texture2D
#include "glass.frag"

void main() {
    gl_FragColor = dockGlass();
}
