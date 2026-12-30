#version 300 es
#ifdef VIDEO
#extension GL_OES_EGL_image_external_essl3 : require
uniform highp samplerExternalOES movie;
uniform highp mat4 transform;
uniform bool playing;
#endif
precision highp float;
uniform sampler2D artwork;
uniform sampler2D poster;
uniform vec4 region; // cropped origin and size in launcher units, zero for full scene
uniform vec4 card;
uniform sampler2D softArtwork;
uniform sampler2D prevArtwork;
uniform sampler2D prevSoftArtwork;
uniform vec2 prevMix; // x: previous texture blend weight [0..1], y: previous wallDim
uniform vec2 wallOffset; // x: incoming horizontal UV offset, y: frozen outgoing offset
uniform vec3 lower;
uniform float entrance;
uniform float wallDim;
uniform vec4 scene; // animated tint and artwork opacity
uniform vec2 layer; // blur mix, grid dimming
uniform vec3 dimColor;
in vec2 uv;
out vec4 color;

#include "backdrop-core.frag"

#include "glass.frag"

void main() {
    if (crop.z > 0.) {
        color = dockGlass();
        return;
    }
    vec2 point = region.xy + uv*region.zw;
    vec2 p = region.z>0. ? point/vec2(16.,9.) : vec2(uv.x,1.-uv.y);
    vec3 rgb = backgroundAt(p);
    if (region.z>0. && card.z>0.) {
        vec2 local = point-card.xy;
        vec2 q = abs(local-card.zw*.5)-card.zw*.5+.20;
        float dist = length(max(q,0.))-.20;
        vec2 t = local/card.zw;
        vec3 art = texture(poster,t).rgb;
        float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
        art = mix(art, dimColor, layer.y * veil);
        rgb = mix(rgb,art,1.-smoothstep(-.012,.012,dist));
    }
    color = vec4(rgb,1.);
}
