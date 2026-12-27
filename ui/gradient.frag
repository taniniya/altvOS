#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
#ifdef ARTWORK
uniform sampler2D artwork;
#endif
uniform vec4 first;
uniform vec3 last;
#ifndef ARTWORK
uniform vec3 dimColor;
#endif

void main() {
#ifdef ARTWORK
    // At full opacity the tint contributes nothing. Keep the texture
    // lookup outside the branch so derivatives remain well defined.
    vec3 art = texture(artwork, vec2(uv.x, 1.-uv.y)).rgb;
    if (first.a == 1.) {
        color = vec4(art, 1.);
        return;
    }
#endif
    float t = smoothstep(0., 1., 0.60*uv.x + 0.68*(1.-uv.y));
    vec3 rgb = mix(first.rgb, last, t);
#ifdef ARTWORK
    color = vec4(mix(rgb, art, first.a), 1.);
#else
    color = vec4(mix(rgb, dimColor, first.a * (187./255.)), 1.);
#endif
}
