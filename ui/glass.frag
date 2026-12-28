// Shared by backdrop.frag and dock-es2.frag. Keep the contour, refraction,
// tint and highlights identical for the two renderers.
uniform vec4 crop;
uniform vec4 panel;

// ES2 can omit the sharp sampler once both blends have reached the soft
// texture. Keep the actual lift for refraction, tone and moving highlights.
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

vec3 dockOpticalClear(vec2 c) {
    // Uniform, clear Liquid Glass optical smoothing (LOD 1.30, ~2.5px) across the
    // entire capsule — matches tvOS 26/27 videos with zero frosted-center transition.
    const float lod = 1.30;
#if __VERSION__ >= 300
    const vec2 dx = vec2(0.0006, 0.0011);
#else
    // At 1080p the single-level samples straddle 1.46 pixels on each axis.
    const vec2 dx = vec2(0.00076, 0.00135);
#endif
    return 0.25 * (
        textureLod(artwork, clamp(c + vec2( dx.x,  dx.y), vec2(0.001), vec2(0.999)), lod).rgb +
        textureLod(artwork, clamp(c + vec2(-dx.x,  dx.y), vec2(0.001), vec2(0.999)), lod).rgb +
        textureLod(artwork, clamp(c + vec2( dx.x, -dx.y), vec2(0.001), vec2(0.999)), lod).rgb +
        textureLod(artwork, clamp(c + vec2(-dx.x, -dx.y), vec2(0.001), vec2(0.999)), lod).rgb
    );
}

vec3 dockInterior(vec2 p, float lifted) {
    vec2 c = dockCoord(p);
    vec3 rgb;
    if (scene.a > 0.) {
        if (dockSoftOnly || lifted >= 0.55) {
            rgb = texture(softArtwork, c).rgb * (1. - wallDim);
        } else if (lifted > 0.01) {
            vec3 clear = textureLod(artwork, c, 1.30).rgb;
            vec3 soft = texture(softArtwork, c).rgb;
            rgb = mix(clear, soft, lifted / 0.55) * (1. - wallDim);
        } else {
            rgb = dockOpticalClear(c) * (1. - wallDim);
        }
        if (scene.a < 1.) {
            vec3 grad = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*c.x + 0.68*c.y));
            rgb = mix(grad, rgb, scene.a);
        }
    } else {
        rgb = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*c.x + 0.68*c.y));
    }
#ifdef VIDEO
    if (playing) rgb = texture(movie, (transform*vec4(c.x,1.-c.y,0.,1.)).xy).rgb;
#endif
    float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
    return mix(rgb, dimColor, layer.y * veil);
}

vec3 dockBevel(vec2 p, vec2 refractVec, float disp, float slope, float lifted) {
    vec2 cG = dockCoord(p + refractVec);
    vec3 rgb;
    if (scene.a > 0.) {
        if (dockSoftOnly || lifted >= 0.70) {
            rgb = texture(softArtwork, cG).rgb * (1. - wallDim);
        } else {
            // Smooth liquid optical clarity: LOD 1.30 -> 0.85 (no harsh grainy edge,
            // no matte jump into the center).
            float bevelLod = mix(1.30, 0.85, smoothstep(0.0, 0.85, slope));
            vec2 cR = dockCoord(p + refractVec * (1. - disp));
            vec2 cB = dockCoord(p + refractVec * (1. + disp));
            vec3 refracted = vec3(
                textureLod(artwork, cR, bevelLod).r,
                textureLod(artwork, cG, bevelLod).g,
                textureLod(artwork, cB, bevelLod).b
            );
            if (lifted > 0.01) {
                vec3 soft = texture(softArtwork, cG).rgb;
                rgb = mix(refracted, soft, lifted / 0.70) * (1. - wallDim);
            } else {
                rgb = refracted * (1. - wallDim);
            }
        }
        if (scene.a < 1.) {
            vec3 grad = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*cG.x + 0.68*cG.y));
            rgb = mix(grad, rgb, scene.a);
        }
    } else {
        rgb = mix(scene.rgb, lower, smoothstep(0., 1., 0.60*cG.x + 0.68*cG.y));
    }
