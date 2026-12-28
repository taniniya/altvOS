#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D source;
uniform vec2 step_dir;

void main() {
    vec2 lo = vec2(0.004);
    vec2 hi = vec2(0.996);
    vec3 sum = texture2D(source, uv).rgb * 0.227027;
    sum += (texture2D(source, clamp(uv + step_dir * 1.384615, lo, hi)).rgb
          + texture2D(source, clamp(uv - step_dir * 1.384615, lo, hi)).rgb) * 0.316216;
    sum += (texture2D(source, clamp(uv + step_dir * 3.230769, lo, hi)).rgb
          + texture2D(source, clamp(uv - step_dir * 3.230769, lo, hi)).rgb) * 0.070270;
    gl_FragColor = vec4(sum, 1.0);
}
