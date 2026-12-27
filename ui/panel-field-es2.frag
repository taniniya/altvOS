#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D wall;
uniform sampler2D artwork;
uniform sampler2D poster;
uniform vec4 tint;
uniform vec3 lower;
uniform vec4 layer; // expansion, wall brightness (-1 for gradient), dimming, poster
uniform vec3 dimColor;

void main() {
    // Match the top-right Slint crop and the second Top Shelf card.
    vec2 pos = vec2(10.4,0.0) + uv*vec2(5.6,6.4);
    vec2 p = pos/vec2(16.0,9.0);
    vec2 coord = (p-0.5)/layer.x+0.5;
    float t = dot(pos,vec2(0.682,0.73135))/(16.0*0.682+9.0*0.73135);
    vec3 rgb = mix(tint.rgb,lower,t);
    if (layer.y>=0.0) rgb = texture2D(wall,coord).rgb*layer.y;
    if (tint.a>0.0) rgb = mix(rgb,texture2D(artwork,coord).rgb,tint.a);
    if (layer.w>0.0) {
        vec2 local = pos-vec2(8.28,1.65);
        const vec2 size = vec2(6.92,3.8925);
        vec2 q = abs(local-size*0.5)-size*0.5+0.20;
        float d = length(max(q,0.0))-0.20;
        rgb = mix(rgb,texture2D(poster,local/size).rgb,1.0-smoothstep(-0.012,0.012,d));
    }
    gl_FragColor = vec4(mix(rgb,dimColor,layer.z*0.733),1.0);
}
