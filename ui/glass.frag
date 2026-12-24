// Included by backdrop.frag. Use the same scene coordinates for the
// clear core and the refracted edge, even during video and wallpaper zoom.
#include "liquid-glass.glsl"
uniform vec4 crop;
uniform vec4 panel;

vec4 dockGlass() {
    // Same G2 superellipse as corners::dock. Distances are in panel heights.
    const float r = (184. * 0.24 + 23.) / 230.;
    const float n = 2.32;
    vec2 side = min(uv, 1. - uv) * vec2(panel.x, 1.);
    // Inside the straight section there is no refraction or highlight.
    // Keep the same transmission, alpha and background coordinates.
    if (side.x >= r && side.y >= .145) {
        return liquidGlass(backgroundAt(crop.xy + uv * crop.zw),
                           vec2(0.), side.y, 0., 1., 0., 0., 0.);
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
    float aa = max(fwidth(d), 0.0001);
    float coverage = smoothstep(-0.5*aa, 0.5*aa, d);
    float slope = glassSlope(d);
    vec2 scale = crop.zw / vec2(panel.x, 1.);
    vec2 p = crop.xy + uv * crop.zw + normal * scale * glassOffset(slope);
    return liquidGlass(backgroundAt(p), normal, d, slope, coverage,
                       panel.y - uv.x, panel.w, 1.-panel.z);
}
