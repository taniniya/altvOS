// Shared background sampling core for backdrop.frag (ES 3) and backdrop-es2.frag (ES 2).
// Mirrors horizontal edges seamlessly during tvOS-style directional Top Shelf slides.
vec2 mirrorWallX(vec2 p, float offset) {
    float x = p.x - offset;
    x = 1. - abs(1. - abs(x));
    return vec2(x, p.y);
}

vec3 backgroundAt(vec2 p) {
    if (entrance < 1.) {
        p = (p - 0.5) / mix(0.76, 1., entrance) + 0.5;
        p = 1. - abs(1. - abs(p));
    }
    vec2 curP = wallOffset.x != 0. ? mirrorWallX(p, wallOffset.x) : p;
    vec3 rgb;
    if (scene.a > 0.) {
        vec3 artRgb;
        if (layer.x == 1.) {
            artRgb = texture(softArtwork, curP).rgb;
        } else {
#if __VERSION__ >= 300
            artRgb = textureLod(artwork, curP, 0.).rgb;
#else
            artRgb = texture(artwork, curP).rgb;
#endif
            if (layer.x > 0.) artRgb = mix(artRgb, texture(softArtwork, curP).rgb, layer.x);
        }
        artRgb *= 1. - wallDim;
        if (scene.a == 1.) {
            rgb = artRgb;
        } else {
            vec3 grad = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*p.x + 0.68*p.y));
            rgb = mix(grad, artRgb, scene.a);
        }
    } else {
        rgb = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*p.x + 0.68*p.y));
    }
    if (prevMix.x > 0.) {
        vec2 prevP = wallOffset.y != 0. ? mirrorWallX(p, wallOffset.y) : p;
        vec3 prevRgb;
        if (layer.x == 1.) {
            prevRgb = texture(prevSoftArtwork, prevP).rgb;
        } else {
#if __VERSION__ >= 300
            prevRgb = textureLod(prevArtwork, prevP, 0.).rgb;
#else
            prevRgb = texture(prevArtwork, prevP).rgb;
#endif
            if (layer.x > 0.) prevRgb = mix(prevRgb, texture(prevSoftArtwork, prevP).rgb, layer.x);
        }
        prevRgb *= 1. - prevMix.y;
        rgb = mix(rgb, prevRgb, prevMix.x);
    }
#ifdef VIDEO
    if (playing) rgb = texture(movie, (transform*vec4(p.x,1.-p.y,0.,1.)).xy).rgb;
#endif
    float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
    return mix(rgb, dimColor, layer.y * veil);
}
