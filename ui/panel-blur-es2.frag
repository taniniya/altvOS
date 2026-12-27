#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D source;
uniform vec4 step_dir; // (dx, dy, 0, pass: 0 horizontal, 1 vertical+mask)
uniform vec4 mask;     // (left_inner, bottom_inner, feather_x, feather_y) in launcher units
const vec2 extent = vec2(5.6, 6.4);

void main() {
    vec2 step = step_dir.xy;
    vec3 sum = texture2D(source, uv).rgb * 0.340;
    sum += (texture2D(source, uv + step * 0.95).rgb + texture2D(source, uv - step * 0.95).rgb) * 0.245;
    sum += (texture2D(source, uv + step * 1.95).rgb + texture2D(source, uv - step * 1.95).rgb) * 0.085;
    if (step_dir.w < 0.5) {
        gl_FragColor = vec4(sum, 1.0);
        return;
    }
    vec2 pos = uv * extent;
    vec2 over = max(vec2(mask.x - pos.x, pos.y - mask.y), vec2(0.0));
    float dist = length(over / mask.zw);
    float alpha = 1.0 - smoothstep(0.0, 1.0, dist);
    gl_FragColor = vec4(sum * 0.92, alpha * 0.88);
}
