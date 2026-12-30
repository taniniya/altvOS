#version 300 es
precision highp float;
uniform sampler2D artwork;
// x: incoming horizontal UV offset, y: frozen outgoing horizontal UV offset.
uniform vec2 wallOffset;
in vec2 uv;
out vec4 color;

vec2 mirrorWallX(vec2 p, float offset) {
    float x = p.x - offset;
    x = 1. - abs(1. - abs(x));
    return vec2(x, p.y);
}

#if defined(WALL_SHIFT)
uniform vec3 layer; // x: sharp gain
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec2 curP = wallOffset.x != 0. ? mirrorWallX(p, wallOffset.x) : p;
    color = vec4(textureLod(artwork, curP, 0.).rgb * layer.x, 1.);
}
#elif defined(WALL_SLIDE)
uniform sampler2D prevArtwork;
uniform vec3 layer; // x: sharp gain
uniform vec2 prevMix; // x: previous blend weight [0..1], y: previous brightness gain
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec2 curP = wallOffset.x != 0. ? mirrorWallX(p, wallOffset.x) : p;
    vec2 prevP = wallOffset.y != 0. ? mirrorWallX(p, wallOffset.y) : p;
    vec3 rgb = textureLod(artwork, curP, 0.).rgb * layer.x;
    vec3 prevRgb = textureLod(prevArtwork, prevP, 0.).rgb * prevMix.y;
    color = vec4(mix(rgb, prevRgb, prevMix.x), 1.);
}
#else
uniform sampler2D softArtwork;
uniform sampler2D prevArtwork;
uniform sampler2D prevSoftArtwork;
// Sharp and soft contributions, plus the strength of the dimming colour.
// The weights are constant across the whole screen.
uniform vec3 layer;
uniform vec3 dimColor;
// x: previous blend weight [0..1], y: previous total brightness gain.
uniform vec2 prevMix;

void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec2 curP = wallOffset.x != 0. ? mirrorWallX(p, wallOffset.x) : p;
    vec3 rgb = vec3(0.);
    if (layer.x > 0.) rgb += textureLod(artwork, curP, 0.).rgb * layer.x;
    if (layer.y > 0.) rgb += texture(softArtwork, curP).rgb * layer.y;
    if (prevMix.x > 0.) {
        vec2 prevP = wallOffset.y != 0. ? mirrorWallX(p, wallOffset.y) : p;
        vec3 prevRgb;
        if (layer.y > 0. && layer.x == 0.) {
            prevRgb = texture(prevSoftArtwork, prevP).rgb;
        } else {
            prevRgb = textureLod(prevArtwork, prevP, 0.).rgb;
            if (layer.y > 0.) {
                float softRatio = layer.y / (layer.x + layer.y);
                prevRgb = mix(prevRgb, texture(prevSoftArtwork, prevP).rgb, softRatio);
            }
        }
        rgb = mix(rgb, prevRgb * prevMix.y, prevMix.x);
    }
    color = vec4(rgb + dimColor * layer.z, 1.);
}
#endif
