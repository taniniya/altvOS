#version 300 es
precision mediump float;
in vec2 uv;
out vec4 color;
uniform sampler2D source;
uniform vec2 step_dir;

void main() {
    vec2 lo = vec2(0.002);
    vec2 hi = vec2(0.998);
    vec3 sum = texture(source, uv).rgb * 0.227027;
    sum += (texture(source, clamp(uv + step_dir * 1.384615, lo, hi)).rgb
          + texture(source, clamp(uv - step_dir * 1.384615, lo, hi)).rgb) * 0.316216;
    sum += (texture(source, clamp(uv + step_dir * 3.230769, lo, hi)).rgb
          + texture(source, clamp(uv - step_dir * 3.230769, lo, hi)).rgb) * 0.070270;
    color = vec4(sum, 1.0);
}
