// Shared by backdrop.frag and dock-es2.frag. Keep the contour, refraction,
// tint and highlights identical for the two renderers.
uniform vec4 crop;
uniform vec4 panel;

// Match the ES 2 soft-program switch in Dock::draw.
const float softLift = .70;
const float invSoftLift = 1. / softLift;
#ifdef DOCK_SOFT
const bool dockSoftOnly = true;
#else
const bool dockSoftOnly = false;
#endif

vec2 dockCoord(vec2 p) {
    vec2 c = clamp(p, vec2(0.001), vec2(0.999));
    if (entrance < 1.) {
        c = (c - 0.5) / mix(0.76, 1., entrance) + 0.5;
        c = 1. - abs(1. - abs(c));
    }
    return c;
}

// Keep the footprint contiguous. Widely spaced copies of the original
// wallpaper show up as double edges in the narrow gaps between tiles.
vec3 dockDetail(vec2 c, vec2 refraction, float edge) {
#if __VERSION__ >= 300
    // Use the existing mip chain. Dispersion runs at rest on Row 0 and folds out
    // at compile time in the motion variants (lift, slide, entrance, soft).
#if defined(DOCK_ENTRANCE)
    // Pure bilinear level-0 read during the 720 ms entrance zoom (half the texel
    // fetches of trilinear on Mali-G31; resting DOCK_CLEAR restores mip+dispersion).
    return textureLod(artwork, c, 0.).rgb;
#else
    float lod = mix(.60, .20, edge);
    vec3 detail = textureLod(artwork, c, lod).rgb;
#if defined(DOCK_CLEAR)
    if (edge > 0.) {
#elif !defined(DOCK_SOFT) && !defined(DOCK_LIFT) && !defined(DOCK_SLIDE)
    if (edge > 0. && panel.z == 0. && prevMix.x == 0. && entrance >= 1.) {
#else
    if (false) {
#endif
        vec2 split = refraction * .014;
        if (dot(split, split) > 1e-10) {
            detail.r = textureLod(artwork, c - split, lod).r;
            detail.b = textureLod(artwork, c + split, lod).b;
        }
    }
    return detail;
#endif
#else
    // Three overlapping bilinear footprints on the single-level wallpaper.
    // Interpolate the red and blue rays inside that triangle to avoid extra taps.
    float radius = mix(.94, .55, edge);
    vec2 d = vec2(1. / 1920., 1. / 1080.) * radius;
    vec3 top = texture(artwork, c + vec2(0., d.y)).rgb;
    vec3 left = texture(artwork, c + vec2(-.866, -.5) * d).rgb;
    vec3 right = texture(artwork, c + vec2(.866, -.5) * d).rgb;
    vec3 mean = (top + left + right) * (1. / 3.);
    // The horizontal span of the triangle is sqrt(3) times its radius.
    vec2 split = refraction * (vec2(1920. * .57735 * .014, 1080. * .014) / radius);
    vec2 delta = (top.rb - mean.rb) * split.y + (right.rb - left.rb) * split.x;
    // Keep a centre sample on mediump GPUs. Reducing the radius alone
    // can round opposite taps to the same texel on one side of the panel.
    vec3 detail = mix(texture(artwork, c).rgb, mean, .38);
    return vec3(detail.r - delta.x, detail.g, detail.b + delta.y);
#endif
}

vec3 dockScene(vec2 p, vec2 refraction, float slope, float lifted, float isLight) {
    vec2 c = dockCoord(p + refraction);
    vec3 rgb;
#ifdef VIDEO
    if (playing) {
        rgb = texture(movie, (transform*vec4(c.x,1.-c.y,0.,1.)).xy).rgb;
        if (slope > 0.) {
            vec2 split = refraction * (.010 * (1. - .5 * lifted));
            if (dot(split, split) > 1e-10) {
                vec2 cR = dockCoord(p + refraction - split);
                vec2 cB = dockCoord(p + refraction + split);
                rgb.r = texture(movie, (transform*vec4(cR.x,1.-cR.y,0.,1.)).xy).r;
                rgb.b = texture(movie, (transform*vec4(cB.x,1.-cB.y,0.,1.)).xy).b;
            }
        }
    } else
#endif
    {
#if !defined(DOCK_CLEAR) && !defined(DOCK_SOFT) && !defined(DOCK_LIFT) && !defined(DOCK_ENTRANCE)
        vec2 cCur = wallOffset.x != 0.
            ? clamp(vec2(1. - abs(1. - abs(c.x - wallOffset.x)), c.y), vec2(0.001), vec2(0.999))
            : c;
#else
        vec2 cCur = c;
#endif
        if (scene.a > 0.) {
            if (dockSoftOnly || lifted >= softLift) {
                rgb = texture(softArtwork, cCur).rgb;
            } else {
                // Keep the gaps lightly diffused and the refracting lip clear.
                float edge = smoothstep(0., 1., slope);
#if __VERSION__ < 300 && defined(DOCK_SINGLE_TAP)
                rgb = texture(artwork, cCur).rgb;
#else
                rgb = dockDetail(cCur, refraction, edge);
#endif
#if !defined(DOCK_SLIDE) && !defined(DOCK_ENTRANCE)
                // Skip softArtwork taps during 230 ms wallpaper crossfades and home entrance;
                // resting DOCK_CLEAR / full pass immediately restores restBlur on settle.
#if !defined(DOCK_CLEAR) && !defined(DOCK_SOFT) && !defined(DOCK_LIFT)
                if ((prevMix.x == 0. && entrance >= 1.) || lifted > 0.)
#endif
                {
                    vec3 soft = texture(softArtwork, cCur).rgb;
                    float restBlur = mix(.15, .03, edge);
                    float blur = mix(restBlur, 1., lifted * invSoftLift);
                    rgb = mix(rgb, soft, blur);
                }
#endif
            }
            rgb *= 1. - wallDim;
            if (scene.a < 1.) {
                vec3 grad = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*c.x + 0.68*c.y));
                rgb = mix(grad, rgb, scene.a);
            }
        } else {
            rgb = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*c.x + 0.68*c.y));
        }
