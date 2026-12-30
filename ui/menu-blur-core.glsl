// Shared 5-tap separable Gaussian blur for the floating Context Menu glass.
// Callers supply `source`, `uv`, `step_dir`, and define `texture` on ES 2.
vec4 evalMenuBlur() {
#if __VERSION__ >= 300
    vec2 lo = vec2(0.002);
    vec2 hi = vec2(0.998);
#else
    vec2 lo = vec2(0.004);
    vec2 hi = vec2(0.996);
#endif
    vec3 sum = texture(source, uv).rgb * 0.227027;
    sum += (texture(source, clamp(uv + step_dir * 1.384615, lo, hi)).rgb
          + texture(source, clamp(uv - step_dir * 1.384615, lo, hi)).rgb) * 0.316216;
    sum += (texture(source, clamp(uv + step_dir * 3.230769, lo, hi)).rgb
          + texture(source, clamp(uv - step_dir * 3.230769, lo, hi)).rgb) * 0.070270;
    return vec4(sum, 1.0);
}
