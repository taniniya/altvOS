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
#elif defined(WALL_SOFT_ONLY)
uniform sampler2D softArtwork;
uniform vec3 layer; // y: soft gain, z: dim weight
uniform vec3 dimColor;
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    color = vec4(texture(softArtwork, p).rgb * layer.y + dimColor * layer.z, 1.);
}
#elif defined(WALL_SOFT_MIX)
uniform sampler2D softArtwork;
uniform vec3 layer; // x: sharp gain, y: soft gain, z: dim weight
uniform vec3 dimColor;
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec3 rgb = textureLod(artwork, p, 0.).rgb * layer.x + texture(softArtwork, p).rgb * layer.y;
    color = vec4(rgb + dimColor * layer.z, 1.);
}
#elif defined(WALL_ENTRANCE)
uniform vec3 layer; // x: sharp gain, y: invScale = 1 / (0.76 + 0.24 * entrance), z: mistAlpha
// wallOffset.x: screen-top split Y [0..1] above which mist blends in shader; wallOffset.y: isLight
void main() {
    vec2 p = vec2(uv.x, 1. - uv.y);
    vec2 z = (p - 0.5) * layer.y + 0.5;
    z = 1. - abs(1. - abs(z));
    vec3 rgb = textureLod(artwork, z, 0.).rgb * layer.x;
    if (layer.z > 0. && p.y < wallOffset.x) {
        vec3 c0 = mix(vec3(0.0627, 0.1647, 0.2157), vec3(0.8549, 0.8667, 0.9020), wallOffset.y);
        vec3 c1 = mix(vec3(0.0275, 0.0627, 0.0784), vec3(0.7765, 0.7922, 0.8353), wallOffset.y);
        rgb = mix(rgb, mix(c0, c1, 0.39286 * p.x + 0.60714 * p.y), layer.z);
    }
    color = vec4(rgb, 1.);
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