#if !defined(DOCK_CLEAR) && !defined(DOCK_SOFT) && !defined(DOCK_LIFT) && !defined(DOCK_ENTRANCE)
        if (prevMix.x > 0.) {
            vec2 cPrev = wallOffset.y != 0.
                ? clamp(vec2(1. - abs(1. - abs(c.x - wallOffset.y)), c.y), vec2(0.001), vec2(0.999))
                : c;
            vec3 prevRgb;
            if (dockSoftOnly || lifted >= softLift) {
                prevRgb = texture(prevSoftArtwork, cPrev).rgb;
            } else {
                float edge = smoothstep(0., 1., slope);
#if __VERSION__ >= 300
                float lod = mix(.60, .20, edge);
                prevRgb = textureLod(prevArtwork, cPrev, lod).rgb;
#else
                prevRgb = texture(prevArtwork, cPrev).rgb;
#endif
#if !defined(DOCK_SLIDE)
                if (lifted > 0.) {
                    vec3 prevSoft = texture(prevSoftArtwork, cPrev).rgb;
                    float restBlur = mix(.15, .03, edge);
                    float blur = mix(restBlur, 1., lifted * invSoftLift);
                    prevRgb = mix(prevRgb, prevSoft, blur);
                }
#endif
            }
            prevRgb *= 1. - prevMix.y;
            rgb = mix(rgb, prevRgb, prevMix.x);
        }
#endif
    }
    float veil = mix(0.24, 0.32, isLight);
    return mix(rgb, dimColor, layer.y * veil);
}

vec3 dockTone(vec3 base, float lifted, float isLight, out float luma, out vec3 vivid) {
    luma = dot(base, vec3(0.299, 0.587, 0.114));
    vivid = mix(vec3(luma), base, mix(1.18, 1.08, lifted));
    // Tint only the lifted Dock, leaving the wallpaper colour intact at rest.
    vec3 darkG = vivid * .90 + vec3(.082, .090, .104);
    vec3 lightG = mix(vivid, vec3(.98, .98, 1.), .30);
    return mix(base, mix(darkG, lightG, isLight), lifted);
}

