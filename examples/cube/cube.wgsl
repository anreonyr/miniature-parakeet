struct Output {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) shade: f32,
}
@group(0) @binding(0) var<uniform> transform: mat4x4f;
@group(0) @binding(1) var pattern: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;

@vertex fn vertex(@location(0) p: vec3f, @location(1) uv: vec2f,
                  @location(2) shade: f32) -> Output {
    return Output(transform * vec4f(p, 1.0), uv, shade);
}

@fragment fn fragment(v: Output) -> @location(0) vec4f {
    let color = textureSample(pattern, tex_sampler, v.uv);
    return vec4f(color.rgb * v.shade, 1.0);
}
