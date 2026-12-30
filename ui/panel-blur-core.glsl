// Shared 5-tap separable Gaussian blur + feathered Control Center mask.
// Callers supply `source`, `uv`, `step_dir`, `mask`, and define `texture` on ES 2.
const vec2 extent = vec2(5.6, 6.4);

vec4 evalPanelBlur() {
    vec2 step = step_dir.xy;
    vec3 sum = texture(source, uv).rgb * 0.340;
    sum += (texture(source, uv + step * 0.95).rgb + texture(source, uv - step * 0.95).rgb) * 0.245;
    sum += (texture(source, uv + step * 1.95).rgb + texture(source, uv - step * 1.95).rgb) * 0.085;
    if (step_dir.w < 0.5) {
        return vec4(sum, 1.0);
    }
    vec2 pos = uv * extent;
    vec2 over = max(vec2(mask.x - pos.x, pos.y - mask.y), vec2(0.0));
    float dist = length(over / mask.zw);
    float alpha = 1.0 - smoothstep(0.0, 1.0, dist);
    return vec4(sum * 0.92, alpha * 0.88);
}