vec4 dockGlass() {
    // Same G2 superellipse as corners::dock. Distances are in panel heights.
    const float r = (184. * 0.24 + 23.) / 230.;
    const float n = 2.32;
    const float bevel = 0.19;
    vec2 side = min(uv, 1. - uv) * vec2(panel.x, 1.);
#if defined(DOCK_CLEAR) || defined(DOCK_SLIDE) || defined(DOCK_ENTRANCE)
    const float lifted = 0.;
#else
    float lifted = panel.z;
#endif
    float isLight = step(0.5, dimColor.r);
    float dx = panel.y - uv.x;
    vec2 baseP = crop.xy + uv * crop.zw;

    // A shallow cylindrical lens spans the whole Dock. Its centre line
    // and perimeter stay pinned to the scene, independent of tile focus.
#ifndef DOCK_SOFT
    float y = .5 - uv.y;
    float crown = y * (1. - 4. * y * y) * smoothstep(r, 2. * r, side.x);
    baseP.y += crop.w * (.14 * max(1. - lifted * invSoftLift, 0.)) * crown;
#endif
    // ES 2 normally redraws just the rim while focus moves over clear glass.
    // On Mali-470 a single sampling path is faster for these narrow strips.
#ifndef DOCK_CLEAR
    if (side.x >= r && side.y >= bevel) {
        vec3 col = dockScene(baseP, vec2(0.), 0., lifted, isLight);
        if (lifted > 0.) {
            float luma;
            vec3 vivid;
            col = dockTone(col, lifted, isLight, luma, vivid);
        }
        return vec4(clamp(col, 0., 1.), 1.0);
    }
#endif
    float d = min(side.x, side.y);
    vec2 normal = side.x < side.y ? vec2(1.,0.) : vec2(0.,1.);
    if (max(side.x, side.y) < r) {
        vec2 q = 1. - side / r;
        if (min(q.x, q.y) > 0.) {
            vec2 grad = pow(q, vec2(n - 1.));
            float gradLen = length(grad);
            if (gradLen > 1e-4) {
                normal = grad / gradLen;
                float norm = pow(dot(grad, q), 1. / n);
                d = r * (1. - norm) * pow(norm, n - 1.) / gradLen;
            }
        }
    }
    normal *= sign(0.5 - uv);
#if __VERSION__ >= 300 || defined(GL_OES_standard_derivatives)
    float aa = max(fwidth(d), 0.0001);
#else
    const float aa = 1.0 / 194.0;
#endif
    float coverage = smoothstep(-0.5*aa, 0.5*aa, d);
    float slope = clamp(1. - max(d, 0.) / bevel, 0., 1.);
    float bend = slope * slope;
    // Join the rounded lip to the body with zero offset and zero slope.
    float wave = (1. - slope) * bend * 6.75;
    vec2 scale = crop.zw / vec2(panel.x, 1.);
    vec2 refraction = normal * scale * (mix(.051, .014, lifted) * wave);
    vec3 base = dockScene(baseP, refraction, slope, lifted, isLight);
    float luma;
    vec3 vivid;
    vec3 col = dockTone(base, lifted, isLight, luma, vivid);
    if (slope > 0.) {
        float focus = exp2(-72. * dx * dx) * (1. - lifted);
        vec2 light = normalize(vec2(dx * 0.8 + .22, .55 + .18 * panel.w));
        float facing = dot(normal, light);
        float spec = facing * facing;
        float corner = smoothstep(0.12, 0.65, abs(normal.x));
        float rim = 1. - smoothstep(.001, .011, d);
        // Subtle 3D rounded-meniscus highlight along the curved shoulder (~5px from edge).
        float sd = (d - 0.022) / 0.014;
        float shoulder = exp2(-sd * sd) * (1. - lifted);
        // Total internal reflection: edge caustic and Fresnel rim pick up the color
        // of bright scene light passing through the glass edge.
        vec3 rimTint = mix(vec3(1.0), clamp(vivid * 1.55, 0.0, 1.35), 0.58 * (1. - lifted));
        vec3 causticTint = mix(vec3(1.0), clamp(vivid * 1.40, 0.0, 1.35), 0.65 * (1. - lifted));
        col += causticTint * (bend * (.012 + .085 * luma + .028 * facing + .042 * focus + .024 * corner));
        col += causticTint * (shoulder * (.019 + .046 * luma + .014 * facing + .018 * corner));
        col += rimTint * (rim * (.14 + .09 * lifted + .24 * luma + .22 * spec * spec + .14 * corner + .15 * focus) * (.74 + .26 * facing));
    }
    return vec4(clamp(col, 0., 1.), coverage);
}