#ifdef VIDEO
    if (playing) {
        vec2 cR = dockCoord(p + refractVec * (1. - disp));
        vec2 cB = dockCoord(p + refractVec * (1. + disp));
        rgb = vec3(
            texture(movie, (transform*vec4(cR.x,1.-cR.y,0.,1.)).xy).r,
            texture(movie, (transform*vec4(cG.x,1.-cG.y,0.,1.)).xy).g,
            texture(movie, (transform*vec4(cB.x,1.-cB.y,0.,1.)).xy).b
        );
    }
#endif
    float veil = mix(0.24, 0.32, step(0.5, dimColor.r));
    return mix(rgb, dimColor, layer.y * veil);
}

vec3 dockTone(vec3 base, float lifted, float isLight, out float luma, out vec3 vivid) {
    luma = dot(base, vec3(0.299, 0.587, 0.114));
    vivid = mix(vec3(luma), base, mix(1.18, 1.08, lifted));
    // High-transmission clear Liquid Glass at bottom (preserves bright colors & contrast);
    // luminous frosted vibrancy when lifted over the blurred grid.
    vec3 darkG = mix(vivid * 0.93 + vec3(0.010, 0.012, 0.016),
                     vivid * 0.90 + vec3(0.082, 0.090, 0.104), lifted);
    vec3 lightG = mix(mix(vivid, vec3(0.96, 0.97, 1.00), 0.12),
                      mix(vivid, vec3(0.98, 0.98, 1.00), 0.30), lifted);
    return mix(darkG, lightG, isLight);
}

vec4 dockGlass() {
    // Same G2 superellipse as corners::dock. Distances are in panel heights.
    const float r = (184. * 0.24 + 23.) / 230.;
    const float n = 2.32;
    const float bevel = 0.19;
    vec2 side = min(uv, 1. - uv) * vec2(panel.x, 1.);
#ifdef DOCK_CLEAR
    const float lifted = 0.;
#else
    float lifted = panel.z;
#endif
    float isLight = step(0.5, dimColor.r);
    float dx = panel.y - uv.x;
    vec2 baseP = crop.xy + uv * crop.zw;
    if (side.x >= r && side.y >= bevel) {
        float luma;
        vec3 vivid;
        vec3 col = dockTone(dockInterior(baseP, lifted), lifted, isLight, luma, vivid);
        return vec4(clamp(col, 0., 1.), 1.0);
    }
    vec2 q = max(1. - side / r, 0.);
    float d = min(side.x, side.y);
    vec2 normal = side.x < side.y ? vec2(1.,0.) : vec2(0.,1.);
    if (min(q.x,q.y) > 0.) {
        vec2 grad = pow(q, vec2(n - 1.));
        normal = normalize(grad);
        float norm = pow(dot(grad,q), 1./n);
        d = r * (1. - norm) * pow(norm, n - 1.) / max(length(grad), 1e-8);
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
    vec3 base;
    if (slope > 0.) {
        // Balanced seamless convex rim wave (+normal, inward) across the visible
        // 23px glass lip: 0px at d=0 (exact edge alignment), gentle +8.7px peak at
        // d~14.5px, min derivative 0.55 (no arches or icicle streaks).
        float u = clamp(1. - slope, 0., 1.);
        float wave = u * (slope * slope) * 6.75;
        vec2 scale = crop.zw / vec2(panel.x, 1.);
        float amp = mix(0.038, 0.014, lifted);
        vec2 refractVec = normal * scale * (amp * wave);
        float disp = 0.010 * (1. - 0.5 * lifted);
        base = dockBevel(baseP, refractVec, disp, slope, lifted);
    } else {
        base = dockInterior(baseP, lifted);
    }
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
        col += causticTint * (shoulder * (.010 + .038 * luma + .014 * facing + .018 * corner));
        col += rimTint * (rim * (.14 + .09 * lifted + .24 * luma + .22 * spec * spec + .14 * corner + .15 * focus) * (.74 + .26 * facing));
    }
    return vec4(clamp(col, 0., 1.), coverage);
}
